//! The worker thread behind a recording's live decode, and the calls that
//! start, finish and cancel it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;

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
    pub fn start_stream(&self) {
        if self.router.is_open() || self.worker_slot.load(Ordering::Acquire) != 0 {
            warn!("start_stream called while a stream worker is already active");
            return;
        }
        let id = self.worker_ids.fetch_add(1, Ordering::Relaxed);
        let claimed = self
            .worker_slot
            .compare_exchange(0, id, Ordering::AcqRel, Ordering::Acquire);
        if claimed.is_err() {
            warn!("start_stream lost a race with another stream worker");
            return;
        }
        let (commands, cancelled) = self.router.open();
        self.live_running.store(false, Ordering::Release);

        let tm = self.clone();
        thread::spawn(move || {
            crate::helpers::priority::raise_current_thread();
            tm.stream_worker(commands, cancelled, id)
        });
    }

    fn stream_worker(
        &self,
        commands: mpsc::Receiver<StreamCmd>,
        cancelled: Arc<AtomicBool>,
        id: u64,
    ) {
        let _exit = StreamWorkerGuard {
            worker_id: id,
            active_stream_worker: self.worker_slot.clone(),
            stream_active: self.live_running.clone(),
            router: self.router.clone(),
            cancelled: cancelled.clone(),
        };

        // start_stream races the background load kicked off when recording
        // starts, so wait for it.
        self.wait_for_load();

        let model_id = self.get_current_model().unwrap_or_default();
        let session = self
            .engine
            .loaded()
            .and_then(|info| self.open_live(&info, &model_id));
        let Some(session) = session else {
            // No live decode: the finished recording goes through batch.
            self.router.clear();
            drain_until_finalize(commands);
            return;
        };
        self.mark_used();
        self.serve(session, commands, &cancelled);
    }

    /// Starts the live decode the loaded model supports. The loaded model, not
    /// the registry entry, decides what the run path may use.
    fn open_live<'a>(&'a self, info: &LoadedInfo, model_id: &str) -> Option<LiveSession<'a>> {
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
        LiveSession::begin(self, mode, info, model_id)
    }

    /// Applies queued commands to `session` until the stream ends. Dropping
    /// the session on return resets the worker's stream.
    fn serve(
        &self,
        mut session: LiveSession<'_>,
        commands: mpsc::Receiver<StreamCmd>,
        cancelled: &AtomicBool,
    ) {
        let is_cancelled = || cancelled.load(Ordering::Acquire);
        let mut backlog: Vec<StreamCmd> = Vec::new();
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
            }
            match drained.end {
                Some(StreamCmd::Finalize { reply, samples }) => {
                    let result = match is_cancelled() {
                        true => Err(EngineError::Cancelled),
                        false => session.finish(samples),
                    };
                    let _ = reply.send(result);
                    return;
                }
                Some(StreamCmd::Cancel) => return,
                Some(StreamCmd::Feed(_)) | None => {}
            }
            // More arrived while decoding: apply it before any preview.
            backlog.extend(commands.try_iter());
            if backlog.is_empty() && !is_cancelled() {
                session.preview_if_due();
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
    pub(super) fn finalize_live(&self, recorded_samples: usize) -> Result<Option<RunOutcome>> {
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
