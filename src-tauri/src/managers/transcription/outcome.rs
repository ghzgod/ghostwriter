//! What a transcription decoded, and how its chunks become one result.

use log::debug;
use transcribe_cpp::Transcript;

use super::postprocess::{
    post_process_traced, post_process_transcription_text, PostProcessed, PreviewScript,
};
use super::setup::RunSetup;
use crate::audio_toolkit::chunking;
use crate::audio_toolkit::text::align_confidence_rows;
use crate::audio_toolkit::{
    detect_output_language, word_confidences, OutputLanguageEvidence, WordChange, WordConfidence,
};
use crate::engine_supervisor::EngineError;
use crate::language_detection::LanguageDecision;
use crate::overlay_edit::{
    cut, gap_after, marks_after, number_went_on, number_with_unit, two_numbers, EditSplit,
};
use crate::settings::AppSettings;

/// A finished transcription.
pub struct Transcription {
    pub text: String,
    /// The language it ran in and how that was chosen; `None` when there was
    /// no audio to run.
    pub language: Option<LanguageDecision>,
    /// Every word the dictionary rewrote in `text`.
    pub word_changes: Vec<WordChange>,
    /// A dictation's words before the text rules.
    pub heard: Option<Box<HeardText>>,
}

impl Transcription {
    /// The result for a clip with nothing in it.
    pub(super) fn empty() -> Self {
        Transcription {
            text: String::new(),
            language: None,
            word_changes: Vec::new(),
            heard: None,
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

/// What the model heard, with everything the text rules need, so a part of it
/// can go through them by itself.
pub struct HeardText {
    text: String,
    settings: AppSettings,
    custom_words_prompted: bool,
    confidences: Vec<WordConfidence>,
    output_language: OutputLanguageEvidence,
    languages: Vec<String>,
}

impl HeardText {
    pub(super) fn new(outcome: &RunOutcome, settings: &AppSettings) -> Self {
        let known = outcome
            .setup
            .output_language(settings, outcome.model_detected_language.clone());
        Self::of(
            &outcome.text,
            settings,
            outcome.setup.custom_words_prompted(),
            &outcome.confidences,
            &known,
            &outcome.setup.languages,
        )
    }

    pub(super) fn of(
        text: &str,
        settings: &AppSettings,
        custom_words_prompted: bool,
        confidences: &[WordConfidence],
        known: &OutputLanguageEvidence,
        languages: &[String],
    ) -> Self {
        // Decided once, from all of it: a few words say too little.
        let output_language = match known {
            OutputLanguageEvidence::Unknown if settings.selected_language == "auto" => {
                detect_output_language(text, languages)
                    .map_or(OutputLanguageEvidence::Unknown, |language| {
                        OutputLanguageEvidence::TextDetected(language)
                    })
            }
            known => known.clone(),
        };
        // The preview is in the script the user writes in.
        let script = PreviewScript::new(settings.chinese_script, &output_language);
        HeardText {
            text: script.convert(text, "").0,
            settings: settings.clone(),
            custom_words_prompted,
            confidences: confidences.to_vec(),
            output_language,
            languages: languages.to_vec(),
        }
    }

    fn written(
        &self,
        text: &str,
        confidences: &[WordConfidence],
        settings: &AppSettings,
    ) -> String {
        post_process_transcription_text(
            text.to_string(),
            settings,
            self.custom_words_prompted,
            confidences,
            &self.output_language,
            &self.languages,
        )
        .text
    }

    /// The model's confidences for the words after the first `words`.
    fn confidences_after(&self, words: usize) -> &[WordConfidence] {
        let all: Vec<&str> = self.text.split_whitespace().collect();
        let rows = align_confidence_rows(&all, &self.confidences);
        let first = rows.iter().skip(words).find_map(|row| *row);
        &self.confidences[first.unwrap_or(self.confidences.len())..]
    }

    /// Cut where `base`, a preview of it, ended.
    pub fn split_after(&self, base: &str) -> EditSplit {
        // As `preview_text` has it.
        let mut previewed = self.settings.clone();
        previewed.number_format.enabled = false;
        let shown = |text: &str| self.written(text, &self.confidences, &previewed);
        let finished = |text: &str| self.written(text, &self.confidences, &self.settings);
        // Every number in digits, whether or not the text is to have it so.
        let mut digits = self.settings.clone();
        digits.number_format.enabled = true;
        digits.number_format.spell_out_up_to = 0;
        let counted = |text: &str| self.written(text, &self.confidences, &digits);
        let (before, after) = self.text.split_at(cut(base, &self.text, shown, counted));
        // Written by themselves, the words that go on with a number would be
        // another one: "$1,000" for the "thousand dollars" of "five thousand
        // dollars". They stay as said.
        let as_said = number_goes_on(before, after, counted);
        let space = after[as_said..].len() - after[as_said..].trim_start().len();
        let (as_said, after) = after.split_at(if as_said > 0 { as_said + space } else { 0 });
        let said = before.split_whitespace().count() + as_said.split_whitespace().count();
        let rest = self.confidences_after(said);
        let written = finished(before);
        EditSplit {
            whole: self.written(&self.text, &self.confidences, &self.settings),
            seen: marks_after(&finished(base)),
            number: number_went_on(base, before, &written, counted),
            with_unit: number_with_unit(base, &written),
            before: two_numbers(&written, base),
            after: as_said.to_string() + &self.written(after, rest, &self.settings),
            gap: gap_after(before),
        }
    }
}

/// How much of `after` belongs to the number `before` ends in: "thousand dollars"
/// after "five". `counted` writes numbers in digits.
fn number_goes_on(before: &str, after: &str, counted: impl Fn(&str) -> String) -> usize {
    let size = |text: &str| text.split_whitespace().count();
    let ends_in_number = |text: &str| {
        let last = text.split_whitespace().next_back();
        last.is_some_and(|word| word.contains(char::is_numeric))
    };
    let first = after.split_whitespace().next().unwrap_or_default();
    // "five" of "twenty five", but not the "2" said after a "5".
    if first.contains(char::is_numeric) || !ends_in_number(&counted(first)) {
        return 0;
    }
    let started = counted(before);
    if !ends_in_number(&started) {
        return 0;
    }
    let words = crate::audio_toolkit::word_spans(after);
    let longest = words.iter().take(LONGEST_NUMBER).rev();
    let ends = longest.map(|&(_, end)| end);
    ends.into_iter()
        .find(|&end| {
            let whole = counted(&[before, &after[..end]].concat());
            size(&whole) == size(&started) && ends_in_number(&whole) && whole != started
        })
        .unwrap_or(0)
}

/// The most words looked at for the rest of a number.
const LONGEST_NUMBER: usize = 12;

/// The final text of an outcome: output language resolved first, then the
/// cleanup pipeline.
pub(super) fn finish_text(outcome: RunOutcome, settings: &AppSettings) -> PostProcessed {
    let evidence = outcome
        .setup
        .output_language(settings, outcome.model_detected_language);
    debug!("Output language evidence: {:?}", evidence);
    post_process_traced(
        outcome.text,
        settings,
        // Fuzzy correction is pointless when the model was handed the words.
        outcome.setup.custom_words_prompted(),
        &outcome.confidences,
        &evidence,
        &outcome.setup.languages,
        true,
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
