//! What Ghostwriter learns from the answers to "what did you mean?": pairs of
//! a heard phrase and its meaning, scored by how often the person confirmed
//! them, and what each score earns (ask, suggest, fix on its own).
//!
//! Everything here is pure: the database lives in `store.rs` and the dictation
//! flow in `mod.rs`.

use crate::audio_toolkit::build_match_key;
use crate::settings::{AppSettings, BlockedSwap, SuggestedSwap, WordAlias, WordOrigin};
use serde::{Deserialize, Serialize};
use specta::Type;
use std::collections::HashSet;
use std::sync::RwLock;

/// Evidence loses half its weight every this many days.
pub const HALF_LIFE_DAYS: f64 = 60.0;
/// Wilson interval z for 95%.
pub const WILSON_Z: f64 = 1.96;
/// Suggest: the pop-up preselects the meaning. Two clean answers score 0.34.
pub const SUGGEST_MIN_SCORE: f64 = 0.33;
pub const SUGGEST_MIN_CONFIRMED: u32 = 2;
/// Auto: the meaning is written without asking. Five clean answers score
/// 0.57; one rejection among them holds it back until about nine more.
pub const AUTO_MIN_SCORE: f64 = 0.55;
pub const AUTO_MIN_CONFIRMED: u32 = 5;
/// Words kept on each side of a span as context.
pub const NEIGHBORS_PER_SIDE: usize = 2;
/// Most evidence rows kept per pair.
pub const EVIDENCE_PER_PAIR_CAP: usize = 200;
/// Evidence older than this many days is dropped (its weight is under 1%).
pub const EVIDENCE_MAX_AGE_DAYS: i64 = 400;
/// Confirmations that put a meaning in the Dictionary even before Auto.
pub const DICTIONARY_AFTER_CONFIRMED: usize = 2;
/// Terms handed to the speech model as vocabulary, at most.
pub const VOCAB_CAP: usize = 60;
/// Learned spellings handed to Ghost Edit, at most.
pub const PERSONAL_SPELLINGS_CAP: usize = 20;

/// How far a learned pair has earned the right to skip the question.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum LearnStage {
    Ask,
    Suggest,
    Auto,
}

/// One answer, kept as evidence for a pair.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Evidence {
    /// Unix seconds.
    pub at: i64,
    /// The person confirmed this meaning (true) or turned it down (false).
    pub confirmed: bool,
    /// The app in front when dictation began; empty when unknown.
    pub app: String,
    /// Up to two normalized words on each side of the heard phrase.
    pub neighbors: Vec<String>,
    /// Stable id of the microphone; empty when unknown.
    pub mic_id: String,
    /// Display name of the microphone.
    pub mic_name: String,
}

/// Where a dictation is happening, for context gating.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Context {
    pub app: String,
    pub neighbors: Vec<String>,
}

