//! Decoding a whole clip: a finished recording that had no live result, a
//! history entry transcribed again, or a file from the CLI.

use std::time::Instant;

use anyhow::Result;
use log::{debug, info, warn};
use transcribe_cpp::{RunOptions, Transcript};

use super::chunked::{ChunkSetup, ChunkedDecode};
use super::outcome::{engine_error, finish_text, RunOutcome, Transcription};
use super::perf::real_time_factor;
use super::policy::{batch_decode, BatchDecode, ModelTraits};
use super::postprocess::PostProcessed;
use super::setup::{echoes_vocabulary, run_setup, RunSetup};
use super::TranscriptionManager;
use crate::audio_toolkit::{cap_pauses_counted, MAX_PAUSE_MS};
use crate::engine_supervisor::{CancelMark, EngineError, LoadedInfo};
use crate::language_detection::speech::speech_head;
use crate::language_detection::{IdentifyError, Plan};
use crate::managers::audio::{create_detector, create_smoothed_detector};
use crate::settings::{get_settings, AppSettings};

/// Samples per second of the audio that reaches the decoder.
const RATE: f64 = 16_000.0;

/// What a batch transcription runs with, read once before its first run.
pub(super) struct BatchContext {
    pub(super) info: LoadedInfo,
    pub(super) settings: AppSettings,
    pub(super) active_model: String,
    pub(super) setup: RunSetup,
}

impl TranscriptionManager {
    /// Transcribe a whole clip in batch: a re-transcribed history entry, or
    /// a file from the CLI.
    pub fn transcribe(&self, audio: Vec<f32>) -> Result<String> {
        self.finish_transcription(audio, None, Instant::now())
            .map(|done| done.text)
    }

    /// Transcribe a finished recording: what its live decode produced, or a
    /// batch run of the whole recording when there is no live result.
    pub fn transcribe_recording(&self, samples: Vec<f32>) -> Result<Transcription> {
        let began = Instant::now();
        let live = self.finalize_live(samples.len())?;
        self.finish_transcription(samples, live, began)
    }

    /// The final text of one transcription, from its live result or else a
    /// batch run of `audio`. Every transcription finishes here.
    fn finish_transcription(
        &self,
        audio: Vec<f32>,
        live: Option<RunOutcome>,
        began: Instant,
    ) -> Result<Transcription> {
        #[cfg(debug_assertions)]
        if std::env::var("GHOSTWRITER_FORCE_TRANSCRIPTION_FAILURE").is_ok() {
            anyhow::bail!(
                "Simulated transcription failure (GHOSTWRITER_FORCE_TRANSCRIPTION_FAILURE)"
            );
        }

        crate::unsure::clear_decode();
        let n_samples = audio.len();
        debug!("Audio vector length: {}", n_samples);
        if n_samples == 0 {
            debug!("Empty audio vector");
            self.maybe_unload_immediately("empty audio");
            return Ok(Transcription::empty());
        }

        let outcome = live.map_or_else(|| self.decode_whole_clip(audio), Ok)?;
        crate::unsure::stash_confidences(outcome.confidences.clone());
        if let Some(timings) = outcome.timings.clone() {
            crate::unsure::stash_timings(timings);
        }
        let settings = get_settings(&self.app_handle);
        let language = outcome
            .setup
            .spoken_language(outcome.model_detected_language.as_deref());
        let PostProcessed { text, word_changes } = finish_text(outcome, &settings);
        if crate::decision_trace::enabled() {
            crate::decision_trace::set_model(self.get_current_model());
            crate::decision_trace::set_decode(
                n_samples as f64 / RATE,
                began.elapsed().as_secs_f64(),
            );
        }

        // Input PCM is 16 kHz mono, so audio length in seconds is
        // samples / 16000; the factor reads e.g. 4.00x for four times faster
        // than real time.
        let took = began.elapsed().as_secs_f64();
        let clip_secs = n_samples as f64 / RATE;
        let suffix = if settings.translate_to_english {
            " (translated)"
        } else {
            ""
        };
        info!(
            "Transcription completed in {:.2}s for {:.2}s of audio ({:.2}x real-time){}",
            took,
            clip_secs,
            real_time_factor(clip_secs, took),
            suffix
        );
        if text.is_empty() {
            info!("Transcription result is empty");
        } else {
            info!("Transcription result: {}", crate::utils::redact_text(&text));
        }

        self.maybe_unload_immediately("transcription");
        Ok(Transcription {
            text,
            language: Some(language),
            word_changes,
        })
    }

