//! Whether to stop and ask what a doubtful word meant, and what to offer.
//!
//! Model confidence alone is a poor error detector, so a word is asked about
//! only when it is the shakiest span below a confidence threshold **and** a
//! second signal agrees: the live preview heard something else there, the
//! phrase is a learned pair still being confirmed, or the microphone is not
//! trusted right now, or a word in the span is not a real word (English only).

use super::learning::{normalize_phrase, LearnStage};
use crate::audio_toolkit::chunking::ends_sentence;
use crate::audio_toolkit::text::{core_word, lower_word};
use crate::audio_toolkit::{
    align_confidence_rows, build_match_key, close_dictionary_guesses, is_listed_english_word,
    WordConfidence, UNSURE_P,
};
use crate::settings::AskSensitivity;
use std::collections::HashSet;

/// Confidence threshold per sensitivity, as multiples of [`UNSURE_P`] (0.9):
/// Less 0.63, Balanced 0.90, More 0.99 (the 1.3x of 0.9 is capped under 1 so
/// a word the model was certain of is never asked about).
pub const LESS_FACTOR: f32 = 0.7;
pub const BALANCED_FACTOR: f32 = 1.0;
pub const MORE_FACTOR: f32 = 1.3;
pub const MAX_THRESHOLD: f32 = 0.99;
/// Words in the asked span, at most.
pub const MAX_SPAN_WORDS: usize = 3;
/// Guesses offered, at most.
pub const MAX_GUESSES: usize = 3;
/// A learned fix is applied without asking only to a word the model was
/// under this sure of; a word it was certain of is left alone.
pub const AUTO_MAX_P: f32 = 0.97;
/// Close-match threshold for dictionary guesses (the app's own default is
/// used when the person has not changed it).
pub const GUESS_THRESHOLD: f64 = 0.18;
/// Words of context shown on each side of the span.
pub const CONTEXT_WORDS: usize = 6;

/// The confidence under which a word is a candidate for a question.
pub fn threshold(sensitivity: AskSensitivity) -> f32 {
    let factor = match sensitivity {
        AskSensitivity::Less => LESS_FACTOR,
        AskSensitivity::Balanced => BALANCED_FACTOR,
        AskSensitivity::More => MORE_FACTOR,
    };
    (UNSURE_P * factor).min(MAX_THRESHOLD)
}

/// Second signals that must agree with the low confidence.
pub fn signals_required(sensitivity: AskSensitivity) -> usize {
    match sensitivity {
        AskSensitivity::Less => 2,
        AskSensitivity::Balanced | AskSensitivity::More => 1,
    }
}

/// A learned pair for a phrase, as the decision sees it.
#[derive(Clone, Debug, PartialEq)]
pub struct LearnedView {
    /// Normalized heard phrase.
    pub heard: String,
    pub meant: String,
    /// The stage on this dictation (context and mic applied).
    pub stage: LearnStage,
    pub score: f64,
}

pub struct DecisionInput<'a> {
    pub text: &'a str,
    pub confidences: &'a [WordConfidence],
    /// The last live preview text; empty when there was none.
    pub preview: &'a str,
    pub sensitivity: AskSensitivity,
    pub mic_untrusted: bool,
    pub learned: &'a [LearnedView],
    /// Custom words and alias words.
    pub dictionary: &'a [String],
    /// The person speaks English (or has not said): the not-a-word signal
    /// and split guesses use an English word list, so they need this.
    pub english: bool,
    /// Lowercase words the system spell checker marked as misspelled in
    /// `text`; `None` when there is no system checker, which falls back to
    /// the bundled word list.
    pub misspelled: Option<&'a HashSet<String>>,
}

/// Which second signals agreed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Signals {
    pub preview_disagrees: bool,
    pub learned_pair: bool,
    pub mic_untrusted: bool,
    /// A word in the span is not a known word.
    pub not_a_word: bool,
}

impl Signals {
    pub fn count(self) -> usize {
        usize::from(self.preview_disagrees)
            + usize::from(self.learned_pair)
            + usize::from(self.mic_untrusted)
            + usize::from(self.not_a_word)
    }
}

/// Whether the spoken languages include English, or none are set.
pub fn speaks_english(spoken_languages: &[String]) -> bool {
    spoken_languages.is_empty()
        || spoken_languages
            .iter()
            .any(|l| crate::languages::is_english(l))
}

/// Short function words a first syllable can be misheard as, with the
/// spellings (match keys) that sound like each. Order sets guess order.
const FUNCTION_WORDS: &[(&str, &[&str])] = &[
    ("our", &["our", "ar", "aur", "hour"]),
    ("are", &["are", "ar", "r"]),
    ("a", &["a", "uh", "ah"]),
    ("an", &["an", "en"]),
    ("the", &["the", "thu", "tha"]),
    ("in", &["in", "inn"]),
    ("on", &["on"]),
    ("I", &["i", "eye", "ai"]),
    ("my", &["my", "mi"]),
    ("your", &["your", "yer", "yor"]),
    ("you", &["you", "yu", "u"]),
    ("of", &["of", "uv", "ov"]),
    ("to", &["to", "too", "tu"]),
    ("for", &["for", "fer", "four", "fore"]),
    ("and", &["and", "an", "nd"]),
    ("or", &["or", "ore", "er"]),
    ("at", &["at", "ut"]),
    ("it", &["it", "ut"]),
    ("is", &["is", "iz"]),
    ("as", &["as", "az"]),
    ("be", &["be", "bee", "bi"]),
    ("we", &["we", "wee", "wi"]),
    ("me", &["me", "mee", "mi"]),
    ("no", &["no", "know", "nu"]),
    ("so", &["so", "sew", "su"]),
    ("all", &["all", "awl", "ol"]),
    ("her", &["her", "hur", "hr"]),
    ("his", &["his", "hiz"]),
];