/// A heard phrase as the key evidence is filed under: lowercase letters and
/// digits of each word, single spaces.
pub fn normalize_phrase(text: &str) -> String {
    text.split_whitespace()
        .map(build_match_key)
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// `text` without the marks and quotes around it. Symbols that belong to a
/// word ("C++", "#tag") stay.
pub fn strip_edge_punctuation(text: &str) -> &str {
    text.trim().trim_matches(|c: char| {
        matches!(
            c,
            ',' | '.'
                | ';'
                | ':'
                | '!'
                | '?'
                | '\u{2026}'
                | '"'
                | '\''
                | '('
                | ')'
                | '['
                | ']'
                | '\u{201c}'
                | '\u{201d}'
                | '\u{2018}'
                | '\u{2019}'
        )
    })
}

/// Function words that say nothing about context.
const STOPWORDS: &[&str] = &[
    "a", "an", "the", "and", "or", "but", "of", "to", "in", "on", "at", "for", "with", "is", "it",
    "i", "you", "we", "he", "she", "they", "that", "this", "be", "are", "was", "so", "as", "my",
    "your", "our", "if", "by", "from", "do", "not", "no", "can",
];

/// Whether every word of `phrase` is a function word ("I", "the", "it is").
/// Such a phrase is in nearly every dictation, so a rule for it would rewrite
/// far more than the one slip it was learned from. Learning never makes one.
pub fn is_function_phrase(phrase: &str) -> bool {
    let keys: Vec<String> = phrase
        .split_whitespace()
        .map(build_match_key)
        .filter(|k| !k.is_empty())
        .collect();
    !keys.is_empty() && keys.iter().all(|k| STOPWORDS.contains(&k.as_str()))
}

fn phrase_keys(phrase: &str) -> Vec<String> {
    phrase
        .split(|c: char| c.is_whitespace() || c == '-')
        .map(build_match_key)
        .filter(|k| !k.is_empty())
        .collect()
}

/// Whether `a` and `b` are the same phrase apart from the last word being
/// singular in one and plural in the other ("instruction", "instructions").
pub fn only_plural_differs(a: &str, b: &str) -> bool {
    let (a, b) = (phrase_keys(a), phrase_keys(b));
    let Some(n) = a.len().checked_sub(1) else {
        return false;
    };
    if a.len() != b.len() || a[..n] != b[..n] {
        return false;
    }
    let plural_of = |one: &str, many: &str| {
        many == format!("{one}s")
            || many == format!("{one}es")
            || one
                .strip_suffix('y')
                .is_some_and(|stem| many == format!("{stem}ies"))
    };
    plural_of(a[n].as_str(), b[n].as_str()) || plural_of(b[n].as_str(), a[n].as_str())
}

/// Whether swapping `heard` for `meant` says nothing worth learning: the same
/// words apart from case or punctuation ("so" for "So"), only a plural
/// ending apart, or a function phrase ([`is_function_phrase`]). Learning
/// never records, offers or adds one.
pub fn is_trivial_swap(heard: &str, meant: &str) -> bool {
    phrase_keys(heard) == phrase_keys(meant)
        || only_plural_differs(heard, meant)
        || is_function_phrase(heard)
}

/// The normalized context words around `words[start..end]`: up to
/// [`NEIGHBORS_PER_SIDE`] on each side, without function words.
pub fn neighbor_words(words: &[&str], start: usize, end: usize) -> Vec<String> {
    let keep = |w: &&str| {
        let key = build_match_key(w);
        (!key.is_empty() && !STOPWORDS.contains(&key.as_str())).then_some(key)
    };
    let before = words[..start.min(words.len())]
        .iter()
        .rev()
        .take(NEIGHBORS_PER_SIDE)
        .filter_map(keep);
    let after = words[end.min(words.len())..]
        .iter()
        .take(NEIGHBORS_PER_SIDE)
        .filter_map(keep);
    let mut out: Vec<String> = before.collect();
    out.reverse();
    out.extend(after);
    out
}

/// Weight of evidence that is `age_secs` old.
pub fn decay_weight(age_secs: i64) -> f64 {
    if age_secs <= 0 {
        return 1.0;
    }
    0.5f64.powf(age_secs as f64 / 86_400.0 / HALF_LIFE_DAYS)
}

/// Decayed (confirmed, rejected) counts at `now`.
pub fn weighted_counts(rows: &[Evidence], now: i64) -> (f64, f64) {
    rows.iter().fold((0.0, 0.0), |(c, r), row| {
        let w = decay_weight(now - row.at);
        if row.confirmed {
            (c + w, r)
        } else {
            (c, r + w)
        }
    })
}

/// Lower bound of the Wilson score interval for `confirmed` of
/// `confirmed + rejected` (z = [`WILSON_Z`]). Zero with no evidence.
pub fn wilson_lower(confirmed: f64, rejected: f64) -> f64 {
    let n = confirmed + rejected;
    if n <= 0.0 {
        return 0.0;
    }
    let p = confirmed / n;
    let z2 = WILSON_Z * WILSON_Z;
    let center = p + z2 / (2.0 * n);
    let margin = WILSON_Z * (p * (1.0 - p) / n + z2 / (4.0 * n * n)).sqrt();
    ((center - margin) / (1.0 + z2 / n)).max(0.0)
}

/// The pair's score at `now`.
pub fn score(rows: &[Evidence], now: i64) -> f64 {
    let (c, r) = weighted_counts(rows, now);
    wilson_lower(c, r)
}

/// The stage the score alone earns. A count is the decayed total rounded, so
/// two confirmations a day apart still count as two.
pub fn stage_for(rows: &[Evidence], now: i64) -> LearnStage {
    let (c, r) = weighted_counts(rows, now);
    let score = wilson_lower(c, r);
    let confirmed = c.round() as u32;
    if score >= AUTO_MIN_SCORE && confirmed >= AUTO_MIN_CONFIRMED {
        LearnStage::Auto
    } else if score >= SUGGEST_MIN_SCORE && confirmed >= SUGGEST_MIN_CONFIRMED {
        LearnStage::Suggest
    } else {
        LearnStage::Ask
    }
}

/// Whether a pair that has earned Suggest or Auto applies here: it has
/// confirmed evidence in the same app or with overlapping neighbor words, or
/// it has been confirmed in two different apps without a single rejection.
pub fn applies_in_context(rows: &[Evidence], ctx: &Context) -> bool {
    let confirmed: Vec<&Evidence> = rows.iter().filter(|r| r.confirmed).collect();
    let rejected = rows.iter().any(|r| !r.confirmed);
    let apps: HashSet<&str> = confirmed
        .iter()
        .map(|r| r.app.as_str())
        .filter(|a| !a.is_empty())
        .collect();
    if apps.len() >= 2 && !rejected {
        return true;
    }
    confirmed
        .iter()
        .any(|r| r.app == ctx.app || r.neighbors.iter().any(|n| ctx.neighbors.contains(n)))
}

/// Microphones a pair was confirmed on.
pub fn confirmed_mics(rows: &[Evidence]) -> Vec<String> {
    let mut mics: Vec<String> = Vec::new();
    for row in rows.iter().filter(|r| r.confirmed && !r.mic_id.is_empty()) {
        if !mics.contains(&row.mic_id) {
            mics.push(row.mic_id.clone());
        }
    }
    mics
}

/// The stage a pair has on this dictation: its score's stage, held back to
/// Ask outside the contexts it was confirmed in, and to Suggest on a
/// microphone it was never confirmed on.
pub fn effective_stage(rows: &[Evidence], now: i64, ctx: &Context, mic_id: &str) -> LearnStage {
    let base = stage_for(rows, now);
    if base == LearnStage::Ask || !applies_in_context(rows, ctx) {
        return LearnStage::Ask;
    }
    if base == LearnStage::Auto
        && !mic_id.is_empty()
        && !confirmed_mics(rows).iter().any(|m| m == mic_id)
    {
        return LearnStage::Suggest;
    }
    base
}

/// Adds `heard` as a "misheard as" phrase for `meant` in the Dictionary.
/// Appends to the entry that already writes `meant` (ignoring case and
/// surrounding space) rather than adding a second one, and skips a phrase the
/// entry already lists or a swap the person undid. A change that would
/// conflict with another entry (see [`crate::settings::find_conflicts`]) is
/// skipped too, so learning never starts a fight between two entries. A new
/// entry is recorded as coming from `origin`. A function phrase
/// or another trivial swap ([`is_trivial_swap`]) is never added. Returns
/// whether anything changed.
pub fn add_dictionary_alias(
    settings: &mut AppSettings,
    heard: &str,
    meant: &str,
    origin: WordOrigin,
) -> bool {
    let heard = heard.trim();
    let meant = meant.trim();
    if heard.is_empty() || meant.is_empty() || is_trivial_swap(heard, meant) {
        return false;
    }
    let same = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();
    if settings
        .blocked_swaps
        .iter()
        .any(|b| same(&b.heard, heard) && same(&b.word, meant))
    {
        return false;
    }
    let mut aliases = settings.word_aliases.clone();
    let mut created = false;
    if let Some(alias) = aliases.iter_mut().find(|a| same(&a.word, meant)) {
        if alias.heard.iter().any(|h| same(h, heard)) {
            return false;
        }
        alias.heard.push(heard.to_string());
    } else {
        // Keep the spelling the Dictionary already has for the word.
        let word = settings
            .custom_words
            .iter()
            .find(|w| same(w, meant))
            .cloned()
            .unwrap_or_else(|| meant.to_string());
        created = !settings.has_entry(&word);
        aliases.push(WordAlias {
            word,
            heard: vec![heard.to_string()],
            replace: None,
            only_with: Vec::new(),
        });
    }
    let fresh = crate::settings::new_conflicts(
        (&settings.custom_words, &settings.word_aliases),
        (&settings.custom_words, &aliases),
    );
    if !fresh.is_empty() {
        log::debug!("Skipped a learned phrase: it would conflict with another dictionary entry");
        return false;
    }
    if created {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(0));
        settings.note_origin(meant, origin, now_ms);
    }
    settings.word_aliases = aliases;
    true
}

