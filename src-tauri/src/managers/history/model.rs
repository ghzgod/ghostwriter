//! Types that cross the command and event boundary. Serde names are part of
//! the frontend contract; field order is not.

use crate::audio_toolkit::{ChangeKind, WordChange};
use crate::language_detection::LanguageSource;
use chrono::{DateTime, Local, Utc};
use serde::{Deserialize, Serialize};
use specta::Type;

/// An entry id with the recording file it points at; what retention picks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stale {
    pub id: i64,
    pub file: String,
}

/// Usage of one dictionary word.
#[derive(Type, Serialize, Deserialize, Clone, Debug)]
pub struct WordCount {
    /// Entries containing it as a whole word.
    pub seen: u32,
    /// Rewrites that produced the word.
    pub replaced: u32,
    pub word: String,
}

/// One dictionary rewrite plus the entry it happened in.
#[derive(Type, Serialize, Deserialize, Clone, Debug)]
pub struct RecentWordChange {
    pub kind: ChangeKind,
    pub to: String,
    pub from: String,
    /// Which of the entry's equal rewrites this is: `WordChange::at`.
    #[serde(default)]
    pub at: Option<u32>,
    /// Entry time in unix milliseconds.
    pub timestamp: i64,
    pub entry_id: i64,
}

/// A saved dictation or transcribed file.
#[derive(Type, Serialize, Deserialize, Clone, Debug)]
pub struct HistoryEntry {
    pub id: i64,
    pub title: String,
    pub timestamp: i64,
    pub saved: bool,
    pub file_name: String,
    pub transcription_text: String,
    pub post_processed_text: Option<String>,
    pub post_process_prompt: Option<String>,
    pub post_process_requested: bool,
    /// Dictionary rewrites applied to `transcription_text`.
    pub word_changes: Vec<WordChange>,
    /// Original file name for a transcribed file; `None` for a dictation.
    pub source_name: Option<String>,
    /// Language the text was produced in, if it was recorded.
    pub language: Option<String>,
    /// How that language was picked; `None` for older rows.
    pub language_source: Option<LanguageSource>,
    /// Why there is no text; `None` when text was typed or for older rows.
    #[serde(default)]
    pub outcome: Option<HistoryOutcome>,
    /// Audio length in milliseconds, filled in on read from the WAV header.
    pub duration_ms: Option<i64>,
}

/// Why a dictation row has no text. `None` on a row means text was typed, or
/// the row predates this column.
#[derive(Type, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HistoryOutcome {
    /// Transcription itself failed.
    Failed,
    /// The microphone sent only digital silence.
    NoAudio,
    /// There was sound, but no words came out of it.
    NothingHeard,
}

impl HistoryOutcome {
    /// How it is stored in history.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Failed => "failed",
            Self::NoAudio => "no_audio",
            Self::NothingHeard => "nothing_heard",
        }
    }

    /// Reads [`as_str`](Self::as_str); `None` for anything else (a newer
    /// Ghostwriter's value).
    pub fn parse(value: &str) -> Option<Self> {
        [Self::Failed, Self::NoAudio, Self::NothingHeard]
            .into_iter()
            .find(|outcome| outcome.as_str() == value)
    }
}

/// What applying a retention setting removed.
#[derive(Type, Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CleanupReport {
    pub removed_entries: u32,
    /// Entries that kept their text and lost their audio.
    pub removed_recordings: u32,
    /// Recording files that could not be erased.
    pub failed: u32,
}

/// Which retention setting a preview is about.
#[derive(Type, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RetentionKind {
    History,
    Recording,
}

/// What a retention setting would remove if applied now.
#[derive(Type, Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct RetentionImpact {
    pub entries: u32,
    /// Entries that would keep their text and lose only their audio.
    pub recordings: u32,
    pub selection: Option<String>,
}

/// A page of entries and whether older ones remain.
#[derive(Type, Serialize, Deserialize, Clone, Debug)]
pub struct PaginatedHistory {
    pub has_more: bool,
    pub entries: Vec<HistoryEntry>,
}

/// Lifetime dictation counters, kept apart from the entries so deleting
/// history never lowers them.
#[derive(Type, Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UsageTotals {
    pub speech_ms: u64,
    pub words: u64,
}

/// Pushed to the frontend whenever history changes.
#[derive(Type, Serialize, Deserialize, Clone, Debug, tauri_specta::Event)]
#[serde(tag = "action", rename_all = "lowercase")]
pub enum HistoryUpdatePayload {
    Added { entry: HistoryEntry },
    Updated { entry: HistoryEntry },
    Deleted { id: i64 },
    Toggled { id: i64, saved: bool },
}

impl Stale {
    pub fn new(id: i64, file: impl Into<String>) -> Self {
        Self {
            id,
            file: file.into(),
        }
    }
}

