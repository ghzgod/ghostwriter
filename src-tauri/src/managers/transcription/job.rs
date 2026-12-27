//! Transcription of stored audio in the background (a file, or a history
//! entry done again). It works piece by piece so it can report progress, give
//! way to dictation between pieces and retry a piece that dictation cut off.

use std::time::Instant;

use anyhow::Result;
use log::{debug, info, warn};
use transcribe_cpp::{RunOptions, Transcript};

use super::batch::BatchContext;
use super::outcome::{agreed_language, engine_error, Transcription};
use super::perf::real_time_factor;
use super::postprocess::{post_process_transcription_text, PostProcessed};
use super::setup::RunSetup;
use super::TranscriptionManager;
use crate::audio_toolkit::chunking::Chunker;
use crate::audio_toolkit::{word_confidences, WordChange};
use crate::engine_supervisor::EngineError;
use crate::managers::audio::create_detector;
use crate::managers::history::offset;
use crate::settings::AppSettings;

/// How many times one piece is tried when dictation keeps cancelling it.
const ATTEMPTS_PER_PIECE: usize = 3;

/// How much audio goes to the chunker per call, so the first piece can be
/// decoded without scoring the entire file first. The cuts equal those of a
/// whole-file plan, except that a short blip right at a feed boundary can move
/// one within its pause.
const FEED_LEN: usize = 60 * 16_000;

/// The caller's side of a background transcription.
pub trait ChunkControl {
    /// Asked before each feed to the chunker and before each piece is
    /// decoded. Blocks while dictation has the engine; `false` ends the
    /// transcription.
    fn proceed(&self) -> bool;
    /// `done` of `total` samples are transcribed.
    fn progress(&self, done: usize, total: usize);
}

/// Settings and setup shared by every piece of one background run.
struct PieceRun<'a> {
    model: &'a str,
    setup: &'a RunSetup,
    tm: &'a TranscriptionManager,
}

impl PieceRun<'_> {
    /// Decodes one piece. `Ok(None)` when `control` stopped the run first.
    /// A cancel caught by the piece is retried, up to the attempt limit.
    fn decode(&self, control: &dyn ChunkControl, piece: &[f32]) -> Result<Option<Transcript>> {
        let options: &RunOptions = &self.setup.run_options;
        for attempt in 1..=ATTEMPTS_PER_PIECE {
            if !control.proceed() {
                return Ok(None);
            }
            // A fresh mark per piece: a dictation's cancel stops only the
            // piece it caught, which is then tried again.
            let mark = self.tm.engine.cancel_mark();
            match self
                .tm
                .decode_run(mark, piece.to_vec(), options, self.model)
            {
                Ok(transcript) => return Ok(Some(transcript)),
                Err(EngineError::Cancelled) if attempt < ATTEMPTS_PER_PIECE => {
                    warn!("A background chunk was cancelled; trying it again");
                }
                Err(e) => return Err(engine_error(e)),
            }
        }
        unreachable!("the last attempt returns")
    }
}

/// Whether Proofreading follows once the pieces are paragraphs.
fn proofreads(asked: bool, enabled: bool, transcripts: &[Transcript]) -> bool {
    let heard: Vec<&str> = transcripts.iter().map(|piece| piece.text.trim()).collect();
    crate::actions::proofreads_again(asked, enabled, heard.join(" ").trim())
}

/// Makes `settings` proofread as `now` says.
fn proofread_as(settings: &mut AppSettings, now: AppSettings) {
    settings.post_process_enabled = now.post_process_enabled;
    settings.cleanup_runs_on = now.cleanup_runs_on;
    settings.cleanup_model_id = now.cleanup_model_id;
    settings.cleanup_server_url = now.cleanup_server_url;
}

/// Post-processes each piece into a paragraph, dropping the empty ones.
fn paragraphs_of(
    transcripts: Vec<Transcript>,
    settings: &AppSettings,
    setup: &RunSetup,
) -> (Vec<String>, Vec<WordChange>) {
    let mut paragraphs = Vec::new();
    let mut changes = Vec::new();
    for piece in transcripts {
        let evidence = setup.output_language(settings, piece.language);
        let confidences = word_confidences(&piece.words, &piece.tokens);
        let PostProcessed {
            text,
            mut word_changes,
        } = post_process_transcription_text(
            piece.text,
            settings,
            setup.custom_words_prompted(),
            &confidences,
            &evidence,
            &setup.languages,
        );
        if text.trim().is_empty() {
            continue;
        }
        offset(&paragraphs, &mut word_changes);
        changes.extend(word_changes);
        paragraphs.push(text);
    }
    (paragraphs, changes)
}

