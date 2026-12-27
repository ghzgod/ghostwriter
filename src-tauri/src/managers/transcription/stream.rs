//! The worker thread behind a recording's live decode, and the calls that
//! start, finish and cancel it.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::Duration;

use anyhow::Result;
use log::{info, warn};

use super::events::{emit_working_phase, StreamWorkKind};
use super::live::LiveSession;
use super::outcome::RunOutcome;
use super::policy::{live_decode, ModelTraits};
use super::router::{drain_commands, drain_until_finalize, StreamCmd, StreamWorkerGuard};
use super::TranscriptionManager;
use crate::engine_supervisor::{EngineError, LoadedInfo};
use crate::settings::get_settings;

/// Waits for the worker before this one to end, then takes its place. `false`
/// when the dictation was cancelled first.
fn claim_slot(slot: &AtomicU64, id: u64, cancelled: &AtomicBool) -> bool {
    while slot
        .compare_exchange(0, id, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        if cancelled.load(Ordering::Acquire) {
            return false;
        }
        thread::sleep(Duration::from_millis(5));
    }
    true
}

/// Whether another model than the one the live decode `began` with is loaded.
/// None at all keeps what is decoded: there may be nothing better.
pub(super) fn is_other_model(loaded: Option<&str>, began: &str) -> bool {
    loaded.is_some_and(|loaded| loaded != began)
}

impl TranscriptionManager {
    /// Begin a recording's live decode on the held engine's session. Audio
    /// frames pushed via [`StreamRouter::feed`](super::StreamRouter::feed)
    /// (captured directly by the audio recorder) are streamed, with preview
    /// text emitted to the overlay as `StreamTextEvent`, or cut into long-form
    /// chunks decoded as the recording goes; [`live_decode`] picks which.
    ///
    /// Non-blocking: spawns a worker that waits for any in-progress model load,
    /// then begins the live decode the loaded model calls for. With none, the
    /// worker idles until finalize/cancel and reports `None` so the caller
    /// falls back to batch transcription. Frames sent before the decode begins
    /// queue on the channel and are not lost.
    ///
    /// A cancelled worker can still be in the middle of a decode. The new one
    /// takes audio from the start all the same and waits for it to end.
    pub fn start_stream(&self, dictation: u64) {
        if self.router.is_open() {
            warn!("start_stream called while a stream is already open");
            return;
        }
        let id = self.worker_ids.fetch_add(1, Ordering::Relaxed);
        let (commands, cancelled) = self.router.open();
        self.live_running.store(false, Ordering::Release);

        let tm = self.clone();
        thread::spawn(move || {
            crate::helpers::priority::raise_current_thread();
            if claim_slot(&tm.worker_slot, id, &cancelled) {
                tm.stream_worker(commands, cancelled, id, dictation)
            }
        });
    }

    fn stream_worker(
        &self,
        commands: mpsc::Receiver<StreamCmd>,
        cancelled: Arc<AtomicBool>,
        id: u64,
        dictation: u64,
    ) {
        let _exit = StreamWorkerGuard {
            worker_id: id,
            active_stream_worker: self.worker_slot.clone(),
            stream_active: self.live_running.clone(),
            router: self.router.clone(),
            cancelled: cancelled.clone(),
        };
        // The worker before this one has ended, so none of its words follow.
        self.forget_early_words();

        // start_stream races the background load kicked off when recording
        // starts, and that load can be for the model selected before.
        self.wait_for_load();
        let selected = match cancelled.load(Ordering::Acquire) {
            true => false,
            false => match self.require_selected_model() {
                Ok(_) => true,
                Err(e) => {
                    warn!("No live words: {e}");
                    false
                }
            },
        };

        let model_id = self.get_current_model().unwrap_or_default();
        let session = self
            .engine
            .loaded()
            .filter(|_| selected)
            .and_then(|info| self.open_live(&info, &model_id, dictation));
        let Some(session) = session else {
            // No live decode: the finished recording goes through batch.
            self.router.clear(&cancelled);
            drain_until_finalize(commands);
            return;
        };
        self.mark_used();
        self.serve(session, &model_id, commands, &cancelled);
    }

