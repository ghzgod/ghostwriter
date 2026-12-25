//! Dictionary, word swapping and number formatting.

use serde::{Deserialize, Deserializer, Serialize};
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
    /// The sentence decides. With context words (`WordAlias::only_with`), one
    /// of them in the sentence is enough. With none, Proofreading reads the
    /// sentence ("Coast Writer" the app, not the comic); when it is off or its
    /// model can't be told about the entry, the same as `WhenUnsure`.
    ByContext,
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
    /// Centered on the screen with the cursor, near the top third.
    #[default]
    ScreenMiddle,
    /// Centered on the recording pill, just above or below it.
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

/// A labeled group of dictionary words. Folders only organize the list and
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
    /// The context words: one of them must be in the same sentence for the phrases to be
    /// rewritten, so "red" becomes "Redd" only beside "Rover". Empty means
    /// any sentence.
    // Left out of the JSON when empty. `default` comes last because specta
    // reads these in order and `skip_serializing_if` would unset optional.
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub only_with: Vec<String>,
}

impl WordAlias {
    /// Whether Proofreading is the one to decide: by context, with no context
    /// words to decide it here.
    pub fn waits_for_proofreading(&self) -> bool {
        self.replace == Some(AliasReplace::ByContext) && self.only_with.is_empty()
    }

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

/// An edit to one built-in spoken mark, kept by the built-in's default phrase.
#[derive(Clone, Debug, PartialEq, Eq, Type, Serialize, Deserialize)]
pub struct BuiltinMarkEdit {
    /// The built-in's default phrase ("comma").
    pub id: String,
    /// The phrase to catch in its place.
    pub said: String,
    /// The text typed in its place.
    pub typed: String,
    /// Whether the built-in runs at all.
    pub enabled: bool,
}

/// What one `{slot}` of a spoken pattern stands for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Type, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartKind {
    /// One word: letters, digits and . _ + - '.
    #[default]
    OneWord,
    /// Like one word, but a plain everyday English word doesn't count.
    Name,
    /// One to four words, typed with single spaces.
    FewWords,
    /// A number written in digits.
    Number,
    /// A domain such as inkwell.io, or "inkwell dot io" said aloud.
    WebAddress,
    /// One word from a list.
    OneOf,
}

/// What one `{slot}` in a pattern's `said` text matches.
#[derive(Clone, Debug, PartialEq, Eq, Type, Serialize, Deserialize)]
pub struct PatternPart {
    pub slot: String,
    #[serde(default)]
    pub kind: PartKind,
    /// The allowed words, for `OneOf`.
    #[serde(default)]
    pub words: Vec<String>,
}

/// A rule that rewrites a spoken shape, such as "{name} at {site}", into
/// typed text, such as "{name}@{site}".
#[derive(Clone, Debug, PartialEq, Eq, Type, Serialize, Deserialize)]
pub struct SpokenPattern {
    pub name: String,
    #[serde(default = "super::defaults::yes")]
    pub enabled: bool,
    /// What is said. In simple mode, words plus {slot} parts. In regex mode, a
    /// regular expression (case-insensitive).
    pub said: String,
    /// What is typed. {slot} is replaced by that part; in regex mode {name} is
    /// a named group and {1} a numbered one.
    pub typed: String,
    #[serde(default)]
    pub parts: Vec<PatternPart>,
    /// Whether "dot", "underscore" and "dash" said between words join them.
    #[serde(default)]
    pub spoken_symbols: bool,
    /// Whether the typed text is written in lowercase.
    #[serde(default)]
    pub lowercase: bool,
    /// When not empty, the rule applies only if one of these words is said.
    #[serde(default)]
    pub only_when: Vec<String>,
    #[serde(default)]
    pub is_regex: bool,
}

/// Why a pattern can't run.
#[derive(Clone, Debug, PartialEq, Eq, Type, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum PatternProblem {
    EmptySaid,
    EmptyTyped,
    UnknownSlot { slot: String },
    BadRegex { detail: String },
}

/// A span of a tested sample; `changed` marks text a match produced.
#[derive(Clone, Debug, PartialEq, Eq, Type, Serialize, Deserialize)]
pub struct PatternPiece {
    pub text: String,
    pub changed: bool,
}

/// The result of trying one pattern on a sample.
#[derive(Clone, Debug, PartialEq, Eq, Type, Serialize, Deserialize)]
pub struct PatternTest {
    pub pieces: Vec<PatternPiece>,
    pub matched: bool,
    pub problem: Option<PatternProblem>,
}

/// A swap the person reverted: `heard` is not rewritten to `word` again.
#[derive(Clone, Debug, PartialEq, Eq, Type, Serialize, Deserialize)]
pub struct BlockedSwap {
    pub heard: String,
    pub word: String,
}

/// A word fix typed the same way twice in the Ghost Bar, waiting for the
/// person to add it to the Dictionary: `heard` would be written as `word`.
/// Edits never change the Dictionary on their own, because one slip of the
/// keys would then rewrite every dictation after it.
#[derive(Clone, Debug, PartialEq, Eq, Type, Serialize, Deserialize)]
pub struct SuggestedSwap {
    pub heard: String,
    pub word: String,
}