impl TranscriptionManager {
    /// Runs the selected model over `audio` one chunk at a time and returns
    /// a paragraph per chunk, or `None` when `control` cut the run short.
    pub fn transcribe_in_chunks(
        &self,
        audio: Vec<f32>,
        proofread: bool,
        control: &dyn ChunkControl,
    ) -> Result<Option<Transcription>> {
        let clock = Instant::now();
        let total = audio.len();
        if audio.is_empty() {
            return Ok(Some(Transcription::empty()));
        }

        self.mark_used();
        self.initiate_model_load(false);
        // Read once: the model can't change until the job ends.
        let BatchContext {
            mut settings,
            active_model,
            setup,
            ..
        } = self.read_batch_context(&audio)?;
        let run = PieceRun {
            model: &active_model,
            setup: &setup,
            tm: self,
        };
        let Some(transcripts) = self.decode_all(&run, control, &settings, &audio)? else {
            return Ok(None);
        };

        debug!("Transcribed {} chunks in the background", transcripts.len());
        // What the Dictionary leaves for Proofreading is settled here when none
        // will follow. Decoding takes a while, so the switch is read after it.
        // So is what proofreads: not every model takes the phrases left to it.
        let now = crate::settings::get_settings(&self.app_handle);
        proofread_as(&mut settings, now);
        settings.post_process_enabled =
            proofreads(proofread, settings.post_process_enabled, &transcripts);
        let language = setup.spoken_language(agreed_language(&transcripts).as_deref());
        let (paragraphs, word_changes) = paragraphs_of(transcripts, &settings, &setup);

        let elapsed = clock.elapsed().as_secs_f64();
        let audio_secs = total as f64 / 16_000.0;
        info!(
            "Background transcription of {:.1}s of audio in {} paragraphs took {:.1}s ({:.1}x real time)",
            audio_secs,
            paragraphs.len(),
            elapsed,
            real_time_factor(audio_secs, elapsed)
        );
        Ok(Some(Transcription {
            text: paragraphs.join("\n\n"),
            language: Some(language),
            word_changes,
            heard: None,
        }))
    }

    /// Feeds `audio` to a chunker in slices and decodes every piece it cuts.
    /// `None` when `control` stopped the run.
    fn decode_all(
        &self,
        run: &PieceRun<'_>,
        control: &dyn ChunkControl,
        settings: &AppSettings,
        audio: &[f32],
    ) -> Result<Option<Vec<Transcript>>> {
        let (backend, app) = (settings.vad_backend, self.app_handle.clone());
        let mut chunker = Chunker::new(Box::new(move || create_detector(backend, &app)));
        let total = audio.len();
        let mut transcripts = Vec::new();
        let mut done = 0usize;
        control.progress(done, total);

        let mut slices = audio.chunks(FEED_LEN);
        loop {
            // Scoring waits out dictation too, and stops on cancel.
            if !control.proceed() {
                return Ok(None);
            }
            let next = slices.next();
            let pieces = match next {
                Some(slice) => chunker.push(slice),
                None => chunker.finish(),
            };
            for piece in pieces {
                let Some(transcript) = run.decode(control, &piece)? else {
                    return Ok(None);
                };
                transcripts.push(transcript);
                done += piece.len();
                control.progress(done, total);
            }
            if next.is_none() {
                return Ok(Some(transcripts));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{get_default_settings, CleanupRunsOn};

    #[test]
    fn a_change_of_what_proofreads_during_the_run_counts() {
        let mut settings = get_default_settings();
        settings.cleanup_server_url = "http://old.test/v1".into();
        let mut now = settings.clone();
        now.post_process_enabled = !settings.post_process_enabled;
        now.cleanup_runs_on = CleanupRunsOn::OwnServer;
        now.cleanup_model_id = Some("other".into());
        now.cleanup_server_url = "http://new.test/v1".into();
        proofread_as(&mut settings, now.clone());
        assert_eq!(settings.post_process_enabled, now.post_process_enabled);
        assert!(settings.cleanup_runs_on == CleanupRunsOn::OwnServer);
        assert_eq!(settings.cleanup_model_id, now.cleanup_model_id);
        assert_eq!(settings.cleanup_server_url, now.cleanup_server_url);
    }
}