    /// Decode a whole clip with the loaded model, loading it first if a load
    /// is under way.
    fn decode_whole_clip(&self, audio: Vec<f32>) -> Result<RunOutcome> {
        // A cancel from here on (during the model-load wait or chunk planning
        // included) stops every run of this transcription.
        let mark = self.engine.cancel_mark();
        self.mark_used();
        let ctx = self.read_batch_context(&audio)?;
        self.run_decoder(mark, ctx, audio)
    }

    /// Waits out any model load, then reads what a batch transcription of
    /// `audio` runs with: the loaded model, the settings, and the language
    /// resolved for it.
    pub(super) fn read_batch_context(&self, audio: &[f32]) -> Result<BatchContext> {
        self.wait_for_load();
        let info = self
            .engine
            .loaded()
            .ok_or_else(|| anyhow::anyhow!("Model is not loaded for transcription."))?;
        let settings = get_settings(&self.app_handle);
        // Check against the model actually loaded. A caller such as the
        // --transcribe-file path can load one that differs from the saved
        // selection.
        let active_model = match self.get_current_model() {
            Some(current) => current,
            None => settings.selected_model.clone(),
        };
        let plan = self.plan_language(&settings, &active_model, &info);
        Ok(BatchContext {
            setup: self.resolve_setup(&info, &settings, &plan, audio),
            info,
            settings,
            active_model,
        })
    }

    /// How a transcription on `model_id` picks its language, decided before
    /// any audio. Computed fresh each time and never written back to
    /// settings, so the persisted intent survives switching models and back.
    pub(super) fn plan_language(
        &self,
        settings: &AppSettings,
        model_id: &str,
        info: &LoadedInfo,
    ) -> Plan {
        let registered = self.model_manager.get_model_info(model_id);
        crate::language_detection::plan_for(
            settings,
            registered.as_ref(),
            info.capabilities.supports_streaming,
        )
    }

    /// Resolves `plan` with the transcription's `audio` into the run setup
    /// every run of it uses. Detection runs only for a detect plan.
    pub(super) fn resolve_setup(
        &self,
        info: &LoadedInfo,
        settings: &AppSettings,
        plan: &Plan,
        audio: &[f32],
    ) -> RunSetup {
        let detector_path = || self.model_manager.language_detector_path();
        // Skip the VAD pass when no detector exists to consume the speech.
        let speech = match (plan.detects(), detector_path().is_some()) {
            (false, _) => Some(Vec::new()),
            (true, true) => Some(self.detection_speech(settings, audio)),
            (true, false) => None,
        };
        let identify = |heard: &[f32], allowed: &_| {
            let model_path = detector_path().ok_or(IdentifyError::Missing)?;
            let detector = &self.language_detector;
            detector
                .identify(&model_path, heard, allowed)
                .map_err(IdentifyError::Failed)
        };
        let decided = plan.decide(speech.as_deref(), identify);
        info!(
            "Transcription language: {} ({:?})",
            decided.intent(),
            decided.source
        );
        run_setup(info, settings, decided)
    }

    /// The first window of speech in `audio`: silence is always cut out by
    /// VAD first, whatever `vad_enabled` says, so the window is all speech.
    fn detection_speech(&self, settings: &AppSettings, clip: &[f32]) -> Vec<f32> {
        let limit = settings.language_detection_window_samples();
        let head = create_smoothed_detector(settings.vad_backend, &self.app_handle)
            .and_then(|mut vad| speech_head(&mut vad, clip, limit));
        match head {
            Ok(speech) => speech,
            Err(e) => {
                warn!("Language detection: VAD failed: {e:#}");
                Vec::new()
            }
        }
    }

    /// Picks the decode the model's traits call for and runs it.
    fn run_decoder(
        &self,
        mark: CancelMark,
        context: BatchContext,
        audio: Vec<f32>,
    ) -> Result<RunOutcome> {
        let strategy = batch_decode(
            ModelTraits::of(&context.info),
            context.settings.long_form_chunking,
        );
        // One mark spans all pieces, so a cancel between two halts the rest,
        // and one failed piece fails the transcription.
        let (transcripts, setup) = match strategy {
            BatchDecode::Chunked => self.decode_pieces(mark, context, audio),
            BatchDecode::Whole => self.decode_single(mark, context, audio),
        }
        .map_err(engine_error)?;
        Ok(RunOutcome::from_transcripts(setup, transcripts))
    }

    fn decode_pieces(
        &self,
        mark: CancelMark,
        context: BatchContext,
        audio: Vec<f32>,
    ) -> Result<(Vec<Transcript>, RunSetup), EngineError> {
        let BatchContext {
            settings,
            active_model,
            setup,
            ..
        } = context;
        let setup = ChunkSetup::Ready(Box::new(setup));
        ChunkedDecode::decode_clip(
            self,
            audio,
            &active_model,
            settings.vad_backend,
            setup,
            mark,
        )
    }

