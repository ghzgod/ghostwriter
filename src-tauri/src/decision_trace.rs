//! Decision trace: while debug mode is on, records why each dictation's text
//! came out the way it did, in a form that can be shared without the text.
//!
//! Two files sit in the log folder, joined by the dictation id:
//!
//! - `decisions.jsonl` holds the masked trace. Every distinct word is a token
//!   (`W1`, `W2`, ...) with a shape (length, case, digits, script). It never
//!   holds a word, a dictionary entry or a path.
//! - `decisions-text.jsonl` holds the sidecar: the raw transcript, the final
//!   text and the token to word map.
//!
//! Nothing is recorded or written while debug mode is off.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use specta::Type;
use tauri::{AppHandle, Emitter};

use crate::audio_toolkit::{OutputLanguageEvidence, WordChange, WordConfidence};
use crate::settings::AppSettings;

pub const MASKED_FILE: &str = "decisions.jsonl";
pub const SIDECAR_FILE: &str = "decisions-text.jsonl";
/// Newest dictations kept in each file.
const MAX_RECORDS: usize = 500;
/// Size cap of each file.
const MAX_BYTES: u64 = 5 * 1024 * 1024;
/// Past this many word pairs a diff reports one span instead (a 2000-word
/// rewrite of a 2000-word dictation).
const MAX_DIFF_CELLS: usize = 4_000_000;

// ---------------------------------------------------------------------------
// Output records
// ---------------------------------------------------------------------------

/// What a word looks like, without the word.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct Shape {
    pub letters: u32,
    /// `lower`, `Title`, `UPPER`, `mixed` or `none` (no cased letter).
    pub case: String,
    pub has_digits: bool,
    /// `latin`, `cjk` or `other`.
    pub script: String,
}

/// One word of a change: its token and shape.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct MaskedWord {
    pub token: String,
    #[serde(flatten)]
    pub shape: Shape,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct MaskedChange {
    pub kind: String,
    pub from: Vec<MaskedWord>,
    pub to: Vec<MaskedWord>,
    /// Position of the first changed word, when it could be found.
    pub word_index: Option<u32>,
    /// The model's confidence in the original word, when known.
    pub confidence: Option<f32>,
    /// Which dictionary entry applied: kind letter, list position and a short
    /// hash. Never the entry's text.
    pub rule: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct MaskedStep {
    pub name: String,
    pub ran: bool,
    /// Why it was skipped, or a short note on what it did.
    pub reason: Option<String>,
    pub duration_ms: f32,
    /// Which piece of a long recording the step ran on (0 for most).
    pub piece: u32,
    pub changes: Vec<MaskedChange>,
}

/// The settings that steer the decisions. Values only, never user text.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct TraceSettings {
    pub close_match_mode: String,
    pub names_by_context: bool,
    pub proofreading: bool,
    pub proofreading_runs_on: String,
    pub ask_when_unsure: bool,
    pub ask_sensitivity: String,
    pub filler_removal: bool,
    pub custom_fillers: bool,
    pub restart_removal: String,
    pub spoken_punctuation: bool,
    pub spoken_symbols: bool,
    pub learn_from_edits: bool,
    pub selected_language: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct MaskedTrace {
    pub v: u32,
    pub id: String,
    /// Milliseconds since the Unix epoch when the dictation began.
    pub at_ms: f64,
    pub model: String,
    /// How the output language was settled, such as `model_detected:en`.
    pub language: String,
    pub audio_ms: Option<f32>,
    pub decode_ms: Option<f32>,
    pub total_ms: f32,
    pub settings: TraceSettings,
    /// Shape of each token, from its first use.
    pub words: BTreeMap<String, Shape>,
    pub raw_masked: String,
    pub final_masked: String,
    pub steps: Vec<MaskedStep>,
}

/// The text behind a masked trace.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct SidecarTrace {
    pub id: String,
    pub raw: String,
    pub final_text: String,
    /// Token to the lower-cased word it stands for.
    pub tokens: BTreeMap<String, String>,
}

// ---------------------------------------------------------------------------
// Masking
// ---------------------------------------------------------------------------

fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xAC00..=0xD7AF
        | 0xF900..=0xFAFF | 0xFF66..=0xFF9F)
}

fn is_latin(c: char) -> bool {
    c.is_ascii_alphabetic() || matches!(c as u32, 0x00C0..=0x024F)
}

fn shape_of(word: &str) -> Shape {
    let letters: Vec<char> = word.chars().filter(|c| c.is_alphabetic()).collect();
    let cased: Vec<char> = letters
        .iter()
        .copied()
        .filter(|c| c.is_lowercase() || c.is_uppercase())
        .collect();
    let case = if cased.is_empty() {
        "none"
    } else if cased.iter().all(|c| c.is_lowercase()) {
        "lower"
    } else if cased.iter().all(|c| c.is_uppercase()) {
        "UPPER"
    } else if cased[0].is_uppercase() && cased[1..].iter().all(|c| c.is_lowercase()) {
        "Title"
    } else {
        "mixed"
    };
    let script = if letters.iter().any(|c| is_cjk(*c)) {
        "cjk"
    } else if letters.iter().all(|c| is_latin(*c)) {
        "latin"
    } else {
        "other"
    };
    Shape {
        letters: letters.len() as u32,
        case: case.to_string(),
        has_digits: word.chars().any(char::is_numeric),
        script: script.to_string(),
    }
}

