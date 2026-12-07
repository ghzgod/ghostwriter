//! What a transcription decoded, and how its chunks become one result.

use log::debug;
use transcribe_cpp::Transcript;

use super::postprocess::{post_process_transcription_text, PostProcessed};
use super::setup::RunSetup;
use crate::audio_toolkit::chunking;
use crate::audio_toolkit::{word_confidences, WordChange, WordConfidence};
use crate::engine_supervisor::EngineError;
use crate::language_detection::LanguageDecision;
use crate::settings::AppSettings;

/// A finished transcription.
pub struct Transcription {
    pub text: String,
    /// The language it ran in and how that was chosen; `None` when there was
    /// no audio to run.
    pub language: Option<LanguageDecision>,
    /// Every word the dictionary rewrote in `text`.
    pub word_changes: Vec<WordChange>,
}

impl Transcription {
    /// The result for a clip with nothing in it.
    pub(super) fn empty() -> Self {
        Transcription {
            text: String::new(),
            language: None,
            word_changes: Vec::new(),
        }
    }
}

/// What one transcription decoded (live or in batch), with how its runs were
/// set up, which post-processing needs to know.
pub(super) struct RunOutcome {
    pub(super) setup: RunSetup,
    pub(super) text: String,
    /// The language the model itself detected, if it reported one.
    pub(super) model_detected_language: Option<String>,
    /// How sure the model was of each word, in order. Empty when it gave no
    /// word-level data (or the run was a live stream).
    pub(super) confidences: Vec<WordConfidence>,
    /// Each word's (start, end) in ms from the start of the recording, one
    /// per confidence row, when every chunk gave word times.
    pub(super) timings: Option<Vec<(i64, i64)>>,
}

impl RunOutcome {
    /// Builds the outcome of a decode that produced `transcripts`, in order.
    pub(super) fn from_transcripts(setup: RunSetup, transcripts: Vec<Transcript>) -> Self {
        let confidences = chunk_confidences(&transcripts);
        let timings = chunking::chunk_timings(&transcripts).filter(|times| !times.is_empty());
        let (text, model_detected_language) = join_chunks(transcripts);
        RunOutcome {
            setup,
            text,
            model_detected_language,
            confidences,
            timings,
        }
    }
}

/// The final text of an outcome: output language resolved first, then the
/// cleanup pipeline.
pub(super) fn finish_text(outcome: RunOutcome, settings: &AppSettings) -> PostProcessed {
    let evidence = outcome
        .setup
        .output_language(settings, outcome.model_detected_language);
    debug!("Output language evidence: {:?}", evidence);
    post_process_transcription_text(
        outcome.text,
        settings,
        // Fuzzy correction is pointless when the model was handed the words.
        outcome.setup.custom_words_prompted(),
        &outcome.confidences,
        &evidence,
        &outcome.setup.languages,
    )
}

/// One transcription's text from its chunks, in order, and the model's
/// detected language (Whisper's audio-based LID, auto mode only; `None` when a
/// language hint was passed). Chunks that disagree leave it unknown. A single
/// transcript passes through untouched.
pub(super) fn join_chunks(transcripts: Vec<Transcript>) -> (String, Option<String>) {
    let language = agreed_language(&transcripts);
    if transcripts.len() == 1 {
        let only = transcripts.into_iter().next().unwrap_or_default();
        return (only.text, language);
    }
    let pieces: Vec<&str> = transcripts.iter().map(|t| t.text.as_str()).collect();
    (chunking::join_transcripts(&pieces), language)
}

/// How sure the model was of each word of every chunk, in order.
pub(super) fn chunk_confidences(transcripts: &[Transcript]) -> Vec<WordConfidence> {
    let mut all = Vec::new();
    for chunk in transcripts {
        all.extend(word_confidences(&chunk.words, &chunk.tokens));
    }
    all
}

/// The language every chunk's model reported, if they all agree.
pub(super) fn agreed_language(transcripts: &[Transcript]) -> Option<String> {
    let mut reported = transcripts.iter().map(|t| t.language.as_deref());
    let first = reported.next()??;
    reported
        .all(|language| language == Some(first))
        .then(|| first.to_string())
}

/// A batch run's error: a cancel stays recognisable as one.
pub(super) fn engine_error(failure: EngineError) -> anyhow::Error {
    match failure {
        EngineError::Cancelled => anyhow::Error::new(EngineError::Cancelled),
        other => anyhow::anyhow!("transcribe-cpp transcription failed: {}", other),
    }
}

/// The message a caught panic carried.
pub(crate) fn panic_payload_message(payload: &(dyn std::any::Any + Send)) -> String {
    let literal = payload.downcast_ref::<&str>().map(|text| text.to_string());
    let owned = || payload.downcast_ref::<String>().cloned();
    literal
        .or_else(owned)
        .unwrap_or_else(|| "unknown panic".to_string())
}