/// How thousands and decimals are written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Type, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NumberStyle {
    /// The dictation language's own habit: 1,234.5 in English, 1.234,5 in
    /// German and the like, 1 234,5 in French.
    #[default]
    Language,
    /// 1,234.5
    CommaDot,
    /// 1.234,5
    DotComma,
    /// 1 234,5, with a narrow no-break space.
    SpaceComma,
    /// 1234.5 or 1234,5 (the language's decimal mark), never grouped.
    Plain,
}

/// How a time of day is written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Type, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClockStyle {
    /// "3:30 PM".
    #[default]
    Twelve,
    /// "15:30".
    TwentyFour,
}

/// What goes between the groups of a phone number.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Type, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PhoneStyle {
    /// "555-123-4567".
    #[default]
    Dash,
    /// "555 123 4567".
    Space,
    /// "555.123.4567".
    Dot,
}

/// Words the person says and the digits typed in their place, like "nine one
/// one" for "911".
#[derive(Clone, Debug, PartialEq, Eq, Type, Serialize, Deserialize)]
pub struct NumberRule {
    /// The phrase to catch, matched as whole words without regard to case.
    pub said: String,
    /// The text that replaces it, left as written.
    pub typed: String,
}

/// Which spoken numbers are written as digits, and how.
#[derive(Clone, Debug, PartialEq, Type, Serialize)]
#[serde(default)]
pub struct NumberFormat {
    /// Master switch for writing numbers as digits.
    pub enabled: bool,
    /// Numbers up to this stay words when they stand alone: 0 never spells
    /// out, 9 is the usual style-guide rule, 10 and 100 are the other
    /// common ones. Matching ordinals (first, tenth) follow it.
    pub spell_out_up_to: u32,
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
    /// Grouping and decimal mark.
    pub style: NumberStyle,
    /// 12 or 24 hour times.
    pub clock: ClockStyle,
    /// Separator inside a phone number.
    pub phone_style: PhoneStyle,
    /// "2 million" rather than "2,000,000".
    pub round_large: bool,
    /// The person's own phrases whose numbers stay words.
    pub keep_as_words: Vec<String>,
    /// Built-in fixed phrases ("nine to five") the person turned off.
    pub removed_phrases: Vec<String>,
    /// Said phrases typed as given, applied before numbers are converted.
    pub rules: Vec<NumberRule>,
}

impl Default for NumberFormat {
    fn default() -> Self {
        let on = true;
        Self {
            enabled: on,
            spell_out_up_to: 9,
            ordinals: on,
            money: on,
            percent: on,
            times: on,
            years: on,
            phone_numbers: on,
            style: NumberStyle::default(),
            clock: ClockStyle::default(),
            phone_style: PhoneStyle::default(),
            round_large: on,
            keep_as_words: Vec::new(),
            removed_phrases: Vec::new(),
            rules: Vec::new(),
        }
    }
}

fn on() -> bool {
    true
}

/// What a store holds: the current fields, plus the two older switches that
/// the spelling limit and the style replaced.
#[derive(Deserialize)]
struct StoredNumberFormat {
    #[serde(default = "on")]
    enabled: bool,
    spell_out_up_to: Option<u32>,
    #[serde(default = "on")]
    ordinals: bool,
    #[serde(default = "on")]
    money: bool,
    #[serde(default = "on")]
    percent: bool,
    #[serde(default = "on")]
    times: bool,
    #[serde(default = "on")]
    years: bool,
    #[serde(default = "on")]
    phone_numbers: bool,
    style: Option<NumberStyle>,
    #[serde(default)]
    clock: ClockStyle,
    #[serde(default)]
    phone_style: PhoneStyle,
    #[serde(default = "on")]
    round_large: bool,
    #[serde(default)]
    keep_as_words: Vec<String>,
    #[serde(default)]
    removed_phrases: Vec<String>,
    #[serde(default)]
    rules: Vec<NumberRule>,
    /// Old: false meant no word limit.
    small_as_words: Option<bool>,
    /// Old: false meant no grouping.
    thousands_separator: Option<bool>,
}

/// An old switch is read only while its replacement is missing, and the
/// old keys are not written back.
impl From<StoredNumberFormat> for NumberFormat {
    fn from(s: StoredNumberFormat) -> Self {
        let spell_out_up_to = s
            .spell_out_up_to
            .unwrap_or(if s.small_as_words == Some(false) {
                0
            } else {
                9
            });
        let style = s.style.unwrap_or(if s.thousands_separator == Some(false) {
            NumberStyle::Plain
        } else {
            NumberStyle::Language
        });
        Self {
            enabled: s.enabled,
            spell_out_up_to,
            ordinals: s.ordinals,
            money: s.money,
            percent: s.percent,
            times: s.times,
            years: s.years,
            phone_numbers: s.phone_numbers,
            style,
            clock: s.clock,
            phone_style: s.phone_style,
            round_large: s.round_large,
            keep_as_words: s.keep_as_words,
            removed_phrases: s.removed_phrases,
            rules: s.rules,
        }
    }
}

impl<'de> Deserialize<'de> for NumberFormat {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        StoredNumberFormat::deserialize(deserializer).map(Self::from)
    }
}