/// Byte spans of the words in `text`: runs of letters and digits, with an
/// apostrophe or hyphen between two of them kept inside the word.
fn word_spans(text: &str) -> Vec<(usize, usize)> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut spans = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].1.is_alphanumeric() {
            i += 1;
            continue;
        }
        let start = chars[i].0;
        let mut j = i;
        while j < chars.len() {
            let c = chars[j].1;
            let joiner = matches!(c, '\'' | '\u{2019}' | '-')
                && j + 1 < chars.len()
                && chars[j + 1].1.is_alphanumeric();
            if c.is_alphanumeric() || joiner {
                j += 1;
            } else {
                break;
            }
        }
        let end = chars.get(j).map_or(text.len(), |&(b, _)| b);
        spans.push((start, end));
        i = j;
    }
    spans
}

/// Maps each distinct word (case-insensitive) of one dictation to a token.
#[derive(Default)]
struct Masker {
    tokens: HashMap<String, String>,
    words: BTreeMap<String, Shape>,
    map: BTreeMap<String, String>,
}

impl Masker {
    fn word(&mut self, word: &str) -> MaskedWord {
        let key = word.to_lowercase();
        let shape = shape_of(word);
        let next = self.tokens.len() + 1;
        let token = self
            .tokens
            .entry(key.clone())
            .or_insert_with(|| format!("W{next}"))
            .clone();
        self.words
            .entry(token.clone())
            .or_insert_with(|| shape.clone());
        self.map.entry(token.clone()).or_insert(key);
        MaskedWord { token, shape }
    }

    /// The words of a phrase, in order.
    fn phrase(&mut self, text: &str) -> Vec<MaskedWord> {
        word_spans(text)
            .into_iter()
            .map(|(a, b)| self.word(&text[a..b]))
            .collect()
    }

    /// `text` with each word replaced by its token; punctuation and spacing
    /// stay as they were.
    fn text(&mut self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut last = 0;
        for (a, b) in word_spans(text) {
            out.push_str(&text[last..a]);
            out.push_str(&self.word(&text[a..b]).token);
            last = b;
        }
        out.push_str(&text[last..]);
        out
    }
}

// ---------------------------------------------------------------------------
// Raw records, held in memory only
// ---------------------------------------------------------------------------

/// One change before masking. Never serialized.
#[derive(Clone, Debug)]
pub struct StepChange {
    kind: String,
    from: String,
    to: String,
    word_index: Option<u32>,
    confidence: Option<f32>,
    rule: Option<String>,
}

impl StepChange {
    pub fn new(kind: &str, from: &str, to: &str) -> Self {
        StepChange {
            kind: kind.to_string(),
            from: from.to_string(),
            to: to.to_string(),
            word_index: None,
            confidence: None,
            rule: None,
        }
    }

    pub fn from_word_change(change: &WordChange) -> Self {
        StepChange::new(&format!("{:?}", change.kind), &change.from, &change.to)
    }
    /// The word runs that differ between `before` and `after`, one change per
    /// run, found by the longest common run of words. A text too long to
    /// compare word by word comes back as one change over the differing span.
    pub fn diff(before: &str, after: &str) -> Vec<Self> {
        if before == after {
            return Vec::new();
        }
        let a: Vec<&str> = before.split_whitespace().collect();
        let b: Vec<&str> = after.split_whitespace().collect();
        let prefix = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
        let suffix = a[prefix..]
            .iter()
            .rev()
            .zip(b[prefix..].iter().rev())
            .take_while(|(x, y)| x == y)
            .count();
        let (a_mid, b_mid) = (&a[prefix..a.len() - suffix], &b[prefix..b.len() - suffix]);
        if a_mid.len().saturating_mul(b_mid.len()) > MAX_DIFF_CELLS {
            return vec![Self::hunk(a_mid, b_mid, prefix)];
        }
        // lcs[i][j]: longest common run of a_mid[i..] and b_mid[j..].
        let (n, m) = (a_mid.len(), b_mid.len());
        let mut lcs = vec![vec![0u32; m + 1]; n + 1];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                lcs[i][j] = if a_mid[i] == b_mid[j] {
                    lcs[i + 1][j + 1] + 1
                } else {
                    lcs[i + 1][j].max(lcs[i][j + 1])
                };
            }
        }
        let mut changes = Vec::new();
        let (mut i, mut j) = (0, 0);
        while i < n || j < m {
            if i < n && j < m && a_mid[i] == b_mid[j] {
                i += 1;
                j += 1;
                continue;
            }
            let (from_start, to_start) = (i, j);
            while (i < n || j < m) && !(i < n && j < m && a_mid[i] == b_mid[j]) {
                if j == m || (i < n && lcs[i + 1][j] >= lcs[i][j + 1]) {
                    i += 1;
                } else {
                    j += 1;
                }
            }
            changes.push(Self::hunk(
                &a_mid[from_start..i],
                &b_mid[to_start..j],
                prefix + from_start,
            ));
        }
        changes
    }

    fn hunk(from: &[&str], to: &[&str], word_index: usize) -> Self {
        let kind = match (from.is_empty(), to.is_empty()) {
            (true, false) => "Inserted",
            (false, true) => "Removed",
            _ => "Replaced",
        };
        let mut change = StepChange::new(kind, &from.join(" "), &to.join(" "));
        change.word_index = Some(word_index as u32);
        change
    }
}