    /// Starts the live decode the loaded model supports. The loaded model, not
    /// the registry entry, decides what the run path may use.
    fn open_live<'a>(
        &'a self,
        info: &LoadedInfo,
        model_id: &str,
        dictation: u64,
    ) -> Option<LiveSession<'a>> {
        let caps = &info.capabilities;
        info!(
            "Live preview for '{}': arch={} variant={} streaming={} translate={} languages={:?}",
            model_id,
            info.arch,
            info.variant,
            caps.supports_streaming,
            caps.supports_translate,
            caps.languages,
        );
        let chunking = get_settings(&self.app_handle).long_form_chunking;
        let mode = live_decode(ModelTraits::of(info), chunking);
        LiveSession::begin(self, mode, info, model_id, dictation)
    }

    /// Applies queued commands to `session` until the stream ends. Dropping
    /// the session on return resets the worker's stream.
    fn serve(
        &self,
        mut session: LiveSession<'_>,
        model_id: &str,
        commands: mpsc::Receiver<StreamCmd>,
        cancelled: &AtomicBool,
    ) {
        let is_cancelled = || cancelled.load(Ordering::Acquire);
        let mut backlog: Vec<StreamCmd> = Vec::new();
        // Another model can be chosen while the recording runs. Pieces decoded
        // by two models never make one text.
        let mut replaced = false;
        loop {
            let mut pending = std::mem::take(&mut backlog);
            if pending.is_empty() {
                // A preview's interval can wake the loop with no command.
                let woke = match session.preview_wait() {
                    Some(wait) => match commands.recv_timeout(wait) {
                        Ok(cmd) => Some(cmd),
                        Err(mpsc::RecvTimeoutError::Timeout) => None,
                        Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    },
                    None => match commands.recv() {
                        Ok(cmd) => Some(cmd),
                        Err(_) => return,
                    },
                };
                pending.extend(woke);
            }
            // Take everything already queued, so a slow preview can never
            // run once per queued frame.
            pending.extend(commands.try_iter());
            let drained = drain_commands(pending);
            for pcm in drained.feeds {
                // Audio queued ahead of a cancel is dropped, not decoded.
                if is_cancelled() {
                    continue;
                }
                self.mark_used();
                session.feed(pcm);
                replaced |= is_other_model(self.get_current_model().as_deref(), model_id);
            }
            match drained.end {
                Some(StreamCmd::Finalize { reply, samples }) => {
                    let result = match is_cancelled() {
                        true => Err(EngineError::Cancelled),
                        false => session.finish(samples),
                    };
                    replaced |= is_other_model(self.get_current_model().as_deref(), model_id);
                    let result = match result {
                        Ok(_) if replaced => {
                            info!("The model changed during the recording; decoding it whole");
                            Ok(None)
                        }
                        done => done,
                    };
                    let live = |outcome| (outcome, model_id.to_owned());
                    let _ = reply.send(result.map(|done| done.map(live)));
                    return;
                }
                Some(StreamCmd::Cancel) => return,
                Some(StreamCmd::Feed(_)) | None => {}
            }
            // More arrived while decoding: apply it before any preview.
            backlog.extend(commands.try_iter());
            if backlog.is_empty() && !is_cancelled() {
                session.preview_if_due(self.router.stop_requested());
            }
        }
    }

    /// Closes the live decode and hands back its result. `recorded_samples`
    /// is the whole recording's length; a chunked decode that saw fewer
    /// samples yields nothing.
    ///
    /// `Ok(None)`: no usable live result, so the caller transcribes in batch.
    /// `Err`: the transcription was cancelled. No timeout applies, since
    /// waiting behind a model load is only a place in line and the engine
    /// already limits finalize to the audio left to decode.
    pub(super) fn finalize_live(
        &self,
        recorded_samples: usize,
    ) -> Result<Option<(RunOutcome, String)>> {
        let Some(route) = self.router.take() else {
            return Ok(None);
        };
        let (reply, inbox) = mpsc::channel();
        let request = StreamCmd::Finalize {
            samples: recorded_samples,
            reply,
        };
        if route.tx.send(request).is_err() {
            return Ok(None);
        }
        inbox
            .recv()
            .map_or(Ok(None), |answer| answer.map_err(anyhow::Error::from))
    }

    /// The recording is being stopped: no new preview starts, so none is in
    /// the way of the final decode.
    pub fn stop_previews(&self) {
        self.router.request_stop();
    }

    /// Drops what an earlier dictation's preview heard.
    pub fn forget_early_words(&self) {
        let mut early = self.early_words.lock().unwrap_or_else(|e| e.into_inner());
        early.0 = None;
    }

    /// Drops the live decode without any text, as on a cancel. A chunk that
    /// is mid-decode completes; audio waiting behind it is discarded.
    pub fn cancel_stream(&self) {
        self.router.cancel_live();
        if let Some(route) = self.router.take() {
            route.cancelled.store(true, Ordering::Release);
            let _ = route.tx.send(StreamCmd::Cancel);
        }
        self.live_running.store(false, Ordering::Release);
    }

    /// Explicit user cancel: stops the running transcription (batch or stream
    /// finalize) and whatever waits behind it. The engine worker doing it is
    /// stopped, the model stays loaded, and the next use gets a fresh worker.
    pub fn cancel_transcription(&self) {
        self.router.cancel_live();
        self.engine.cancel();
    }

    /// Switches the streaming overlay to its spinner with the label for `kind`.
    pub fn emit_stream_working(&self, kind: StreamWorkKind) {
        emit_working_phase(&self.app_handle, kind);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_another_loaded_model_replaces_the_live_one() {
        assert!(is_other_model(Some("b"), "a"));
        assert!(!is_other_model(Some("a"), "a"));
        assert!(!is_other_model(None, "a"));
    }

    #[test]
    fn a_new_worker_waits_for_the_cancelled_one_and_gives_up_if_cancelled_too() {
        let slot = AtomicU64::new(1);
        let cancelled = AtomicBool::new(false);
        thread::scope(|scope| {
            let claimed = scope.spawn(|| claim_slot(&slot, 2, &cancelled));
            thread::sleep(Duration::from_millis(30));
            assert_eq!(slot.load(Ordering::Acquire), 1);
            slot.store(0, Ordering::Release);
            assert!(claimed.join().unwrap());
        });
        assert_eq!(slot.load(Ordering::Acquire), 2);
        cancelled.store(true, Ordering::Release);
        assert!(!claim_slot(&slot, 3, &cancelled));
        assert_eq!(slot.load(Ordering::Acquire), 2);
    }
}