/// Files `heard` written as `meant` for the person to add to the Dictionary
/// or dismiss. Skipped when the Dictionary already writes it, the person
/// dismissed it before, it is already waiting, or `heard` is a function
/// phrase. Returns whether anything changed.
pub fn add_suggestion(settings: &mut AppSettings, heard: &str, meant: &str) -> bool {
    let heard = heard.trim();
    let meant = meant.trim();
    if heard.is_empty() || meant.is_empty() || is_trivial_swap(heard, meant) {
        return false;
    }
    let same = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();
    let blocked = settings
        .blocked_swaps
        .iter()
        .any(|b| same(&b.heard, heard) && same(&b.word, meant));
    let known = has_rule(settings, heard, meant);
    let waiting = settings
        .suggested_swaps
        .iter()
        .any(|w| same(&w.heard, heard) && same(&w.word, meant));
    if blocked || known || waiting {
        return false;
    }
    settings.suggested_swaps.push(SuggestedSwap {
        heard: heard.to_string(),
        word: meant.to_string(),
    });
    true
}

/// Whether two pairs of a heard phrase and its word are the same swap.
pub fn same_swap(a: (&str, &str), b: (&str, &str)) -> bool {
    let same = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();
    same(a.0, b.0) && same(a.1, b.1)
}

