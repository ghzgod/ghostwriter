//! Entry points for the headless audio benchmark (`examples/gw_bench.rs`):
//! a settings profile read from JSON, the vocabulary dictation would send to
//! the model, and the text pipeline that runs after it.

use crate::audio_toolkit::{OutputLanguageEvidence, WordConfidence};
use crate::settings::{get_default_settings, AppSettings, CloseMatchMode};

/// A settings profile: the default settings with the JSON object's keys laid
/// over them, using the field names of the settings file.
pub struct TextProfile {
    settings: AppSettings,
}

/// One dictionary rewrite, as plain strings.
pub struct BenchChange {
    pub from: String,
    pub to: String,
    pub kind: &'static str,
}

impl TextProfile {
    pub fn from_json(overrides: &serde_json::Value) -> Result<Self, String> {
        let mut value = serde_json::to_value(get_default_settings()).map_err(|e| e.to_string())?;
        let (Some(base), Some(over)) = (value.as_object_mut(), overrides.as_object()) else {
            return Err("a profile is a JSON object".into());
        };
        for (key, item) in over {
            if !base.contains_key(key) {
                return Err(format!("unknown setting '{key}'"));
            }
            base.insert(key.clone(), item.clone());
        }
        let settings = serde_json::from_value(value).map_err(|e| e.to_string())?;
        Ok(Self { settings })
    }

    /// The words dictation sends the model as vocabulary.
    pub fn vocabulary(&self) -> Vec<String> {
        crate::managers::transcription::run_vocabulary(&self.settings)
    }

    /// Whether dictation would ask the model for per-word confidence.
    pub fn wants_word_confidence(&self) -> bool {
        self.settings.close_match_mode == CloseMatchMode::WhenUnsure
            && !self.settings.custom_words.is_empty()
    }

    /// The post-model text pipeline. `language` is the language the model ran
    /// in, if one is known.
    pub fn process(
        &self,
        raw: &str,
        confidences: &[WordConfidence],
        language: Option<&str>,
        vocabulary_sent: bool,
    ) -> (String, Vec<BenchChange>) {
        let evidence = match language {
            Some(code) => OutputLanguageEvidence::ModelConstrained(code.to_string()),
            None => OutputLanguageEvidence::Unknown,
        };
        let (text, changes) = crate::managers::transcription::run_text_pipeline(
            raw.to_string(),
            &self.settings,
            vocabulary_sent,
            confidences,
            &evidence,
        );
        let changes = changes
            .into_iter()
            .map(|c| BenchChange {
                from: c.from,
                to: c.to,
                kind: match c.kind {
                    crate::audio_toolkit::ChangeKind::Alias => "alias",
                    crate::audio_toolkit::ChangeKind::CloseMatch => "close_match",
                    crate::audio_toolkit::ChangeKind::Spelling => "spelling",
                    crate::audio_toolkit::ChangeKind::Name => "name",
                    crate::audio_toolkit::ChangeKind::Split => "split",
                    crate::audio_toolkit::ChangeKind::Learned => "learned",
                },
            })
            .collect();
        (text, changes)
    }
}