#[derive(Clone, Debug)]
struct Step {
    name: String,
    ran: bool,
    reason: Option<String>,
    duration_ms: f32,
    piece: u32,
    changes: Vec<StepChange>,
}

/// Dictionary positions and short hashes, so a rule can be named without its
/// text. Held for one dictation, never serialized.
#[derive(Default)]
struct RuleIndex {
    /// Lower-cased word and heard phrases of each "heard as" entry.
    aliases: Vec<(String, Vec<String>)>,
    words: Vec<String>,
}

/// A random salt made fresh each launch and never written anywhere, so a
/// rule id can't be checked against a guessed word outside this run.
static RULE_SALT: std::sync::LazyLock<[u8; 16]> = std::sync::LazyLock::new(|| {
    let mut salt = [0u8; 16];
    if getrandom::fill(&mut salt).is_err() {
        // No entropy: fall back to the clock, still unknown outside this run.
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        salt = nanos.to_le_bytes();
    }
    salt
});

fn rule_hash(kind: char, text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(*RULE_SALT);
    hasher.update([kind as u8]);
    hasher.update(text.as_bytes());
    let digest = hasher.finalize();
    format!("{:02x}{:02x}", digest[0], digest[1])
}

impl RuleIndex {
    fn new(settings: &AppSettings) -> Self {
        RuleIndex {
            aliases: settings
                .word_aliases
                .iter()
                .map(|a| {
                    (
                        a.word.to_lowercase(),
                        a.heard.iter().map(|h| h.to_lowercase()).collect(),
                    )
                })
                .collect(),
            words: settings
                .custom_words
                .iter()
                .map(|w| w.to_lowercase())
                .collect(),
        }
    }

    fn rule_for(&self, from: &str, to: &str) -> Option<String> {
        let from = from.to_lowercase();
        let to = to.to_lowercase();
        if let Some(i) = self
            .aliases
            .iter()
            .position(|(word, heard)| *word == to && heard.contains(&from))
        {
            return Some(format!("a{i}-{}", rule_hash('a', &self.aliases[i].0)));
        }
        if let Some(i) = self.aliases.iter().position(|(word, _)| *word == to) {
            return Some(format!("a{i}-{}", rule_hash('a', &self.aliases[i].0)));
        }
        let i = self.words.iter().position(|w| *w == to)?;
        Some(format!("w{i}-{}", rule_hash('w', &self.words[i])))
    }
}

/// Lower-case letters and digits of a word, to compare across punctuation.
fn key_of(word: &str) -> String {
    word.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Index of the first word of `phrase` in `text`, by whitespace words.
fn find_word_index(text: &str, phrase: &str) -> Option<u32> {
    let want: Vec<String> = phrase.split_whitespace().map(key_of).collect();
    if want.is_empty() || want.iter().any(String::is_empty) {
        return None;
    }
    let have: Vec<String> = text.split_whitespace().map(key_of).collect();
    have.windows(want.len())
        .position(|w| w == want.as_slice())
        .map(|i| i as u32)
}

/// Steps recorded inside one post-processing run.
pub struct StepLog<'a> {
    on: bool,
    rules: RuleIndex,
    confidences: &'a [WordConfidence],
    steps: Vec<Step>,
}

impl<'a> StepLog<'a> {
    pub fn new(on: bool, settings: &AppSettings, confidences: &'a [WordConfidence]) -> Self {
        StepLog {
            on,
            rules: if on {
                RuleIndex::new(settings)
            } else {
                RuleIndex::default()
            },
            confidences,
            steps: Vec::new(),
        }
    }

    pub fn on(&self) -> bool {
        self.on
    }

    /// Runs a step that reports no changes of its own and records what it
    /// changed by comparing the text before and after.
    pub fn run(&mut self, name: &str, text: String, f: impl FnOnce(String) -> String) -> String {
        if !self.on {
            return f(text);
        }
        let before = text.clone();
        let started = Instant::now();
        let out = f(text);
        let changes = StepChange::diff(&before, &out);
        self.push(name, true, None, started, changes);
        out
    }

    /// Like [`run`](Self::run), but when `skip` holds a reason the step is
    /// recorded as skipped. The step still runs, since it ignores its own off
    /// switch; that keeps behavior the same with tracing on or off.
    pub fn run_unless(
        &mut self,
        name: &str,
        skip: Option<&str>,
        text: String,
        f: impl FnOnce(String) -> String,
    ) -> String {
        match skip {
            Some(reason) if self.on => {
                self.skip(name, reason);
                f(text)
            }
            _ => self.run(name, text, f),
        }
    }