/// Takes `heard` written as `word` off the waiting suggestions. Returns
/// whether it was there.
pub fn take_suggestion(settings: &mut AppSettings, heard: &str, word: &str) -> bool {
    let before = settings.suggested_swaps.len();
    settings
        .suggested_swaps
        .retain(|w| !same_swap((&w.heard, &w.word), (heard, word)));
    settings.suggested_swaps.len() != before
}

/// Whether the Dictionary has `heard` as a phrase of `word`.
fn has_rule(settings: &AppSettings, heard: &str, word: &str) -> bool {
    let same = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();
    settings
        .word_aliases
        .iter()
        .any(|a| same(&a.word, word) && a.heard.iter().any(|h| same(h, heard)))
}

/// Never writes `heard` as `word` again, unless the Dictionary says so: a rule
/// the person added there stays in use.
pub fn block_swap(settings: &mut AppSettings, heard: &str, word: &str) {
    let same = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();
    let blocked = settings
        .blocked_swaps
        .iter()
        .any(|b| same(&b.heard, heard) && same(&b.word, word));
    if !blocked && !has_rule(settings, heard, word) {
        settings.blocked_swaps.push(BlockedSwap {
            heard: heard.trim().to_string(),
            word: word.trim().to_string(),
        });
    }
}

/// Lifts the dismissal of every swap the Dictionary has a rule for now and had
/// none for in `before`: adding the rule is the newer choice.
pub fn unblock_new_rules(settings: &mut AppSettings, before: &AppSettings) {
    let blocked = std::mem::take(&mut settings.blocked_swaps);
    settings.blocked_swaps = blocked
        .into_iter()
        .filter(|b| has_rule(before, &b.heard, &b.word) || !has_rule(settings, &b.heard, &b.word))
        .collect();
}

/// Takes off every waiting suggestion the Dictionary already has a rule for.
pub fn drop_answered_suggestions(settings: &mut AppSettings) {
    let waiting = std::mem::take(&mut settings.suggested_swaps);
    settings.suggested_swaps = waiting
        .into_iter()
        .filter(|swap| !has_rule(settings, &swap.heard, &swap.word))
        .collect();
}

/// Adds a suggested fix the person accepted. Its phrase first leaves the
/// entries in `instead_of`, the ones they were shown. Accepting it also lifts
/// an earlier dismissal. Returns whether the Dictionary now writes `heard` as
/// `word`; if not, its entries are as they were, and a suggestion that was a
/// choice between entries stays one.
pub fn accept_suggestion(
    settings: &mut AppSettings,
    heard: &str,
    word: &str,
    instead_of: &[String],
) -> bool {
    let same = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();
    let mut next = settings.clone();
    take_suggestion(&mut next, heard, word);
    next.blocked_swaps
        .retain(|b| !(same(&b.heard, heard) && same(&b.word, word)));
    let catches = |h: &String| crate::audio_toolkit::text::same_heard(h, heard);
    let mut taken = false;
    for alias in next.word_aliases.iter_mut() {
        if same(&alias.word, word) {
            continue;
        }
        if instead_of.iter().any(|w| same(w, &alias.word)) {
            alias.heard.retain(|h| !catches(h));
        }
        taken |= alias.heard.iter().any(catches);
    }
    let added = !taken
        && (add_dictionary_alias(&mut next, heard, word, WordOrigin::Edits)
            || has_rule(&next, heard, word));
    if added {
        *settings = next;
    } else if instead_of.is_empty() {
        take_suggestion(settings, heard, word);
    }
    added
}

/// The terms handed to the speech model: the person's custom words first,
/// then learned meanings (best first) until [`VOCAB_CAP`], skipping repeats
/// ignoring case. Custom words are never dropped.
pub fn merge_vocabulary(custom: &[String], learned_ranked: &[String]) -> Vec<String> {
    let mut out: Vec<String> = custom.to_vec();
    let mut seen: HashSet<String> = out.iter().map(|w| w.trim().to_lowercase()).collect();
    for term in learned_ranked {
        if out.len() >= VOCAB_CAP {
            break;
        }
        let term = term.trim();
        if !term.is_empty() && seen.insert(term.to_lowercase()) {
            out.push(term.to_string());
        }
    }
    out
}

static LEARNED_VOCAB: RwLock<Vec<String>> = RwLock::new(Vec::new());

/// Replaces the ranked learned meanings the engine and Ghost Edit draw on.
pub fn set_learned_vocabulary(ranked: Vec<String>) {
    *LEARNED_VOCAB.write().unwrap_or_else(|e| e.into_inner()) = ranked;
}