/// The words a person has taught, as match keys: custom and alias words and
/// the meant text of learned pairs.
fn taught_keys(dictionary: &[String], learned: &[LearnedView]) -> HashSet<String> {
    dictionary
        .iter()
        .map(String::as_str)
        .chain(learned.iter().map(|l| l.meant.as_str()))
        .flat_map(str::split_whitespace)
        .map(build_match_key)
        .filter(|k| !k.is_empty())
        .collect()
}

/// Characters that make a token code or a path rather than a spoken word.
const CODE_CHARS: &[char] = &[
    '_', '.', '/', '\\', '@', '#', '=', '(', ')', '[', ']', '{', '}', '<', '>',
];

/// Whether a word is exempt from the not-a-word signal whatever any list
/// says: code and file tokens, digits, short words, acronyms and names.
fn exempt_from_not_a_word(word: &str, sentence_start: bool) -> bool {
    let word = core_word(word);
    let letters = word.chars().filter(|c| c.is_alphabetic()).count();
    if letters <= 2
        || word
            .chars()
            .any(|c| c.is_ascii_digit() || CODE_CHARS.contains(&c))
    {
        return true;
    }
    if word.chars().all(|c| !c.is_lowercase()) {
        return true; // an acronym
    }
    // Likely a name.
    word.chars().any(|c| c.is_uppercase()) && !sentence_start
}

/// Whether any word of `text` could be flagged as not a word, so the system
/// spell checker is worth asking.
pub fn any_word_may_be_flagged(text: &str) -> bool {
    let words: Vec<&str> = text.split_whitespace().collect();
    (0..words.len()).any(|i| !exempt_from_not_a_word(words[i], opens_sentence(&words, i)))
}

/// A contraction the word list knows: "don't", "we're", "can't", "he'd".
fn is_known_contraction(lower: &str, taught: &HashSet<String>) -> bool {
    let Some((stem, tail)) = lower.rsplit_once('\'') else {
        return false;
    };
    if stem.is_empty() {
        return false;
    }
    let known = |w: &str| is_listed_english_word(w) || taught.contains(&build_match_key(w));
    match tail {
        "t" => stem
            .strip_suffix('n')
            .is_some_and(|base| matches!(base, "ca" | "wo" | "ai" | "sha") || known(base)),
        "re" | "ll" | "ve" | "d" | "m" | "s" => known(stem),
        _ => false,
    }
}

fn is_known(word: &str, taught: &HashSet<String>) -> bool {
    let lower = lower_word(word);
    if lower.is_empty() {
        return true;
    }
    is_listed_english_word(&lower)
        || taught.contains(&build_match_key(&lower))
        || is_known_contraction(&lower, taught)
}

/// Whether `word` is not a real word. `sentence_start` is whether it opens a
/// sentence, the one place a capital letter says nothing about a name.
/// `misspelled` is the system spell checker's verdict on the text when there
/// is one; without it the bundled word list decides.
fn is_not_a_word(
    word: &str,
    sentence_start: bool,
    taught: &HashSet<String>,
    misspelled: Option<&HashSet<String>>,
) -> bool {
    if exempt_from_not_a_word(word, sentence_start) {
        return false;
    }
    let word = core_word(word);
    word.split('-')
        .filter(|part| part.chars().filter(|c| c.is_alphabetic()).count() > 2)
        .any(|part| match misspelled {
            Some(set) => {
                let lower = lower_word(part);
                set.contains(&lower) && !taught.contains(&build_match_key(&lower))
            }
            None => !is_known(part, taught),
        })
}

/// Whether the word before index `i` ends a sentence (or `i` is first).
fn opens_sentence(words: &[&str], i: usize) -> bool {
    i == 0 || ends_sentence(words[i - 1])
}

