//! Dictionary, word swapping and number formatting.

use serde::{Deserialize, Serialize};
use specta::Type;

/// How the close-match pass treats a word that sounds like a dictionary word.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Type, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloseMatchMode {
    /// Never swap in a similar-sounding word.
    Off,
    /// Swap only words the model doubted. When the model reports no
    /// confidence and was not given the dictionary, any close word qualifies.
    #[default]
    WhenUnsure,
    /// Check every word, even if the model was given the dictionary.
    Always,
}

/// How much of a restarted phrase is deleted ("if I didn't, if I wouldn't be"
/// becomes "if I wouldn't be"). English only.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Type, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestartRemoval {
    /// Keep every restart.
    Off,
    /// Delete a restart only when the retry clearly replaces the abandoned try.
    #[default]
    Careful,
    /// Delete any short repeated opening followed by a comma.
    Thorough,
}

/// When an alias's "misheard as" phrases are rewritten.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Type, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AliasReplace {
    /// Whenever the phrase shows up.
    Always,
    /// Only if the speech model doubted what it wrote.
    WhenUnsure,
}

/// How eagerly the app stops to ask what an uncertain word meant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Type, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AskSensitivity {
    /// Only when the model was plainly unsure and two signals agree.
    Less,
    #[default]
    Balanced,
    /// Whenever a doubtful word has one more signal behind it.
    More,
}

/// How long the Ask When Unsure card waits for an answer, in seconds.
pub const DEFAULT_UNSURE_ANSWER_SECS: u32 = 30;
pub const UNSURE_ANSWER_SECS: [u32; 4] = [10, 20, 30, 60];
/// How long the card has to appear before the dictation goes through as heard.
pub const DEFAULT_UNSURE_CARD_LIMIT_SECS: u32 = 2;
pub const UNSURE_CARD_LIMIT_SECS: [u32; 4] = [1, 2, 3, 5];

/// A value that is not on offer falls back to the default.
pub fn clamp_unsure_answer_secs(secs: u32) -> u32 {
    super::defaults::offered_or(secs, &UNSURE_ANSWER_SECS, DEFAULT_UNSURE_ANSWER_SECS)
}

/// A value that is not on offer falls back to the default.
pub fn clamp_unsure_card_limit_secs(secs: u32) -> u32 {
    super::defaults::offered_or(
        secs,
        &UNSURE_CARD_LIMIT_SECS,
        DEFAULT_UNSURE_CARD_LIMIT_SECS,
    )
}

/// Where the Ask When Unsure card appears.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Type, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnsureCardPosition {
    /// Centred on the screen with the cursor, near the top third.
    #[default]
    ScreenMiddle,
    /// Centred on the recording pill, just above or below it.
    ByRecordingPill,
    /// Where the person last dropped it.
    WhereLeft,
    /// Exactly where the recording pill sits, sharing its edge nearest the
    /// screen edge and growing away from it.
    InPlaceOfPill,
}

/// A spot on screen in logical points: the card's top-left corner.
#[derive(Clone, Copy, Debug, PartialEq, Type, Serialize, Deserialize)]
pub struct CardSpot {
    pub x: f64,
    pub y: f64,
}

/// A labelled group of dictionary words. Folders only organise the list and
/// never change matching.
#[derive(Clone, Debug, PartialEq, Eq, Type, Serialize, Deserialize)]
pub struct DictionaryFolder {
    pub name: String,
    /// The words filed here; each word sits in one folder at most.
    #[serde(default)]
    pub words: Vec<String>,
    /// Whether the list shows the folder collapsed.
    #[serde(default)]
    pub collapsed: bool,
    /// The priority of every word filed here that has none of its own.
    #[serde(default)]
    pub priority: Option<WordPriority>,
    /// A flat emoji shown in place of the folder glyph.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

/// How much a dictionary word is trusted. High words are sent to the speech
/// engine first and are never changed by Ghost Edit, Medium is the default,
/// and a Low word is not sent, never snapped to by Fix Close Matches, and
/// changes text only through its exact "heard as" phrases.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Type, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WordPriority {
    High,
    #[default]
    Medium,
    Low,
}

impl WordPriority {
    /// Sorts High before Medium before Low.
    pub fn rank(self) -> u8 {
        match self {
            WordPriority::High => 0,
            WordPriority::Medium => 1,
            WordPriority::Low => 2,
        }
    }
}

