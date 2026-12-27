//! Decoding that runs while the microphone is still open. Two shapes exist:
//! a model-side stream fed raw audio, or a long-form chunker that decodes
//! each piece once its boundary is settled.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use log::{debug, error, info};
use transcribe_cpp::StreamOptions;

use super::chunked::{ChunkSetup, ChunkedDecode, PendingSetup};
use super::events::emit_stream_text;
use super::outcome::RunOutcome;
use super::perf::{lock_perf, StreamPerf};
use super::policy::LiveDecode;
use super::postprocess::PreviewScript;
use super::preview::{should_run, PreviewClock, Tick};
use super::router::StreamFinalizeReply;
use super::setup::RunSetup;
use super::TranscriptionManager;
use crate::audio_toolkit::OutputLanguageEvidence;
use crate::engine_supervisor::{EngineError, LoadedInfo, StreamHandle, StreamProgress};
use crate::helpers::saver;
use crate::settings::{get_settings, OverlayStyle};

/// Final text plus the language the model claimed, when it claimed one.
type Decoded = (String, Option<String>);

/// One in-flight live decode, owned by the stream worker for a recording.
pub(super) struct LiveSession<'a> {
    engine: Engine<'a>,
    /// Pacing for open-piece previews. Present only when pieces are decoded
    /// under the Live overlay; a model stream previews on its own.
    pacing: Option<PreviewClock>,
}

enum Engine<'a> {
    /// A model stream plus the setup its text is wrapped up with.
    Streaming(StreamSession<'a>, Box<RunSetup>),
    /// Piece-wise decoding; the first piece settles the setup.
    Pieces(Box<ChunkedDecode<'a>>),
}

impl<'a> LiveSession<'a> {
    /// Starts whichever live decode `mode` selects. Returns `None` when there
    /// is nothing to start or the start failed, which sends the recording down
    /// the batch path after it stops.
    pub(super) fn begin(
        manager: &'a TranscriptionManager,
        mode: LiveDecode,
        loaded: &LoadedInfo,
        model_id: &str,
        dictation: u64,
    ) -> Option<Self> {
        let (tm, info) = (manager, loaded);
        let (engine, pacing) = match mode {
            LiveDecode::None => return None,
            LiveDecode::Stream => (open_stream(tm, info, model_id, dictation)?, None),
            LiveDecode::Chunked => open_pieces(tm, info, model_id, dictation),
        };
        Some(Self { engine, pacing })
    }

    pub(super) fn feed(&mut self, pcm: Vec<f32>) {
        if let Engine::Streaming(stream, _) = &mut self.engine {
            stream.feed(pcm);
            return;
        }
        let Engine::Pieces(pieces) = &mut self.engine else {
            return;
        };
        let count_before = pieces.decoded();
        pieces.push(pcm);
        let progressed = pieces.decoded() > count_before;
        if let Some(pacing) = self.pacing.as_mut() {
            pacing.note_feed(progressed);
        }
    }

    /// Time left before a preview may run, when the clock alone gates it.
    pub(super) fn preview_wait(&self) -> Option<Duration> {
        self.pacing
            .as_ref()
            .and_then(|pacing| pacing.wait(saver::current()))
    }

    /// Decodes a preview of the still-open piece when the clock allows.
    pub(super) fn preview_if_due(&mut self, stopping: bool) {
        let Engine::Pieces(pieces) = &mut self.engine else {
            return;
        };
        let Some(pacing) = self.pacing.as_mut() else {
            return;
        };
        if pieces.failed() {
            return;
        }
        let verdict = pacing.tick(pieces.open_secs(), saver::current());
        if should_run(Tick {
            stopping,
            ..verdict
        }) {
            let t0 = Instant::now();
            pieces.show_preview();
            pacing.ran(t0);
        }
    }

    /// Closes the decode. `Ok(None)` means: redo the whole recording in batch.
    /// `recorded_samples` is how much audio the recording really holds.
    pub(super) fn finish(self, recorded_samples: usize) -> StreamFinalizeReply {
        if let Some(pacing) = &self.pacing {
            // Next to the `latency:` line of the paste: how the previews flowed.
            info!("{}", pacing.summary());
        }
        match self.engine {
            Engine::Pieces(pieces) => close_pieces(*pieces, recorded_samples),
            Engine::Streaming(stream, setup) => {
                let outcome = stream.finish()?.map(|(text, language)| RunOutcome {
                    setup: *setup,
                    text,
                    model_detected_language: language,
                    confidences: vec![],
                    timings: None,
                });
                Ok(outcome)
            }
        }
    }
}

fn open_stream<'a>(
    tm: &'a TranscriptionManager,
    info: &LoadedInfo,
    model_id: &str,
    dictation: u64,
) -> Option<Engine<'a>> {
    let settings = get_settings(&tm.app_handle);
    let plan = tm.plan_language(&settings, model_id, info);
    // The stream's language has to be known before audio arrives, so no
    // detection pass is possible and detect plans degrade.
    let setup = tm.resolve_setup(info, &settings, &plan, &[]);
    let output_language = setup.output_language(&settings, None);
    let perf = Arc::new(Mutex::new(StreamPerf::new()));

    let callback = {
        let perf = Arc::clone(&perf);
        let app = tm.app_handle.clone();
        let script = PreviewScript::new(settings.chinese_script, &output_language);
        move |progress: StreamProgress| {
            let mut stats = lock_perf(&perf);
            stats.record_compute(progress.elapsed);
            stats.record_update(&progress.update);
            if let Some(text) = progress.text {
                stats.record_emit();
                let (done, pending) = script.convert(&text.committed, &text.tentative);
                emit_stream_text(&app, dictation, &done, &pending);
            }
            stats.maybe_log();
        }
    };

    // The engine runs the stream in a separate worker process. Feeding never
    // blocks; if that worker dies or hangs, finalize yields nothing and the
    // caller transcribes the whole clip instead.
    let handle = match tm.engine.start_stream(
        setup.run_options.clone(),
        StreamOptions::default(),
        callback,
    ) {
        Ok(handle) => handle,
        Err(err) => {
            error!("Failed to begin stream: {}", err);
            tm.drop_stale_model(model_id, &err.to_string());
            return None;
        }
    };

    tm.live_running.store(true, Ordering::Release);
    info!(
        "Live streaming transcription started (model '{}', backend '{}')",
        model_id, info.backend
    );
    let session = StreamSession {
        tm,
        model_id: model_id.to_string(),
        stream: handle,
        perf,
        want_language: matches!(output_language, OutputLanguageEvidence::Unknown),
    };
    Some(Engine::Streaming(session, Box::new(setup)))
}