    /// Runs a step that appends the dictionary rewrites it made to `made`.
    pub fn run_changes(
        &mut self,
        name: &str,
        text: String,
        made: &mut Vec<WordChange>,
        f: impl FnOnce(String, &mut Vec<WordChange>) -> String,
    ) -> String {
        if !self.on {
            return f(text, made);
        }
        let before = text.clone();
        let first = made.len();
        let started = Instant::now();
        let out = f(text, made);
        let changes = made[first..]
            .iter()
            .map(|c| {
                let mut change = StepChange::from_word_change(c);
                change.word_index = find_word_index(&before, &c.from);
                change.confidence = self.confidence_of(&c.from);
                change.rule = self.rules.rule_for(&c.from, &c.to);
                change
            })
            .collect();
        self.push(name, true, None, started, changes);
        out
    }

    pub fn skip(&mut self, name: &str, reason: impl Into<String>) {
        if self.on {
            self.steps.push(Step {
                name: name.to_string(),
                ran: false,
                reason: Some(reason.into()),
                duration_ms: 0.0,
                piece: 0,
                changes: Vec::new(),
            });
        }
    }

    fn confidence_of(&self, from: &str) -> Option<f32> {
        let key = key_of(from.split_whitespace().next()?);
        self.confidences
            .iter()
            .find(|c| c.key == key)
            .map(|c| c.p)
            .filter(|p| p.is_finite())
    }

    fn push(
        &mut self,
        name: &str,
        ran: bool,
        reason: Option<String>,
        started: Instant,
        changes: Vec<StepChange>,
    ) {
        self.steps.push(Step {
            name: name.to_string(),
            ran,
            reason,
            duration_ms: started.elapsed().as_secs_f32() * 1000.0,
            piece: 0,
            changes,
        });
    }

    /// Hands the steps to the dictation in progress, with the transcript the
    /// run started from and how the language was settled.
    pub fn submit(self, raw: &str, evidence: &OutputLanguageEvidence) {
        if !self.on {
            return;
        }
        let language = language_label(evidence);
        RECORDER.with(|trace| trace.absorb(self.steps, raw, language));
    }
}

fn language_label(evidence: &OutputLanguageEvidence) -> String {
    match evidence {
        OutputLanguageEvidence::UserSelected(l) => format!("user_selected:{l}"),
        OutputLanguageEvidence::ModelConstrained(l) => format!("model_constrained:{l}"),
        OutputLanguageEvidence::ModelDetected(l) => format!("model_detected:{l}"),
        OutputLanguageEvidence::Detected(l) => format!("detected:{l}"),
        OutputLanguageEvidence::TextDetected(l) => format!("text_detected:{l}"),
        OutputLanguageEvidence::TranslatedToEnglish => "translated_to_english".to_string(),
        OutputLanguageEvidence::Unknown => "unknown".to_string(),
    }
}

// ---------------------------------------------------------------------------
// The trace of one dictation
// ---------------------------------------------------------------------------

static NEXT_SEQ: AtomicU32 = AtomicU32::new(1);

fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_millis() as f64)
}

/// A model id is a catalog name. Anything that looks like a path or a file
/// name chosen by the user is reduced to `custom`.
fn safe_model_id(id: &str) -> String {
    let plain = !id.is_empty()
        && id.len() <= 48
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if plain {
        id.to_string()
    } else {
        "custom".to_string()
    }
}

pub struct Trace {
    id: String,
    at_ms: f64,
    started: Instant,
    model: String,
    language: String,
    audio_ms: Option<f32>,
    decode_ms: Option<f32>,
    settings: TraceSettings,
    rules: RuleIndex,
    raw: String,
    pieces: u32,
    steps: Vec<Step>,
}

impl Trace {
    pub fn new(settings: &AppSettings) -> Self {
        let at_ms = now_ms();
        let seq = NEXT_SEQ.fetch_add(1, Ordering::Relaxed);
        Trace {
            id: format!("d{:x}-{seq}", at_ms as u64),
            at_ms,
            started: Instant::now(),
            model: String::from("unknown"),
            language: String::from("unknown"),
            audio_ms: None,
            decode_ms: None,
            settings: TraceSettings {
                close_match_mode: format!("{:?}", settings.close_match_mode),
                names_by_context: settings.names_by_context,
                proofreading: settings.post_process_enabled,
                proofreading_runs_on: format!("{:?}", settings.cleanup_runs_on),
                ask_when_unsure: settings.ask_when_unsure,
                ask_sensitivity: format!("{:?}", settings.ask_sensitivity),
                filler_removal: settings.filler_word_removal_enabled,
                custom_fillers: settings.custom_filler_words.is_some(),
                restart_removal: format!("{:?}", settings.restart_removal),
                spoken_punctuation: settings.spoken_punctuation,
                spoken_symbols: settings.spoken_symbols,
                learn_from_edits: settings.learn_from_edits,
                selected_language: settings.selected_language.clone(),
            },
            rules: RuleIndex::new(settings),
            raw: String::new(),
            pieces: 0,
            steps: Vec::new(),
        }
    }

