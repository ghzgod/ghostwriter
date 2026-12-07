//! How a transcription's runs are configured on the loaded model, and what
//! its output language is known to be afterwards.

use log::{debug, warn};
use transcribe_cpp::{RunOptions, Task, TimestampKind};

use crate::audio_toolkit::OutputLanguageEvidence;
use crate::engine_supervisor::LoadedInfo;
use crate::language_detection::{LanguageDecision, LanguageSource};
use crate::settings::{AppSettings, CloseMatchMode, WordPriority};

/// How every run of one transcription (each chunk, or a whole clip) is
/// configured on the loaded model, and what post-processing needs to know.
pub(super) struct RunSetup {
    pub(super) run_options: RunOptions,
    /// The language every run uses, and how it was chosen.
    pub(super) language: LanguageDecision,
    pub(super) languages: Vec<String>,
    pub(super) applied_language_hint: Option<String>,
    pub(super) output_was_translated: bool,
}

/// A code that names a language, as opposed to the empty string or "auto".
fn names_a_language(code: &str) -> bool {
    !code.is_empty() && code != "auto"
}

impl RunSetup {
    /// Custom words went to the model as vocabulary; skip fuzzy correction.
    pub(super) fn custom_words_prompted(&self) -> bool {
        !self.run_options.vocabulary.is_empty()
    }

    /// The language the runs were in. When the model decided, the language
    /// it reported (if any).
    pub(super) fn spoken_language(
        &self,
        model_detected_language: Option<&str>,
    ) -> LanguageDecision {
        if self.language.language.is_some() {
            return self.language.clone();
        }
        LanguageDecision {
            language: model_detected_language
                .filter(|code| names_a_language(code))
                .map(String::from),
            source: self.language.source,
        }
    }

    /// What the output language is known to be, given the model's own
    /// detection when it reported one.
    pub(super) fn output_language(
        &self,
        settings: &AppSettings,
        model_detected_language: Option<String>,
    ) -> OutputLanguageEvidence {
        let before_the_run = resolve_output_language_evidence(
            settings,
            self.applied_language_hint.as_deref(),
            self.language.source == LanguageSource::Detected,
            &self.languages,
            self.output_was_translated,
        );
        with_model_detected_language(before_the_run, model_detected_language)
    }
}

/// Settles what a decision means once the model's advertised languages are
/// known. A language the model was not given is recorded as the model's own
/// choice, since it reports what it detects instead.
fn reconcile_language(
    decision: LanguageDecision,
    hint: Option<&str>,
    advertised: &[String],
) -> LanguageDecision {
    let (Some(chosen), None) = (decision.language.as_deref(), hint) else {
        return decision;
    };
    if matches!(
        decision.source,
        LanguageSource::Detected | LanguageSource::Fallback
    ) {
        warn!(
            "Language '{}' isn't one the loaded model advertises ({:?}); it runs without a language",
            chosen, advertised
        );
    }
    LanguageDecision {
        language: None,
        source: LanguageSource::Model,
    }
}

/// The loaded model's live capabilities (cheap GGUF-metadata reads) are the
/// source of truth, not the ModelManager copy; translate is gated on what the
/// model advertises.
pub(super) fn run_setup(
    info: &LoadedInfo,
    settings: &AppSettings,
    language: LanguageDecision,
) -> RunSetup {
    let caps = &info.capabilities;
    debug!(
        "run setup for '{}' (backend '{}'): prompt={} vocab={} translate={} langs={:?}",
        settings.selected_model,
        info.backend,
        info.supports_initial_prompt,
        info.supports_vocabulary,
        caps.supports_translate,
        caps.languages
    );

    let plan = transcribe_cpp_run_plan(
        language.intent(),
        settings.translate_to_english,
        caps.supports_translate,
        &caps.languages,
    );
    let language = reconcile_language(language, plan.language.as_deref(), &caps.languages);
    let output_was_translated = matches!(plan.target_language.as_deref(), Some("en"));
    let applied_language_hint = plan.language.clone();

    let vocabulary = vocabulary_for_model(info.supports_vocabulary, &vocabulary_terms(settings));
    let run_options = RunOptions {
        task: plan.task,
        language: plan.language,
        target_language: plan.target_language,
        vocabulary,
        timestamps: confidence_timestamps(info, settings),
        ..Default::default()
    };
    debug!(
        "run options: task={:?} language={:?} vocabulary_terms={}",
        run_options.task,
        run_options.language,
        run_options.vocabulary.len()
    );

    let languages = caps.languages.clone();
    RunSetup {
        languages,
        language,
        run_options,
        output_was_translated,
        applied_language_hint,
    }
}

