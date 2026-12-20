//! Turns a raw transcript into the text that is pasted: script conversion,
//! the dictionary, fillers and number formatting.

use std::panic::{catch_unwind, AssertUnwindSafe};

use log::{debug, error};

use super::outcome::panic_payload_message;
use crate::audio_toolkit::{
    americanize_spelling, apply_close_matches, apply_names_by_context, apply_spoken_marks,
    apply_spoken_patterns, apply_term_spelling, apply_word_aliases, detect_output_language,
    format_numbers, normalize_transcription_output, quote_direct_speech, quote_given_names,
    remove_filler_words, remove_restarts, split_merged_words, unsure_word_flags,
    OutputLanguageEvidence, WordChange, WordConfidence,
};
use crate::chinese_script::{chinese_variety_for_text, convert_chinese_script};
use crate::settings::{
    AliasReplace, AppSettings, ChineseScript, CloseMatchMode, EffectiveDictionary, RestartRemoval,
    WordAlias,
};

/// Post-processed text and every word the dictionary rewrote in it.
pub(super) struct PostProcessed {
    pub(super) text: String,
    pub(super) word_changes: Vec<WordChange>,
}

/// Which words the close-match pass may replace.
pub(super) enum CloseMatchEligibility {
    /// Run no close-match pass.
    Skip,
    /// Run it; `None` allows every word, `Some` one flag per word.
    Words(Option<Vec<bool>>),
}

/// Decides the close-match pass from the mode, what the model was handed and
/// how sure it was of each word.
///
/// `Off` skips it. `Always` checks every word, even when the model was handed
/// the dictionary. `WhenUnsure` checks words below `UNSURE_P` confidence; with
/// no confidence for a word it falls back to the old rule: check it only when
/// the model was not handed the dictionary.
pub(super) fn close_match_eligibility(
    settings: &AppSettings,
    text: &str,
    confidences: &[WordConfidence],
    custom_words_already_prompted: bool,
) -> CloseMatchEligibility {
    // "Heard as" phrases are compared too, so an entry with no word of its own
    // in the list still counts.
    if settings.custom_words.is_empty() && settings.word_aliases.is_empty() {
        return CloseMatchEligibility::Skip;
    }
    let flags = match settings.close_match_mode {
        CloseMatchMode::Off => return CloseMatchEligibility::Skip,
        CloseMatchMode::Always => return CloseMatchEligibility::Words(None),
        CloseMatchMode::WhenUnsure => {
            unsure_word_flags(text, confidences, custom_words_already_prompted)
        }
    };
    if flags.contains(&true) {
        CloseMatchEligibility::Words(Some(flags))
    } else {
        CloseMatchEligibility::Skip
    }
}

/// Whether the glued-word splitter runs: the output language is English, or
/// unknown and the user has not picked another language.
pub(super) fn merged_word_split_applies(
    settings: &AppSettings,
    evidence: &OutputLanguageEvidence,
) -> bool {
    match evidence.language() {
        Some(code) => crate::languages::is_english(code),
        None => {
            settings.selected_language == "auto"
                || crate::languages::is_english(&settings.selected_language)
        }
    }
}

/// Optional text cleanup must never discard a successful model result. The
/// transform is pure and owns its input, so recovering the untouched text is
/// safe even if a bug in custom-word or filler filtering unwinds.
pub(super) fn fail_open_text_transform<F>(raw: String, transform: F) -> String
where
    F: FnOnce(String) -> String,
{
    let untouched = raw.clone();
    let attempt = catch_unwind(AssertUnwindSafe(move || transform(raw)));
    attempt.unwrap_or_else(|payload| {
        error!(
            "Optional transcription text post-processing panicked: {}; using the raw transcription",
            panic_payload_message(payload.as_ref())
        );
        untouched
    })
}

/// Everything the cleanup steps read, gathered once.
struct Cleanup<'a> {
    settings: &'a AppSettings,
    confidences: &'a [WordConfidence],
    prompted: bool,
    supported: &'a [String],
    /// Custom words and aliases with priorities and conflicts settled.
    dictionary: EffectiveDictionary,
}