/// "armetrics" -> "our metrics": every split into a prefix that sounds like a
/// short function word and a known word of 3+ letters.
fn split_guesses(word: &str, taught: &HashSet<String>) -> Vec<String> {
    let word = core_word(word);
    let chars: Vec<char> = word.chars().collect();
    let capital = chars.first().is_some_and(|c| c.is_uppercase());
    let mut out: Vec<String> = Vec::new();
    for at in 1..chars.len().saturating_sub(2) {
        let prefix: String = chars[..at].iter().collect();
        let rest: String = chars[at..].iter().collect();
        if rest.chars().filter(|c| c.is_alphabetic()).count() < 3 || !is_known(&rest, taught) {
            continue;
        }
        let key = build_match_key(&prefix);
        for (func, sounds) in FUNCTION_WORDS {
            if !sounds.contains(&key.as_str()) {
                continue;
            }
            let mut guess = format!("{func} {}", rest.to_lowercase());
            if capital {
                let mut it = guess.chars();
                guess = it
                    .next()
                    .map(|c| c.to_uppercase().chain(it).collect())
                    .unwrap_or_default();
            }
            if !out.contains(&guess) {
                out.push(guess);
            }
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Guess {
    pub text: String,
    /// It came from a learned pair.
    pub learned: bool,
}

/// The one question to ask.
#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    /// Whitespace-word range of the span in the text, end exclusive.
    pub first_word: usize,
    pub end_word: usize,
    /// Char range of the span, without surrounding punctuation.
    pub start: usize,
    pub end: usize,
    pub heard: String,
    pub guesses: Vec<Guess>,
    /// Index into `guesses` the pop-up should preselect.
    pub preselected: Option<usize>,
    pub min_p: f32,
    pub signals: Signals,
    /// First and last confidence rows (and so word timings) the span's words
    /// matched, when any did.
    pub rows: Option<(usize, usize)>,
}

/// The byte range of `words[first..end]` without the first word's leading
/// punctuation and the last word's trailing punctuation.
fn trimmed_byte_range(
    text: &str,
    spans: &[(usize, usize)],
    first: usize,
    end: usize,
) -> (usize, usize) {
    let (mut a, _) = spans[first];
    let (_, mut b) = spans[end - 1];
    while let Some(c) = text[a..b].chars().next() {
        if c.is_alphanumeric() || a >= b {
            break;
        }
        a += c.len_utf8();
    }
    while let Some(c) = text[a..b].chars().next_back() {
        if c.is_alphanumeric() || a >= b {
            break;
        }
        b -= c.len_utf8();
    }
    (a, b)
}

/// Marks a typed answer can carry that the transcript may already have.
fn is_mark(c: char) -> bool {
    matches!(c, ',' | '.' | ';' | ':' | '!' | '?' | '\u{2026}')
}

/// Replaces the char range `start..end` with `replacement`, but marks at the end of `replacement` take the
/// place of marks that directly follow the span, and marks at its start take
/// the place of marks directly before it, so "workaround," typed over
/// "workaround," stays one comma. Without marks it is the plain replace.
pub fn replace_span(text: &str, start: usize, end: usize, replacement: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let (mut start, mut end) = (start.min(chars.len()), end.min(chars.len()));
    let rep: Vec<char> = replacement.chars().collect();
    if rep.iter().any(|&c| is_mark(c)) {
        if rep.first().is_some_and(|&c| is_mark(c)) {
            while start > 0 && is_mark(chars[start - 1]) {
                start -= 1;
            }
        }
        if rep.last().is_some_and(|&c| is_mark(c)) {
            while end < chars.len() && is_mark(chars[end]) {
                end += 1;
            }
        }
    }
    let mut out: String = chars[..start].iter().collect();
    out.push_str(replacement);
    out.extend(&chars[end..]);
    out
}

fn lcs_alignment(a: &[String], b: &[String]) -> Option<Vec<Option<usize>>> {
    if a.len().saturating_mul(b.len()) > 250_000 {
        return None;
    }
    let (n, m) = (a.len(), b.len());
    let mut table = vec![0u16; (n + 1) * (m + 1)];
    let at = |i: usize, j: usize| i * (m + 1) + j;
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            table[at(i, j)] = if a[i] == b[j] {
                table[at(i + 1, j + 1)] + 1
            } else {
                table[at(i + 1, j)].max(table[at(i, j + 1)])
            };
        }
    }
    let mut out = vec![None; n];
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if a[i] == b[j] {
            out[i] = Some(j);
            i += 1;
            j += 1;
        } else if table[at(i + 1, j)] >= table[at(i, j + 1)] {
            i += 1;
        } else {
            j += 1;
        }
    }
    Some(out)
}

/// Whether the preview heard something else at `first..end` of the final
/// text, and what. The span must have a matched word after it: the preview
/// is cut off at the end of what was decoded live, and words past that are
/// not a disagreement.
fn preview_view(
    final_keys: &[String],
    preview_words: &[&str],
    preview_keys: &[String],
    first: usize,
    end: usize,
) -> (bool, Option<String>) {
    if preview_keys.is_empty() {
        return (false, None);
    }
    let Some(align) = lcs_alignment(final_keys, preview_keys) else {
        return (false, None);
    };
    if (first..end).all(|i| align[i].is_some()) {
        return (false, None);
    }
    let Some(next) = (end..align.len()).find_map(|j| align[j]) else {
        return (false, None);
    };
    let from = (0..first).rev().find_map(|i| align[i]).map_or(0, |p| p + 1);
    let version: Vec<&str> = preview_words[from.min(next)..next]
        .iter()
        .map(|w| core_word(w))
        .filter(|w| !w.is_empty())
        .collect();
    let version =
        (!version.is_empty() && version.len() <= MAX_SPAN_WORDS + 1).then(|| version.join(" "));
    (true, version)
}

struct Span {
    first: usize,
    end: usize,
    min_p: f32,
}