/// The timestamp kind to request so the model returns per-word confidence.
///
/// Only asked for when close matching waits on confidence (`WhenUnsure`) and
/// there are custom words, or when Ask When Unsure is on (it needs the word
/// confidence and timing), and only at a granularity the model advertises as
/// its finest (`max_timestamp_kind`), so the run can never fail for asking too
/// much. Streaming-capable models and models without word-level output keep
/// the default (`Auto`).
pub(super) fn confidence_timestamps(info: &LoadedInfo, settings: &AppSettings) -> TimestampKind {
    let close_match_needs_it = settings.close_match_mode == CloseMatchMode::WhenUnsure
        && !settings.custom_words.is_empty();
    let wanted = close_match_needs_it || settings.ask_when_unsure;
    if !wanted || info.capabilities.supports_streaming {
        return TimestampKind::Auto;
    }
    match info.capabilities.max_timestamp_kind {
        finest @ (TimestampKind::Token | TimestampKind::Word) => finest,
        _ => TimestampKind::Auto,
    }
}

/// Resolve how confidently Ghostwriter knows the language of the text produced by a
/// transcription run. The UI language is deliberately not part of this
/// decision.
pub(super) fn resolve_output_language_evidence(
    settings: &AppSettings,
    hint_given: Option<&str>,
    detected: bool,
    supported_languages: &[String],
    translated_to_english: bool,
) -> OutputLanguageEvidence {
    use crate::managers::model::canonical_language_code as canonical;

    if translated_to_english {
        return OutputLanguageEvidence::TranslatedToEnglish;
    }
    // Stored language intent is only evidence when this specific engine run
    // actually received the hint. Some multilingual engines (notably Parakeet
    // V3) always auto-detect and ignore Ghostwriter's selection; transcribe-cpp also
    // drops a requested hint when the loaded model does not advertise it.
    match (
        hint_given.filter(|code| names_a_language(code)),
        supported_languages,
    ) {
        (Some(hint), _) if detected => OutputLanguageEvidence::Detected(hint.to_string()),
        (Some(hint), _) => {
            let picked = &settings.selected_language;
            if picked != "auto" && canonical(picked) == canonical(hint) {
                OutputLanguageEvidence::UserSelected(hint.to_string())
            } else {
                // The engine may have required a concrete fallback even
                // though the persisted language was auto or unsupported.
                OutputLanguageEvidence::ModelConstrained(hint.to_string())
            }
        }
        // A single-language model has a known output language without
        // needing a selectable language hint.
        (None, [only]) => OutputLanguageEvidence::ModelConstrained(only.clone()),
        (None, _) => OutputLanguageEvidence::Unknown,
    }
}

/// Upgrade [`OutputLanguageEvidence::Unknown`] with the language the model
/// itself detected during the run (audio-based LID, e.g. Whisper in auto
/// mode). Stronger evidence resolved before the run is never overridden.
pub(super) fn with_model_detected_language(
    evidence: OutputLanguageEvidence,
    detected: Option<String>,
) -> OutputLanguageEvidence {
    if evidence != OutputLanguageEvidence::Unknown {
        return evidence;
    }
    detected.filter(|code| names_a_language(code)).map_or(
        OutputLanguageEvidence::Unknown,
        OutputLanguageEvidence::ModelDetected,
    )
}