    pub fn set_model(&mut self, id: &str) {
        self.model = safe_model_id(id);
    }

    pub fn set_decode(&mut self, audio_secs: f64, took_secs: f64) {
        self.audio_ms = Some((audio_secs * 1000.0) as f32);
        self.decode_ms = Some((took_secs * 1000.0) as f32);
    }

    /// Adds the steps of one post-processing run.
    fn absorb(&mut self, steps: Vec<Step>, raw: &str, language: String) {
        if self.pieces > 0 {
            self.raw.push('\n');
        }
        self.raw.push_str(raw);
        self.language = language;
        let piece = self.pieces;
        self.pieces += 1;
        self.steps.extend(steps.into_iter().map(|mut s| {
            s.piece = piece;
            s
        }));
    }

    /// Adds one step from outside the post-processing run.
    pub fn push_step(
        &mut self,
        name: &str,
        ran: bool,
        reason: Option<String>,
        started: Option<Instant>,
        changes: Vec<StepChange>,
    ) {
        let changes = changes
            .into_iter()
            .map(|mut c| {
                if c.rule.is_none() {
                    c.rule = self.rules.rule_for(&c.from, &c.to);
                }
                c
            })
            .collect();
        self.steps.push(Step {
            name: name.to_string(),
            ran,
            reason,
            duration_ms: started.map_or(0.0, |s| s.elapsed().as_secs_f32() * 1000.0),
            piece: self.pieces.saturating_sub(1),
            changes,
        });
    }

    /// Splits the trace into the masked record and its sidecar.
    pub fn finish(self, final_text: &str) -> (MaskedTrace, SidecarTrace) {
        let mut masker = Masker::default();
        let raw_masked = masker.text(&self.raw);
        let steps = self
            .steps
            .iter()
            .map(|s| MaskedStep {
                name: s.name.clone(),
                ran: s.ran,
                reason: s.reason.clone(),
                duration_ms: s.duration_ms,
                piece: s.piece,
                changes: s
                    .changes
                    .iter()
                    .map(|c| MaskedChange {
                        kind: c.kind.clone(),
                        from: masker.phrase(&c.from),
                        to: masker.phrase(&c.to),
                        word_index: c.word_index,
                        confidence: c.confidence,
                        rule: c.rule.clone(),
                    })
                    .collect(),
            })
            .collect();
        let final_masked = masker.text(final_text);
        let masked = MaskedTrace {
            v: 1,
            id: self.id.clone(),
            at_ms: self.at_ms,
            model: self.model,
            language: self.language,
            audio_ms: self.audio_ms,
            decode_ms: self.decode_ms,
            total_ms: self.started.elapsed().as_secs_f32() * 1000.0,
            settings: self.settings,
            words: masker.words,
            raw_masked,
            final_masked,
            steps,
        };
        let sidecar = SidecarTrace {
            id: self.id,
            raw: self.raw,
            final_text: final_text.to_string(),
            tokens: masker.map,
        };
        (masked, sidecar)
    }
}

// ---------------------------------------------------------------------------
// The dictation in progress
// ---------------------------------------------------------------------------

/// Holds the trace of the dictation in progress. Everything is a no-op while
/// disabled.
pub struct Recorder {
    enabled: AtomicBool,
    current: Mutex<Option<Trace>>,
}

impl Recorder {
    pub const fn new() -> Self {
        Recorder {
            enabled: AtomicBool::new(false),
            current: Mutex::new(None),
        }
    }