/// Where a dictionary entry came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Type, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WordOrigin {
    /// Typed into the Dictionary by the person.
    You,
    /// Learned from a word fixed in the recording pill.
    Edits,
    /// Learned from an answer to Ask When Unsure.
    Ask,
}

/// What the Dictionary knows about one word beyond its spelling. Keyed by the
/// word, ignoring case. A word with no record is Medium priority, of unknown
/// origin.
#[derive(Clone, Debug, PartialEq, Eq, Type, Serialize, Deserialize)]
pub struct WordMeta {
    pub word: String,
    /// The word's own priority; unset means its folder's, else Medium.
    #[serde(default)]
    pub priority: Option<WordPriority>,
    #[serde(default)]
    pub origin: Option<WordOrigin>,
    /// When the entry was added, in milliseconds since the epoch.
    #[serde(default)]
    pub added_at: Option<i64>,
}

/// A dictionary word with the exact phrases the model tends to write for it.
#[derive(Clone, Debug, PartialEq, Eq, Type, Serialize, Deserialize)]
pub struct WordAlias {
    /// The spelling that should appear.
    pub word: String,
    /// Phrases to catch, matched as whole phrases without regard to case.
    #[serde(default)]
    pub heard: Vec<String>,
    /// When to rewrite. Unset means each phrase decides: an everyday phrase
    /// (`crate::audio_toolkit::is_everyday_phrase`) waits for doubt, any other
    /// is rewritten always.
    #[serde(default)]
    pub replace: Option<AliasReplace>,
}

impl WordAlias {
    /// The rule for one phrase. Judging phrase by phrase stops a single
    /// everyday phrase from holding back the entry's other phrases.
    pub fn replace_for(&self, heard: &str) -> AliasReplace {
        if let Some(chosen) = self.replace {
            return chosen;
        }
        if crate::audio_toolkit::is_everyday_phrase(heard) {
            AliasReplace::WhenUnsure
        } else {
            AliasReplace::Always
        }
    }
}

/// How a spoken mark sits against the words around it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Type, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkSpacing {
    /// Joins the word before it, like a comma.
    #[default]
    Before,
    /// Joins the word after it, like an opening bracket.
    After,
    /// Stands as a word of its own, like an emoticon.
    Spaced,
}

/// A phrase the person says and the text typed in its place.
#[derive(Clone, Debug, PartialEq, Eq, Type, Serialize, Deserialize)]
pub struct CustomMark {
    /// The phrase to catch, matched as whole words without regard to case.
    pub said: String,
    /// The text that replaces it.
    pub typed: String,
    /// How the typed text sits against the words around it.
    #[serde(default)]
    pub spacing: MarkSpacing,
}

/// A swap the person reverted: `heard` is not rewritten to `word` again.
#[derive(Clone, Debug, PartialEq, Eq, Type, Serialize, Deserialize)]
pub struct BlockedSwap {
    pub heard: String,
    pub word: String,
}

/// Which spoken numbers are written as digits, and how.
#[derive(Clone, Debug, PartialEq, Type, Serialize, Deserialize)]
#[serde(default)]
pub struct NumberFormat {
    /// Master switch for writing numbers as digits.
    pub enabled: bool,
    /// Leave one to nine (and first to ninth) as words when standing alone.
    pub small_as_words: bool,
    /// "twenty first" becomes 21st.
    pub ordinals: bool,
    /// "$20.50", "$5", "€30".
    pub money: bool,
    /// "50%".
    pub percent: bool,
    /// "3:30 PM".
    pub times: bool,
    /// "1984", "2026".
    pub years: bool,
    /// Runs of single digits, "555-1234".
    pub phone_numbers: bool,
    /// "12,500" rather than "12500".
    pub thousands_separator: bool,
    /// "2 million" rather than "2,000,000".
    pub round_large: bool,
}

impl Default for NumberFormat {
    fn default() -> Self {
        let on = true;
        Self {
            enabled: on,
            small_as_words: on,
            ordinals: on,
            money: on,
            percent: on,
            times: on,
            years: on,
            phone_numbers: on,
            thousands_separator: on,
            round_large: on,
        }
    }
}