/// Runs of words under the threshold, each cut to [`MAX_SPAN_WORDS`] around
/// its shakiest word, shakiest span first.
fn candidate_spans(p: &[Option<f32>], limit: f32) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut i = 0;
    while i < p.len() {
        if p[i].is_some_and(|v| v < limit) {
            let start = i;
            while i < p.len() && p[i].is_some_and(|v| v < limit) {
                i += 1;
            }
            let run = start..i;
            let worst = run
                .clone()
                .min_by(|&a, &b| p[a].partial_cmp(&p[b]).unwrap_or(std::cmp::Ordering::Equal))
                .unwrap_or(start);
            let len = run.len().min(MAX_SPAN_WORDS);
            let first = worst
                .saturating_sub(len / 2)
                .clamp(run.start, run.end - len);
            spans.push(Span {
                first,
                end: first + len,
                min_p: p[worst].unwrap_or(0.0),
            });
        } else {
            i += 1;
        }
    }
    spans.sort_by(|a, b| {
        a.min_p
            .partial_cmp(&b.min_p)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    spans
}

/// Decides whether to ask, and about what. `None` means paste as is.
pub fn decide(input: &DecisionInput) -> Option<Question> {
    let spans = crate::audio_toolkit::word_spans(input.text);
    if spans.is_empty() || input.confidences.is_empty() {
        return None;
    }
    let words: Vec<&str> = spans.iter().map(|&(a, b)| &input.text[a..b]).collect();
    let row_of = align_confidence_rows(&words, input.confidences);
    let p: Vec<Option<f32>> = row_of
        .iter()
        .map(|row| row.and_then(|r| Some(input.confidences[r].p).filter(|p| !p.is_nan())))
        .collect();
    let candidates = candidate_spans(&p, threshold(input.sensitivity));
    if candidates.is_empty() {
        return None;
    }
    let final_keys: Vec<String> = words.iter().map(|w| build_match_key(w)).collect();
    let preview_words: Vec<&str> = input.preview.split_whitespace().collect();
    let preview_keys: Vec<String> = preview_words.iter().map(|w| build_match_key(w)).collect();
    let required = signals_required(input.sensitivity);
    let taught = taught_keys(input.dictionary, input.learned);

    for span in candidates {
        let (a, b) = trimmed_byte_range(input.text, &spans, span.first, span.end);
        let heard = input.text[a..b].to_string();
        let key = normalize_phrase(&heard);
        if key.is_empty() {
            continue;
        }
        let (disagrees, preview_version) = preview_view(
            &final_keys,
            &preview_words,
            &preview_keys,
            span.first,
            span.end,
        );
        let mut learned: Vec<&LearnedView> = input
            .learned
            .iter()
            .filter(|l| l.heard == key && l.stage != LearnStage::Auto)
            .collect();
        learned.sort_by(|x, y| {
            y.score
                .partial_cmp(&x.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let not_a_word = input.english
            && (span.first..span.end).any(|i| {
                is_not_a_word(
                    words[i],
                    opens_sentence(&words, i),
                    &taught,
                    input.misspelled,
                )
            });
        let signals = Signals {
            preview_disagrees: disagrees,
            learned_pair: !learned.is_empty(),
            mic_untrusted: input.mic_untrusted,
            not_a_word,
        };
        if signals.count() < required {
            continue;
        }

        let mut guesses: Vec<Guess> = Vec::new();
        let mut push = |text: &str, learned: bool| {
            let text = text.trim();
            let dup = guesses
                .iter()
                .any(|g| g.text.to_lowercase() == text.to_lowercase());
            if !text.is_empty()
                && text.to_lowercase() != heard.to_lowercase()
                && !dup
                && guesses.len() < MAX_GUESSES
            {
                guesses.push(Guess {
                    text: text.to_string(),
                    learned,
                });
            }
        };
        for l in &learned {
            push(&l.meant, true);
        }
        for word in close_dictionary_guesses(&heard, input.dictionary, GUESS_THRESHOLD, MAX_GUESSES)
        {
            push(&word, false);
        }
        if not_a_word && span.end - span.first == 1 {
            for guess in split_guesses(&heard, &taught) {
                push(&guess, false);
            }
        }
        if let Some(version) = &preview_version {
            push(version, false);
        }
        // A card with nothing to pick only makes the person retype.
        if guesses.is_empty() {
            continue;
        }
        let preselected = guesses.iter().position(|g| {
            g.learned
                && learned.iter().any(|l| {
                    l.stage == LearnStage::Suggest
                        && l.meant.to_lowercase() == g.text.to_lowercase()
                })
        });
        return Some(Question {
            first_word: span.first,
            end_word: span.end,
            start: input.text[..a].chars().count(),
            end: input.text[..b].chars().count(),
            heard,
            guesses,
            preselected,
            min_p: span.min_p,
            signals,
            rows: {
                let found: Vec<usize> = row_of[span.first..span.end]
                    .iter()
                    .flatten()
                    .copied()
                    .collect();
                found.iter().min().copied().zip(found.iter().max().copied())
            },
        });
    }
    None
}

/// Up to [`CONTEXT_WORDS`] words of text on each side of a question's span.
pub fn context_around(text: &str, q: &Question) -> (String, String) {
    let spans = crate::audio_toolkit::word_spans(text);
    let from = q.first_word.saturating_sub(CONTEXT_WORDS);
    let to = (q.end_word + CONTEXT_WORDS).min(spans.len());
    let before = if q.first_word > from {
        text[spans[from].0..spans[q.first_word].0]
            .trim()
            .to_string()
    } else {
        String::new()
    };
    let after = if to > q.end_word {
        text[spans[q.end_word].0..spans[to - 1].1]
            .trim()
            .to_string()
    } else {
        String::new()
    };
    (before, after)
}

/// A fix a learned pair makes without asking.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoFix {
    pub from: String,
    pub to: String,
}

/// Writes each Auto pair's meaning over its heard phrase, leaving a word the
/// model was certain of alone. `blocked` holds swaps the person undid.
pub fn apply_auto(
    text: &str,
    confidences: &[WordConfidence],
    auto: &[LearnedView],
    blocked: &[(String, String)],
) -> (String, Vec<AutoFix>) {
    let spans = crate::audio_toolkit::word_spans(text);
    if spans.is_empty() || auto.is_empty() {
        return (text.to_string(), Vec::new());
    }
    let words: Vec<&str> = spans.iter().map(|&(a, b)| &text[a..b]).collect();
    let keys: Vec<String> = words.iter().map(|w| build_match_key(w)).collect();
    let p: Vec<Option<f32>> = align_confidence_rows(&words, confidences)
        .into_iter()
        .map(|row| row.and_then(|r| Some(confidences[r].p).filter(|p| !p.is_nan())))
        .collect();
    let mut pairs: Vec<&LearnedView> = auto
        .iter()
        .filter(|l| l.stage == LearnStage::Auto)
        .collect();
    pairs.sort_by_key(|l| std::cmp::Reverse(l.heard.split(' ').count()));
    let mut taken = vec![false; words.len()];
    let mut edits: Vec<(usize, usize, String, String)> = Vec::new();
    for pair in pairs {
        let n = pair.heard.split(' ').count();
        if n == 0 || n > words.len() {
            continue;
        }
        for first in 0..=(words.len() - n) {
            if taken[first..first + n].iter().any(|t| *t) {
                continue;
            }
            if keys[first..first + n].join(" ") != pair.heard {
                continue;
            }
            // A word the model was sure of stays as heard.
            if p[first..first + n]
                .iter()
                .flatten()
                .any(|v| *v >= AUTO_MAX_P)
            {
                continue;
            }
            let (a, b) = trimmed_byte_range(text, &spans, first, first + n);
            let from = text[a..b].to_string();
            let undone = blocked.iter().any(|(h, w)| {
                h.trim().to_lowercase() == from.to_lowercase()
                    && w.trim().to_lowercase() == pair.meant.to_lowercase()
            });
            if undone || from == pair.meant {
                continue;
            }
            taken[first..first + n].iter_mut().for_each(|t| *t = true);
            edits.push((a, b, from, pair.meant.clone()));
        }
    }
    edits.sort_by_key(|e| std::cmp::Reverse(e.0));
    let mut out = text.to_string();
    let mut fixes = Vec::new();
    for (a, b, from, to) in edits {
        out.replace_range(a..b, &to);
        fixes.push(AutoFix { from, to });
    }
    fixes.reverse();
    (out, fixes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conf(words: &[(&str, f32)]) -> Vec<WordConfidence> {
        words
            .iter()
            .map(|(w, p)| WordConfidence {
                key: build_match_key(w),
                p: *p,
            })
            .collect()
    }

    fn input<'a>(
        text: &'a str,
        confidences: &'a [WordConfidence],
        preview: &'a str,
        sensitivity: AskSensitivity,
        mic_untrusted: bool,
        learned: &'a [LearnedView],
        dictionary: &'a [String],
    ) -> DecisionInput<'a> {
        DecisionInput {
            text,
            confidences,
            preview,
            sensitivity,
            mic_untrusted,
            learned,
            dictionary,
            // The older tests use made-up words; the not-a-word signal has its own.
            english: false,
            misspelled: None,
        }
    }

    fn view(heard: &str, meant: &str, stage: LearnStage, score: f64) -> LearnedView {
        LearnedView {
            heard: heard.into(),
            meant: meant.into(),
            stage,
            score,
        }
    }

    #[test]
    fn thresholds_and_signal_counts_per_sensitivity() {
        assert!((threshold(AskSensitivity::Less) - 0.63).abs() < 1e-6);
        assert!((threshold(AskSensitivity::Balanced) - 0.9).abs() < 1e-6);
        assert!((threshold(AskSensitivity::More) - 0.99).abs() < 1e-6);
        assert_eq!(signals_required(AskSensitivity::Less), 2);
        assert_eq!(signals_required(AskSensitivity::Balanced), 1);
        assert_eq!(signals_required(AskSensitivity::More), 1);
    }

    const TEXT: &str = "we deploy cooper nettys to prod";

    fn c(p_cooper: f32, p_nettys: f32) -> Vec<WordConfidence> {
        conf(&[
            ("we", 0.99),
            ("deploy", 0.99),
            ("cooper", p_cooper),
            ("nettys", p_nettys),
            ("to", 0.99),
            ("prod", 0.99),
        ])
    }

    #[test]
    fn low_confidence_alone_never_asks() {
        let conf = c(0.5, 0.6);
        for s in [
            AskSensitivity::Less,
            AskSensitivity::Balanced,
            AskSensitivity::More,
        ] {
            assert!(decide(&input(TEXT, &conf, "", s, false, &[], &[])).is_none());
        }
    }

    #[test]
    fn confident_text_never_asks_even_with_every_signal() {
        let conf = c(0.995, 0.995);
        let learned = [view("cooper nettys", "Kubernetes", LearnStage::Ask, 0.2)];
        let q = decide(&input(
            TEXT,
            &conf,
            "we deploy kubernetes to prod",
            AskSensitivity::More,
            true,
            &learned,
            &[],
        ));
        assert!(q.is_none());
    }

    #[test]
    fn a_mic_signal_asks_at_balanced_and_more_but_not_less() {
        let conf = c(0.8, 0.8);
        let dict = vec!["Cooper Netties".to_string()];
        let ask = |s| decide(&input(TEXT, &conf, "", s, true, &[], &dict));
        let q = ask(AskSensitivity::Balanced).expect("asks");
        assert_eq!(q.heard, "cooper nettys");
        assert_eq!((q.start, q.end), (10, 23));
        assert_eq!(&TEXT[q.start..q.end], "cooper nettys");
        assert!(ask(AskSensitivity::More).is_some());
        // Less needs two signals and a confidence under 0.63; neither holds.
        assert!(ask(AskSensitivity::Less).is_none());
    }

    #[test]
    fn less_needs_two_signals_and_a_lower_confidence() {
        let conf = c(0.5, 0.55);
        let learned = [view("cooper nettys", "Kubernetes", LearnStage::Ask, 0.2)];
        let less = |mic, preview| {
            decide(&input(
                TEXT,
                &conf,
                preview,
                AskSensitivity::Less,
                mic,
                &learned,
                &[],
            ))
        };
        // One signal (learned pair) is not enough.
        assert!(less(false, "").is_none());
        // Learned pair plus mic.
        assert!(less(true, "").is_some());
        // Learned pair plus the preview disagreeing.
        assert!(less(false, "we deploy kubernetes to prod").is_some());
        // Confidence between 0.63 and 0.9 is too high for Less.
        let high = c(0.8, 0.8);
        assert!(decide(&input(
            TEXT,
            &high,
            "",
            AskSensitivity::Less,
            true,
            &learned,
            &[]
        ))
        .is_none());
    }

    #[test]
    fn the_preview_disagreeing_is_a_signal_and_a_guess() {
        let conf = c(0.8, 0.85);
        let q = decide(&input(
            TEXT,
            &conf,
            "we deploy kubernetes to prod",
            AskSensitivity::Balanced,
            false,
            &[],
            &[],
        ))
        .expect("asks");
        assert!(q.signals.preview_disagrees && !q.signals.learned_pair && !q.signals.mic_untrusted);
        assert_eq!(
            q.guesses,
            vec![Guess {
                text: "kubernetes".into(),
                learned: false
            }]
        );
        // The same preview as the final text is no signal.
        assert!(decide(&input(
            TEXT,
            &conf,
            TEXT,
            AskSensitivity::Balanced,
            false,
            &[],
            &[]
        ))
        .is_none());
        // A preview that ends before the span says nothing about it.
        assert!(decide(&input(
            TEXT,
            &conf,
            "we deploy",
            AskSensitivity::Balanced,
            false,
            &[],
            &[]
        ))
        .is_none());
    }

    #[test]
    fn only_the_worst_span_is_asked_about() {
        let conf = conf(&[
            ("we", 0.99),
            ("deploy", 0.7),
            ("cooper", 0.99),
            ("nettys", 0.4),
            ("to", 0.99),
            ("prod", 0.99),
        ]);
        let dict = vec!["Netties".to_string()];
        let q = decide(&input(
            TEXT,
            &conf,
            "",
            AskSensitivity::Balanced,
            true,
            &[],
            &dict,
        ))
        .expect("asks");
        assert_eq!(q.heard, "nettys");
        assert!((q.min_p - 0.4).abs() < 1e-6);
    }

    #[test]
    fn a_span_is_at_most_three_words_around_the_shakiest() {
        let text = "one two three four five six";
        let c = conf(&[
            ("one", 0.8),
            ("two", 0.8),
            ("three", 0.8),
            ("four", 0.3),
            ("five", 0.8),
            ("six", 0.8),
        ]);
        let dict = vec![
            "Three fore five".to_string(),
            "Two three fore".to_string(),
            "Fore five six".to_string(),
        ];
        let q = decide(&input(
            text,
            &c,
            "",
            AskSensitivity::Balanced,
            true,
            &[],
            &dict,
        ))
        .unwrap();
        assert_eq!(q.heard.split(' ').count(), 3);
        assert!(q.heard.contains("four"));
    }

    #[test]
    fn guesses_are_learned_first_deduped_capped_and_never_the_heard_text() {
        let conf = c(0.8, 0.8);
        let learned = [
            view("cooper nettys", "Kubernetes", LearnStage::Suggest, 0.6),
            view("cooper nettys", "kubernetes", LearnStage::Ask, 0.3),
            view("cooper nettys", "Cooper Nettys", LearnStage::Ask, 0.2),
            view("cooper nettys", "K8s", LearnStage::Ask, 0.1),
            view("other", "Nope", LearnStage::Ask, 0.9),
        ];
        let dict: Vec<String> = ["Kubernetes"].iter().map(|s| s.to_string()).collect();
        let q = decide(&input(
            TEXT,
            &conf,
            "",
            AskSensitivity::Balanced,
            false,
            &learned,
            &dict,
        ))
        .expect("asks");
        let texts: Vec<&str> = q.guesses.iter().map(|g| g.text.as_str()).collect();
        assert_eq!(texts, vec!["Kubernetes", "K8s"]);
        assert_eq!(q.preselected, Some(0));
        assert!(q.guesses.len() <= MAX_GUESSES);
    }

    #[test]
    fn dictionary_words_that_sound_alike_are_offered() {
        let conf = conf(&[("use", 0.99), ("postgress", 0.7), ("daily", 0.99)]);
        let dict = vec!["PostgreSQL".to_string(), "Redis".to_string()];
        let q = decide(&input(
            "use postgress daily",
            &conf,
            "",
            AskSensitivity::Balanced,
            true,
            &[],
            &dict,
        ))
        .expect("asks");
        assert_eq!(q.heard, "postgress");
        assert_eq!(
            q.guesses.first().map(|g| g.text.as_str()),
            Some("PostgreSQL")
        );
    }

    #[test]
    fn no_guess_means_no_question() {
        let conf = c(0.8, 0.8);
        let q = decide(&input(
            TEXT,
            &conf,
            "",
            AskSensitivity::Balanced,
            true,
            &[],
            &[],
        ));
        assert!(q.is_none());
    }

    #[test]
    fn an_auto_pair_is_not_a_reason_to_ask() {
        let conf = c(0.8, 0.8);
        let learned = [view("cooper nettys", "Kubernetes", LearnStage::Auto, 0.9)];
        assert!(decide(&input(
            TEXT,
            &conf,
            "",
            AskSensitivity::Balanced,
            false,
            &learned,
            &[]
        ))
        .is_none());
    }

    #[test]
    fn no_confidence_data_means_no_question() {
        assert!(decide(&input(TEXT, &[], "x", AskSensitivity::More, true, &[], &[])).is_none());
    }

    #[test]
    fn the_span_range_skips_punctuation_and_counts_chars() {
        let text = "Ça va, cooper nettys!";
        let conf = conf(&[("ça", 0.99), ("va", 0.99), ("cooper", 0.5), ("nettys", 0.5)]);
        let dict = vec!["Cooper Netties".to_string()];
        let q = decide(&input(
            text,
            &conf,
            "",
            AskSensitivity::Balanced,
            true,
            &[],
            &dict,
        ))
        .unwrap();
        let chars: Vec<char> = text.chars().collect();
        let got: String = chars[q.start..q.end].iter().collect();
        assert_eq!(got, "cooper nettys");
        assert_eq!(
            replace_span(text, q.start, q.end, "Kubernetes"),
            "Ça va, Kubernetes!"
        );
        let (before, after) = context_around(text, &q);
        assert_eq!(before, "Ça va,");
        assert_eq!(after, "");
    }

    #[test]
    fn auto_fixes_apply_only_where_the_model_was_not_certain() {
        let auto = [view("cooper nettys", "Kubernetes", LearnStage::Auto, 0.9)];
        let (out, fixes) = apply_auto(TEXT, &c(0.8, 0.85), &auto, &[]);
        assert_eq!(out, "we deploy Kubernetes to prod");
        assert_eq!(
            fixes,
            vec![AutoFix {
                from: "cooper nettys".into(),
                to: "Kubernetes".into()
            }]
        );
        // Certain of the words: left alone.
        let (out, fixes) = apply_auto(TEXT, &c(0.99, 0.99), &auto, &[]);
        assert_eq!(out, TEXT);
        assert!(fixes.is_empty());
        // An undone swap is never made again.
        let blocked = [("Cooper Nettys".to_string(), "kubernetes".to_string())];
        assert_eq!(apply_auto(TEXT, &c(0.8, 0.8), &auto, &blocked).0, TEXT);
        // Not Auto: no fix.
        let suggest = [view(
            "cooper nettys",
            "Kubernetes",
            LearnStage::Suggest,
            0.6,
        )];
        assert_eq!(apply_auto(TEXT, &c(0.8, 0.8), &suggest, &[]).0, TEXT);
    }

    fn english_input<'a>(
        text: &'a str,
        confidences: &'a [WordConfidence],
        sensitivity: AskSensitivity,
        english: bool,
    ) -> DecisionInput<'a> {
        DecisionInput {
            english,
            ..input(text, confidences, "", sensitivity, false, &[], &[])
        }
    }

    const ARMETRICS: &str = "we should track armetrics every week";

    fn armetrics_conf(p: f32) -> Vec<WordConfidence> {
        conf(&[
            ("we", 0.99),
            ("should", 0.99),
            ("track", 0.99),
            ("armetrics", p),
            ("every", 0.99),
            ("week", 0.99),
        ])
    }

    #[test]
    fn not_a_word_asks_and_offers_a_split() {
        let conf = armetrics_conf(0.5);
        let q = decide(&english_input(
            ARMETRICS,
            &conf,
            AskSensitivity::Balanced,
            true,
        ))
        .expect("asks");
        assert_eq!(q.heard, "armetrics");
        assert!(q.signals.not_a_word);
        assert_eq!(q.guesses[0].text, "our metrics");
    }

    #[test]
    fn a_not_a_word_span_with_no_guesses_asks_nothing() {
        let text = "we should track asdfgh every week";
        let c = conf(&[
            ("we", 0.99),
            ("should", 0.99),
            ("track", 0.99),
            ("asdfgh", 0.5),
            ("every", 0.99),
            ("week", 0.99),
        ]);
        assert!(decide(&english_input(text, &c, AskSensitivity::Balanced, true)).is_none());
    }

    #[test]
    fn typed_marks_replace_the_ones_already_there() {
        let t = "janky workaround, you did it";
        // "workaround" is chars 6..16.
        assert_eq!(
            replace_span(t, 6, 16, "workaround,"),
            "janky workaround, you did it"
        );
        assert_eq!(
            replace_span(t, 6, 16, "workaround."),
            "janky workaround. you did it"
        );
        assert_eq!(
            replace_span(t, 6, 16, "work around"),
            "janky work around, you did it"
        );
        assert_eq!(replace_span("so,okay", 3, 7, ",Okay"), "so,Okay");
        assert_eq!(replace_span("a b", 2, 3, "c"), "a c");
    }

    #[test]
    fn split_guess_keeps_a_leading_capital() {
        let conf = conf(&[("Armetrics", 0.5), ("matter", 0.99), ("most", 0.99)]);
        let q = decide(&english_input(
            "Armetrics matter most",
            &conf,
            AskSensitivity::Balanced,
            true,
        ))
        .expect("asks");
        assert_eq!(q.guesses[0].text, "Our metrics");
    }

    #[test]
    fn real_words_at_low_confidence_do_not_ask_alone() {
        for (text, word) in [
            ("we should track metrics every week", "metrics"),
            ("we are running every week now", "running"),
        ] {
            let conf: Vec<WordConfidence> = text
                .split(' ')
                .map(|w| WordConfidence {
                    key: build_match_key(w),
                    p: if w == word { 0.4 } else { 0.99 },
                })
                .collect();
            for s in [AskSensitivity::Balanced, AskSensitivity::More] {
                assert!(
                    decide(&english_input(text, &conf, s, true)).is_none(),
                    "{word}"
                );
            }
        }
    }

    #[test]
    fn capitalized_mid_sentence_words_are_not_flagged() {
        for text in ["we met in Niño last week", "we met with El last week"] {
            let conf: Vec<WordConfidence> = text
                .split(' ')
                .map(|w| WordConfidence {
                    key: build_match_key(w),
                    p: if w.starts_with(char::is_uppercase) {
                        0.4
                    } else {
                        0.99
                    },
                })
                .collect();
            assert!(decide(&english_input(text, &conf, AskSensitivity::More, true)).is_none());
        }
    }

    #[test]
    fn taught_words_acronyms_and_digits_are_known() {
        let taught = taught_keys(&["Kubernetes".to_string()], &[]);
        assert!(!is_not_a_word("kubernetes", false, &taught, None));
        assert!(!is_not_a_word("NATS", false, &taught, None));
        assert!(!is_not_a_word("h264x", false, &taught, None));
        assert!(is_not_a_word("armetrics", false, &taught, None));
    }

    #[test]
    fn system_checker_verdict_decides_when_present() {
        let taught = taught_keys(&["Zorbit".to_string()], &[]);
        let flagged: HashSet<String> = ["armetrics", "zorbit"].map(String::from).into();
        assert!(is_not_a_word("armetrics", false, &taught, Some(&flagged)));
        assert!(is_not_a_word("Armetrics", true, &taught, Some(&flagged)));
        assert!(!is_not_a_word("zorbit", false, &taught, Some(&flagged)));
        assert!(!is_not_a_word("don't", false, &taught, Some(&flagged)));
        assert!(!is_not_a_word(
            "don\u{2019}t",
            false,
            &taught,
            Some(&flagged)
        ));
        assert!(!is_not_a_word(
            "src/main.rs",
            false,
            &taught,
            Some(&flagged)
        ));
    }

    #[test]
    fn fallback_knows_contractions_and_code_tokens() {
        let taught = HashSet::new();
        for w in [
            "don't",
            "we're",
            "doesn't",
            "you're",
            "didn't",
            "shouldn't",
            "can't",
            "they're",
            "we'll",
            "isn't",
            "won't",
            "i'll",
            "wouldn't",
            "aren't",
            "haven't",
            "it'll",
            "ain't",
            "shan't",
            "he'd",
            "we've",
            "that's",
            "don\u{2019}t",
            "src/main.rs",
            "config.json",
            "calc_total_price",
            "test_stats.py",
            "llama.cpp",
            "leading/trailing",
            "limits.rps",
            "path\\to",
            "a@b",
            "#tag",
            "key=value",
            "f(x)",
        ] {
            assert!(!is_not_a_word(w, false, &taught, None), "{w}");
        }
        assert!(is_not_a_word("armetrics", false, &taught, None));
        assert!(is_not_a_word("xqzt'll", false, &taught, None));
        assert!(!any_word_may_be_flagged("it is OK at 5"));
        assert!(any_word_may_be_flagged("we track armetrics"));
    }

    #[test]
    fn other_languages_get_no_not_a_word_signal() {
        let conf = armetrics_conf(0.5);
        assert!(decide(&english_input(
            ARMETRICS,
            &conf,
            AskSensitivity::More,
            false
        ))
        .is_none());
        assert!(speaks_english(&[]));
        assert!(speaks_english(&["de".to_string(), "en".to_string()]));
        assert!(!speaks_english(&["de".to_string(), "ja".to_string()]));
    }

    #[test]
    fn less_sensitivity_still_needs_two_signals_for_not_a_word() {
        let conf = armetrics_conf(0.5);
        assert!(decide(&english_input(ARMETRICS, &conf, AskSensitivity::Less, true)).is_none());
        let mut with_mic = english_input(ARMETRICS, &conf, AskSensitivity::Less, true);
        with_mic.mic_untrusted = true;
        assert_eq!(decide(&with_mic).expect("asks").signals.count(), 2);
    }
}