    pub fn set_enabled(&self, on: bool) {
        self.enabled.store(on, Ordering::Relaxed);
        if !on {
            *self.lock() = None;
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Trace>> {
        self.current.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Starts a trace, dropping one left over from a dictation that never
    /// finished.
    pub fn begin(&self, settings: &AppSettings) {
        if self.is_enabled() {
            *self.lock() = Some(Trace::new(settings));
        }
    }

    /// Runs `f` on the trace in progress, if there is one.
    pub fn with(&self, f: impl FnOnce(&mut Trace)) {
        if !self.is_enabled() {
            return;
        }
        if let Some(trace) = self.lock().as_mut() {
            f(trace);
        }
    }

    /// Ends the trace and appends it to the files in `store`. Returns the
    /// dictation id when something was written.
    pub fn finish(&self, store: &Store, final_text: &str) -> io::Result<Option<String>> {
        if !self.is_enabled() {
            return Ok(None);
        }
        let Some(trace) = self.lock().take() else {
            return Ok(None);
        };
        let (masked, sidecar) = trace.finish(final_text);
        store.append(&masked, &sidecar)?;
        Ok(Some(masked.id))
    }
}

impl Default for Recorder {
    fn default() -> Self {
        Self::new()
    }
}

pub static RECORDER: Recorder = Recorder::new();

pub fn enabled() -> bool {
    RECORDER.is_enabled()
}

/// Turns tracing on or off to match debug mode.
pub fn set_enabled(on: bool) {
    RECORDER.set_enabled(on);
}

/// Starts the trace of a dictation. Call before transcribing.
pub fn begin(app: &AppHandle) {
    if enabled() {
        RECORDER.begin(&crate::settings::get_settings(app));
    }
}

pub fn set_model(id: Option<String>) {
    if let Some(id) = id {
        RECORDER.with(|t| t.set_model(&id));
    }
}

pub fn set_decode(audio_secs: f64, took_secs: f64) {
    RECORDER.with(|t| t.set_decode(audio_secs, took_secs));
}

/// Records a step that ran outside post-processing. Check [`enabled`] first
/// when building `changes` costs anything.
pub fn record_step(
    name: &str,
    ran: bool,
    reason: Option<String>,
    started: Option<Instant>,
    changes: Vec<StepChange>,
) {
    RECORDER.with(|t| t.push_step(name, ran, reason, started, changes));
}

/// Ends the trace and writes it to the log folder.
pub fn finish(app: &AppHandle, final_text: &str) {
    if !enabled() {
        return;
    }
    let Some(store) = Store::for_app(app) else {
        return;
    };
    match RECORDER.finish(&store, final_text) {
        Ok(Some(id)) => {
            log::debug!("Decision trace {id} written");
            // The Debug page lists the traces and refreshes on this.
            let _ = app.emit("decision-trace-written", &id);
        }
        Ok(None) => {}
        Err(e) => log::warn!("Could not write the decision trace: {e}"),
    }
}

/// Ends the trace of a dictation that was cancelled, recording why, so a
/// dictation that typed nothing still shows how far it got.
pub fn abandon(app: &AppHandle, reason: &str) {
    if !enabled() {
        return;
    }
    record_step(
        "cancelled",
        false,
        Some(reason.to_string()),
        None,
        Vec::new(),
    );
    finish(app, "");
}

// ---------------------------------------------------------------------------
// Files
// ---------------------------------------------------------------------------

/// The two JSON lines files and their caps.
pub struct Store {
    dir: PathBuf,
    max_records: usize,
    max_bytes: u64,
}

impl Store {
    pub fn new(dir: PathBuf, max_records: usize, max_bytes: u64) -> Self {
        Store {
            dir,
            max_records,
            max_bytes,
        }
    }

    pub fn for_app(app: &AppHandle) -> Option<Self> {
        let dir = crate::portable::app_log_dir(app).ok()?;
        Some(Store::new(dir, MAX_RECORDS, MAX_BYTES))
    }

    fn masked_path(&self) -> PathBuf {
        self.dir.join(MASKED_FILE)
    }

    fn sidecar_path(&self) -> PathBuf {
        self.dir.join(SIDECAR_FILE)
    }

    pub fn append(&self, masked: &MaskedTrace, sidecar: &SidecarTrace) -> io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        self.append_line(&self.masked_path(), masked)?;
        self.append_line(&self.sidecar_path(), sidecar)
    }

    fn append_line<T: Serialize>(&self, path: &Path, record: &T) -> io::Result<()> {
        let line = serde_json::to_string(record).map_err(io::Error::other)?;
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)?;
        writeln!(file, "{line}")?;
        drop(file);
        self.trim(path)
    }

    /// Drops the oldest lines until the file fits both caps.
    fn trim(&self, path: &Path) -> io::Result<()> {
        let text = fs::read_to_string(path)?;
        let lines: Vec<&str> = text.lines().collect();
        let mut start = lines.len().saturating_sub(self.max_records);
        let mut bytes: u64 = lines[start..].iter().map(|l| l.len() as u64 + 1).sum();
        // Always keep the newest line, even if it alone is over the size cap.
        while bytes > self.max_bytes && start + 1 < lines.len() {
            bytes -= lines[start].len() as u64 + 1;
            start += 1;
        }
        if start == 0 {
            return Ok(());
        }
        let kept = lines[start..].join("\n") + "\n";
        let tmp = path.with_extension("jsonl.tmp");
        fs::write(&tmp, kept)?;
        fs::rename(&tmp, path)
    }

    fn lines(path: &Path) -> Vec<String> {
        fs::read_to_string(path)
            .map(|t| t.lines().map(str::to_string).collect())
            .unwrap_or_default()
    }

    /// The newest `limit` masked traces, newest first.
    pub fn recent(&self, limit: usize) -> Vec<MaskedTrace> {
        Store::lines(&self.masked_path())
            .iter()
            .rev()
            .filter_map(|l| serde_json::from_str(l).ok())
            .take(limit)
            .collect()
    }

    /// The masked log as JSON lines. A dictation listed in `include_text_for`
    /// also gets its sidecar under `text`; no other does.
    pub fn export(&self, include_text_for: &[String]) -> String {
        let sidecars: HashMap<String, serde_json::Value> = if include_text_for.is_empty() {
            HashMap::new()
        } else {
            Store::lines(&self.sidecar_path())
                .iter()
                .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
                .filter_map(|v| Some((v.get("id")?.as_str()?.to_string(), v)))
                .collect()
        };
        let mut out = Vec::new();
        for line in Store::lines(&self.masked_path()) {
            let Ok(mut value) = serde_json::from_str::<serde_json::Value>(&line) else {
                continue;
            };
            let id = value
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            if include_text_for.contains(&id) {
                if let (Some(side), Some(map)) = (sidecars.get(&id), value.as_object_mut()) {
                    map.insert("text".to_string(), side.clone());
                }
            }
            out.push(value.to_string());
        }
        if out.is_empty() {
            String::new()
        } else {
            out.join("\n") + "\n"
        }
    }

    pub fn clear(&self) -> io::Result<()> {
        for path in [self.masked_path(), self.sidecar_path()] {
            match fs::remove_file(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

fn store_for(app: &AppHandle) -> Result<Store, String> {
    Store::for_app(app).ok_or_else(|| "The log folder is not available".to_string())
}

/// The newest masked traces, newest first.
#[tauri::command]
#[specta::specta]
pub fn get_decision_traces(app: AppHandle, limit: u32) -> Result<Vec<MaskedTrace>, String> {
    Ok(store_for(&app)?.recent(limit as usize))
}

/// The masked log as JSON lines, with the text joined in only for the
/// dictations listed.
#[tauri::command]
#[specta::specta]
pub fn export_decision_log(
    app: AppHandle,
    include_text_for: Vec<String>,
) -> Result<String, String> {
    Ok(store_for(&app)?.export(&include_text_for))
}

/// Deletes both decision files.
#[tauri::command]
#[specta::specta]
pub fn clear_decision_traces(app: AppHandle) -> Result<(), String> {
    store_for(&app)?.clear().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ghostwriter-decision-trace-{tag}-{}-{}",
            std::process::id(),
            NEXT_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn sample_trace() -> Trace {
        let settings = AppSettings {
            custom_words: vec!["Zorbel".to_string()],
            ..AppSettings::default()
        };
        let mut trace = Trace::new(&settings);
        trace.set_model("whisper-small");
        let mut alias = StepChange::new("Alias", "zorble", "Zorbel");
        alias.word_index = Some(1);
        alias.rule = trace.rules.rule_for("zorble", "Zorbel");
        trace.absorb(
            vec![Step {
                name: "aliases".to_string(),
                ran: true,
                reason: None,
                duration_ms: 0.5,
                piece: 0,
                changes: vec![alias],
            }],
            "tell zorble quantix, please",
            "model_detected:en".to_string(),
        );
        trace
    }

    fn debug_recorder(on: bool) -> Recorder {
        let recorder = Recorder::new();
        recorder.set_enabled(on);
        recorder
    }

    #[test]
    fn masked_trace_never_contains_a_word() {
        let (masked, _) = sample_trace().finish("Tell Zorbel quantix, please.");
        let json = serde_json::to_string(&masked).unwrap().to_lowercase();
        for leaked in ["zorbel", "zorble", "quantix", "tell", "please"] {
            assert!(!json.contains(leaked), "leaked {leaked} in {json}");
        }
        assert!(masked.raw_masked.contains(','));
        assert!(masked.final_masked.ends_with('.'));
    }

    #[test]
    fn rule_id_hides_the_entry_text() {
        let (masked, _) = sample_trace().finish("x");
        let rule = masked.steps[0].changes[0].rule.clone().unwrap();
        assert!(rule.starts_with("w0-"), "{rule}");
        assert!(!rule.to_lowercase().contains("zorbel"));
    }

    #[test]
    fn same_word_gets_the_same_token_any_case() {
        let mut masker = Masker::default();
        let a = masker.word("Zorbel");
        let b = masker.word("ZORBEL");
        let c = masker.word("quantix");
        assert_eq!(a.token, b.token);
        assert_ne!(a.token, c.token);
        assert_eq!(a.shape.case, "Title");
        assert_eq!(b.shape.case, "UPPER");
        assert_eq!(masker.text("Zorbel, quantix!"), "W1, W2!");
    }

    #[test]
    fn shape_describes_without_the_word() {
        assert_eq!(
            shape_of("abc12"),
            Shape {
                letters: 3,
                case: "lower".into(),
                has_digits: true,
                script: "latin".into()
            }
        );
        assert_eq!(shape_of("iPhone").case, "mixed");
        assert_eq!(shape_of("\u{4f60}\u{597d}").script, "cjk");
        assert_eq!(shape_of("\u{43f}\u{440}\u{438}").script, "other");
    }

    #[test]
    fn paths_and_emails_are_masked() {
        let mut masker = Masker::default();
        assert_eq!(masker.text("/srv/zorbel/quantix.txt"), "/W1/W2/W3.W4");
        assert_eq!(masker.text("don't stop-gap"), "W5 W6");
    }

    #[test]
    fn sidecar_holds_the_text_and_the_token_map() {
        let (masked, sidecar) = sample_trace().finish("Tell Zorbel quantix, please.");
        assert_eq!(masked.id, sidecar.id);
        assert_eq!(sidecar.raw, "tell zorble quantix, please");
        assert_eq!(sidecar.final_text, "Tell Zorbel quantix, please.");
        assert!(sidecar.tokens.values().any(|w| w == "zorbel"));
    }

    #[test]
    fn export_joins_text_only_for_listed_ids() {
        let dir = temp_dir("export");
        let store = Store::new(dir.clone(), 500, MAX_BYTES);
        let recorder = debug_recorder(true);
        let mut ids = Vec::new();
        for _ in 0..2 {
            *recorder.lock() = Some(sample_trace());
            ids.push(recorder.finish(&store, "Tell Zorbel.").unwrap().unwrap());
        }
        let none = store.export(&[]);
        assert!(!none.to_lowercase().contains("zorbel"));
        let one = store.export(&ids[..1]);
        let rows: Vec<serde_json::Value> = one
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(rows.len(), 2);
        assert!(rows[0].get("text").is_some());
        assert!(rows[1].get("text").is_none());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn nothing_is_written_when_debug_is_off() {
        let dir = temp_dir("off");
        let store = Store::new(dir.clone(), 500, MAX_BYTES);
        let recorder = debug_recorder(false);
        recorder.begin(&AppSettings::default());
        assert!(recorder.lock().is_none());
        *recorder.lock() = Some(sample_trace());
        assert_eq!(recorder.finish(&store, "text").unwrap(), None);
        assert!(!dir.exists());
        // Turning it off drops a trace in progress.
        let recorder = debug_recorder(true);
        *recorder.lock() = Some(sample_trace());
        recorder.set_enabled(false);
        assert!(recorder.lock().is_none());
    }

    #[test]
    fn cap_trims_the_oldest() {
        let dir = temp_dir("cap");
        let store = Store::new(dir.clone(), 3, MAX_BYTES);
        let recorder = debug_recorder(true);
        let mut ids = Vec::new();
        for _ in 0..5 {
            *recorder.lock() = Some(sample_trace());
            ids.push(recorder.finish(&store, "x").unwrap().unwrap());
        }
        let kept: Vec<String> = store.recent(10).into_iter().map(|t| t.id).collect();
        assert_eq!(kept, vec![ids[4].clone(), ids[3].clone(), ids[2].clone()]);
        assert_eq!(Store::lines(&store.sidecar_path()).len(), 3);
        // The size cap trims too, and keeps the newest.
        let small = Store::new(dir.clone(), 500, 1);
        *recorder.lock() = Some(sample_trace());
        let newest = recorder.finish(&small, "x").unwrap().unwrap();
        assert_eq!(small.recent(10).len(), 1);
        assert_eq!(small.recent(10)[0].id, newest);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn clear_removes_both_files() {
        let dir = temp_dir("clear");
        let store = Store::new(dir.clone(), 500, MAX_BYTES);
        let recorder = debug_recorder(true);
        *recorder.lock() = Some(sample_trace());
        recorder.finish(&store, "x").unwrap();
        assert!(store.masked_path().exists() && store.sidecar_path().exists());
        store.clear().unwrap();
        assert!(!store.masked_path().exists() && !store.sidecar_path().exists());
        store.clear().unwrap();
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn diff_finds_the_changed_span() {
        let c = &StepChange::diff("so um tell zorbel", "so tell zorbel")[0];
        assert_eq!(
            (c.kind.as_str(), c.from.as_str(), c.to.as_str()),
            ("Removed", "um", "")
        );
        assert_eq!(c.word_index, Some(1));
        assert!(StepChange::diff("a b", "a b").is_empty());
    }

    #[test]
    fn diff_keeps_separate_edits_apart() {
        let changes = StepChange::diff(
            "um the quix fox jumped over a dog",
            "the quick fox jumped over the lazy dog",
        );
        let got: Vec<_> = changes
            .iter()
            .map(|c| {
                (
                    c.kind.as_str(),
                    c.from.as_str(),
                    c.to.as_str(),
                    c.word_index,
                )
            })
            .collect();
        assert_eq!(
            got,
            vec![
                ("Removed", "um", "", Some(0)),
                ("Replaced", "quix", "quick", Some(2)),
                ("Replaced", "a", "the lazy", Some(6)),
            ]
        );
    }

    #[test]
    fn step_log_records_changes_with_index_and_confidence() {
        let settings = AppSettings::default();
        let conf = [WordConfidence {
            key: "zorble".to_string(),
            p: 0.4,
        }];
        let mut log = StepLog::new(true, &settings, &conf);
        let mut made = Vec::new();
        let out = log.run_changes("aliases", "tell zorble now".into(), &mut made, |t, m| {
            m.push(WordChange {
                from: "zorble".into(),
                to: "Zorbel".into(),
                kind: crate::audio_toolkit::ChangeKind::Alias,
                at: None,
            });
            t.replace("zorble", "Zorbel")
        });
        assert_eq!(out, "tell Zorbel now");
        let change = &log.steps[0].changes[0];
        assert_eq!(change.word_index, Some(1));
        assert_eq!(change.confidence, Some(0.4));
        // Off: runs the step and records nothing.
        let mut off = StepLog::new(false, &settings, &[]);
        assert_eq!(off.run("x", "a".into(), |t| t + "b"), "ab");
        assert!(off.steps.is_empty());
    }
}