/// The preview schedule of a recording. Choosing Live shows words on every
/// power tier; saving power only slows them.
fn preview_clock(style: OverlayStyle) -> Option<PreviewClock> {
    (style == OverlayStyle::Live).then(PreviewClock::new)
}

fn open_pieces<'a>(
    tm: &'a TranscriptionManager,
    info: &LoadedInfo,
    model_id: &str,
    dictation: u64,
) -> (Engine<'a>, Option<PreviewClock>) {
    let settings = get_settings(&tm.app_handle);
    let plan = tm.plan_language(&settings, model_id, info);
    info!("Live long-form chunking started (model '{}')", model_id);
    // The stop path reads this to know the live overlay is up.
    tm.live_running.store(true, Ordering::Release);
    let pacing = preview_clock(settings.overlay_style);
    let vad = settings.vad_backend;
    let setup = ChunkSetup::Pending(Box::new(PendingSetup {
        settings,
        plan,
        info: info.clone(),
    }));
    let pieces = ChunkedDecode::live(tm, model_id, vad, setup, tm.engine.cancel_mark(), dictation);
    (Engine::Pieces(Box::new(pieces)), pacing)
}

fn close_pieces(
    pieces: ChunkedDecode<'_>,
    recorded_samples: usize,
) -> Result<Option<RunOutcome>, EngineError> {
    // If a piece failed the decode stopped early, so the failure itself is
    // the thing to surface instead of a sample count mismatch.
    let saw = pieces.samples();
    if saw != recorded_samples && !pieces.failed() {
        debug!(
            "Live chunks saw {} of the recording's {} samples; transcribing it in batch",
            saw, recorded_samples
        );
        return Ok(None);
    }
    let early = pieces.decoded();
    match pieces.finish() {
        Err(EngineError::Cancelled) => Err(EngineError::Cancelled),
        Err(other) => {
            info!("Live chunks failed ({}); transcribing in batch", other);
            Ok(None)
        }
        Ok((transcripts, setup)) => {
            if early > 0 {
                info!(
                    "{} of {} chunks were decoded while recording",
                    early,
                    transcripts.len()
                );
            }
            Ok(Some(RunOutcome::from_transcripts(setup, transcripts)))
        }
    }
}

/// A model-side stream, previewing into the overlay as audio comes in.
struct StreamSession<'a> {
    stream: StreamHandle,
    perf: Arc<Mutex<StreamPerf>>,
    tm: &'a TranscriptionManager,
    model_id: String,
    /// With language on auto, the model's own detection is the last evidence
    /// available, so it is only requested when it could change the result.
    want_language: bool,
}

impl StreamSession<'_> {
    fn feed(&mut self, pcm: Vec<f32>) {
        lock_perf(&self.perf).record_feed(pcm.len());
        self.stream.feed(pcm);
    }

    fn finish(self) -> Result<Option<Decoded>, EngineError> {
        let reply = self.stream.finalize(self.want_language);
        let decoded = match reply {
            Err(err) => {
                info!("Live transcription finalize stopped: {}", err);
                Err(err)
            }
            Ok(None) => {
                error!(
                    "Live transcription could not be finalized; \
                     falling back to batch transcription"
                );
                self.tm.drop_stale_model(
                    &self.model_id,
                    "live transcription failed and the model could not be restarted",
                );
                Ok(None)
            }
            Ok(Some(done)) => {
                let mut stats = lock_perf(&self.perf);
                stats.record_compute(done.elapsed);
                stats.record_update(&done.update);
                drop(stats);
                // Once finalized the committed part already is the whole
                // text, so reading full is safe.
                let text = done.text.full;
                if text.trim().is_empty() {
                    // Whole-recording runs sometimes find speech a stream
                    // missed, so blank output goes to batch.
                    info!("Live transcription produced no text; retrying in batch");
                    Ok(None)
                } else {
                    Ok(Some((text, done.language)))
                }
            }
        };
        let produced = match &decoded {
            Ok(Some((text, _))) => text.len(),
            _ => 0,
        };
        lock_perf(&self.perf).log_finalized(produced);
        decoded
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::helpers::saver::Tier;

    #[test]
    fn live_on_low_power_still_previews() {
        let mut clock = preview_clock(OverlayStyle::Live).expect("Live has a preview clock");
        clock.note_feed(false);
        assert!(super::super::preview::should_run(
            clock.tick(1.0, Tier::Low)
        ));
    }

    #[test]
    fn other_styles_have_no_preview() {
        assert!(preview_clock(OverlayStyle::None).is_none());
        assert!(preview_clock(OverlayStyle::Minimal).is_none());
    }
}