impl Cleanup<'_> {
    /// Last-resort language evidence: confidence-gated detection from the
    /// transcribed text itself, constrained to the model's languages. Only
    /// consulted when it can change the outcome (built-in gated fillers).
    fn evidence_for(&self, text: &str, known: &OutputLanguageEvidence) -> OutputLanguageEvidence {
        let gated_fillers_matter = self.settings.filler_word_removal_enabled
            && self.settings.custom_filler_words.is_none();
        if !(matches!(known, OutputLanguageEvidence::Unknown) && gated_fillers_matter) {
            return known.clone();
        }
        let Some(language) = detect_output_language(text, self.supported) else {
            return OutputLanguageEvidence::Unknown;
        };
        debug!("Text-based language detection resolved '{}'", language);
        OutputLanguageEvidence::TextDetected(language)
    }

    /// Convert the script before custom words so they match in the script
    /// the user writes in. Decided from the text, since mixed Mandarin/English
    /// is often detected as English; Japanese is never rewritten.
    fn script(&self, text: String, evidence: &OutputLanguageEvidence) -> String {
        match chinese_variety_for_text(&text, evidence) {
            Some(variety) => convert_chinese_script(&text, variety, self.settings.chinese_script),
            None => text,
        }
    }

    /// Exact "misheard as" phrases, for every model and every mode. A word
    /// with no known confidence counts as sure, so a when-unsure alias leaves
    /// it alone. With Proofreading on, a by-context alias is left for it to
    /// decide from the sentence (see `cleanup::with_personal_spellings`).
    fn aliases(&self, text: String, changes: &mut Vec<WordChange>) -> String {
        let flags = unsure_word_flags(&text, self.confidences, true);
        let proofread = self.settings.post_process_enabled;
        let aliases: Vec<WordAlias> = self
            .dictionary
            .aliases
            .iter()
            .filter(|alias| !(proofread && alias.replace == Some(AliasReplace::ByContext)))
            .cloned()
            .collect();
        let (text, made) =
            apply_word_aliases(&text, &aliases, &self.settings.blocked_swaps, Some(&flags));
        changes.extend(made);
        text
    }

    /// Words the model glued together ("BookRed"), English or unknown only.
    fn unglue(
        &self,
        text: String,
        evidence: &OutputLanguageEvidence,
        changes: &mut Vec<WordChange>,
    ) -> String {
        if !merged_word_split_applies(self.settings, evidence) {
            return text;
        }
        let keep: Vec<String> = self
            .settings
            .custom_words
            .iter()
            .cloned()
            .chain(
                self.settings
                    .word_aliases
                    .iter()
                    .map(|alias| alias.word.clone()),
            )
            .collect();
        let (text, made) = split_merged_words(&text, &keep, &self.settings.blocked_swaps);
        changes.extend(made);
        text
    }

    /// Custom words in their own spelling, whatever the model was sure of,
    /// then the names the words around them choose, then the close-match pass
    /// where it is allowed. `english` says the text is English.
    fn dictionary(&self, text: String, english: bool, changes: &mut Vec<WordChange>) -> String {
        let (text, spelled) =
            apply_term_spelling(&text, &self.dictionary.words, &self.settings.blocked_swaps);
        changes.extend(spelled);
        let eligibility =
            close_match_eligibility(self.settings, &text, self.confidences, self.prompted);

        // A name that sounds like an everyday word ("Will", "will"): the
        // context writes the name, or marks the word to be left as it is.
        // It rewrites one word for one word, so word positions hold.
        let mut text = text;
        let mut kept: Vec<bool> = Vec::new();
        if english
            && self.settings.names_by_context
            && self.settings.close_match_mode != CloseMatchMode::Off
        {
            let context = apply_names_by_context(
                &text,
                &self.dictionary.words,
                self.settings.word_correction_threshold,
                &self.settings.blocked_swaps,
            );
            changes.extend(context.changes);
            kept = context.keep;
            text = context.text;
        }

        match eligibility {
            CloseMatchEligibility::Skip => text,
            CloseMatchEligibility::Words(only) => {
                let only = if kept.contains(&true) {
                    let count = text.split_whitespace().count();
                    let flags: Vec<bool> = (0..count)
                        .map(|i| {
                            let allowed = only
                                .as_ref()
                                .is_none_or(|flags| flags.get(i).copied().unwrap_or(false));
                            allowed && !kept.get(i).copied().unwrap_or(false)
                        })
                        .collect();
                    Some(flags)
                } else {
                    only
                };
                let (fixed, made) = apply_close_matches(
                    &text,
                    &self.dictionary.words,
                    &self.dictionary.heard,
                    self.settings.word_correction_threshold,
                    only.as_deref(),
                    &self.settings.blocked_swaps,
                );
                changes.extend(made);
                fixed
            }
        }
    }

    /// The language spoken numbers are written in: what the evidence says,
    /// else the user's pick, else English only if the text reads as it.
    fn number_language(&self, text: &str, evidence: &OutputLanguageEvidence) -> Option<String> {
        let picked = &self.settings.selected_language;
        evidence
            .language()
            .map(String::from)
            .or_else(|| (picked != "auto").then(|| picked.clone()))
            .or_else(|| {
                detect_output_language(text, self.supported).filter(|language| language == "en")
            })
    }
}