/// Learned meanings at Suggest or Auto, best first.
pub fn learned_vocabulary() -> Vec<String> {
    LEARNED_VOCAB
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

/// The line Ghost Edit's chat prompt gets: "Personal spellings: X, Y".
pub fn personal_spellings_line() -> Option<String> {
    let terms = learned_vocabulary();
    if terms.is_empty() {
        return None;
    }
    let list = terms
        .iter()
        .take(PERSONAL_SPELLINGS_CAP)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    Some(format!("Personal spellings: {list}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::get_default_settings;

    const DAY: i64 = 86_400;
    const NOW: i64 = 100 * DAY;

    fn row(confirmed: bool, age_days: i64, app: &str, neighbors: &[&str], mic: &str) -> Evidence {
        Evidence {
            at: NOW - age_days * DAY,
            confirmed,
            app: app.into(),
            neighbors: neighbors.iter().map(|s| s.to_string()).collect(),
            mic_id: mic.into(),
            mic_name: mic.into(),
        }
    }

    fn yes(n: usize) -> Vec<Evidence> {
        (0..n)
            .map(|_| row(true, 0, "app.a", &["x"], "mic1"))
            .collect()
    }

    #[test]
    fn a_rule_added_by_hand_answers_its_suggestion() {
        let mut s = get_default_settings();
        assert!(add_suggestion(&mut s, "cube or net", "Kubernetes"));
        assert!(add_suggestion(&mut s, "castrol", "Kestrel"));
        assert!(add_dictionary_alias(
            &mut s,
            "Cube or net",
            "Kubernetes",
            WordOrigin::You
        ));
        // A page that still shows it can dismiss it: the rule stays in use.
        block_swap(&mut s, "cube or net", "Kubernetes");
        assert!(s.blocked_swaps.is_empty());
        drop_answered_suggestions(&mut s);
        let waiting: Vec<_> = s.suggested_swaps.iter().map(|w| w.word.as_str()).collect();
        assert_eq!(waiting, ["Kestrel"]);
        block_swap(&mut s, "castrol", "Kestrel");
        block_swap(&mut s, "Castrol", "Kestrel");
        assert_eq!(s.blocked_swaps.len(), 1);
    }

    #[test]
    fn wilson_matches_known_values() {
        assert_eq!(wilson_lower(0.0, 0.0), 0.0);
        assert!((wilson_lower(4.0, 0.0) - 0.5101).abs() < 0.001);
        assert!((wilson_lower(15.0, 0.0) - 0.7961).abs() < 0.002);
        assert!(wilson_lower(16.0, 0.0) >= AUTO_MIN_SCORE);
        assert!(wilson_lower(1.0, 1.0) < wilson_lower(8.0, 8.0));
    }

    #[test]
    fn evidence_halves_every_sixty_days() {
        assert!((decay_weight(0) - 1.0).abs() < 1e-9);
        assert!((decay_weight(60 * DAY) - 0.5).abs() < 1e-9);
        assert!((decay_weight(120 * DAY) - 0.25).abs() < 1e-9);
        assert_eq!(decay_weight(-5), 1.0);
        let old = vec![row(true, 60, "a", &[], ""), row(true, 0, "a", &[], "")];
        let (c, r) = weighted_counts(&old, NOW);
        assert!((c - 1.5).abs() < 1e-9 && r == 0.0);
    }

    #[test]
    fn stages_follow_score_and_confirmations() {
        assert_eq!(stage_for(&yes(1), NOW), LearnStage::Ask);
        // 2 clean confirmations score 0.34: the pop-up preselects it.
        assert_eq!(stage_for(&yes(2), NOW), LearnStage::Suggest);
        assert_eq!(stage_for(&yes(4), NOW), LearnStage::Suggest);
        // 5 clean confirmations score 0.57: it stops asking.
        assert_eq!(stage_for(&yes(5), NOW), LearnStage::Auto);
        assert_eq!(stage_for(&yes(16), NOW), LearnStage::Auto);
    }

    #[test]
    fn old_evidence_demotes_a_pair() {
        let mut rows = yes(16);
        assert_eq!(stage_for(&rows, NOW), LearnStage::Auto);
        for r in &mut rows {
            r.at = NOW - 300 * DAY;
        }
        assert_eq!(stage_for(&rows, NOW), LearnStage::Ask);
    }

    #[test]
    fn an_undo_demotes_auto() {
        let mut rows = yes(5);
        assert_eq!(stage_for(&rows, NOW), LearnStage::Auto);
        rows.push(row(false, 0, "app.a", &["x"], "mic1"));
        assert_eq!(stage_for(&rows, NOW), LearnStage::Suggest);
        for _ in 0..11 {
            rows.push(row(false, 0, "app.a", &["x"], "mic1"));
        }
        assert_eq!(stage_for(&rows, NOW), LearnStage::Ask);
    }

    #[test]
    fn context_needs_evidence_there() {
        let rows = vec![row(true, 0, "app.a", &["deploy", "server"], "m")];
        let ctx = |app: &str, n: &[&str]| Context {
            app: app.into(),
            neighbors: n.iter().map(|s| s.to_string()).collect(),
        };
        assert!(applies_in_context(&rows, &ctx("app.a", &[])));
        assert!(applies_in_context(&rows, &ctx("app.b", &["server"])));
        assert!(!applies_in_context(&rows, &ctx("app.b", &["cooking"])));
    }

    #[test]
    fn two_apps_without_a_rejection_apply_everywhere() {
        let mut rows = vec![
            row(true, 0, "app.a", &["x"], "m"),
            row(true, 0, "app.b", &["y"], "m"),
        ];
        let elsewhere = Context {
            app: "app.c".into(),
            neighbors: vec!["z".into()],
        };
        assert!(applies_in_context(&rows, &elsewhere));
        rows.push(row(false, 0, "app.a", &["x"], "m"));
        assert!(!applies_in_context(&rows, &elsewhere));
    }

    #[test]
    fn an_earned_stage_is_held_back_outside_its_context_and_mic() {
        let rows = yes(16);
        let here = Context {
            app: "app.a".into(),
            neighbors: vec![],
        };
        let away = Context {
            app: "app.z".into(),
            neighbors: vec![],
        };
        assert_eq!(effective_stage(&rows, NOW, &here, "mic1"), LearnStage::Auto);
        assert_eq!(effective_stage(&rows, NOW, &away, "mic1"), LearnStage::Ask);
        // Learned on one mic: at most Suggest on another.
        assert_eq!(
            effective_stage(&rows, NOW, &here, "mic2"),
            LearnStage::Suggest
        );
        // An unknown mic does not hold anything back.
        assert_eq!(effective_stage(&rows, NOW, &here, ""), LearnStage::Auto);
    }

    #[test]
    fn neighbors_skip_function_words() {
        let words = ["we", "deploy", "the", "kubernetes", "cluster", "to", "prod"];
        assert_eq!(
            neighbor_words(&words, 3, 4),
            vec!["deploy".to_string(), "cluster".to_string()]
        );
        assert_eq!(normalize_phrase("Post-Grass, SQL"), "postgrass sql");
    }

    #[test]
    fn alias_appends_to_the_entry_for_that_word() {
        let mut s = get_default_settings();
        s.word_aliases.push(WordAlias {
            word: "PostgreSQL".into(),
            heard: vec!["post gress".into()],
            replace: None,
            only_with: Vec::new(),
        });
        assert!(add_dictionary_alias(
            &mut s,
            "post grass",
            "  postgresql ",
            WordOrigin::Edits
        ));
        assert_eq!(s.word_aliases.len(), 1);
        assert_eq!(s.word_aliases[0].heard, vec!["post gress", "post grass"]);
        // Same phrase again, other case: nothing changes.
        assert!(!add_dictionary_alias(
            &mut s,
            "POST GRASS",
            "PostgreSQL",
            WordOrigin::Edits
        ));
        assert_eq!(s.word_aliases[0].heard.len(), 2);
        assert_eq!(s.word_aliases.len(), 1);
    }

    #[test]
    fn taking_a_phrase_over_moves_it_or_changes_nothing() {
        let entry = |word: &str, heard: &[&str]| WordAlias {
            word: word.into(),
            heard: heard.iter().map(|h| h.to_string()).collect(),
            replace: None,
            only_with: Vec::new(),
        };
        let heard_of = |s: &AppSettings, word: &str| {
            s.word_aliases
                .iter()
                .find(|a| a.word == word)
                .map(|a| a.heard.clone())
                .unwrap_or_default()
        };
        // Dismissed once, then picked: the pick wins.
        let mut s = get_default_settings();
        s.word_aliases = vec![entry("Zibbo", &["castrol", "zip oh"])];
        s.blocked_swaps.push(BlockedSwap {
            heard: "castrol".into(),
            word: "Kestrel".into(),
        });
        assert!(accept_suggestion(
            &mut s,
            "Castrol",
            "Kestrel",
            &["Zibbo".into()]
        ));
        assert_eq!(heard_of(&s, "Zibbo"), ["zip oh"]);
        assert_eq!(heard_of(&s, "Kestrel"), ["Castrol"]);
        assert!(s.blocked_swaps.is_empty());

        // A hyphen counts as a space, as it does when the phrase is matched.
        s.word_aliases = vec![entry("Zibbo", &["cast-rol"])];
        assert!(accept_suggestion(
            &mut s,
            "cast rol",
            "Kestrel",
            &["Zibbo".into()]
        ));
        assert!(heard_of(&s, "Zibbo").is_empty());
        assert_eq!(heard_of(&s, "Kestrel"), ["cast rol"]);

        // Both entries had it: it stays with the one picked.
        s.word_aliases = vec![entry("Zibbo", &["castrol"]), entry("Kestrel", &["castrol"])];
        assert!(accept_suggestion(
            &mut s,
            "castrol",
            "Kestrel",
            &["Zibbo".into()]
        ));
        assert!(heard_of(&s, "Zibbo").is_empty());
        assert_eq!(heard_of(&s, "Kestrel"), ["castrol"]);

        // The phrase is itself another entry, so it can't move: nobody loses it.
        s.custom_words = vec!["Castrol".into()];
        s.word_aliases = vec![entry("Zibbo", &["castrol"])];
        let before = (s.custom_words.clone(), s.word_aliases.clone());
        assert!(!accept_suggestion(
            &mut s,
            "castrol",
            "Kestrel",
            &["Zibbo".into()]
        ));
        assert_eq!((s.custom_words.clone(), s.word_aliases.clone()), before);

        // Another entry took the phrase since the choice was shown: nothing
        // changes, and the choice is still there to make.
        s.custom_words.clear();
        s.word_aliases = vec![entry("Zibbo", &["castrol"]), entry("Castro", &["castrol"])];
        let before = s.word_aliases.clone();
        assert!(add_suggestion(&mut s, "castrol", "Kestrel"));
        assert!(!accept_suggestion(
            &mut s,
            "castrol",
            "Kestrel",
            &["Zibbo".into()]
        ));
        assert_eq!(s.word_aliases, before);
        assert_eq!(s.suggested_swaps.len(), 1);
        let both = ["Zibbo".into(), "Castro".into()];
        assert!(accept_suggestion(&mut s, "castrol", "Kestrel", &both));
        assert!(heard_of(&s, "Zibbo").is_empty() && heard_of(&s, "Castro").is_empty());
        assert!(s.suggested_swaps.is_empty());
    }

    #[test]
    fn alias_for_a_custom_word_creates_one_entry_in_its_spelling() {
        let mut s = get_default_settings();
        s.custom_words.push("Kubernetes".into());
        assert!(add_dictionary_alias(
            &mut s,
            "cooper nettys",
            "kubernetes",
            WordOrigin::Ask
        ));
        assert_eq!(s.word_aliases.len(), 1);
        assert_eq!(s.word_aliases[0].word, "Kubernetes");
        assert!(add_dictionary_alias(
            &mut s,
            "cuber netties",
            "Kubernetes",
            WordOrigin::Ask
        ));
        assert_eq!(s.word_aliases.len(), 1);
        assert_eq!(s.word_aliases[0].heard.len(), 2);
        assert_eq!(s.custom_words, vec!["Kubernetes".to_string()]);
    }

    #[test]
    fn alias_skips_undone_swaps_and_nonsense() {
        let mut s = get_default_settings();
        s.blocked_swaps.push(BlockedSwap {
            heard: "Right".into(),
            word: "Wright".into(),
        });
        assert!(!add_dictionary_alias(
            &mut s,
            "right",
            "wright",
            WordOrigin::Ask
        ));
        assert!(!add_dictionary_alias(&mut s, "", "x", WordOrigin::Ask));
        assert!(!add_dictionary_alias(
            &mut s,
            "same",
            "SAME",
            WordOrigin::Ask
        ));
        assert!(s.word_aliases.is_empty());
    }

    #[test]
    fn function_words_never_become_rules() {
        assert!(is_function_phrase("I"));
        assert!(is_function_phrase("i,"));
        assert!(is_function_phrase("it is"));
        assert!(!is_function_phrase("Yeah"));
        assert!(!is_function_phrase("I Kubernetes"));
        assert!(!is_function_phrase(""));
    }

    #[test]
    fn same_word_and_plural_swaps_are_trivial() {
        assert!(is_trivial_swap("so", "So"));
        assert!(is_trivial_swap("post-grass", "Post Grass"));
        assert!(is_trivial_swap("instruction", "instructions"));
        assert!(is_trivial_swap("instructions", "instruction"));
        assert!(is_trivial_swap("library", "libraries"));
        assert!(is_trivial_swap("bus", "buses"));
        assert!(is_trivial_swap("new box", "new boxes"));
        assert!(!is_trivial_swap("red", "Redd"));
        assert!(!is_trivial_swap("cube or net", "Kubernetes"));
        assert!(!is_trivial_swap("boxes new", "box new old"));
        let mut s = get_default_settings();
        assert!(!add_suggestion(&mut s, "instruction", "instructions"));
        assert!(!add_suggestion(&mut s, "so", "So"));
        assert!(!add_dictionary_alias(&mut s, "So", "so", WordOrigin::Ask));
        assert!(s.suggested_swaps.is_empty());

        let mut s = get_default_settings();
        assert!(!add_dictionary_alias(
            &mut s,
            "I",
            "Yeah",
            WordOrigin::Edits
        ));
        assert!(!add_dictionary_alias(
            &mut s,
            "the",
            "Thea",
            WordOrigin::Ask
        ));
        assert!(!add_suggestion(&mut s, "i", "Yeah"));
        assert!(s.word_aliases.is_empty());
        assert!(s.suggested_swaps.is_empty());
    }

    #[test]
    fn edits_wait_as_suggestions_until_added_or_dismissed() {
        let mut s = get_default_settings();
        assert!(add_suggestion(&mut s, "cube or net", "Kubernetes"));
        assert!(
            !add_suggestion(&mut s, "Cube or net", "kubernetes"),
            "already waiting"
        );
        assert_eq!(s.suggested_swaps.len(), 1);
        assert!(
            s.word_aliases.is_empty(),
            "a suggestion changes nothing on its own"
        );

        assert!(take_suggestion(&mut s, "cube or net", "Kubernetes"));
        assert!(!take_suggestion(&mut s, "cube or net", "Kubernetes"));
        assert!(add_dictionary_alias(
            &mut s,
            "cube or net",
            "Kubernetes",
            WordOrigin::Edits
        ));
        assert!(
            !add_suggestion(&mut s, "cube or net", "Kubernetes"),
            "already in the Dictionary"
        );

        s.blocked_swaps.push(BlockedSwap {
            heard: "post grass".into(),
            word: "Postgres".into(),
        });
        assert!(
            !add_suggestion(&mut s, "Post Grass", "postgres"),
            "dismissed before"
        );
        assert!(s.suggested_swaps.is_empty());
    }

    #[test]
    fn learning_records_where_a_new_entry_came_from() {
        let mut s = get_default_settings();
        assert!(add_dictionary_alias(
            &mut s,
            "post grass",
            "PostgreSQL",
            WordOrigin::Edits
        ));
        assert!(add_dictionary_alias(
            &mut s,
            "post gress",
            "PostgreSQL",
            WordOrigin::Ask
        ));
        assert_eq!(s.dictionary_meta.len(), 1);
        assert_eq!(s.dictionary_meta[0].word, "PostgreSQL");
        assert_eq!(s.dictionary_meta[0].origin, Some(WordOrigin::Edits));
        assert!(s.dictionary_meta[0].added_at.is_some());
        // A word the person typed in keeps its (unknown) origin.
        let mut s = get_default_settings();
        s.custom_words.push("Kubernetes".into());
        assert!(add_dictionary_alias(
            &mut s,
            "cooper nettys",
            "kubernetes",
            WordOrigin::Ask
        ));
        assert!(s.dictionary_meta.is_empty());
    }

    #[test]
    fn learning_never_creates_a_conflict() {
        // The owner's loop: "Postgres" is a word, so it cannot be heard
        // as "post grass", and "post grass" cannot become a word that is
        // already heard as "Postgres".
        let mut s = get_default_settings();
        s.custom_words = vec!["Postgres".into()];
        s.word_aliases = vec![WordAlias {
            word: "Postgres".into(),
            heard: vec!["Post Grass".into()],
            replace: None,
            only_with: Vec::new(),
        }];
        let before = s.word_aliases.clone();
        assert!(!add_dictionary_alias(
            &mut s,
            "Postgres",
            "post grass",
            WordOrigin::Edits
        ));
        assert!(!add_dictionary_alias(
            &mut s,
            "pos grass",
            "Post Grass",
            WordOrigin::Ask
        ));
        assert_eq!(s.word_aliases, before);
        assert!(s.dictionary_meta.is_empty());
        // A spacing variant of an existing word is skipped, not added beside it.
        s.custom_words = vec!["Sun Dial".into()];
        assert!(!add_dictionary_alias(
            &mut s,
            "son dial",
            "Sun-Dial",
            WordOrigin::Ask
        ));
        // An ordinary phrase still lands.
        assert!(add_dictionary_alias(
            &mut s,
            "son dial",
            "Sun Dial",
            WordOrigin::Ask
        ));
    }

    #[test]
    fn vocabulary_keeps_custom_words_then_learned_up_to_the_cap() {
        let custom: Vec<String> = (0..45).map(|i| format!("word{i}")).collect();
        let learned: Vec<String> = (0..30)
            .map(|i| format!("learned{i}"))
            .chain(["WORD3".to_string()])
            .collect();
        let out = merge_vocabulary(&custom, &learned);
        assert_eq!(out.len(), VOCAB_CAP);
        assert_eq!(&out[..45], &custom[..]);
        assert_eq!(out[45], "learned0");
        assert_eq!(out[59], "learned14");
        // Repeats are skipped, ignoring case.
        let out = merge_vocabulary(&["Rust".to_string()], &["rust".into(), "Zig".into()]);
        assert_eq!(out, vec!["Rust", "Zig"]);
        // More custom words than the cap are all kept, with no learned ones.
        let many: Vec<String> = (0..70).map(|i| format!("c{i}")).collect();
        assert_eq!(merge_vocabulary(&many, &["x".into()]).len(), 70);
    }
}