impl HistoryEntry {
    /// A not-yet-stored dictation stamped with the current time.
    pub fn draft(file_name: String) -> Self {
        let mut entry = Self::from_parts(file_name, Utc::now().timestamp());
        entry.title = Self::title_for(entry.timestamp);
        entry
    }

    /// A draft for an imported file. Its words are never proofread, so it is not
    /// marked for it.
    pub fn imported(file_name: String, source_name: String) -> Self {
        Self {
            source_name: Some(source_name),
            ..Self::draft(file_name)
        }
    }

    fn from_parts(file_name: String, timestamp: i64) -> Self {
        Self {
            id: 0,
            title: String::new(),
            timestamp,
            saved: false,
            file_name,
            transcription_text: String::new(),
            post_processed_text: None,
            post_process_prompt: None,
            post_process_requested: false,
            word_changes: Vec::new(),
            source_name: None,
            language: None,
            language_source: None,
            outcome: None,
            duration_ms: None,
        }
    }

    /// Local-time label shown for an entry saved at `timestamp`.
    pub fn title_for(timestamp: i64) -> String {
        match DateTime::from_timestamp(timestamp, 0) {
            Some(utc) => utc
                .with_timezone(&Local)
                .format("%B %e, %Y - %l:%M%p")
                .to_string(),
            None => format!("Recording {}", timestamp),
        }
    }

    /// Past the age limit and not exempt, whether or not cleanup has run.
    pub fn expired(&self, policy: crate::settings::HistoryRetention, now: i64) -> bool {
        !self.saved
            && self.source_name.is_none()
            && policy
                .max_age_secs()
                .is_some_and(|age| self.timestamp < now - age)
    }

    /// What was actually typed: the cleaned-up text when there is one.
    pub fn final_text(&self) -> &str {
        self.post_processed_text
            .as_deref()
            .unwrap_or(&self.transcription_text)
    }
}

impl PaginatedHistory {
    pub fn with_durations(mut self, mut measure: impl FnMut(HistoryEntry) -> HistoryEntry) -> Self {
        self.entries = self.entries.into_iter().map(&mut measure).collect();
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_import_names_its_file_and_is_never_marked_for_proofreading() {
        let import = HistoryEntry::imported("ghostwriter-1.wav".into(), "talk.mp3".into());
        assert_eq!(import.source_name.as_deref(), Some("talk.mp3"));
        assert!(!import.post_process_requested);
    }

    #[test]
    fn a_draft_is_unsaved_untouched_and_titled() {
        let d = HistoryEntry::draft("ghostwriter-1.wav".to_string());
        assert_eq!((d.id, d.saved, d.source_name.is_none()), (0, false, true));
        assert!(d.word_changes.is_empty() && d.duration_ms.is_none());
        assert_eq!(d.title, HistoryEntry::title_for(d.timestamp));
        assert!(!d.title.is_empty());
    }

    #[test]
    fn final_text_prefers_the_cleaned_version() {
        let mut e = HistoryEntry::draft(String::new());
        e.transcription_text = "raw".into();
        assert_eq!(e.final_text(), "raw");
        e.post_processed_text = Some("clean".into());
        assert_eq!(e.final_text(), "clean");
    }

    #[test]
    fn only_an_old_unstarred_dictation_expires_and_only_by_age() {
        use crate::settings::HistoryRetention::{Day1, Forever, Last5};
        let mut e = HistoryEntry::draft(String::new());
        let now = e.timestamp + 2 * 86_400;
        assert!(e.expired(Day1, now));
        assert!(!e.expired(Day1, e.timestamp + 60));
        assert!(!e.expired(Last5, now) && !e.expired(Forever, now));
        e.saved = true;
        assert!(!e.expired(Day1, now), "starred");
        e.saved = false;
        e.source_name = Some("memo.wav".into());
        assert!(!e.expired(Day1, now), "imported");
    }

    #[test]
    fn an_unrepresentable_time_falls_back_to_a_plain_label() {
        assert_eq!(
            HistoryEntry::title_for(i64::MAX),
            format!("Recording {}", i64::MAX)
        );
    }

    #[test]
    fn update_payloads_keep_their_wire_tags() {
        let json = serde_json::to_value(HistoryUpdatePayload::Deleted { id: 4 }).unwrap();
        assert_eq!(json, serde_json::json!({"action": "deleted", "id": 4}));
        let json =
            serde_json::to_value(HistoryUpdatePayload::Toggled { id: 9, saved: true }).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"action": "toggled", "id": 9, "saved": true})
        );
    }

    #[test]
    fn stale_pairs_an_id_with_its_file() {
        assert_eq!(
            Stale::new(3, "a.gwa"),
            Stale {
                id: 3,
                file: "a.gwa".into()
            }
        );
    }
}