/// Cleans up a transcript: Chinese script, the dictionary, fillers, output
/// normalization. Aliases always run; the close-match pass follows
/// `settings.close_match_mode` (see [`CloseMatchMode`]) and, in `WhenUnsure`,
/// only touches words `confidences` marks as unsure. Fails open: a panic
/// returns the raw text and no changes.
pub(super) fn post_process_transcription_text(
    raw: String,
    settings: &AppSettings,
    custom_words_already_prompted: bool,
    confidences: &[WordConfidence],
    output_language: &OutputLanguageEvidence,
    supported_languages: &[String],
) -> PostProcessed {
    let cleanup = Cleanup {
        settings,
        confidences,
        prompted: custom_words_already_prompted,
        supported: supported_languages,
        dictionary: settings.effective_dictionary(),
    };
    let mut word_changes = Vec::new();
    let mut completed = false;
    let text = fail_open_text_transform(raw, |raw| {
        let evidence = cleanup.evidence_for(&raw, output_language);
        let text = cleanup.script(raw, &evidence);
        let text = cleanup.aliases(text, &mut word_changes);
        let text = cleanup.unglue(text, &evidence, &mut word_changes);
        let english = cleanup
            .number_language(&text, &evidence)
            .as_deref()
            .is_some_and(crate::languages::is_english);
        let text = cleanup.dictionary(text, english, &mut word_changes);
        // The spelling of the English they speak (English (UK): "colour"),
        // English only. A form in the person's own dictionary is what they
        // meant, so it stays.
        let text = if english {
            let keep: std::collections::HashSet<String> = cleanup
                .dictionary
                .words
                .iter()
                .flat_map(|word| {
                    word.split(|c: char| !c.is_alphabetic() && c != '\'' && c != '\u{2019}')
                        .filter(|part| !part.is_empty())
                        .map(str::to_lowercase)
                        .collect::<Vec<_>>()
                })
                .collect();
            match crate::audio_toolkit::spelling_for(&settings.spoken_languages) {
                crate::audio_toolkit::Spelling::American => americanize_spelling(&text, &keep),
                crate::audio_toolkit::Spelling::British => {
                    crate::audio_toolkit::britishize_spelling(&text, &keep)
                }
            }
        } else {
            text
        };

        let text = remove_filler_words(
            &text,
            &evidence,
            &settings.custom_filler_words,
            settings.filler_word_removal_enabled,
        );
        // A phrase said twice after a cut-off start. English only.
        let text = if settings.restart_removal != RestartRemoval::Off
            && cleanup
                .number_language(&text, &evidence)
                .as_deref()
                .is_some_and(crate::languages::is_english)
        {
            remove_restarts(&text, settings.restart_removal)
        } else {
            text
        };
        // Spoken numbers as digits, in the language the text is in.
        let number_language = cleanup.number_language(&text, &evidence);
        let text = match &number_language {
            Some(language) => format_numbers(&text, language, &settings.number_format),
            None => text,
        };
        // Spoken punctuation names as the marks; the built-in names are English.
        let english = number_language
            .as_deref()
            .is_some_and(crate::languages::is_english);
        // The person's spoken patterns ("fern at inkwell dot io"), before the marks
        // so a spoken "period" after one still joins it. Any language.
        let text = apply_spoken_patterns(&text, &settings.spoken_patterns);
        let text = apply_spoken_marks(
            &text,
            settings.spoken_punctuation && english,
            &settings.custom_marks,
            &settings.builtin_mark_edits,
        );
        // Words repeated from someone, in quote marks. English only, after the
        // spoken marks so the person's own quotes are already in place.
        // The same switch quotes the name a thing is given ("call it The
        // Phantom of the Opera").
        let text = if settings.quote_direct_speech && english {
            quote_given_names(&quote_direct_speech(&text))
        } else {
            text
        };
        let text = normalize_transcription_output(&text, number_language.as_deref());
        // Quote cues the user taught by editing the pill. Last, so the live
        // preview and the final text agree and Ghost Edit sees the quotes.
        let text = if settings.learn_from_edits {
            crate::unsure::quotes::apply_quote_cues(&text, &crate::unsure::quotes::rules())
        } else {
            text
        };
        completed = true;
        // Short, wordless clips often come back as just "." or "?".
        if text.chars().any(char::is_alphanumeric) {
            text
        } else {
            String::new()
        }
    });
    if !completed {
        word_changes.clear();
    }
    PostProcessed { text, word_changes }
}

/// Converts live-preview text into the configured Chinese script as it
/// streams, by the same rule as the final paste so the two agree.
pub(super) struct PreviewScript {
    script: ChineseScript,
    output_language: OutputLanguageEvidence,
}

impl PreviewScript {
    pub(super) fn new(script: ChineseScript, output_language: &OutputLanguageEvidence) -> Self {
        PreviewScript {
            script,
            output_language: output_language.clone(),
        }
    }

    /// Converts the model's raw committed/tentative text. Always fed the raw
    /// text, never a previous conversion.
    pub(super) fn convert(&self, committed: &str, tentative: &str) -> (String, String) {
        let whole = [committed, tentative].concat();
        let Some(variety) = chinese_variety_for_text(&whole, &self.output_language) else {
            return (committed.to_owned(), tentative.to_owned());
        };
        let convert = |part: &str| convert_chinese_script(part, variety, self.script);
        (convert(committed), convert(tentative))
    }
}