/// The person's custom words, High priority first and then Medium (Low words
/// are not sent), then (when Ask When Unsure is on) the meanings they have
/// confirmed often enough, best first, up to the vocabulary cap. The custom
/// words are never cut by the cap, so a High word always fits.
pub(super) fn vocabulary_terms(settings: &AppSettings) -> Vec<String> {
    let own = settings.effective_dictionary().words;
    if settings.ask_when_unsure {
        let learned: Vec<String> = crate::unsure::learned_vocabulary()
            .into_iter()
            .filter(|word| settings.priority_of(word) != WordPriority::Low)
            .collect();
        crate::unsure::merge_vocabulary(&own, &learned)
    } else {
        own
    }
}

/// Custom words for transcribe-cpp's `vocabulary` slot, in priority order.
/// Empty for models without `Feature::Vocabulary`, which would warn on every
/// run and rely on fuzzy correction instead.
pub(super) fn vocabulary_for_model(
    supports_vocabulary: bool,
    custom_words: &[String],
) -> Vec<String> {
    if !supports_vocabulary {
        return Vec::new();
    }
    custom_words.to_vec()
}

/// Lowercased alphanumeric runs of `text`.
fn lowercase_words(text: &str) -> Vec<String> {
    text.split(|ch: char| !ch.is_alphanumeric())
        .filter(|piece| !piece.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// Whether `text` is the custom words read back instead of a transcript. A
/// model that takes them as a prompt can answer audio with no speech in it by
/// repeating the list, or the end of it, in order.
pub(super) fn echoes_vocabulary(text: &str, vocabulary: &[String]) -> bool {
    let said = lowercase_words(text);
    // One pass over the text, finding the list's entries in their order.
    let (mut cursor, mut matched, mut covered) = (0usize, 0usize, 0usize);
    for entry in vocabulary.iter().map(|term| lowercase_words(term)) {
        if entry.is_empty() {
            continue;
        }
        let found = said[cursor..]
            .windows(entry.len())
            .position(|window| window == entry.as_slice());
        if let Some(offset) = found {
            cursor += offset + entry.len();
            matched += 1;
            covered += entry.len();
        }
    }
    // A sentence that uses a few custom words is speech. Three or more of
    // them in list order, with next to nothing else, is the list.
    matched >= 3 && 4 * covered >= 3 * said.len()
}

pub(super) struct TranscribeCppRunPlan {
    pub(super) task: Task,
    pub(super) language: Option<String>,
    pub(super) target_language: Option<String>,
}

/// Build the transcribe-cpp language/task options shared by batch and live
/// streaming paths.
pub(super) fn transcribe_cpp_run_plan(
    effective_language: &str,
    translate_to_english: bool,
    model_supports_translate: bool,
    model_languages: &[String],
) -> TranscribeCppRunPlan {
    // Only pass a language the loaded model actually advertises (per
    // capabilities().languages); otherwise auto-detect rather than failing with
    // UNSUPPORTED_LANGUAGE. Language-agnostic models report an empty list, so
    // they always stay on auto.
    let language = Some(effective_language)
        .filter(|code| *code != "auto")
        .filter(|code| model_languages.iter().any(|known| known == code))
        .map(String::from);
    let translation = cpp_translation_task(
        translate_to_english,
        model_supports_translate,
        language.as_deref(),
    );
    let (task, target_language) = translation;
    TranscribeCppRunPlan {
        task,
        language,
        target_language,
    }
}

/// Decide a transcribe-cpp run's task + translation target from settings.
///
/// "Translate to English" only fires where the model advertises translation.
/// Unlike transcribe-rs (which forces the target to English itself when its
/// `translate` flag is set), transcribe-cpp requires an explicit
/// `target_language`: a null target defaults to the *source*, so a non-English
/// source silently becomes e.g. es→es and Canary rejects the unadvertised pair.
/// An English source is skipped entirely, en→en is not a real translation, and
/// it's reachable by default since auto-detect-less models coerce intent to "en".
///
/// Returns `(task, target_language)` ready to drop into `RunOptions`.
pub(super) fn cpp_translation_task(
    translate_to_english: bool,
    model_supports_translate: bool,
    source_language: Option<&str>,
) -> (Task, Option<String>) {
    match (
        translate_to_english && model_supports_translate,
        source_language,
    ) {
        (true, Some("en")) | (false, _) => (Task::Transcribe, None),
        (true, _) => (Task::Translate, Some(String::from("en"))),
    }
}