    fn decode_single(
        &self,
        mark: CancelMark,
        context: BatchContext,
        audio: Vec<f32>,
    ) -> Result<(Vec<Transcript>, RunSetup), EngineError> {
        let transcript = self.decode_run(
            mark,
            audio,
            &context.setup.run_options,
            &context.active_model,
        )?;
        if !transcript.words.is_empty() {
            crate::unsure::stash_timings(crate::unsure::timings_of(&transcript.words));
        }
        Ok((vec![transcript], context.setup))
    }

    /// `pcm` with every pause inside speech shortened to `MAX_PAUSE_MS`, for
    /// the decode only. Any failure leaves the audio as it was.
    pub(super) fn cap_pauses(&self, pcm: Vec<f32>) -> Vec<f32> {
        if !get_settings(&self.app_handle).vad_enabled {
            return pcm;
        }
        let (probs, frame) = match self.score_speech(&pcm) {
            Ok(scored) => scored,
            Err(e) => {
                if !self
                    .pause_cap_warned
                    .swap(true, std::sync::atomic::Ordering::Relaxed)
                {
                    warn!("Pause cap unavailable, decoding audio as recorded: {e:#}");
                }
                return pcm;
            }
        };
        let longest_kept = (MAX_PAUSE_MS * 16) as usize;
        let Some((capped, count)) = cap_pauses_counted(&pcm, &probs, frame, longest_kept) else {
            return pcm;
        };
        debug!(
            "Capped {count} pauses: {:.1}s -> {:.1}s",
            pcm.len() as f32 / 16000.0,
            capped.len() as f32 / 16000.0
        );
        capped
    }

    /// Frame-level speech probabilities for `pcm` and the frame size, from
    /// the shared pause scorer (created on first use).
    pub(super) fn score_speech(&self, pcm: &[f32]) -> Result<(Vec<f32>, usize)> {
        let mut slot = self.pause_scorer.lock().unwrap_or_else(|e| e.into_inner());
        let scorer = match &mut *slot {
            Some(existing) => existing,
            empty => empty.insert(create_detector(
                crate::settings::VadBackend::Silero,
                &self.app_handle,
            )?),
        };
        scorer.reset();
        let frame = scorer.frame_samples();
        let whole_frames = pcm.len() / frame * frame;
        let probs = scorer.score(&pcm[..whole_frames])?;
        Ok((probs, frame))
    }

    /// One batch run of a transcription that began at `mark`, so a cancel
    /// since then stops it. Keeps the idle watcher from unloading the model
    /// between the runs of a chunked transcription.
    pub(super) fn decode_run(
        &self,
        mark: CancelMark,
        pcm: Vec<f32>,
        run_options: &RunOptions,
        model_id: &str,
    ) -> Result<Transcript, EngineError> {
        self.decode_run_at(mark, pcm, run_options, model_id, false)
    }

    /// [`decode_run`](Self::decode_run) for a live preview: its text only feeds
    /// the overlay, so on battery the worker runs it at low priority.
    pub(super) fn decode_preview(
        &self,
        mark: CancelMark,
        pcm: Vec<f32>,
        run_options: &RunOptions,
        active_model: &str,
    ) -> Result<Transcript, EngineError> {
        let on_battery = crate::helpers::saver::current().saving();
        self.decode_run_at(mark, pcm, run_options, active_model, on_battery)
    }

    fn decode_run_at(
        &self,
        mark: CancelMark,
        pcm: Vec<f32>,
        run_options: &RunOptions,
        active_model: &str,
        low_priority: bool,
    ) -> Result<Transcript, EngineError> {
        self.mark_used();
        let pcm = self.cap_pauses(pcm);
        let options = run_options.clone();
        let ran = match low_priority {
            true => self.engine.transcribe_preview_since(mark, pcm, options),
            false => self.engine.transcribe_since(mark, pcm, options),
        };
        let mut transcript = ran.inspect_err(|e| self.note_failed_run(active_model, e))?;
        if echoes_vocabulary(&transcript.text, &run_options.vocabulary) {
            info!("The model returned the custom words, not speech; dropping them");
            transcript.text.clear();
        }
        Ok(transcript)
    }

    /// A failed run other than a cancel may mean the engine gave the model up.
    pub(super) fn note_failed_run(&self, model_id: &str, failure: &EngineError) {
        if !matches!(failure, EngineError::Cancelled) {
            self.drop_stale_model(model_id, &failure.to_string());
        }
    }
}
