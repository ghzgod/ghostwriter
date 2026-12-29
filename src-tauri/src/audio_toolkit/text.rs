use natural::phonetics::soundex;
use once_cell::sync::Lazy;
use regex::Regex;
use serde::{Deserialize, Serialize};
use specta::Type;
use std::collections::HashSet;
use std::sync::OnceLock;
use strsim::levenshtein;
use transcribe_cpp::{Token, Word};

use crate::settings::{AliasReplace, BlockedSwap, RestartRemoval, WordAlias};

/// Common English words (SCOWL size 50, see common_english_words.LICENSE).
/// The fuzzy pass never replaces a run of these with a dictionary term.
fn common_english_words() -> &'static HashSet<&'static str> {
    static WORDS: OnceLock<HashSet<&'static str>> = OnceLock::new();
    WORDS.get_or_init(|| {
        include_str!("common_english_words.txt")
            .lines()
            .map(str::trim)
            .filter(|w| !w.is_empty())
            .collect()
    })
}

/// Whether a lowercase, punctuation-free word is in the English list, either
/// as is or after stripping one common suffix ("metrics" -> "metric").
pub fn is_listed_english_word(word: &str) -> bool {
    is_listed_plain_word(word) || is_listed_compound(word)
}

/// [`is_listed_english_word`] without compounds.
fn is_listed_plain_word(word: &str) -> bool {
    let common = common_english_words();
    if common.contains(word) {
        return true;
    }
    let has = |s: &str| common.contains(s);
    if let Some(stem) = word.strip_suffix("'s") {
        if has(stem) {
            return true;
        }
    }
    if let Some(stem) = word.strip_suffix("ies") {
        if has(&format!("{stem}y")) {
            return true;
        }
    }
    for suffix in ["s", "es", "ed", "d", "ing", "ly", "er", "est"] {
        if let Some(stem) = word.strip_suffix(suffix) {
            if stem.chars().count() >= 2 && (has(stem) || has(&format!("{stem}e"))) {
                return true;
            }
            // Doubled final consonant: "running" -> "run".
            let mut chars: Vec<char> = stem.chars().collect();
            if chars.len() >= 3 && chars[chars.len() - 1] == chars[chars.len() - 2] {
                chars.pop();
                if has(&chars.iter().collect::<String>()) {
                    return true;
                }
            }
        }
    }
    false
}

/// A closed compound: a listed word followed by another English word, each
/// part at least three letters ("backfill", "datasets"). Rejects "armetrics".
/// Worked from the end so each suffix is judged once; a token longer than any
/// real compound is not split.
fn is_listed_compound(word: &str) -> bool {
    const MAX_COMPOUND_LEN: usize = 64;
    let common = common_english_words();
    let mut at: Vec<usize> = word.char_indices().map(|(i, _)| i).collect();
    let len = at.len();
    if !(6..=MAX_COMPOUND_LEN).contains(&len) || !word.chars().all(char::is_alphabetic) {
        return false;
    }
    at.push(word.len());
    // `good[i]`: the letters from `i` on are a word or a compound.
    let mut good = vec![false; len];
    let splits = |i: usize, good: &[bool]| {
        (i + 3..=len.saturating_sub(3)).any(|j| good[j] && common.contains(&word[at[i]..at[j]]))
    };
    for i in (3..=len - 3).rev() {
        good[i] = is_listed_plain_word(&word[at[i]..]) || splits(i, &good);
    }
    splits(0, &good)
}

/// Whether a phrase is made only of everyday words ("any one", "write"), so
/// an alias that replaces it also rewrites ordinary speech. Single letters
/// are spelled-out fragments, matching the fuzzy pass's guard, except the
/// words "a" and "I", which are in nearly every sentence. Three or more
/// words in one exact order are specific enough that they almost never come up
/// meaning something else, so they never count.
pub fn is_everyday_phrase(phrase: &str) -> bool {
    let keys: Vec<String> = phrase
        .split(|c: char| c.is_whitespace() || c == '-')
        .map(build_match_key)
        .filter(|k| !k.is_empty())
        .collect();
    (1..=2).contains(&keys.len())
        && keys
            .iter()
            .all(|key| is_common_key(key) || key == "a" || key == "i")
}

/// Whether a phrase of several words starts or ends with an ordinary word the
/// term doesn't contain there, like the "a" in "a crane" or the "in" in "in
/// Charlestown". Swapping the whole phrase would swallow that word.
fn edge_word_outside_term(ngram_words: &[&str], replacement: &str) -> bool {
    let common = common_english_words();
    let term = build_match_key(replacement);
    let outside = |word: &str, at_start: bool| {
        let key = build_match_key(word);
        let part_of_term = if at_start {
            term.starts_with(&key)
        } else {
            term.ends_with(&key)
        };
        // Single letters are spelled-out fragments ("Charge B"), except
        // the words "a" and "I".
        let ordinary = if key.chars().count() == 1 {
            key == "a" || key == "i"
        } else {
            common.contains(key.as_str())
        };
        ordinary && !part_of_term
    };
    match (ngram_words.first(), ngram_words.last()) {
        (Some(first), Some(last)) => outside(first, true) || outside(last, false),
        _ => false,
    }
}

/// Each word's match key, joined by single spaces.
fn word_keys<'a>(words: impl Iterator<Item = &'a str>) -> String {
    words.map(build_match_key).collect::<Vec<_>>().join(" ")
}

/// The words of a "heard as" phrase as they are matched: a hyphen counts as a
/// space, and case and other marks don't count.
fn heard_keys(heard: &str) -> Vec<String> {
    heard
        .split(|c: char| c.is_whitespace() || c == '-')
        .map(phrase_key)
        .filter(|k| !k.is_empty())
        .collect()
}

/// The marks a "heard as" phrase needs after it to match: "++" for "C++".
fn heard_marks(heard: &str) -> &str {
    term_marks(extract_punctuation(heard.trim_end()).1)
}

/// Whether two "heard as" phrases catch the same words.
pub(crate) fn same_heard(a: &str, b: &str) -> bool {
    let (left, right) = (heard_keys(a), heard_keys(b));
    if left.is_empty() || right.is_empty() {
        return a.trim().to_lowercase() == b.trim().to_lowercase();
    }
    left == right && heard_marks(a) == heard_marks(b)
}

/// Builds an n-gram string by cleaning and concatenating words
///
/// Strips punctuation from each word, lowercases, and joins without spaces.
/// This allows matching "Charge B" against "ChargeBee".
fn build_ngram(words: &[&str]) -> String {
    words
        .iter()
        .map(|w| build_match_key(w))
        .collect::<Vec<_>>()
        .concat()
}

/// `word` without the punctuation around it: trimmed to its first and last
/// letter or digit.
pub(crate) fn core_word(word: &str) -> &str {
    word.trim_matches(|c: char| !c.is_alphanumeric())
}

/// A word as compared: edge punctuation trimmed, curly apostrophes made
/// straight, lowercased.
pub(crate) fn lower_word(word: &str) -> String {
    core_word(word).replace('\u{2019}', "'").to_lowercase()
}

pub(crate) fn build_match_key(word: &str) -> String {
    word.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

/// Whether the mark `c` at byte `at` of `word` is inside a number: "1,5",
/// "10:30", "24/7".
fn in_number(word: &str, at: usize, c: char) -> bool {
    matches!(c, '.' | ',' | ':' | '/')
        && word[..at].chars().next_back().is_some_and(char::is_numeric)
        && word[at + c.len_utf8()..]
            .chars()
            .next()
            .is_some_and(char::is_numeric)
}

/// [`build_match_key`] for a "heard as" phrase, which matches a number only as
/// it is written: "1,5" is not "15".
fn phrase_key(word: &str) -> String {
    word.char_indices()
        .filter(|&(at, c)| c.is_alphanumeric() || in_number(word, at, c))
        .flat_map(|(_, c)| c.to_lowercase())
        .collect()
}

/// The numbers of `words` as they are written, a space after each: "B12" has
/// one, "B1 2" has two. Two texts with different numbers are never a near miss
/// of each other.
fn numbers_in<'a>(words: impl IntoIterator<Item = &'a str>) -> String {
    let mut numbers = String::new();
    for word in words {
        let mut inside = false;
        for (at, c) in word.char_indices() {
            let digit = c.is_numeric() || in_number(word, at, c);
            if digit {
                numbers.push(c);
            } else if inside {
                numbers.push(' ');
            }
            inside = digit;
        }
        if inside {
            numbers.push(' ');
        }
    }
    numbers
}

/// Whether two texts that share a match key have the same numbers, going by
/// what stands between their digits: a space can be a hyphen in one ("10 4",
/// "10-4") and nothing in the other ("1 2 3", "123"), but "10-4" is not "104".
fn same_numbers(a: &[&str], b: &[&str]) -> bool {
    #[derive(Clone, Copy, PartialEq)]
    enum Gap {
        None,
        Space,
        Mark,
    }
    let digits = |words: &[&str]| {
        let mut out: Vec<(Gap, char)> = Vec::new();
        let mut gap = Gap::None;
        for word in words {
            for (at, c) in word.char_indices() {
                if c.is_numeric() || in_number(word, at, c) {
                    out.push((gap, c));
                    gap = Gap::None;
                } else {
                    gap = Gap::Mark;
                }
            }
            if gap == Gap::None {
                gap = Gap::Space;
            }
        }
        // What is ahead of the first one parts nothing.
        if let Some(first) = out.first_mut() {
            first.0 = Gap::None;
        }
        out
    };
    let (a, b) = (digits(a), digits(b));
    a.len() == b.len()
        && a.iter().zip(&b).all(|((gap, c), (other, d))| {
            c == d
                && !matches!(
                    (gap, other),
                    (Gap::None, Gap::Mark) | (Gap::Mark, Gap::None)
                )
        })
}

/// Whether `group`, more words than `term` has, only looks like it in pieces:
/// ordinary little words that follow each other in any sentence ("is a" for
/// "Isa"), or two words that make another ordinary one ("every one"). A term
/// written with a capital or a digit inside ("GoPro") is made of such pieces.
fn joins_ordinary_words(group: &[&str], key: &str, term: &str) -> bool {
    if group.len() <= term.split_whitespace().count() {
        return false;
    }
    let inside = term.chars().skip(1);
    let mixed = term.chars().any(char::is_lowercase) && inside.clone().any(char::is_uppercase);
    if mixed || inside.clone().any(char::is_numeric) {
        return false;
    }
    let keys: Vec<String> = group.iter().map(|word| build_match_key(word)).collect();
    // Letters said one by one: "u s b".
    if keys.iter().all(|key| key.chars().count() == 1) {
        return false;
    }
    let little = |key: &String| {
        matches!(key.as_str(), "a" | "i" | "the" | "and" | "for")
            || (key.chars().count() == 2 && is_common_key(key))
    };
    is_common_key(key) || keys.iter().any(little)
}

struct CustomWordMatchKey {
    word_index: usize,
    key: String,
    /// The word's [`numbers_in`].
    numbers: String,
}

fn build_custom_word_match_keys(word: &str, word_index: usize) -> Vec<CustomWordMatchKey> {
    let primary_key = build_match_key(word);
    let numbers = numbers_in(word.split_whitespace());
    let mut keys = Vec::with_capacity(2);

    // The fallback matcher is intentionally limited to ASCII terms. Its
    // whitespace tokenization and Soundex scoring are not suitable for CJK
    // scripts. Unicode custom words remain available to models that accept
    // them as native decode prompts; they are simply skipped by this fallback.
    if is_supported_fuzzy_key(&primary_key) {
        keys.push(CustomWordMatchKey {
            word_index,
            key: primary_key.clone(),
            numbers: numbers.clone(),
        });
    }

    if word.contains('&') {
        let expanded_key = build_match_key(&word.replace('&', " and "));
        if is_supported_fuzzy_key(&expanded_key) && expanded_key != primary_key {
            keys.push(CustomWordMatchKey {
                word_index,
                key: expanded_key,
                numbers,
            });
        }
    }

    keys
}

fn is_supported_fuzzy_key(key: &str) -> bool {
    !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric())
}

fn supports_soundex(key: &str) -> bool {
    !key.is_empty() && key.chars().all(|c| c.is_ascii_alphabetic())
}

/// Finds the best matching custom word for a candidate string
///
/// Uses Levenshtein distance and Soundex phonetic matching to find
/// the best match above the given threshold.
///
/// # Arguments
/// * `candidate` - The cleaned/lowercased candidate string to match
/// * `custom_words` - Original custom words (for returning the replacement)
/// * `custom_word_match_keys` - Normalized custom-word keys for comparison
/// * `threshold` - Maximum similarity score to accept
///
/// # Returns
/// The best matching custom word and its score, if any match was found
fn find_best_match<'a>(
    candidate: &str,
    custom_words: &'a [String],
    custom_word_match_keys: &[CustomWordMatchKey],
    threshold: f64,
) -> Option<(&'a String, f64)> {
    find_best_match_key(candidate, None, custom_word_match_keys, threshold)
        .map(|(at, score)| (&custom_words[custom_word_match_keys[at].word_index], score))
}

/// The scoring behind [`find_best_match`]: the position in
/// `custom_word_match_keys` of the closest key, and its score. On a tie the
/// earlier key wins. A key must hold `numbers` when they are given.
fn find_best_match_key(
    candidate: &str,
    numbers: Option<&str>,
    custom_word_match_keys: &[CustomWordMatchKey],
    threshold: f64,
) -> Option<(usize, f64)> {
    if !is_supported_fuzzy_key(candidate) || candidate.chars().count() > 50 {
        return None;
    }

    let mut best_match: Option<usize> = None;
    let mut best_score = f64::MAX;

    for (at, custom_word_key) in custom_word_match_keys.iter().enumerate() {
        if numbers.is_some_and(|numbers| numbers != custom_word_key.numbers) {
            continue;
        }
        // Skip if lengths are too different (optimization + prevents over-matching)
        // Use percentage-based check: max 25% length difference (prevents n-grams from
        // matching significantly shorter custom words, e.g., "githubapi" vs "github")
        let candidate_len = candidate.chars().count();
        let custom_word_len = custom_word_key.key.chars().count();
        let len_diff = candidate_len.abs_diff(custom_word_len) as f64;
        let max_len = candidate_len.max(custom_word_len) as f64;
        let max_allowed_diff = (max_len * 0.25).max(2.0); // At least 2 chars difference allowed
        if len_diff > max_allowed_diff {
            continue;
        }

        // Calculate Levenshtein distance (normalized by length)
        let levenshtein_dist = levenshtein(candidate, &custom_word_key.key);
        let levenshtein_score = if max_len > 0.0 {
            levenshtein_dist as f64 / max_len
        } else {
            1.0
        };

        // Soundex is an English/ASCII phonetic algorithm. Numeric terms can
        // still use edit distance, but must not receive a phonetic boost.
        let phonetic_match = supports_soundex(candidate)
            && supports_soundex(&custom_word_key.key)
            && soundex(candidate, &custom_word_key.key);

        // Combine scores: favor phonetic matches, but also consider string similarity
        let combined_score = if phonetic_match {
            levenshtein_score * 0.3 // Give significant boost to phonetic matches
        } else {
            levenshtein_score
        };

        // Accept if the score is good enough (configurable threshold)
        if combined_score < threshold && combined_score < best_score {
            best_match = Some(at);
            best_score = combined_score;
        }
    }

    best_match.map(|at| (at, best_score))
}

/// Dictionary words that sound or look like `heard`, closest first, at most
/// `limit`. The same edit-distance and Soundex scoring the close-match pass
/// uses, without its everyday-word guard: these are offered as guesses for the
/// person to pick from, never applied.
pub fn close_dictionary_guesses(
    heard: &str,
    words: &[String],
    threshold: f64,
    limit: usize,
) -> Vec<String> {
    let candidate = build_match_key(heard);
    let mut scored: Vec<(f64, &String)> = Vec::new();
    for word in words {
        let keys = build_custom_word_match_keys(word, 0);
        if let Some((_, score)) =
            find_best_match(&candidate, std::slice::from_ref(word), &keys, threshold)
        {
            scored.push((score, word));
        }
    }
    scored.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    scored
        .into_iter()
        .take(limit)
        .map(|(_, word)| word.clone())
        .collect()
}

/// Words below this model confidence (the minimum token probability of the
/// word) count as "unsure" in `CloseMatchMode::WhenUnsure`. Calibrated with
/// the `dictionary_eval` example (see `examples/dictionary_eval.rs`): raise it
/// to catch more mishearings at the cost of more wrong swaps.
///
/// Measured on Parakeet TDT 0.6B v2 over synthetic speech (324 clips, three
/// voices): a mishearing keeps a high probability, 0.8 to 0.97, so 0.5 never
/// fires. 0.9 made every correct fix available with no wrong swap; 0.95 let in
/// the first wrong swap (a homophone heard at 0.95). Other model families
/// have not been calibrated.
pub const UNSURE_P: f32 = 0.9;

/// What kind of rewrite produced a [`WordChange`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    /// An exact "misheard as" phrase.
    Alias,
    /// A similar-sounding word swapped for a dictionary word.
    CloseMatch,
    /// The right word, rewritten in the dictionary's own spelling.
    Spelling,
    /// A name chosen over an everyday word by the words around it.
    Name,
    /// Everyday words the model joined, split apart. No dictionary word.
    Split,
    /// A swap learned from earlier edits and answers.
    Learned,
}

/// One word or phrase the dictionary rewrote.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct WordChange {
    /// What the model wrote, without surrounding punctuation.
    pub from: String,
    /// What it was rewritten to, without surrounding punctuation.
    pub to: String,
    pub kind: ChangeKind,
    /// Which whole-word occurrence of `to` in the transcription this is,
    /// counting from 0 and ignoring case. `None` when not known, as for
    /// entries saved without it.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub at: Option<u32>,
}

/// Whether `from` -> `to` is a swap the person undid. Case-insensitive.
fn is_blocked(blocked: &[BlockedSwap], from: &str, to: &str) -> bool {
    let from = from.trim().to_lowercase();
    let to = to.trim().to_lowercase();
    blocked
        .iter()
        .any(|b| b.heard.trim().to_lowercase() == from && b.word.trim().to_lowercase() == to)
}

/// Whether `key` (a match key) is an ordinary English word. Single letters
/// are spelled-out fragments ("Charge B", "R and D"), so they never count.
fn is_common_key(key: &str) -> bool {
    key.chars().count() > 1 && common_english_words().contains(key)
}

/// Whether a candidate phrase has punctuation closing a word before its last,
/// so a match would swallow across a clause boundary ("Charge B, che").
fn crosses_punctuation(group: &[&str]) -> bool {
    group[..group.len().saturating_sub(1)]
        .iter()
        .any(|word| !extract_punctuation(word).1.is_empty())
}

/// What of `group` a swap to `to` replaces, between the punctuation around it.
/// Marks that belong to the term (".NET", "C++") are part of the match.
fn matched_part<'a>(group: &[&'a str], to: &str) -> (&'a str, String, &'a str) {
    let (mut prefix, _) = extract_punctuation(group[0]);
    let (_, mut suffix) = extract_punctuation(group[group.len() - 1]);
    let mut from = phrase_text(group);
    let (lead, trail) = extract_punctuation(to);
    if let Some(around) = prefix.strip_suffix(lead).filter(|_| !lead.is_empty()) {
        prefix = around;
        from.insert_str(0, lead);
    }
    if let Some(around) = suffix.strip_prefix(trail).filter(|_| !trail.is_empty()) {
        suffix = around;
        from.push_str(trail);
    }
    (prefix, from, suffix)
}

/// The term in `terms` that `group` spells, going by its match key. "C++" and
/// "C#" share one: the term whose own marks are there comes first, and one that
/// would leave another term's marks behind ("C++#") is none. "AB" and "A/B"
/// share one too: the term written the same but for the case comes first. A
/// term with another number is none (see [`same_numbers`]).
fn term_for<'a>(group: &[&str], key: &str, terms: &[(&'a str, String)]) -> Option<&'a str> {
    let fits = |term: &str, k: &str| {
        k == key
            && same_numbers(group, &term.split_whitespace().collect::<Vec<_>>())
            && !joins_ordinary_words(group, key, term)
    };
    let written = |term: &str| {
        let (_, from, suffix) = matched_part(group, term);
        !suffix.starts_with(['+', '#']) && from.to_lowercase() == term.trim().to_lowercase()
    };
    let same = terms
        .iter()
        .find(|(term, k)| fits(term, k) && written(term));
    if let Some((term, _)) = same {
        return Some(term);
    }
    let mut found = None;
    for (term, _) in terms.iter().filter(|(term, k)| fits(term, k)) {
        let (_, from, suffix) = matched_part(group, term);
        if suffix.starts_with(['+', '#']) {
            continue;
        }
        let (lead, trail) = extract_punctuation(term);
        if from.starts_with(lead) && from.ends_with(trail) {
            return Some(term);
        }
        found = found.or(Some(*term));
    }
    found
}

/// Writes `to` in place of `group`, keeping the punctuation around the phrase,
/// and the change record when the words actually differ.
fn splice(group: &[&str], to: &str, kind: ChangeKind) -> (String, Option<WordChange>) {
    let (prefix, from, suffix) = matched_part(group, to);
    let change = (from != to).then(|| WordChange {
        from,
        to: to.to_string(),
        kind,
        at: None,
    });
    (format!("{prefix}{to}{suffix}"), change)
}

/// The text of `words` (whitespace-split words of one string) from the first
/// word's first letter to the last word's last letter.
fn phrase_text(words: &[&str]) -> String {
    let Some(first) = words.first() else {
        return String::new();
    };
    let Some(last) = words.last() else {
        return String::new();
    };
    let (prefix, _) = extract_punctuation(first);
    let (_, suffix) = extract_punctuation(last);
    let joined = words.join(" ");
    joined[prefix.len()..joined.len() - suffix.len()].to_string()
}

/// Splits a word at the first punctuation inside it that is not a hyphen or
/// an apostrophe: "kestral.md" is "kestral" and ".md", "example.com/x" is
/// "example" and ".com/x". A correction rewrites the first part and keeps the
/// rest, so a file name or an address keeps its extension. A word with no such
/// punctuation, or spelled out letter by letter ("U.S."), is all first part.
fn split_compound(word: &str) -> (&str, &str) {
    split_word(word, false)
}

/// [`split_compound`], where `whole_numbers` keeps "1,5" in one piece.
fn split_word(word: &str, whole_numbers: bool) -> (&str, &str) {
    if is_spelled_out(word) {
        return (word, "");
    }
    let mut seen_letter = false;
    for (index, c) in word.char_indices() {
        if c.is_alphanumeric() {
            seen_letter = true;
        } else if seen_letter
            && !matches!(c, '-' | '\'' | '\u{2019}')
            && !(whole_numbers && in_number(word, index, c))
            && word[index..].chars().any(char::is_alphanumeric)
        {
            return (&word[..index], &word[index..]);
        }
    }
    (word, "")
}

/// The ending of `term`'s last word: ".js" for "Paperplane.js".
fn ending(term: &str) -> &str {
    term.split_whitespace()
        .last()
        .map_or("", |w| split_compound(w).1)
}

/// The words of `full` as far as the ending `term` shares with the last one's
/// tail, and what follows it: "paperplane.js" and "/docs" of
/// "paperplane.js/docs" for "Paperplane.js". Writing the term for a word with
/// that ending must not add it again.
fn with_own_ending<'a>(
    full: &[&'a str],
    tails: &[&str],
    term: &str,
) -> Option<(Vec<&'a str>, &'a str)> {
    let own = ending(term);
    let tail = tails.last()?;
    let shared = tail.get(..own.len())?;
    let rest = &tail[own.len()..];
    if own.is_empty()
        || shared.to_lowercase() != own.to_lowercase()
        || rest.chars().next().is_some_and(char::is_alphanumeric)
    {
        return None;
    }
    let mut words = full.to_vec();
    let last = words.last_mut()?;
    let (kept, rest) = last.split_at(last.len() - rest.len());
    *last = kept;
    Some((words, rest))
}

/// Writes `to` for the phrase `full`, whose words are split into `words` and
/// `tails`. The last word's tail stays, unless it is part of `to`.
fn splice_compound(
    full: &[&str],
    words: &[&str],
    tails: &[&str],
    to: &str,
    kind: ChangeKind,
) -> (String, Option<WordChange>) {
    if let Some((group, rest)) = with_own_ending(full, tails, to) {
        let (spliced, change) = splice(&group, to, kind);
        return (spliced + rest, change);
    }
    let tail = tails.last().copied().unwrap_or("");
    let (spliced, change) = splice(words, to, kind);
    (spliced + tail, change)
}

/// The start of `after`, what follows a phrase, that tells one term from
/// another: "++" of "C++,".
fn term_marks(after: &str) -> &str {
    &after[..after.len() - after.trim_start_matches(['+', '#']).len()]
}

/// What the last of `words` ends in, or its tail when that is nothing.
fn after_phrase<'a>(words: &[&'a str], tails: &[&'a str]) -> &'a str {
    match words.last().map_or("", |word| extract_punctuation(word).1) {
        "" => tails.last().copied().unwrap_or(""),
        suffix => suffix,
    }
}

/// Whether [`splice_compound`] would leave the marks of another term behind
/// `to`: "C" is not the word in "C#".
fn leaves_other_marks(full: &[&str], words: &[&str], tails: &[&str], to: &str) -> bool {
    let rest = match with_own_ending(full, tails, to) {
        Some((_, rest)) => rest,
        None => match matched_part(words, to).2 {
            "" => tails.last().copied().unwrap_or(""),
            suffix => suffix,
        },
    };
    rest.starts_with(['+', '#'])
}

/// Whether the person undid the swap [`splice_compound`] would make here: it
/// is recorded with the last word's tail when `to` has it too.
fn compound_blocked(
    blocked: &[BlockedSwap],
    full: &[&str],
    words: &[&str],
    tails: &[&str],
    to: &str,
) -> bool {
    let undone = |group: &[&str]| is_blocked(blocked, &matched_part(group, to).1, to);
    undone(words) || with_own_ending(full, tails, to).is_some_and(|(group, _)| undone(&group))
}

/// `term`, which has an ending of its own, for the words of `group`: as the
/// dictionary has it when it has a capital ("README.md"), else in the case of
/// what was heard, all of it.
fn case_like(group: &[&str], term: &str) -> String {
    if term.chars().any(char::is_uppercase) {
        return term.to_string();
    }
    let letters: String = group
        .iter()
        .flat_map(|word| word.chars())
        .filter(|c| c.is_alphabetic())
        .collect();
    preserve_case_pattern(&letters, term)
}

/// Whether `word` is letters spelled out one by one with hyphens or periods
/// between them ("U-N-R-A-I-D", "U.S."). The person is spelling it, so the
/// dictionary never rewrites it.
fn is_spelled_out(word: &str) -> bool {
    let core = core_word(word);
    let mut letters = 0;
    for part in core.split(['-', '.']) {
        let mut chars = part.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) if c.is_alphabetic() => letters += 1,
            _ => return false,
        }
    }
    letters >= 2
}

/// Byte spans of the whitespace-separated words of `text`.
pub(crate) fn word_spans(text: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut start: Option<usize> = None;
    for (index, c) in text.char_indices() {
        if c.is_whitespace() {
            if let Some(s) = start.take() {
                spans.push((s, index));
            }
        } else if start.is_none() {
            start = Some(index);
        }
    }
    if let Some(s) = start {
        spans.push((s, text.len()));
    }
    spans
}

/// One phrase to catch: its word keys, the word to write, whether it must be
/// one hyphenated word, its rule, the words its sentence needs, whether the
/// phrase is itself spelled out letter by letter, the marks it ends in and the
/// phrase as it was typed.
type AliasEntry<'a> = (
    Vec<String>,
    &'a str,
    bool,
    AliasReplace,
    &'a [String],
    bool,
    &'a str,
    &'a str,
);

/// Whether the sentence holding word `at` has one of `phrases` in it, as
/// whole words ignoring case. A phrase in lowercase also counts in its plural
/// or singular ("token" finds "tokens"); a name is matched as written. A sentence ends after a word ending in ".",
/// "!" or "?" (a closing quote or bracket after it is fine).
fn sentence_has(words: &[&str], keys: &[String], at: usize, phrases: &[String]) -> bool {
    let ends = |w: &str| {
        w.trim_end_matches(['"', '\'', ')', ']', '\u{201d}', '\u{2019}'])
            .ends_with(['.', '!', '?'])
    };
    let start = (0..at).rev().find(|&k| ends(words[k])).map_or(0, |k| k + 1);
    let end = (at..words.len())
        .find(|&k| ends(words[k]))
        .map_or(words.len(), |k| k + 1);
    let sentence = &keys[start..end];
    phrases.iter().any(|phrase| {
        let want: Vec<String> = phrase
            .split_whitespace()
            .map(phrase_key)
            .filter(|k| !k.is_empty())
            .collect();
        let Some((last, rest)) = want.split_last() else {
            return false;
        };
        let plural = last.len() > 2 && !phrase.chars().any(char::is_uppercase);
        let same = |key: &String| {
            key == last
                || (plural
                    && (key.strip_suffix('s') == Some(last) || last.strip_suffix('s') == Some(key)))
        };
        sentence
            .windows(want.len())
            .any(|w| w[..rest.len()] == *rest && same(&w[rest.len()]))
    })
}

/// Rewrites exact "misheard as" phrases to their dictionary word.
///
/// Matching is case-insensitive and whole-word; a phrase of several words
/// matches only when the words are adjacent with no punctuation between them.
/// The longest phrase wins at each position. Punctuation around the match is
/// kept, and so is all whitespace in the text. The alias's `word` spelling is
/// authoritative: it is written as is when it has any capital letter,
/// otherwise it takes the case of what was heard (sentence start, all caps).
/// Pairs in `blocked` are skipped.
///
/// `unsure` has one flag per whitespace-separated word of `text`. An alias
/// phrase whose `replace_for()` is `WhenUnsure` matches only when `unsure` is
/// `Some` and every word of the matched group is flagged (a missing flag
/// counts as false). `Always` aliases ignore the flags.
///
/// An alias with `only_with` words matches only in a sentence that also has
/// one of them, as whole words ignoring case. For a `ByContext` alias that is
/// enough; without such words it needs the flags, like `WhenUnsure`.
pub fn apply_word_aliases(
    text: &str,
    aliases: &[WordAlias],
    blocked: &[BlockedSwap],
    unsure: Option<&[bool]>,
) -> (String, Vec<WordChange>) {
    let (text, made) = apply_word_aliases_placed(text, aliases, blocked, unsure);
    (text, made.into_iter().map(|(change, _)| change).collect())
}

/// [`apply_word_aliases`], with the byte of the new text each change's `to`
/// starts at.
pub fn apply_word_aliases_placed(
    text: &str,
    aliases: &[WordAlias],
    blocked: &[BlockedSwap],
    unsure: Option<&[bool]>,
) -> (String, Vec<(WordChange, usize)>) {
    // (heard keys, word, hyphenated), longest phrase first. A hyphen in the
    // heard phrase counts as a space, and a phrase of several words also
    // matches one hyphenated word ("post grass" matches "post-grass"), but
    // never an unhyphenated one, so "any one" leaves "anyone" alone.
    let mut entries: Vec<AliasEntry> = Vec::new();
    for alias in aliases {
        let word = alias.word.trim();
        if word.is_empty() {
            continue;
        }
        for heard in &alias.heard {
            let mode = alias.replace_for(heard);
            let keys = heard_keys(heard);
            let only = alias.only_with.as_slice();
            let spelled = is_spelled_out(heard);
            let marks = heard_marks(heard);
            if keys.len() > 1 {
                let joined = vec![keys.concat()];
                entries.push((joined, word, true, mode, only, spelled, marks, &**heard));
            }
            if !keys.is_empty() {
                entries.push((keys, word, false, mode, only, spelled, marks, &**heard));
            }
        }
    }
    if entries.is_empty() {
        return (text.to_string(), Vec::new());
    }
    entries.sort_by(|a, b| {
        let len = |e: &AliasEntry| e.0.iter().map(String::len).sum::<usize>();
        b.0.len().cmp(&a.0.len()).then(len(b).cmp(&len(a)))
    });

    let spans = word_spans(text);
    let full: Vec<&str> = spans.iter().map(|&(s, e)| &text[s..e]).collect();
    // A word is matched by its first part; the rest (".md") is written back.
    let (words, tails): (Vec<&str>, Vec<&str>) = full.iter().map(|w| split_word(w, true)).unzip();
    let keys: Vec<String> = words.iter().map(|w| phrase_key(w)).collect();

    let mut out = String::with_capacity(text.len());
    let mut changes = Vec::new();
    let mut copied = 0;
    let mut i = 0;
    while i < words.len() {
        // A dictionary word of several words, or with an ending of its own,
        // is there already: "paperplane" heard for "Project Paperplane.js" must
        // not be found inside it. A phrase that takes in all of it is still
        // rewritten.
        let there = aliases
            .iter()
            .map(|alias| alias.word.trim())
            .map(|word| (word, i + word.split_whitespace().count()))
            .filter(|&(_, end)| end <= full.len() && end > i)
            .filter(|&(_, end)| end - i > 1 || !tails[i].is_empty())
            .filter_map(|(word, end)| {
                let is_term = |group: &[&str]| {
                    let (_, from, _) = matched_part(group, word);
                    from.to_lowercase() == word.to_lowercase()
                };
                // With an ending that is not the term's: "Paper Plane.app".
                let mut plain = full[i..end].to_vec();
                plain[end - i - 1] = words[end - 1];
                let own = is_term(&full[i..end]);
                (own || (end - i > 1 && is_term(&plain))).then_some((end, own))
            })
            .max();

        let mut matched = None;
        for (heard, word, hyphenated, mode, only_with, spelled, marks, phrase) in &entries {
            let n = heard.len();
            if i + n > words.len() || keys[i..i + n] != heard[..] {
                continue;
            }
            if *hyphenated && !words[i].contains('-') {
                continue;
            }
            // Only the phrase's last word may run on into ".md" and the like.
            if tails[i..i + n - 1].iter().any(|t| !t.is_empty()) {
                continue;
            }
            // Spelled-out letters match only a phrase spelled out the same way.
            if !spelled && (i..i + n).any(|k| is_spelled_out(words[k])) {
                continue;
            }
            let group = &words[i..i + n];
            // No punctuation inside the phrase.
            let clean_inside = !crosses_punctuation(group)
                && group[1..]
                    .iter()
                    .all(|w| extract_punctuation(w).0.is_empty());
            if !clean_inside {
                continue;
            }
            // A hyphen parts numbers as a space does: "10-4" is not "104".
            if numbers_in(group.iter().copied()) != numbers_in([*phrase]) {
                continue;
            }
            // By context, a context word in the sentence stands in for doubt.
            let needs_doubt = match mode {
                AliasReplace::Always => false,
                AliasReplace::WhenUnsure => true,
                AliasReplace::ByContext => only_with.is_empty(),
            };
            if needs_doubt {
                let flagged = unsure.is_some_and(|flags| {
                    (i..i + n).all(|k| flags.get(k).copied().unwrap_or(false))
                });
                if !flagged {
                    continue;
                }
            }
            if !only_with.is_empty() && !sentence_has(&full, &keys, i, only_with) {
                continue;
            }
            let (whole, ends) = (&full[i..i + n], &tails[i..i + n]);
            if compound_blocked(blocked, whole, group, ends, word) {
                continue;
            }
            // "C++" is heard only where the text has it, and goes with its
            // marks. "C" is not heard in it.
            let left = leaves_other_marks(whole, group, ends, word);
            if marks.is_empty() {
                if left {
                    continue;
                }
            } else {
                let from = phrase_text(group);
                if term_marks(after_phrase(group, ends)) != *marks
                    || (left && is_blocked(blocked, &format!("{from}{marks}"), word))
                {
                    continue;
                }
            }
            matched = Some((n, *word, if left { *marks } else { "" }));
            break;
        }
        if let Some((end, own)) = there {
            let whole = matched.is_some_and(|(n, ..)| {
                i + n > end || (i + n == end && !(own && !tails[end - 1].is_empty()))
            });
            if !whole {
                i = end;
                continue;
            }
        }
        let Some((n, word, marks)) = matched else {
            i += 1;
            continue;
        };
        let written = if word.chars().any(char::is_uppercase) {
            word.to_string()
        } else {
            preserve_case_pattern(
                words[i].trim_start_matches(|c: char| !c.is_alphanumeric()),
                word,
            )
        };
        let range = i..i + n;
        let (mut spliced, mut change) = splice_compound(
            &full[range.clone()],
            &words[range.clone()],
            &tails[range],
            &written,
            ChangeKind::Alias,
        );
        if let Some(at) = spliced.find(&written).filter(|_| !marks.is_empty()) {
            let end = at + written.len();
            if spliced[end..].starts_with(marks) {
                spliced.replace_range(end..end + marks.len(), "");
                let from = change.map_or_else(|| written.clone(), |change| change.from);
                change = Some(WordChange {
                    from: from + marks,
                    to: written.clone(),
                    kind: ChangeKind::Alias,
                    at: None,
                });
            }
        }
        out.push_str(&text[copied..spans[i].0]);
        changes.extend(change.map(|change| {
            let start = out.len() + spliced.find(&change.to).unwrap_or(0);
            (change, start)
        }));
        out.push_str(&spliced);
        copied = spans[i + n - 1].1;
        i += n;
    }
    out.push_str(&text[copied..]);
    (out, changes)
}

/// Applies custom word corrections to transcribed text using fuzzy matching
///
/// This function corrects words in the input text by finding the best matches
/// from a list of custom words using a combination of:
/// - Levenshtein distance for string similarity
/// - Soundex phonetic matching for pronunciation similarity
/// - N-gram matching for multi-word speech artifacts (e.g., "Charge B" -> "ChargeBee")
///
/// # Arguments
/// * `text` - The input text to correct
/// * `custom_words` - List of custom words to match against
/// * `threshold` - Maximum similarity score to accept (0.0 = exact match, 1.0 = any match)
/// * `eligible` - One flag per whitespace-separated word of `text`; only
///   n-grams whose every word is flagged may be replaced. `None` allows all.
///   A missing flag counts as not eligible.
/// * `blocked` - Swaps the person undid; they are never made.
///
/// On a tie in score the earlier word in `custom_words` wins, so callers list
/// higher-priority words first and leave Low ones out
/// (`AppSettings::effective_dictionary`).
///
/// # Returns
/// The corrected text with custom words applied, and each change made. Text
/// with no change is returned untouched.
pub fn apply_custom_words(
    text: &str,
    custom_words: &[String],
    threshold: f64,
    eligible: Option<&[bool]>,
    blocked: &[BlockedSwap],
) -> (String, Vec<WordChange>) {
    apply_close_matches(text, custom_words, &[], threshold, eligible, blocked)
}

/// The fewest letters and digits a "heard as" phrase needs to take part in
/// close matching. Shorter phrases ("pi", "ai") are too easy to hit by chance.
const MIN_HEARD_KEY_LEN: usize = 4;

/// [`apply_custom_words`] that also compares every candidate against the
/// "heard as" phrases of `heard` (the alias entries), writing the entry's word
/// on a match. So an entry "Moss Code" heard as "moth code" also fixes
/// "moth-coat".
///
/// A phrase is compared the way a word is: letters and digits only, so a
/// hyphenated word counts as its parts run together. The same threshold,
/// eligibility, blocked swaps, edge-word check and everyday-word guard apply.
/// A candidate whose words are exactly a heard phrase is left to the alias
/// pass, which has its own rules for when it may rewrite it; the same letters
/// run together ("postgress" for "post gress") are still matched here. A word in `custom_words` wins
/// a tie with a heard phrase, and earlier entries win ties among phrases, so
/// callers list higher priorities first.
pub fn apply_close_matches(
    text: &str,
    custom_words: &[String],
    heard: &[WordAlias],
    threshold: f64,
    eligible: Option<&[bool]>,
    blocked: &[BlockedSwap],
) -> (String, Vec<WordChange>) {
    // Each heard phrase word by word ("post gress" is "post gress", not
    // "postgress"): a candidate with exactly these words is the alias pass's.
    let heard_phrases: std::collections::HashSet<String> = heard
        .iter()
        .flat_map(|alias| alias.heard.iter())
        .map(|phrase| word_keys(phrase.split_whitespace()))
        .collect();
    // Where each match key writes: the dictionary words first, then the word
    // of each heard-as entry.
    let mut targets: Vec<&str> = custom_words.iter().map(String::as_str).collect();
    let mut custom_word_match_keys: Vec<CustomWordMatchKey> = custom_words
        .iter()
        .enumerate()
        .flat_map(|(index, word)| build_custom_word_match_keys(word, index))
        .collect();
    for alias in heard {
        let word = alias.word.trim();
        if word.is_empty() {
            continue;
        }
        let own_key = build_match_key(word);
        let at = targets.len();
        targets.push(word);
        for phrase in &alias.heard {
            // One that needs its marks ("Notepad++") is only ever written in
            // full; without them it is another word.
            if !heard_marks(phrase).is_empty() {
                continue;
            }
            for key in build_custom_word_match_keys(phrase, at) {
                if key.key.chars().count() >= MIN_HEARD_KEY_LEN && key.key != own_key {
                    custom_word_match_keys.push(key);
                }
            }
        }
    }
    if custom_word_match_keys.is_empty() {
        return (text.to_string(), Vec::new());
    }

    let terms: Vec<(&str, String)> = custom_words
        .iter()
        .map(|w| (w.as_str(), build_match_key(w)))
        .collect();
    let longest = custom_words
        .iter()
        .map(|w| w.split_whitespace().count())
        .max()
        .unwrap_or(0);
    let full: Vec<&str> = text.split_whitespace().collect();
    // A word is matched by its first part; the rest (".md") is written back.
    let (words, tails): (Vec<&str>, Vec<&str>) = full.iter().map(|w| split_word(w, true)).unzip();
    // Spelled-out letters ("K-E-S-T-R-A-L") are never a near miss.
    let is_eligible = |index: usize| {
        eligible.is_none_or(|e| e.get(index).copied().unwrap_or(false))
            && !is_spelled_out(words[index])
    };
    let mut result = Vec::new();
    let mut changes = Vec::new();
    let mut i = 0;

    while i < words.len() {
        // A term that holds its own ending ("notes.js") is there already; its
        // first part alone would only look like a near miss.
        let there = (i + 1..=words.len().min(i + longest))
            .rev()
            .find_map(|end| {
                let group = &full[i..end];
                let whole =
                    tails[i..end].iter().any(|t| !t.is_empty()) && !crosses_punctuation(group);
                let term = whole.then(|| term_for(group, &build_ngram(group), &terms));
                Some((end, term.flatten()?))
            });
        if let Some((end, term)) = there {
            let group = &full[i..end];
            let written = case_like(group, term);
            let (_, from, _) = matched_part(group, term);
            if from.to_lowercase() == term.to_lowercase()
                && (i..end).all(is_eligible)
                && !is_blocked(blocked, &from, term)
            {
                let (spliced, change) = splice(group, &written, ChangeKind::Spelling);
                changes.extend(change);
                result.push(spliced);
            } else {
                result.extend(group.iter().map(|w| w.to_string()));
            }
            i = end;
            continue;
        }

        // (words in the phrase, match key position, score)
        let mut best_match: Option<(usize, usize, f64)> = None;

        // Consider n-grams up to three words and choose the closest match. A
        // longest-first match can consume a following ordinary word when both
        // candidates happen to share a Soundex code (for example,
        // "Charge B, che" matching "ChargeBee").
        for n in (1..=3).rev() {
            if i + n > words.len() {
                continue;
            }
            if !(i..i + n).all(is_eligible) {
                continue;
            }

            let ngram_words = &words[i..i + n];
            // Do not consume across a punctuation boundary. In
            // "Charge B, che", the comma closes the candidate at "B,", and
            // in "notes.md file" the ".md".
            if crosses_punctuation(ngram_words) || tails[i..i + n - 1].iter().any(|t| !t.is_empty())
            {
                continue;
            }
            let ngram = build_ngram(ngram_words);
            let numbers = numbers_in(ngram_words.iter().copied());

            if let Some((at, score)) =
                find_best_match_key(&ngram, Some(&numbers), &custom_word_match_keys, threshold)
            {
                let key = &custom_word_match_keys[at];
                if n > 1 {
                    // A heard phrase is checked as the phrase it is, a word
                    // as the word.
                    let term = if key.word_index < custom_words.len() {
                        targets[key.word_index]
                    } else {
                        key.key.as_str()
                    };
                    if edge_word_outside_term(ngram_words, term) {
                        continue;
                    }
                }
                let is_better = best_match
                    .as_ref()
                    .is_none_or(|(_, _, best_score)| score < *best_score);
                if is_better {
                    best_match = Some((n, at, score));
                }
            }
        }

        if let Some((n, at, _)) = best_match {
            let ngram_words = &words[i..i + n];
            let key = &custom_word_match_keys[at];
            let from_heard = key.word_index >= custom_words.len();
            // "C++" and "C#" share a key, so the marks that are there choose.
            let chosen = if !from_heard && key.key == build_match_key(targets[key.word_index]) {
                term_for(ngram_words, &key.key, &terms)
            } else {
                Some(targets[key.word_index])
            };
            let Some(replacement) = chosen else {
                result.push(full[i].to_string());
                i += 1;
                continue;
            };

            // Ordinary words ("grease", "stand", "cloud") are not misheard
            // terms. Refuse to swap them unless they already spell the term.
            // A candidate that is exactly a heard phrase is the alias pass's.
            let ngram = build_ngram(ngram_words);
            let already_term = !from_heard && ngram == build_match_key(replacement);
            let is_heard_phrase =
                from_heard && heard_phrases.contains(&word_keys(ngram_words.iter().copied()));
            // Single letters are spelled-out fragments ("Charge B", "R and D"),
            // not ordinary words, so they never count as common.
            let all_common = ngram_words
                .iter()
                .all(|w| is_common_key(&build_match_key(w)));
            // A near miss of a heard phrase made only of everyday words ("graph
            // on a" for "graph fauna") is ordinary speech; here "a" and "I"
            // count as words.
            let everyday_heard = from_heard
                && ngram_words.iter().all(|w| {
                    let key = build_match_key(w);
                    is_common_key(&key) || key == "a" || key == "i"
                });
            // A word that already holds the term's letters ("PostgreSQLServer")
            // is the term and more; a heard phrase would drop the rest.
            let holds_term = from_heard && ngram.contains(&build_match_key(replacement));
            let range = i..i + n;
            let (whole, ends) = (&full[range.clone()], &tails[range]);
            let undone = compound_blocked(blocked, whole, ngram_words, ends, replacement);
            // So would a term with marks of its own ("C++" in "C++/CLI").
            let marked = from_heard || replacement.ends_with(['+', '#']);
            let other_term = marked && leaves_other_marks(whole, ngram_words, ends, replacement);
            if (!already_term && all_common)
                || is_heard_phrase
                || everyday_heard
                || holds_term
                || undone
                || other_term
            {
                result.push(full[i].to_string());
                i += 1;
                continue;
            }

            // Preserve case from first word.
            let corrected = if ending(replacement).is_empty() {
                preserve_case_pattern(ngram_words[0], replacement)
            } else {
                case_like(ngram_words, replacement)
            };
            let kind = if already_term {
                ChangeKind::Spelling
            } else {
                ChangeKind::CloseMatch
            };
            let (spliced, change) = splice_compound(
                &full[i..i + n],
                ngram_words,
                &tails[i..i + n],
                &corrected,
                kind,
            );
            changes.extend(change);
            result.push(spliced);
            i += n;
        } else {
            result.push(full[i].to_string());
            i += 1;
        }
    }

    if changes.is_empty() {
        return (text.to_string(), changes);
    }
    (result.join(" "), changes)
}

/// What [`apply_names_by_context`] decided.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NameContext {
    /// The text with the names the context chose written in.
    pub text: String,
    /// Every word it rewrote.
    pub changes: Vec<WordChange>,
    /// One flag per whitespace-separated word of the text: the words around it
    /// say it is the everyday word, so the close-match pass must not turn it
    /// into a name.
    pub keep: Vec<bool>,
}

/// Words before a name-like word that make it the everyday word ("the
/// college"). Without a part-of-speech tagger these lists are all there is:
/// "followed by a noun" cannot be told, so only what comes before counts here.
const NAME_DETERMINERS: &[&str] = &[
    "the", "a", "an", "this", "that", "these", "those", "some", "any", "every", "no", "his", "her",
    "our", "their", "your", "my",
];

/// Prepositions before the everyday word ("in college", "from college").
const NAME_PREPOSITIONS: &[&str] = &["in", "at", "from", "into", "of"];

/// Verbs of going: "went to college".
const NAME_GO_VERBS: &[&str] = &["go", "goes", "went", "going", "gone"];

/// A word before a name that makes it a person, twice as strong as the rest.
const NAME_BEFORE_STRONG: &[&str] = &["friend", "buddy", "brother", "sister", "cousin", "named"];

/// A word before a name that leans toward a person.
/// "with" is left out: "with grace", "with will".
const NAME_BEFORE_WEAK: &[&str] = &["texted", "told", "asked", "call", "called", "met"];

/// A word after a name that makes it a person: "Will said".
const NAME_AFTER_STRONG: &[&str] = &["said", "says", "texted", "told", "asked"];

/// A name the context pass can choose: one word of at least three plain
/// letters, a capital first and lowercase after ("Will", "Gollege").
fn is_context_name(word: &str) -> bool {
    let mut chars = word.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    word.chars().count() >= 3 && first.is_ascii_uppercase() && chars.all(|c| c.is_ascii_lowercase())
}

/// Whether a word ends in a mark that closes a clause or sentence.
fn closes_with_mark(word: &str) -> bool {
    word.chars()
        .next_back()
        .is_some_and(|c| !c.is_alphanumeric() && c != '\'' && c != '\u{2019}')
}

/// Whether a word ends a sentence.
fn ends_with_sentence_mark(word: &str) -> bool {
    word.ends_with(['.', '?', '!'])
}

/// The lowercase word `back` places before word `i`, or "" when there is none
/// or a mark sits between it and the word after it.
fn word_before(words: &[&str], i: usize, back: usize) -> String {
    let mut at = i;
    for _ in 0..back {
        if at == 0 || closes_with_mark(words[at - 1]) {
            return String::new();
        }
        at -= 1;
    }
    lower_word(words[at])
}

/// How strongly the words around word `i` say it is a person (first) and an
/// everyday word (second). A verb after it ("College is expensive") and a
/// trailing "'s" ("college's tuition") are not cues: things are subjects and
/// own things as often as people do.
fn name_context_scores(words: &[&str], i: usize) -> (u32, u32) {
    let before1 = word_before(words, i, 1);
    let before2 = word_before(words, i, 2);
    let next1 = if i + 1 < words.len() && !closes_with_mark(words[i]) {
        lower_word(words[i + 1])
    } else {
        String::new()
    };
    let next2 = if !next1.is_empty() && i + 2 < words.len() {
        lower_word(words[i + 2])
    } else {
        String::new()
    };
    let mut person = 0;
    if NAME_BEFORE_STRONG.contains(&before1.as_str()) {
        person += 2;
    } else if NAME_BEFORE_WEAK.contains(&before1.as_str()) {
        person += 1;
    }
    if (before2 == "name" && before1 == "is") || (before2 == "me" && before1 == "and") {
        person += 2;
    }
    // "hey Will" at the start of a sentence.
    if before1 == "hey" && (i < 2 || ends_with_sentence_mark(words[i - 2])) {
        person += 2;
    }
    if NAME_AFTER_STRONG.contains(&next1.as_str()) || (next1 == "is" && next2 == "coming") {
        person += 2;
    } else if next1 == "and" && next2 == "i" {
        person += 1;
    }
    // The speech model capitalized it in the middle of a sentence.
    if core_word(words[i])
        .chars()
        .next()
        .is_some_and(char::is_uppercase)
        && i > 0
        && !ends_with_sentence_mark(words[i - 1])
    {
        person += 1;
    }

    let mut word = 0;
    if NAME_DETERMINERS.contains(&before1.as_str()) {
        word += 2;
    }
    if before1 == "to" && NAME_GO_VERBS.contains(&before2.as_str()) {
        word += 2;
    }
    if before1 == "community" {
        word += 2;
    } else if NAME_PREPOSITIONS.contains(&before1.as_str()) {
        word += 1;
    }
    (person, word)
}

/// Chooses between one of the person's names and the everyday English word it
/// sounds like, from the words around it ("my friend college is coming" is
/// Gollege, "went to college" is college).
///
/// At each word that is an ordinary English word and is, or sounds like (the
/// close-match test at `threshold`), a name in `custom_words` (one word, a
/// capital then lowercase), the cues before and after it are scored. More
/// person than word writes the name, whatever the model was sure of. More word
/// than person keeps the word and flags it in `keep`, so the close-match pass
/// leaves it, but only when the name is spelled differently: a dictionary word
/// with the word's own letters ("Slack", "Email") is how the person spells that
/// word, and product names follow "the" as often as not. A tie changes nothing. The cues are fixed lists, English only;
/// see `name_context_scores`. Swaps in `blocked` are skipped.
pub fn apply_names_by_context(
    text: &str,
    custom_words: &[String],
    threshold: f64,
    blocked: &[BlockedSwap],
) -> NameContext {
    let spans = word_spans(text);
    let words: Vec<&str> = spans.iter().map(|&(s, e)| &text[s..e]).collect();
    let mut keep = vec![false; words.len()];
    let names: Vec<&str> = custom_words
        .iter()
        .map(String::as_str)
        .filter(|w| is_context_name(w))
        .collect();
    if names.is_empty() {
        return NameContext {
            text: text.to_string(),
            changes: Vec::new(),
            keep,
        };
    }
    let name_keys: Vec<CustomWordMatchKey> = names
        .iter()
        .enumerate()
        .flat_map(|(at, name)| build_custom_word_match_keys(name, at))
        .collect();

    let mut out = String::with_capacity(text.len());
    let mut changes = Vec::new();
    let mut copied = 0;
    for (i, word) in words.iter().enumerate() {
        let heard = lower_word(word);
        let (core, possessive) = match heard.strip_suffix("'s") {
            Some(stem) => (stem.to_string(), true),
            None => (heard.clone(), false),
        };
        if core.chars().count() < 3
            || !core.chars().all(|c| c.is_ascii_lowercase())
            || !is_listed_english_word(&core)
        {
            continue;
        }
        let found = name_keys
            .iter()
            .position(|k| k.key == core)
            .map(|at| (at, 0.0))
            .or_else(|| find_best_match_key(&core, None, &name_keys, threshold));
        let Some((at, _)) = found else {
            continue;
        };
        let name = names[name_keys[at].word_index];
        let (person, everyday) = name_context_scores(&words, i);
        if everyday > person {
            keep[i] = core != name.to_lowercase();
            continue;
        }
        if person <= everyday || is_blocked(blocked, &core, name) {
            continue;
        }
        let tail = match (possessive, word.contains('\u{2019}')) {
            (false, _) => "",
            (true, false) => "'s",
            (true, true) => "\u{2019}s",
        };
        let (spliced, change) =
            splice(&words[i..i + 1], &format!("{name}{tail}"), ChangeKind::Name);
        // Undoing "Gollege's" stores the pair with its ending.
        if change
            .as_ref()
            .is_none_or(|c| is_blocked(blocked, &c.from, &c.to))
        {
            continue;
        }
        changes.extend(change);
        out.push_str(&text[copied..spans[i].0]);
        out.push_str(&spliced);
        copied = spans[i].1;
    }
    if changes.is_empty() {
        return NameContext {
            text: text.to_string(),
            changes,
            keep,
        };
    }
    out.push_str(&text[copied..]);
    NameContext {
        text: out,
        changes,
        keep,
    }
}

/// Writes each custom word in its own spelling wherever the text already
/// holds its letters and digits, whatever the model was sure of: "night owl
/// labs" and "nightowl labs" both become "Night Owl Labs". The match is exact
/// (case, spaces and hyphens ignored), longest phrase first.
///
/// A single ordinary English word ("signal") is left alone unless the term
/// itself has an internal capital or a later digit ("iPhone"). Swaps the
/// person undid are skipped. Text with no change is returned untouched.
pub fn apply_term_spelling(
    text: &str,
    custom_words: &[String],
    blocked: &[BlockedSwap],
) -> (String, Vec<WordChange>) {
    let terms: Vec<(&str, String)> = custom_words
        .iter()
        .map(|w| (w.trim(), build_match_key(w)))
        .filter(|(w, key)| !w.is_empty() && !key.is_empty())
        .collect();
    if terms.is_empty() {
        return (text.to_string(), Vec::new());
    }

    let words: Vec<&str> = text.split_whitespace().collect();
    let mut result: Vec<String> = Vec::with_capacity(words.len());
    let mut changes = Vec::new();
    let mut i = 0;

    while i < words.len() {
        let mut matched = false;
        for n in (1..=LONGEST_TERM).rev() {
            if i + n > words.len() {
                continue;
            }
            let ngram_words = &words[i..i + n];
            // Never join words across a punctuation boundary.
            if crosses_punctuation(ngram_words) {
                continue;
            }
            let key = build_ngram(ngram_words);
            if key.is_empty() {
                continue;
            }
            let Some(term) = term_for(ngram_words, &key, &terms) else {
                continue;
            };
            if n == 1 && is_common_key(&key) {
                let distinctive = term
                    .chars()
                    .skip(1)
                    .any(|c| c.is_uppercase() || c.is_ascii_digit());
                if !distinctive {
                    continue;
                }
            }
            let (_, from, _) = matched_part(ngram_words, term);
            if is_blocked(blocked, &from, term) {
                continue;
            }
            let (spliced, change) = splice(ngram_words, term, ChangeKind::Spelling);
            changes.extend(change);
            result.push(spliced);
            i += n;
            matched = true;
            break;
        }
        if !matched {
            result.push(words[i].to_string());
            i += 1;
        }
    }

    if changes.is_empty() {
        return (text.to_string(), changes);
    }
    (result.join(" "), changes)
}

/// The most words tried as one term.
const LONGEST_TERM: usize = 4;

/// Everyday CamelCase brand names whose parts are both common words, so the
/// merge splitter leaves them alone. Sorted, for binary search.
const CAMEL_CASE_BRANDS: &[&str] = &[
    "AirDrop",
    "AirPlay",
    "AirPods",
    "AirTag",
    "AppleCare",
    "BestBuy",
    "BitLocker",
    "BlackBerry",
    "BlueTooth",
    "CarPlay",
    "CodePen",
    "DevOps",
    "DoorDash",
    "DreamWorks",
    "FaceTime",
    "FedEx",
    "FireWire",
    "FootLocker",
    "GameCube",
    "GitHub",
    "GitLab",
    "GoPro",
    "HomeDepot",
    "HomeKit",
    "HomePod",
    "HubSpot",
    "JavaScript",
    "JetBlue",
    "KeyNote",
    "KitchenAid",
    "LastPass",
    "LinkedIn",
    "LiveJournal",
    "LiveNation",
    "MacBook",
    "MasterCard",
    "MoneyGram",
    "MySpace",
    "NetSuite",
    "OneDrive",
    "OneNote",
    "OnePlus",
    "PayPal",
    "PlayStation",
    "PowerPoint",
    "PowerShell",
    "ProtonMail",
    "SeaWorld",
    "SharePoint",
    "SkyDrive",
    "SnapChat",
    "SoundBar",
    "SoundCloud",
    "SouthWest",
    "SpongeBob",
    "StackOverflow",
    "StarCraft",
    "TeamViewer",
    "TypeScript",
    "WalMart",
    "WarCraft",
    "WebEx",
    "WebKit",
    "WestLaw",
    "WhatsApp",
    "WordPress",
    "YouTube",
];

static MERGED_WORD: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^[A-Z][a-z]+(?:[A-Z][a-z]+)+$").expect("valid regex"));

/// Splits two or more everyday words the model glued together with an
/// interior capital ("BookRed" becomes "Book Red"). Only a token of the shape
/// `Word` + `Word`... in plain ASCII letters is considered, every part must be
/// a common English word of two letters or more, and the whole must not be
/// one. Dictionary words (`keep`), a built-in list of brand names, and swaps
/// the person undid are left alone. Text with no change is returned untouched.
pub fn split_merged_words(
    text: &str,
    keep: &[String],
    blocked: &[BlockedSwap],
) -> (String, Vec<WordChange>) {
    let common = common_english_words();
    let keep_keys: HashSet<String> = keep
        .iter()
        .map(|w| build_match_key(w))
        .filter(|k| !k.is_empty())
        .collect();
    let mut changes = Vec::new();
    let result: Vec<String> = text
        .split_whitespace()
        .map(|word| {
            let (prefix, suffix) = extract_punctuation(word);
            let core = &word[prefix.len()..word.len() - suffix.len()];
            if !MERGED_WORD.is_match(core)
                || common.contains(core.to_lowercase().as_str())
                || keep_keys.contains(&build_match_key(core))
                || CAMEL_CASE_BRANDS.binary_search(&core).is_ok()
            {
                return word.to_string();
            }
            let mut parts: Vec<&str> = Vec::new();
            let mut start = 0;
            for (i, c) in core.char_indices().skip(1) {
                if c.is_ascii_uppercase() {
                    parts.push(&core[start..i]);
                    start = i;
                }
            }
            parts.push(&core[start..]);
            if parts
                .iter()
                .any(|p| p.len() < 2 || !common.contains(p.to_lowercase().as_str()))
            {
                return word.to_string();
            }
            let split = parts.join(" ");
            if is_blocked(blocked, core, &split) {
                return word.to_string();
            }
            changes.push(WordChange {
                from: core.to_string(),
                to: split.clone(),
                kind: ChangeKind::Split,
                at: None,
            });
            format!("{prefix}{split}{suffix}")
        })
        .collect();
    if changes.is_empty() {
        return (text.to_string(), changes);
    }
    (result.join(" "), changes)
}

/// How sure the model was of one word it wrote.
#[derive(Clone, Debug, PartialEq)]
pub struct WordConfidence {
    /// Lowercase letters and digits of the word.
    pub key: String,
    /// The lowest token probability in the word; NaN when the model gave none.
    pub p: f32,
}

/// The confidence of each word a transcript holds: the lowest token
/// probability over the word's tokens, NaN if any token has none. Uses the
/// word rows when there are any, else groups tokens by their word index.
/// Empty when the model returned neither.
pub fn word_confidences(words: &[Word], tokens: &[Token]) -> Vec<WordConfidence> {
    let lowest = |toks: &[Token]| -> f32 {
        if toks.is_empty() || toks.iter().any(|t| t.p.is_nan()) {
            f32::NAN
        } else {
            toks.iter().map(|t| t.p).fold(f32::INFINITY, f32::min)
        }
    };
    let mut out = Vec::new();
    if !words.is_empty() {
        for word in words {
            let key = build_match_key(&word.text);
            if key.is_empty() {
                continue;
            }
            let first = usize::try_from(word.first_token).ok();
            let count = usize::try_from(word.n_tokens).ok();
            let toks = match (first, count) {
                (Some(f), Some(c)) => tokens.get(f..f.saturating_add(c)).unwrap_or(&[]),
                _ => &[],
            };
            out.push(WordConfidence {
                key,
                p: lowest(toks),
            });
        }
        return out;
    }
    let mut start = 0;
    while start < tokens.len() {
        let index = tokens[start].word_index;
        let mut end = start + 1;
        while end < tokens.len() && tokens[end].word_index == index && index >= 0 {
            end += 1;
        }
        let group = &tokens[start..end];
        let key = build_match_key(&group.iter().map(|t| t.text.as_str()).collect::<String>());
        if !key.is_empty() {
            out.push(WordConfidence {
                key,
                p: lowest(group),
            });
        }
        start = end;
    }
    out
}

/// Pairs each whitespace-separated word of the text with the model's
/// confidence for it, in order. A word with no clear counterpart (the text was
/// rewritten, the key differs, nothing was returned) is `None`, as is a word
/// the model gave no probability for. Never guesses across a mismatch: a word
/// finds its match within the next few confidence rows or stays unknown.
pub fn align_confidences(words: &[&str], confidences: &[WordConfidence]) -> Vec<Option<f32>> {
    align_confidence_rows(words, confidences)
        .into_iter()
        .map(|row| {
            row.and_then(|r| {
                let p = confidences[r].p;
                (!p.is_nan()).then_some(p)
            })
        })
        .collect()
}

/// [`align_confidences`] but giving the index of the matched confidence row
/// (whether or not it holds a probability), so a caller can reach what else
/// the row stands for, such as the word's timing.
pub fn align_confidence_rows(words: &[&str], confidences: &[WordConfidence]) -> Vec<Option<usize>> {
    const LOOKAHEAD: usize = 3;
    let mut next = 0;
    words
        .iter()
        .map(|word| {
            let key = build_match_key(word);
            if key.is_empty() {
                return None;
            }
            let window = confidences.get(next..).unwrap_or(&[]);
            let found = window.iter().take(LOOKAHEAD + 1).position(|c| c.key == key);
            found.map(|offset| {
                let row = next + offset;
                next = row + 1;
                row
            })
        })
        .collect()
}

/// Which whitespace-separated words of `text` the fuzzy pass may replace in
/// `CloseMatchMode::WhenUnsure`: words the model was unsure of (below
/// [`UNSURE_P`]); and words with no known confidence only when the model was
/// not handed the dictionary (`vocabulary_prompted` false).
pub fn unsure_word_flags(
    text: &str,
    confidences: &[WordConfidence],
    vocabulary_prompted: bool,
) -> Vec<bool> {
    let words: Vec<&str> = text.split_whitespace().collect();
    align_confidences(&words, confidences)
        .into_iter()
        .map(|p| match p {
            Some(p) => p < UNSURE_P,
            None => !vocabulary_prompted,
        })
        .collect()
}

/// Preserves the case pattern of the original word when applying a replacement
fn preserve_case_pattern(original: &str, replacement: &str) -> String {
    if original.chars().all(|c| c.is_uppercase()) {
        replacement.to_uppercase()
    } else if original.chars().next().is_some_and(|c| c.is_uppercase()) {
        let mut chars: Vec<char> = replacement.chars().collect();
        if let Some(first_char) = chars.get_mut(0) {
            *first_char = first_char.to_uppercase().next().unwrap_or(*first_char);
        }
        chars.into_iter().collect()
    } else {
        replacement.to_string()
    }
}

/// Extracts punctuation prefix and suffix from a word
fn extract_punctuation(word: &str) -> (&str, &str) {
    // String slices use byte offsets. Derive both boundaries from char_indices
    // so multibyte punctuation such as `。` and `「」` can never be split.
    let prefix_end = word
        .char_indices()
        .find(|(_, c)| c.is_alphanumeric())
        .map(|(index, _)| index)
        .unwrap_or(word.len());
    let suffix_start = word
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_alphanumeric())
        .map(|(index, c)| index + c.len_utf8())
        // A word with no letter or digit ("...", "?") is all prefix, so the
        // two parts never overlap and `word[prefix.len()..len - suffix.len()]`
        // stays in range.
        .unwrap_or(word.len());

    let prefix = if prefix_end > 0 {
        &word[..prefix_end]
    } else {
        ""
    };

    let suffix = if suffix_start < word.len() {
        &word[suffix_start..]
    } else {
        ""
    };

    (prefix, suffix)
}

/// Evidence for the language of the text being cleaned.
///
/// This intentionally describes the transcription output, not Ghostwriter's UI
/// language. Unknown output languages fail closed: built-in filler removal is
/// skipped rather than applying a language profile speculatively.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OutputLanguageEvidence {
    UserSelected(String),
    ModelConstrained(String),
    /// The transcription model itself identified the language (audio-based
    /// LID, e.g. Whisper in auto mode).
    ModelDetected(String),
    /// Ghostwriter's spoken-language detector picked it, and the model ran with it.
    Detected(String),
    /// Detected from the transcribed text with high confidence, constrained to
    /// the model's supported languages. Weakest accepted evidence.
    TextDetected(String),
    TranslatedToEnglish,
    Unknown,
}

impl OutputLanguageEvidence {
    pub(crate) fn language(&self) -> Option<&str> {
        match self {
            Self::UserSelected(language)
            | Self::ModelConstrained(language)
            | Self::ModelDetected(language)
            | Self::Detected(language)
            | Self::TextDetected(language) => Some(language),
            Self::TranslatedToEnglish => Some("en"),
            Self::Unknown => None,
        }
    }
}

/// Filler tokens that are not lexical words in any language Ghostwriter's models can
/// output, so removing them cannot corrupt text regardless of the (possibly
/// unknown) output language. Kept deliberately conservative: anything that is a
/// real word somewhere ("um" pt/de, "ha" es, "ah"/"eh" interjections, "mm"
/// millimeters) belongs in the language-gated lists instead.
const UNIVERSAL_FILLER_WORDS: &[&str] = &[
    "uh", "uhm", "umm", "uhh", "uhhh", "ehh", "ehm", "ahm", "hmm", "hm", "mmm", "хм", "ммм",
];

/// Filler words that are only safe to remove with evidence for the output
/// language, because the same token is a real word elsewhere (e.g. Portuguese
/// "um" = "a/an", German "um" = "at/around", Spanish "ha" = "has").
fn gated_filler_words_for_language(lang: &str) -> &'static [&'static str] {
    let base_lang = lang.split(&['-', '_'][..]).next().unwrap_or(lang);

    match base_lang {
        "en" => &["um", "ah", "eh"],
        "de" => &["äh", "ähm"],
        "fr" => &["euh"],
        _ => &[],
    }
}

/// A run of spaces or tabs; line breaks (spoken "new line") are kept.
static MULTI_SPACE_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"[^\S\n]{2,}").unwrap());

/// Two or more standalone capitals in a row ("T V", "F B I"), plus a spoken
/// plural "s" ("T V s"). Dotted forms ("U.S.") are left as written.
static LETTER_RUN_PATTERN: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"\b[A-Z]\b(?: [A-Z]\b)+(?: s\b)?").unwrap());

/// "etcetera", "et cetera", "et-cetera", with a sentence period it may carry.
static ETCETERA_PATTERN: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\bet[ -]?cetera\b\.?").unwrap());

/// Letters the model spelled out one by one become one word: "watch T V" ->
/// "watch TV", "the C E O's" -> "the CEO's", "two T V s" -> "two TVs".
fn join_spelled_letters(text: &str) -> String {
    LETTER_RUN_PATTERN
        .replace_all(text, |c: &regex::Captures| c[0].replace(' ', ""))
        .into_owned()
}

/// "etcetera" is written "etc." The abbreviation's period also ends a
/// sentence, so a following one is not doubled.
fn abbreviate_etcetera(text: &str) -> String {
    ETCETERA_PATTERN
        .replace_all(text, |c: &regex::Captures| {
            if c[0].starts_with('E') {
                "Etc."
            } else {
                "etc."
            }
        })
        .into_owned()
}

/// Words that are never grammatical twice in a row in English ("at at",
/// "the the"). Lowercase. Doubles such as "that that", "had had" or "no no"
/// are real, so they are not listed.
const NEVER_DOUBLED_ENGLISH: &[&str] = &[
    "a", "an", "the", "at", "of", "to", "for", "with", "from", "into", "onto", "and", "or", "but",
    "nor", "if", "than", "my", "your", "our", "their", "its", "i", "we", "they",
];

/// Digits as English says them. A number has the same one many times over:
/// "five five five five".
const ENGLISH_DIGITS: &[&str] = &[
    "zero", "oh", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine",
];

/// Collapses repeated words (3+ repetitions) to a single instance. In English,
/// a double of a word in [`NEVER_DOUBLED_ENGLISH`] collapses too.
/// E.g., "wh wh wh wh" -> "wh", "I I I I" -> "I", "ate at at one" -> "ate at one"
fn collapse_stutters(text: &str, english: bool) -> String {
    text.split('\n')
        .map(|line| collapse_line_stutters(line, english))
        .collect::<Vec<_>>()
        .join("\n")
}

/// One line of [`collapse_stutters`], so line breaks survive the rejoin.
fn collapse_line_stutters(text: &str, english: bool) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.is_empty() {
        return text.to_string();
    }

    let mut result: Vec<&str> = Vec::new();
    let mut i = 0;

    while i < words.len() {
        let word = words[i];
        let word_lower = word.to_lowercase();

        let is_digit = english && ENGLISH_DIGITS.contains(&word_lower.as_str());
        if word_lower.chars().all(|c| c.is_alphabetic()) && !is_digit {
            // Count consecutive repetitions (case-insensitive)
            let mut count = 1;
            while i + count < words.len() && words[i + count].to_lowercase() == word_lower {
                count += 1;
            }

            let needed = if english && NEVER_DOUBLED_ENGLISH.contains(&word_lower.as_str()) {
                2
            } else {
                3
            };
            if count >= needed {
                result.push(word);
                i += count;
            } else {
                result.push(word);
                i += 1;
            }
        } else {
            result.push(word);
            i += 1;
        }
    }

    result.join(" ")
}

/// Whether a word appended to `kept` would open a sentence: nothing but
/// whitespace so far, or the last visible character ends a sentence.
fn opens_sentence(kept: &str) -> bool {
    kept.trim_end()
        .chars()
        .next_back()
        .is_none_or(|c| matches!(c, '.' | '!' | '?' | '…'))
}

/// Appends `segment` to `kept`. While `capital_owed` is set, the first
/// alphanumeric character of `segment` is uppercased and the debt is settled.
pub(super) fn push_restoring_capital(kept: &mut String, segment: &str, capital_owed: &mut bool) {
    if *capital_owed {
        if let Some((index, first)) = segment.char_indices().find(|(_, c)| c.is_alphanumeric()) {
            *capital_owed = false;
            kept.push_str(&segment[..index]);
            kept.extend(first.to_uppercase());
            kept.push_str(&segment[index + first.len_utf8()..]);
            return;
        }
    }
    kept.push_str(segment);
}

/// Deletes every match of one filler pattern. A capitalized filler that opened
/// a sentence hands its capital to the word that takes its place, so
/// "Um, so I think" becomes "So I think" rather than "so I think".
fn remove_filler_matches(text: &str, pattern: &Regex) -> String {
    let mut kept = String::with_capacity(text.len());
    let mut resume = 0;
    let mut capital_owed = false;

    for filler in pattern.find_iter(text) {
        push_restoring_capital(&mut kept, &text[resume..filler.start()], &mut capital_owed);
        let capitalized = filler.as_str().starts_with(char::is_uppercase);
        capital_owed |= capitalized && opens_sentence(&kept);
        resume = filler.end();
    }
    push_restoring_capital(&mut kept, &text[resume..], &mut capital_owed);

    kept
}

/// Removes filler words from transcription output when enabled.
///
/// Built-in removal is two-tiered: [`UNIVERSAL_FILLER_WORDS`] apply regardless
/// of language evidence, while [`gated_filler_words_for_language`] tokens are
/// only removed when the output language is known. A custom list is an
/// explicit user override and replaces both tiers without requiring language
/// evidence. `Some(empty vec)` disables removal, preserving the legacy
/// power-user setting. The master toggle takes precedence over both built-in
/// and custom lists.
///
/// # Arguments
/// * `text` - The raw transcription text to filter
/// * `language` - Evidence for the language of the transcription output
/// * `custom_filler_words` - Optional user-provided filler word list. `Some(vec)` overrides
///   language defaults; `Some(empty vec)` disables filtering; `None` uses language defaults.
/// * `enabled` - Whether filler-word removal is enabled
///
/// # Returns
/// The text with configured filler words removed
pub fn remove_filler_words(
    text: &str,
    language: &OutputLanguageEvidence,
    custom_filler_words: &Option<Vec<String>>,
    enabled: bool,
) -> String {
    if !enabled {
        return text.to_string();
    }

    // Build filler patterns from custom list or the built-in tiers
    let patterns: Vec<Regex> = match custom_filler_words {
        Some(words) => words
            .iter()
            .filter_map(|word| Regex::new(&format!(r"(?i)\b{}\b[,.]?", regex::escape(word))).ok())
            .collect(),
        None => UNIVERSAL_FILLER_WORDS
            .iter()
            .chain(
                language
                    .language()
                    .map(gated_filler_words_for_language)
                    .unwrap_or_default(),
            )
            .map(|word| Regex::new(&format!(r"(?i)\b{}\b[,.]?", regex::escape(word))).unwrap())
            .collect(),
    };

    // Remove filler words
    let mut filtered = text.to_string();
    for pattern in &patterns {
        filtered = remove_filler_matches(&filtered, pattern);
    }

    filtered
}

const RESTART_AUX: &[&str] = &[
    "do",
    "does",
    "did",
    "don't",
    "doesn't",
    "didn't",
    "am",
    "is",
    "are",
    "was",
    "were",
    "isn't",
    "aren't",
    "wasn't",
    "weren't",
    "be",
    "been",
    "being",
    "have",
    "has",
    "had",
    "haven't",
    "hasn't",
    "hadn't",
    "will",
    "would",
    "won't",
    "wouldn't",
    "shall",
    "should",
    "shouldn't",
    "can",
    "could",
    "can't",
    "couldn't",
    "may",
    "might",
    "must",
    "mustn't",
    "need",
    "needs",
    "gonna",
    "wanna",
    "gotta",
];
const RESTART_PRONOUNS: &[&str] = &[
    "i", "you", "he", "she", "it", "we", "they", "me", "him", "her", "us", "them",
];
const RESTART_DETERMINERS: &[&str] = &[
    "the", "a", "an", "this", "that", "these", "those", "my", "your", "his", "her", "its", "our",
    "their", "some", "any", "no", "every", "each",
];
const RESTART_PREPOSITIONS: &[&str] = &[
    "in", "on", "at", "to", "for", "from", "with", "by", "about", "of", "into", "onto", "over",
    "under", "after", "before",
];

/// A word as compared for restarts: lowercase, edge punctuation stripped,
/// curly apostrophes straightened.
fn restart_key(word: &str) -> String {
    word.trim_matches(|c: char| !(c.is_alphanumeric() || c == '_' || c == '\''))
        .to_lowercase()
        .replace('\u{2019}', "'")
}

/// The punctuation mark a word ends with, if any (a trailing line break is
/// ignored).
fn restart_trailing_mark(word: &str) -> Option<char> {
    word.trim_end_matches('\n')
        .chars()
        .last()
        .filter(|c| matches!(c, ',' | '.' | ';' | ':' | '!' | '?'))
}

fn restart_same_class(a: &str, b: &str) -> bool {
    [
        RESTART_AUX,
        RESTART_PRONOUNS,
        RESTART_DETERMINERS,
        RESTART_PREPOSITIONS,
    ]
    .iter()
    .any(|class| class.contains(&a) && class.contains(&b))
}

/// Deletes a phrase the speaker cut off and said again: "if I didn't, if I
/// wouldn't be" becomes "if I wouldn't be". The abandoned try and its comma go;
/// the second try stays. English only, so the caller decides when to run it.
///
/// A restart is a comma-ended run of up to six words (the abandoned try, A)
/// followed by a retry (B, the words up to the next punctuation) that starts
/// with the same two or more words. `Careful` also needs the abandoned tail to
/// be at most two words, to swap one word for another of the same kind
/// (auxiliary or modal, pronoun, determiner, preposition) and the retry to
/// carry on for two more words, so lists and rhetorical repeats survive.
/// `Thorough` drops that same-kind test but still keeps parallel lists (a retry
/// that itself ends in a comma). All other text is left exactly as it was.
pub fn remove_restarts(text: &str, mode: RestartRemoval) -> String {
    if mode == RestartRemoval::Off || !text.contains(',') {
        return text.to_string();
    }
    let mut words: Vec<String> = text.split(' ').map(String::from).collect();
    let mut i = 0;
    while i < words.len() {
        if !(words[i].ends_with(',') && i + 1 < words.len()) {
            i += 1;
            continue;
        }
        let mut retry: Vec<String> = Vec::new();
        let mut retry_end: Option<char> = None;
        for word in &words[i + 1..] {
            retry.push(restart_key(word));
            if let Some(mark) = restart_trailing_mark(word) {
                retry_end = Some(mark);
                break;
            }
        }
        let mut hit: Option<usize> = None;
        for j in (i.saturating_sub(5)..=i).rev() {
            if words[j..i]
                .iter()
                .any(|word| restart_trailing_mark(word).is_some())
            {
                break;
            }
            let tried: Vec<String> = words[j..=i].iter().map(|word| restart_key(word)).collect();
            let mut shared = 0;
            while shared < tried.len() && shared < retry.len() && tried[shared] == retry[shared] {
                shared += 1;
            }
            let tail = tried.len() - shared;
            // One shared pronoun, then a different auxiliary: "We should, we could".
            if shared == 1
                && tail == 1
                && retry.len() > 2
                && RESTART_PRONOUNS.contains(&tried[0].as_str())
                && RESTART_AUX.contains(&tried[1].as_str())
                && RESTART_AUX.contains(&retry[1].as_str())
                && tried[1] != retry[1]
            {
                hit = Some(j);
                continue;
            }
            if shared < 2 || tail > 2 || retry.len() - shared < 2 {
                continue;
            }
            let wanted = match mode {
                RestartRemoval::Careful => {
                    tail == 0 || restart_same_class(&tried[shared], &retry[shared])
                }
                _ => retry_end != Some(','),
            };
            if wanted {
                hit = Some(j);
            }
        }
        let Some(start) = hit else {
            i += 1;
            continue;
        };
        let starts_sentence = start == 0
            || matches!(
                restart_trailing_mark(&words[start - 1]),
                Some('.' | '!' | '?')
            );
        if starts_sentence {
            let next = words[i + 1].clone();
            let mut chars = next.chars();
            if let Some(first) = chars.next() {
                words[i + 1] = first.to_uppercase().chain(chars).collect();
            }
        }
        words.drain(start..=i);
        i = start;
    }
    words.join(" ")
}

/// Lead-ins skipped before looking at the first word of a sentence.
const QUESTION_LEAD_INS: &[&str] = &["so", "and", "but", "okay", "ok", "well", "hey"];
const QUESTION_BE: &[&str] = &[
    "is", "are", "was", "were", "am", "isn't", "aren't", "wasn't", "weren't",
];
const QUESTION_MODALS: &[&str] = &[
    "can",
    "could",
    "would",
    "will",
    "should",
    "shall",
    "may",
    "might",
    "must",
    "can't",
    "couldn't",
    "wouldn't",
    "won't",
    "shouldn't",
];
const QUESTION_DO: &[&str] = &["do", "does", "did", "don't", "doesn't", "didn't"];
const QUESTION_HAVE: &[&str] = &["have", "has", "had", "haven't", "hasn't"];
const QUESTION_PRONOUNS: &[&str] = &[
    "i", "you", "he", "she", "it", "we", "they", "this", "that", "these", "those", "there",
];
const QUESTION_DETERMINERS: &[&str] = &[
    "the", "a", "an", "my", "your", "his", "her", "our", "their", "its", "any", "some", "all",
];
const QUESTION_WORDS: &[&str] = &[
    "what", "where", "when", "why", "who", "whom", "whose", "which", "how",
];
const QUESTION_CONTRACTIONS: &[&str] = &["what's", "where's", "who's", "how's", "when's", "why's"];
const QUESTION_AUX: &[&str] = &[
    "is", "are", "was", "were", "do", "does", "did", "can", "could", "would", "will", "should",
    "have", "has",
];

/// Tags that turn a statement into a question when they close it after a comma:
/// "Then it goes to the next line, if that makes sense."
const QUESTION_TAGS: &[&str] = &[
    "if that makes sense",
    "does that make sense",
    "make sense",
    "right",
    "isn't it",
    "aren't they",
    "don't you think",
    "you know what i mean",
    "know what i mean",
    "or not",
    "correct",
    "agreed",
    "sound good",
    "sounds good",
    "is that right",
    "is that okay",
];

/// Whether a sentence ends in one of [`QUESTION_TAGS`] after a comma.
fn ends_in_question_tag(sentence: &str) -> bool {
    sentence.rsplit_once(',').is_some_and(|(_, tail)| {
        let tail = tail
            .split_whitespace()
            .map(|w| {
                w.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'' && c != '\u{2019}')
                    .replace('\u{2019}', "'")
                    .to_lowercase()
            })
            .collect::<Vec<_>>()
            .join(" ");
        QUESTION_TAGS.contains(&tail.as_str())
    })
}

/// Whether one period-terminated English sentence (without its period) reads
/// as a question by its opening words or its closing tag.
fn english_sentence_is_question(sentence: &str) -> bool {
    if ends_in_question_tag(sentence) {
        return true;
    }
    let raw: Vec<&str> = sentence.split_whitespace().collect();
    let norm: Vec<String> = raw.iter().map(|w| lower_word(w)).collect();
    let mut i = 0;
    while i < norm.len() && QUESTION_LEAD_INS.contains(&norm[i].as_str()) {
        i += 1;
    }
    let Some(first) = norm.get(i).map(String::as_str) else {
        return false;
    };
    let next = norm.get(i + 1).map(String::as_str);
    let is_pronoun = |w: &str| QUESTION_PRONOUNS.contains(&w);
    let is_det = |w: &str| QUESTION_DETERMINERS.contains(&w);
    let next_is_name = || {
        raw.get(i + 1)
            .and_then(|w| core_word(w).chars().next())
            .is_some_and(|c| c.is_uppercase())
    };
    let Some(next) = next else {
        return false;
    };

    if QUESTION_BE.contains(&first) {
        return is_pronoun(next) || is_det(next) || next_is_name();
    }
    if QUESTION_MODALS.contains(&first) {
        if first == "will" || first == "may" {
            return is_pronoun(next);
        }
        return is_pronoun(next) || is_det(next) || next_is_name();
    }
    if QUESTION_DO.contains(&first) {
        if is_pronoun(next) {
            return !matches!(next, "it" | "this" | "that");
        }
        return is_det(next) && norm.get(i + 2).is_some_and(|w| !w.is_empty());
    }
    if QUESTION_HAVE.contains(&first) {
        return is_pronoun(next) && !matches!(next, "it" | "this" | "that");
    }
    if QUESTION_CONTRACTIONS.contains(&first) {
        return true;
    }
    if QUESTION_WORDS.contains(&first) {
        if QUESTION_AUX.contains(&next) {
            return true;
        }
        match (first, next) {
            ("how", "about" | "come") | ("what", "about" | "if") | ("why", "not") => return true,
            _ => {}
        }
        // "what time is it", "which one do you want", "how many are there"
        if matches!(first, "what" | "which" | "whose" | "how") && !is_pronoun(next) && !is_det(next)
        {
            return norm
                .get(i + 2)
                .is_some_and(|w| QUESTION_AUX.contains(&w.as_str()));
        }
    }
    false
}

/// Turns a sentence-final "." into "?" when the sentence opens like an
/// English question. "!", "?" and "..." are left alone; spacing is untouched.
fn fix_english_questions(text: &str) -> String {
    let mut out = text.to_string();
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut start = 0usize;
    let mut k = 0usize;
    while k < chars.len() {
        let (i, c) = chars[k];
        if !matches!(c, '.' | '!' | '?') {
            k += 1;
            continue;
        }
        let mut j = k;
        while j < chars.len() && matches!(chars[j].1, '.' | '!' | '?') {
            j += 1;
        }
        let mut after = j;
        while after < chars.len() && matches!(chars[after].1, '"' | '\'' | '\u{201D}' | '\u{2019}')
        {
            after += 1;
        }
        let boundary = after >= chars.len() || chars[after].1.is_whitespace();
        if boundary {
            if j - k == 1 && c == '.' && english_sentence_is_question(&text[start..i]) {
                out.replace_range(i..i + 1, "?");
            }
            start = chars.get(j).map_or(text.len(), |&(b, _)| b);
        }
        k = j;
    }
    out
}

/// Applies non-filler transcription cleanup.
///
/// Kept separate from [`remove_filler_words`] so disabling filler deletion
/// does not also disable the existing repeated-word and whitespace cleanup.
///
/// `language` is the output language when known; doubled-word cleanup that is
/// only right for English runs only for "en" and its regional variants.
pub fn normalize_transcription_output(text: &str, language: Option<&str>) -> String {
    let english = language.is_some_and(crate::languages::is_english);
    let mut normalized = join_spelled_letters(&collapse_stutters(text, english));
    if english {
        normalized = abbreviate_etcetera(&normalized);
    }

    // Clean up multiple spaces to single space
    normalized = MULTI_SPACE_PATTERN
        .replace_all(&normalized, " ")
        .to_string();

    // Trim leading/trailing whitespace
    let normalized = normalized.trim().to_string();
    if english {
        fix_english_questions(&normalized)
    } else {
        normalized
    }
}

/// Verbs and auxiliaries whose presence makes a short dictation a sentence.
const SENTENCE_VERBS: &[&str] = &[
    "is", "are", "was", "were", "be", "been", "being", "am", "do", "does", "did", "done", "have",
    "has", "had", "will", "would", "can", "could", "should", "shall", "may", "might", "must", "go",
    "goes", "went", "get", "gets", "got", "make", "makes", "made", "need", "needs", "want",
    "wants", "think", "know", "see", "like", "love", "said", "say", "says",
];

/// Words that open a clause, so a phrase starting with one is a sentence.
const SUBJECT_PRONOUNS: &[&str] = &[
    "i", "you", "he", "she", "we", "they", "it", "this", "that", "there",
];

/// Drops the closing "." of a dictation that is a name, term or fragment
/// rather than a sentence ("Comfy UI." becomes "Comfy UI"). Deterministic and
/// conservative: it applies only to one sentence of at most four words that
/// has no verb or auxiliary from a short list, no contraction, and does not
/// open with a subject pronoun. "?", "!", "..." and "\u{2026}" are never touched, and
/// whitespace after the text stays after it.
pub fn strip_fragment_period(text: &str) -> String {
    let body = text.trim_end();
    let trailing = &text[body.len()..];
    let Some(core) = body.strip_suffix('.') else {
        return text.to_string();
    };
    if core.ends_with(['.', '\u{2026}']) || core.trim().is_empty() {
        return text.to_string();
    }
    // Any other sentence end: "!", "?", "...", or a "." before a space.
    let mut chars = core.chars().peekable();
    while let Some(c) = chars.next() {
        let ends = match c {
            '!' | '?' | '\u{2026}' => true,
            '.' => chars.peek().is_none_or(|n| n.is_whitespace()),
            _ => false,
        };
        if ends {
            return text.to_string();
        }
    }
    let words: Vec<&str> = core.split_whitespace().collect();
    if words.is_empty() || words.len() > 4 {
        return text.to_string();
    }
    let lower = core.to_lowercase();
    let contraction = ["'s", "'re", "'ve", "'ll", "'d", "n't", "'m"]
        .iter()
        .any(|c| lower.replace('\u{2019}', "'").contains(c));
    if contraction {
        return text.to_string();
    }
    let keys: Vec<String> = words.iter().map(|w| build_match_key(w)).collect();
    if keys.iter().all(|k: &String| k.is_empty())
        || keys.iter().any(|k| SENTENCE_VERBS.contains(&k.as_str()))
        || keys
            .first()
            .is_some_and(|k| SUBJECT_PRONOUNS.contains(&k.as_str()))
    {
        return text.to_string();
    }
    format!("{core}{trailing}")
}

#[cfg(test)]
mod tests {
    #[test]
    fn closed_compounds_are_listed_words() {
        use super::is_listed_english_word as w;
        for ok in [
            "backfill",
            "backfills",
            "offline",
            "dataset",
            "frontend",
            "backend",
            "workaround",
        ] {
            assert!(w(ok), "{ok}");
        }
        for no in ["armetrics", "asdfgh"] {
            assert!(!w(no), "{no}");
        }
    }

    #[test]
    fn normalizing_keeps_line_breaks_and_still_cleans_each_line() {
        assert_eq!(
            normalize_transcription_output("Dear Sam,\n\nthe the  trial \nI I I I go", Some("en")),
            "Dear Sam,\n\nthe trial\nI go"
        );
    }

    #[test]
    fn spelled_letters_join_into_acronyms() {
        let en = |t: &str| normalize_transcription_output(t, Some("en"));
        for (i, o) in [
            (
                "Just stay home and watch T V.",
                "Just stay home and watch TV.",
            ),
            (
                "The F B I and the C I A were there.",
                "The FBI and the CIA were there.",
            ),
            ("I love A I tools.", "I love AI tools."),
            ("We bought two T V s.", "We bought two TVs."),
            ("The C E O's plan works.", "The CEO's plan works."),
        ] {
            assert_eq!(en(i), o);
        }
        for same in [
            "Plan B is fine.",
            "I am here.",
            "R and D is next.",
            "The U.S. team won.",
        ] {
            assert_eq!(en(same), same);
        }
        assert_eq!(
            normalize_transcription_output("Ich sehe T V.", Some("de")),
            "Ich sehe TV."
        );
    }

    #[test]
    fn english_passes_run_for_any_case_of_the_language_code() {
        for code in ["en", "EN", "En-us", "en_GB"] {
            assert_eq!(
                normalize_transcription_output("I need eggs, etcetera.", Some(code)),
                "I need eggs, etc.",
                "{code}"
            );
        }
    }

    #[test]
    fn etcetera_is_abbreviated() {
        let en = |t: &str| normalize_transcription_output(t, Some("en"));
        assert_eq!(
            en("I need eggs, milk, bread, etcetera."),
            "I need eggs, milk, bread, etc."
        );
        assert_eq!(en("Etcetera, etcetera."), "Etc., etc.");
        assert_eq!(en("apples, et cetera, and more"), "apples, etc., and more");
        assert_eq!(
            normalize_transcription_output("und so weiter, etcetera", Some("de")),
            "und so weiter, etcetera"
        );
    }

    #[test]
    fn english_question_marks_are_restored() {
        let en = |t: &str| normalize_transcription_output(t, Some("en"));
        for (i, o) in [
            (
                "Is this the restaurant we all ate at one time in DC.",
                "Is this the restaurant we all ate at one time in DC?",
            ),
            (
                "Okay, cool. Can you send it to me.",
                "Okay, cool. Can you send it to me?",
            ),
            (
                "Do you know where it is. I lost it.",
                "Do you know where it is? I lost it.",
            ),
            ("What time is it.", "What time is it?"),
            ("How about tomorrow.", "How about tomorrow?"),
            ("So what do you think.", "So what do you think?"),
            (
                "Then it can go from left to right as it goes to the next line, if that makes sense.",
                "Then it can go from left to right as it goes to the next line, if that makes sense?",
            ),
            ("We meet at five, sounds good.", "We meet at five, sounds good?"),
            ("It's cold out, isn't it.", "It's cold out, isn't it?"),
        ] {
            assert_eq!(en(i), o);
        }
        for same in [
            "When I got home, I ate.",
            "What a day.",
            "How nice.",
            "Do it now.",
            "Have a good day.",
            "Will Smith is here.",
            "Where we went was great.",
            "I understand this.",
            "Okay, cool. I understand this.",
            "Is it working!",
            "Is it...",
            "Did that.",
            "Okay.",
            "That makes sense.",
            "If that makes sense, do it.",
            "Turn right.",
            "I was tired, you know.",
        ] {
            assert_eq!(en(same), same);
        }
        assert_eq!(
            normalize_transcription_output("Is this it.", Some("de")),
            "Is this it."
        );
    }
    use super::*;

    fn fuzzy(text: &str, words: &[String], threshold: f64) -> String {
        apply_custom_words(text, words, threshold, None, &[]).0
    }

    /// Exercise the complete cleanup sequence with an explicitly selected
    /// language. Individual tests below predate the split between filler
    /// removal and non-filler normalization.
    fn filter_transcription_output(
        text: &str,
        language: &str,
        custom_filler_words: &Option<Vec<String>>,
    ) -> String {
        let language = OutputLanguageEvidence::UserSelected(language.to_string());
        let filtered = remove_filler_words(text, &language, custom_filler_words, true);
        normalize_transcription_output(&filtered, language.language())
    }

    #[test]
    fn english_never_doubled_words_collapse() {
        for (input, expected) in [
            (
                "Is this the restaurant we all ate at at one time in DC?",
                "Is this the restaurant we all ate at one time in DC?",
            ),
            ("I went to the the store", "I went to the store"),
            ("The the plan", "The plan"),
        ] {
            assert_eq!(filter_transcription_output(input, "en", &None), expected);
        }
    }

    #[test]
    fn english_real_doubles_stay() {
        for input in [
            "no no is fine",
            "I know that that is true",
            "she had had enough",
            "very very good",
            "bye bye",
            "log in in the settings",
            "turn it on on Monday",
            "look at, at least, this",
        ] {
            assert_eq!(filter_transcription_output(input, "en", &None), input);
        }
    }

    #[test]
    fn other_languages_keep_doubled_words() {
        assert_eq!(
            filter_transcription_output("ich weiss das das stimmt", "de", &None),
            "ich weiss das das stimmt"
        );
        assert_eq!(
            filter_transcription_output("the the plan", "de", &None),
            "the the plan"
        );
    }

    #[test]
    fn test_apply_custom_words_exact_match() {
        let text = "hello world";
        let custom_words = vec!["Hello".to_string(), "World".to_string()];
        let result = fuzzy(text, &custom_words, 0.5);
        assert_eq!(result, "Hello World");
    }

    #[test]
    fn test_apply_custom_words_fuzzy_match() {
        let text = "helo wrold";
        let custom_words = vec!["hello".to_string(), "world".to_string()];
        let result = fuzzy(text, &custom_words, 0.5);
        assert_eq!(result, "hello world");
    }

    #[test]
    fn common_words_are_not_replaced_by_terms() {
        let words = |w: &[&str]| w.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            fuzzy("add some grease", &words(&["PostgreSQL"]), 0.18),
            "add some grease"
        );
        assert_eq!(
            fuzzy("the stand is empty", &words(&["Zustand"]), 0.18),
            "the stand is empty"
        );
        // Near-matches that the fuzzy pass accepted before the guard existed.
        assert_eq!(
            fuzzy("add some grease", &words(&["Gryss"]), 0.18),
            "add some grease"
        );
        assert_eq!(
            fuzzy("the stand is empty", &words(&["Stend"]), 0.18),
            "the stand is empty"
        );
        assert_eq!(
            fuzzy("a cloud of dust", &words(&["Clot"]), 0.18),
            "a cloud of dust"
        );
    }

    #[test]
    fn misspellings_still_correct_to_terms() {
        let words = |w: &[&str]| w.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            fuzzy("we use postgress daily", &words(&["PostgreSQL"]), 0.18),
            "we use PostgreSQL daily"
        );
        assert_eq!(
            fuzzy("run kubernetis here", &words(&["Kubernetes"]), 0.18),
            "run Kubernetes here"
        );
    }

    #[test]
    fn exact_common_word_match_takes_term_casing() {
        let words = vec!["Cloud".to_string()];
        assert_eq!(
            fuzzy("deploy to the cloud", &words, 0.18),
            "deploy to the Cloud"
        );
    }

    #[test]
    fn test_preserve_case_pattern() {
        assert_eq!(preserve_case_pattern("HELLO", "world"), "WORLD");
        assert_eq!(preserve_case_pattern("Hello", "world"), "World");
        assert_eq!(preserve_case_pattern("hello", "WORLD"), "WORLD");
    }

    #[test]
    fn split_merged_words_survives_punctuation_only_tokens() {
        for input in [
            ".",
            "...",
            "?",
            "Wait … what? Yes ¿ that one.",
            "space before , comma and before . period",
            "what ? really ! yes .",
        ] {
            let (out, changes) = split_merged_words(input, &[], &[]);
            assert_eq!(out, input, "{input:?}");
            assert!(changes.is_empty(), "{input:?}");
        }
        let (out, _) = split_merged_words("? BookRed ...", &[], &[]);
        assert_eq!(out, "? Book Red ...");
    }

    #[test]
    fn test_extract_punctuation() {
        assert_eq!(extract_punctuation("hello"), ("", ""));
        assert_eq!(extract_punctuation("!hello?"), ("!", "?"));
        assert_eq!(extract_punctuation("...hello..."), ("...", "..."));
        assert_eq!(extract_punctuation("..."), ("...", ""));
        assert_eq!(extract_punctuation("?"), ("?", ""));
    }

    #[test]
    fn test_extract_punctuation_uses_unicode_boundaries() {
        assert_eq!(extract_punctuation("你好。"), ("", "。"));
        assert_eq!(extract_punctuation("「你好」"), ("「", "」"));
        assert_eq!(extract_punctuation("你好！"), ("", "！"));
    }

    #[test]
    fn test_empty_custom_words() {
        let text = "hello world";
        let custom_words = vec![];
        let result = fuzzy(text, &custom_words, 0.5);
        assert_eq!(result, "hello world");
    }

    #[test]
    fn test_filter_filler_words() {
        let text = "So uhm I was thinking uh about this";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "So I was thinking about this");
    }

    #[test]
    fn test_filter_filler_words_case_insensitive() {
        let text = "UHM this is UH a test";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "This is a test");
    }

    #[test]
    fn test_filter_filler_words_with_punctuation() {
        let text = "Well, uhm, I think, uh. that's right";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "Well, I think, that's right");
    }

    #[test]
    fn test_filter_cleans_whitespace() {
        let text = "Hello    world   test";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "Hello world test");
    }

    #[test]
    fn test_filter_trims() {
        let text = "  Hello world  ";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "Hello world");
    }

    #[test]
    fn test_filter_combined() {
        let text = "  Uhm, so I was, uh, thinking about this  ";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "So I was, thinking about this");
    }

    #[test]
    fn test_filter_leading_filler_keeps_sentence_capital() {
        let result = filter_transcription_output("Um, so I think we should ship it.", "en", &None);
        assert_eq!(result, "So I think we should ship it.");

        let result = filter_transcription_output("That works. Um, let me check.", "en", &None);
        assert_eq!(result, "That works. Let me check.");

        // Mid-sentence there is no capital to hand over.
        let result = filter_transcription_output("He said, Um, not today.", "en", &None);
        assert_eq!(result, "He said, not today.");
    }

    #[test]
    fn test_filter_preserves_valid_text() {
        let text = "This is a completely normal sentence.";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "This is a completely normal sentence.");
    }

    #[test]
    fn test_filter_stutter_collapse() {
        let text = "w wh wh wh wh wh wh wh wh wh why";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "w wh why");
    }

    #[test]
    fn digits_said_many_times_all_stay() {
        let text = "call four one five five five five one two";
        assert_eq!(collapse_stutters(text, true), text);
    }

    #[test]
    fn test_filter_stutter_short_words() {
        let text = "I I I I think so so so so";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "I think so");
    }

    #[test]
    fn test_filter_stutter_longer_words() {
        let text = "Check data doc doc doc doc documentation.";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "Check data doc documentation.");
    }

    #[test]
    fn test_filter_stutter_mixed_case() {
        let text = "No NO no NO no";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "No");
    }

    #[test]
    fn test_filter_stutter_preserves_two_repetitions() {
        let text = "no no is fine";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "no no is fine");
    }

    #[test]
    fn test_filter_english_removes_um() {
        let text = "um I think um this is good";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "I think this is good");
    }

    #[test]
    fn test_filter_portuguese_preserves_um() {
        // "um" means "a/an" in Portuguese
        let text = "um gato bonito";
        let result = filter_transcription_output(text, "pt", &None);
        assert_eq!(result, "um gato bonito");
    }

    #[test]
    fn test_filter_spanish_preserves_ha() {
        // "ha" means "has" in Spanish
        let text = "ha sido un buen día";
        let result = filter_transcription_output(text, "es", &None);
        assert_eq!(result, "ha sido un buen día");
    }

    #[test]
    fn test_filter_language_code_with_region() {
        // "pt-BR" should normalize to "pt"
        let text = "um gato bonito";
        let result = filter_transcription_output(text, "pt-BR", &None);
        assert_eq!(result, "um gato bonito");
    }

    #[test]
    fn test_filter_custom_filler_words_override() {
        let custom = Some(vec!["okay".to_string(), "right".to_string()]);
        let text = "okay so I think right this works";
        let result = filter_transcription_output(text, "en", &custom);
        assert_eq!(result, "so I think this works");
    }

    #[test]
    fn test_filter_custom_filler_words_empty_disables() {
        let custom = Some(vec![]);
        let text = "So uhm I was thinking uh about this";
        let result = filter_transcription_output(text, "en", &custom);
        // No filler words removed since custom list is empty
        assert_eq!(result, "So uhm I was thinking uh about this");
    }

    #[test]
    fn test_filter_unknown_language_still_removes_universal_fillers() {
        let text = "uh I think uhm this works";
        let result = filter_transcription_output(text, "xx", &None);
        assert_eq!(result, "I think this works");
    }

    #[test]
    fn test_filter_unknown_language_does_not_remove_um() {
        let text = "um I think this works";
        let result = filter_transcription_output(text, "xx", &None);
        assert_eq!(result, "um I think this works");
    }

    #[test]
    fn test_filter_unknown_evidence_removes_universal_keeps_gated() {
        let filtered = remove_filler_words(
            "uhh bueno hmm creo que um ha llegado",
            &OutputLanguageEvidence::Unknown,
            &None,
            true,
        );
        assert_eq!(
            normalize_transcription_output(&filtered, None),
            "bueno creo que um ha llegado"
        );

        let cyrillic = remove_filler_words(
            "хм я думаю ммм это работает",
            &OutputLanguageEvidence::Unknown,
            &None,
            true,
        );
        assert_eq!(
            normalize_transcription_output(&cyrillic, None),
            "я думаю это работает"
        );
    }

    #[test]
    fn test_filter_german_gated_fillers_require_evidence() {
        let text = "äh ich glaube ähm das passt";

        let unknown = remove_filler_words(text, &OutputLanguageEvidence::Unknown, &None, true);
        assert_eq!(normalize_transcription_output(&unknown, None), text);

        let result = filter_transcription_output(text, "de", &None);
        assert_eq!(result, "ich glaube das passt");
    }

    #[test]
    fn test_filter_preserves_millimetre_unit() {
        // "mm" was removed from the filler lists because it eats units.
        let text = "the screw is 5 mm long";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "the screw is 5 mm long");
    }

    #[test]
    fn test_filter_detected_evidence_unlocks_gated_fillers() {
        let model = remove_filler_words(
            "um I think this works",
            &OutputLanguageEvidence::ModelDetected("en".to_string()),
            &None,
            true,
        );
        assert_eq!(
            normalize_transcription_output(&model, None),
            "I think this works"
        );

        let text = remove_filler_words(
            "euh je pense que ça marche",
            &OutputLanguageEvidence::TextDetected("fr".to_string()),
            &None,
            true,
        );
        assert_eq!(
            normalize_transcription_output(&text, None),
            "je pense que ça marche"
        );
    }

    #[test]
    fn test_filter_master_toggle_disables_custom_and_builtin_removal() {
        let text = "um customword I think";
        let language = OutputLanguageEvidence::UserSelected("en".to_string());
        let custom = Some(vec!["customword".to_string()]);

        let result = remove_filler_words(text, &language, &custom, false);

        assert_eq!(result, text);
    }

    #[test]
    fn test_filter_custom_words_apply_without_language_evidence() {
        let custom = Some(vec!["customword".to_string()]);
        let text = "customword should be removed but um should remain";

        let filtered = remove_filler_words(text, &OutputLanguageEvidence::Unknown, &custom, true);
        let result = normalize_transcription_output(&filtered, None);

        assert_eq!(result, "should be removed but um should remain");
    }

    #[test]
    fn test_apply_custom_words_ngram_two_words() {
        let text = "il cui nome è Charge B, che permette";
        let custom_words = vec!["ChargeBee".to_string()];
        let result = fuzzy(text, &custom_words, 0.5);
        assert!(result.contains("ChargeBee,"), "unexpected result: {result}");
        assert!(!result.contains("Charge B"));
    }

    #[test]
    fn test_apply_custom_words_ngram_three_words() {
        let text = "use Web R T C for this";
        let custom_words = vec!["WebRTC".to_string()];
        let result = fuzzy(text, &custom_words, 0.5);
        assert!(result.contains("WebRTC"));
    }

    #[test]
    fn test_apply_custom_words_prefers_longer_ngram() {
        let text = "Git Hub API model";
        let custom_words = vec!["GitHub".to_string(), "API".to_string()];
        let result = fuzzy(text, &custom_words, 0.5);
        assert_eq!(result, "GitHub API model");
    }

    #[test]
    fn test_apply_custom_words_ngram_preserves_case() {
        let text = "CHARGE B is great";
        let custom_words = vec!["ChargeBee".to_string()];
        let result = fuzzy(text, &custom_words, 0.5);
        assert!(result.contains("CHARGEBEE"));
    }

    #[test]
    fn test_apply_custom_words_ngram_with_spaces_in_custom() {
        // Custom word with space should also match against split words
        let text = "using Mac Book Pro";
        let custom_words = vec!["MacBook Pro".to_string()];
        let result = fuzzy(text, &custom_words, 0.5);
        assert_eq!(result, "using MacBook Pro");
    }

    #[test]
    fn test_apply_custom_words_trailing_number_not_doubled() {
        // Verify that trailing non-alpha chars (like numbers) aren't double-counted
        // between build_ngram stripping them and extract_punctuation capturing them
        let text = "use USB3 for this";
        let custom_words = vec!["USB-3".to_string()];
        let result = fuzzy(text, &custom_words, 0.5);
        // Should NOT produce "USB-33" (double-counting the trailing 4)
        assert!(
            !result.contains("USB-33"),
            "got double-counted result: {}",
            result
        );
    }

    #[test]
    fn test_apply_custom_words_matches_ampersand_word() {
        let text = "send it to RD for review";
        let custom_words = vec!["R&D".to_string()];
        let result = fuzzy(text, &custom_words, 0.18);
        assert_eq!(result, "send it to R&D for review");
    }

    #[test]
    fn test_apply_custom_words_matches_spoken_ampersand_word() {
        let text = "send it to R and D for review";
        let custom_words = vec!["R&D".to_string()];
        let result = fuzzy(text, &custom_words, 0.18);
        assert_eq!(result, "send it to R&D for review");
    }

    #[test]
    fn test_apply_custom_words_preserves_ampersand_word() {
        let text = "send it to R&D for review";
        let custom_words = vec!["R&D".to_string()];
        let result = fuzzy(text, &custom_words, 0.18);
        assert_eq!(result, "send it to R&D for review");
    }

    #[test]
    fn test_apply_custom_words_handles_unicode_punctuation() {
        let text = "「Ghostwritr。」";
        let custom_words = vec!["Ghostwriter".to_string()];
        let result = fuzzy(text, &custom_words, 0.5);
        assert_eq!(result, "「Ghostwriter。」");
    }

    #[test]
    fn test_apply_custom_words_skips_cjk_fuzzy_matching() {
        let text = "你好。";
        let custom_words = vec!["你号".to_string()];
        let result = fuzzy(text, &custom_words, 1.0);
        assert_eq!(result, text);
    }

    fn alias(word: &str, heard: &[&str]) -> WordAlias {
        WordAlias {
            word: word.to_string(),
            heard: heard.iter().map(|h| h.to_string()).collect(),
            replace: Some(AliasReplace::Always),
            only_with: Vec::new(),
        }
    }

    #[test]
    fn a_number_heard_is_matched_as_it_is_written() {
        let rewrite = |heard: &str, text: &str| {
            let aliases = [alias("Quillon", &[heard])];
            apply_word_aliases(text, &aliases, &[], None).0
        };
        assert_eq!(rewrite("1,5", "take 15 now"), "take 15 now");
        assert_eq!(rewrite("1,5", "take 1,5, now"), "take Quillon, now");
        assert_eq!(rewrite("mark 3.5", "a mark 3.5.md"), "a Quillon.md");
        assert_eq!(rewrite("10:30", "at 1030 or 10:30."), "at 1030 or Quillon.");
        // A whole number is not the start of a longer one.
        assert_eq!(rewrite("mark 3", "a mark 3.5"), "a mark 3.5");
        assert_eq!(rewrite("mark 3", "a mark 3.md"), "a Quillon.md");
        assert_eq!(rewrite("24/7", "247 or 24/7."), "247 or Quillon.");
        assert_eq!(rewrite("10-4", "104 or 10-4."), "104 or Quillon.");
        assert_eq!(rewrite("104", "10-4 or 104."), "10-4 or Quillon.");
        assert_eq!(rewrite("10-4", "say 10 4 now"), "say Quillon now");
        assert_eq!(rewrite("10 4", "say 10-4 now"), "say Quillon now");
        assert_eq!(rewrite("b12", "take B-12 now"), "take Quillon now");
    }

    #[test]
    fn a_dictionary_word_never_changes_a_number_to_its_own() {
        let spell = |word: &str, text: &str| apply_term_spelling(text, &[word.to_string()], &[]).0;
        for text in ["use version 3.5 now", "at version 3:5 now"] {
            assert_eq!(spell("Version 35", text), text);
        }
        assert_eq!(spell("Version 3.5", "use version 35"), "use version 35");
        assert_eq!(spell("Version 3.5", "use version 3.5."), "use Version 3.5.");
        for text in ["in room 10-4", "in room 1-04"] {
            assert_eq!(spell("Room 104", text), text);
        }
        assert_eq!(spell("Room 10-4", "in room 104"), "in room 104");
        assert_eq!(spell("Room 10-4", "in room 10 4"), "in Room 10-4");
        assert_eq!(spell("Room 1 2 3", "in room 123"), "in Room 1 2 3");
        assert_eq!(spell("Room 123", "in room 1 2 3"), "in Room 123");
        assert_eq!(spell("H 264", "an h264 file"), "an H 264 file");
        assert_eq!(spell("H264", "an h 264 file"), "an H264 file");
        assert_eq!(spell("H264", "an h-264 file"), "an H264 file");
    }

    #[test]
    fn a_term_heard_in_pieces_is_joined_unless_they_are_ordinary_words() {
        // Another entry of two words changes nothing.
        for more in [&[][..], &["Night Owl"]] {
            let spell = |word: &str, text: &str| {
                let words: Vec<String> = [&[word], more]
                    .concat()
                    .iter()
                    .map(|w| w.to_string())
                    .collect();
                apply_term_spelling(text, &words, &[]).0
            };
            assert_eq!(spell("Seaglass", "a sea glass jar"), "a Seaglass jar");
            assert_eq!(spell("GoPro", "my go pro"), "my GoPro");
            assert_eq!(spell("USB", "a u s b plug"), "a USB plug");
            for (word, text) in [
                ("Isa", "this is a test"),
                ("ISA", "this is a test"),
                ("Ina", "put it in a box"),
                ("Everyone", "every one of them"),
                ("Thea", "the a side"),
            ] {
                assert_eq!(spell(word, text), text);
            }
        }
    }

    #[test]
    fn a_near_miss_never_changes_a_number() {
        let heard = [alias("Quillon", &["version 3.5"])];
        let run = |text: &str| apply_close_matches(text, &[], &heard, 0.3, None, &[]).0;
        for text in [
            "use version 3.6 now",
            "use version 3 now",
            "use version now",
        ] {
            assert_eq!(run(text), text);
        }
        assert_eq!(run("use versoin 3.5 now"), "use Quillon now");
        // "B1 2" is not "B12".
        let heard = [alias("Quillon", &["gate B12"])];
        let run = |text: &str| apply_close_matches(text, &[], &heard, 0.3, None, &[]).0;
        assert_eq!(run("gate B1 2 minutes"), "gate B1 2 minutes");
        assert_eq!(run("gaet B12 in minutes"), "Quillon in minutes");
        let words = ["Marlowe 3.5".to_string()];
        let run = |text: &str| apply_custom_words(text, &words, 0.3, None, &[]).0;
        assert_eq!(
            run("try marlow 3.6 or marlow 3"),
            "try marlow 3.6 or marlow 3"
        );
        assert_eq!(run("try marlow 3.5, now"), "try Marlowe 3.5, now");
    }

    #[test]
    fn an_alias_with_only_with_needs_its_word_in_the_sentence() {
        let redd = WordAlias {
            only_with: vec!["Rover".into()],
            ..alias("Redd", &["red"])
        };
        let aliases = [redd];
        let run = |text: &str| apply_word_aliases(text, &aliases, &[], None).0;
        assert_eq!(
            run("I watched red Rover today."),
            "I watched Redd Rover today."
        );
        assert_eq!(run("Rover, red said so!"), "Rover, Redd said so!");
        assert_eq!(run("Red came over."), "Red came over.");
        assert_eq!(
            run("Red came over. Then Rover left."),
            "Red came over. Then Rover left."
        );
        assert_eq!(
            run("Rover called. red answered? red Rover did."),
            "Rover called. red answered? Redd Rover did."
        );
        assert_eq!(run("Red from rovers"), "Red from rovers");
    }

    #[test]
    fn a_context_word_settles_a_by_context_alias_without_doubt() {
        let entry = WordAlias {
            only_with: vec!["pager".into(), "night shift".into()],
            replace: Some(AliasReplace::ByContext),
            ..alias("Kestral", &["kestrel"])
        };
        let aliases = [entry];
        let run = |text: &str| {
            let sure = vec![false; text.split_whitespace().count()];
            apply_word_aliases(text, &aliases, &[], Some(&sure)).0
        };
        assert_eq!(run("kestrel has the pager"), "Kestral has the pager");
        assert_eq!(run("two pagers for kestrel."), "two pagers for Kestral.");
        assert_eq!(
            run("kestrel took the night shifts"),
            "Kestral took the night shifts"
        );
        assert_eq!(run("a kestrel on the roof"), "a kestrel on the roof");
        // Doubt alone is not enough once the context is defined.
        let text = "a kestrel on the roof";
        assert_eq!(
            apply_word_aliases(text, &aliases, &[], Some(&[true; 5])).0,
            text
        );
    }

    fn swap(heard: &str, word: &str) -> BlockedSwap {
        BlockedSwap {
            heard: heard.to_string(),
            word: word.to_string(),
        }
    }

    #[test]
    fn alias_matches_multi_word_phrase_and_keeps_punctuation() {
        let aliases = [alias("Kubernetes", &["cooper netties"])];
        let (text, changes) =
            apply_word_aliases("we run Cooper Netties, daily", &aliases, &[], None);
        assert_eq!(text, "we run Kubernetes, daily");
        assert_eq!(
            changes,
            vec![WordChange {
                from: "Cooper Netties".to_string(),
                to: "Kubernetes".to_string(),
                kind: ChangeKind::Alias,
                at: None,
            }]
        );
    }

    #[test]
    fn every_heard_variant_becomes_the_one_word() {
        let aliases = [alias("Kubernetes", &["cooper netties", "cube or nettys"])];
        let (text, _) = apply_word_aliases(
            "Cooper Netties today, cube or nettys tomorrow",
            &aliases,
            &[],
            None,
        );
        assert_eq!(text, "Kubernetes today, Kubernetes tomorrow");
    }

    #[test]
    fn alias_keeps_whitespace_and_unrelated_words() {
        let aliases = [alias("PostgreSQL", &["post grass"])];
        let (text, changes) = apply_word_aliases(
            "the  post office\nand post grass  rock",
            &aliases,
            &[],
            None,
        );
        assert_eq!(text, "the  post office\nand PostgreSQL  rock");
        assert_eq!(changes.len(), 1);
        let (same, none) = apply_word_aliases("post office grass", &aliases, &[], None);
        assert_eq!(same, "post office grass");
        assert!(none.is_empty());
    }

    #[test]
    fn fuzzy_pass_keeps_the_word_before_a_term() {
        let words = vec!["Charlestown".to_string(), "Montfichet".to_string()];
        for (input, expected) in [
            ("the teacher in charlestown", "the teacher in Charlestown"),
            ("cried a montfichet", "cried a Montfichet"),
        ] {
            let (text, _) = apply_custom_words(input, &words, 0.18, None, &[]);
            assert_eq!(text, expected);
        }
        // A term that really spans an ordinary word still matches it.
        let joined = vec!["ChargeBee".to_string()];
        let (text, _) = apply_custom_words("we use Charge Bee", &joined, 0.18, None, &[]);
        assert_eq!(text, "we use ChargeBee");
    }

    #[test]
    fn everyday_phrase_needs_every_word_common() {
        assert!(is_everyday_phrase("any one"));
        assert!(is_everyday_phrase("post-office"));
        assert!(!is_everyday_phrase("cube or net"));
        assert!(!is_everyday_phrase("cooper netties"));
        assert!(!is_everyday_phrase("shiv on"));
        assert!(!is_everyday_phrase("b"));
        assert!(!is_everyday_phrase("  "));
        // "I" and "a" are words, not fragments: a rule on them waits for doubt.
        assert!(is_everyday_phrase("I"));
        assert!(is_everyday_phrase("a"));
    }

    #[test]
    fn alias_matches_hyphenated_output_but_not_joined_words() {
        let aliases = [
            alias("PostgreSQL", &["post grass"]),
            alias("X", &["any one"]),
        ];
        let (text, changes) = apply_word_aliases("ran post-grass. anyone?", &aliases, &[], None);
        assert_eq!(text, "ran PostgreSQL. anyone?");
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].from, "post-grass");
        let hyphen_heard = [alias("PostgreSQL", &["post-grass"])];
        let (spaced, _) = apply_word_aliases("ran post grass today", &hyphen_heard, &[], None);
        assert_eq!(spaced, "ran PostgreSQL today");
    }

    #[test]
    fn alias_does_not_cross_punctuation_inside_the_phrase() {
        let aliases = [alias("PostgreSQL", &["post grass"])];
        let (text, changes) = apply_word_aliases("post, grass", &aliases, &[], None);
        assert_eq!(text, "post, grass");
        assert!(changes.is_empty());
    }

    #[test]
    fn alias_spelling_is_authoritative_and_lowercase_words_take_the_case() {
        let aliases = [
            alias("PostgreSQL", &["post grass"]),
            alias("kubectl", &["cube cuddle"]),
        ];
        assert_eq!(
            apply_word_aliases("POST GRASS", &aliases, &[], None).0,
            "PostgreSQL"
        );
        assert_eq!(
            apply_word_aliases("Cube cuddle apply", &aliases, &[], None).0,
            "Kubectl apply"
        );
        assert_eq!(
            apply_word_aliases("run cube cuddle now", &aliases, &[], None).0,
            "run kubectl now"
        );
        assert_eq!(
            apply_word_aliases("CUBE CUDDLE", &aliases, &[], None).0,
            "KUBECTL"
        );
    }

    #[test]
    fn alias_longest_phrase_wins() {
        let aliases = [
            alias("Netties", &["netties"]),
            alias("Kubernetes", &["cooper netties"]),
        ];
        assert_eq!(
            apply_word_aliases("cooper netties", &aliases, &[], None).0,
            "Kubernetes"
        );
    }

    #[test]
    fn a_term_with_a_file_ending_is_left_whole() {
        let aliases = [
            alias("Paper Plane Studio", &["studio"]),
            alias("Paperplane.js", &["paperplane js"]),
        ];
        for text in [
            "open Paper Plane Studio",
            "open Paper Plane Studio.app now",
            "open Paperplane.js",
        ] {
            assert_eq!(apply_word_aliases(text, &aliases, &[], None).0, text);
        }
        assert_eq!(
            apply_word_aliases("open studio.app", &aliases, &[], None).0,
            "open Paper Plane Studio.app"
        );
    }

    #[test]
    fn alias_skips_blocked_pairs() {
        let aliases = [alias("PostgreSQL", &["post grass"])];
        let blocked = [swap("Post Grass", "postgresql")];
        let (text, changes) = apply_word_aliases("use post grass", &aliases, &blocked, None);
        assert_eq!(text, "use post grass");
        assert!(changes.is_empty());
    }

    #[test]
    fn a_by_context_alias_without_proofreading_waits_for_doubt() {
        let mut a = alias("Ghostwriter", &["coast writer"]);
        a.replace = Some(AliasReplace::ByContext);
        let aliases = [a];
        let text = "open coast writer now";
        let doubted = [false, true, true, false];
        assert_eq!(
            apply_word_aliases(text, &aliases, &[], Some(&doubted)).0,
            "open Ghostwriter now"
        );
        let sure = [false; 4];
        assert_eq!(apply_word_aliases(text, &aliases, &[], Some(&sure)).0, text);
    }

    #[test]
    fn when_unsure_alias_needs_every_word_flagged() {
        let mut a = alias("Kubernetes", &["cooper netties"]);
        a.replace = Some(AliasReplace::WhenUnsure);
        let aliases = [a];
        let text = "we run cooper netties now";
        let flagged = [false, false, true, true, false];
        assert_eq!(
            apply_word_aliases(text, &aliases, &[], Some(&flagged)).0,
            "we run Kubernetes now"
        );
        let partial = [false, false, true, false, false];
        assert_eq!(
            apply_word_aliases(text, &aliases, &[], Some(&partial)).0,
            text
        );
        let none = [false; 5];
        assert_eq!(apply_word_aliases(text, &aliases, &[], Some(&none)).0, text);
        assert_eq!(apply_word_aliases(text, &aliases, &[], None).0, text);
        assert_eq!(apply_word_aliases(text, &aliases, &[], Some(&[])).0, text);
    }

    #[test]
    fn always_alias_ignores_flags() {
        let aliases = [alias("Kubernetes", &["cooper netties"])];
        let text = "we run cooper netties now";
        let none = [false; 5];
        assert_eq!(
            apply_word_aliases(text, &aliases, &[], Some(&none)).0,
            "we run Kubernetes now"
        );
        assert_eq!(
            apply_word_aliases(text, &aliases, &[], None).0,
            "we run Kubernetes now"
        );
    }

    #[test]
    fn replace_mode_defaults_from_each_heard_phrase() {
        let mut everyday = alias("Kubernetes", &["any one"]);
        assert!(is_everyday_phrase("any one"));
        everyday.replace = None;
        assert_eq!(everyday.replace_for("any one"), AliasReplace::WhenUnsure);
        let mut odd = alias("Kubernetes", &["cooper netties"]);
        assert!(!is_everyday_phrase("cooper netties"));
        odd.replace = None;
        assert_eq!(odd.replace_for("cooper netties"), AliasReplace::Always);
        everyday.replace = Some(AliasReplace::Always);
        assert_eq!(everyday.replace_for("any one"), AliasReplace::Always);
        odd.replace = Some(AliasReplace::WhenUnsure);
        assert_eq!(odd.replace_for("cooper netties"), AliasReplace::WhenUnsure);
    }

    #[test]
    fn an_everyday_form_does_not_hold_back_the_entry_s_other_forms() {
        // The model was sure of every word (no unsure flags).
        let mut both = alias("Kubernetes", &["any one", "coopernetties", "cube or net"]);
        both.replace = None;
        let aliases = vec![both];
        let sure = [false; 8];
        for (text, want) in [
            ("we run coopernetties now", "we run Kubernetes now"),
            ("we run cube or net now", "we run Kubernetes now"),
            ("we run any one now", "we run any one now"),
        ] {
            let flags = &sure[..text.split_whitespace().count()];
            assert_eq!(apply_word_aliases(text, &aliases, &[], Some(flags)).0, want);
        }
    }

    #[test]
    fn fuzzy_reports_its_changes() {
        let words = vec!["PostgreSQL".to_string()];
        let (text, changes) = apply_custom_words("we use postgress daily", &words, 0.18, None, &[]);
        assert_eq!(text, "we use PostgreSQL daily");
        assert_eq!(
            changes,
            vec![WordChange {
                from: "postgress".to_string(),
                to: "PostgreSQL".to_string(),
                kind: ChangeKind::CloseMatch,
                at: None,
            }]
        );
    }

    #[test]
    fn fuzzy_returns_untouched_text_when_nothing_changes() {
        let words = vec!["PostgreSQL".to_string()];
        let (text, changes) = apply_custom_words("nothing  to\nchange", &words, 0.18, None, &[]);
        assert_eq!(text, "nothing  to\nchange");
        assert!(changes.is_empty());
    }

    #[test]
    fn fuzzy_only_changes_eligible_words() {
        let words = vec!["PostgreSQL".to_string()];
        let text = "we use postgress daily";
        let none = [false; 4];
        assert_eq!(
            apply_custom_words(text, &words, 0.18, Some(&none), &[]).0,
            text
        );
        let some = [false, false, true, false];
        assert_eq!(
            apply_custom_words(text, &words, 0.18, Some(&some), &[]).0,
            "we use PostgreSQL daily"
        );
        // A short slice leaves the rest ineligible.
        assert_eq!(
            apply_custom_words(text, &words, 0.18, Some(&[false]), &[]).0,
            text
        );
    }

    #[test]
    fn fuzzy_ngram_needs_every_word_eligible() {
        let words = vec!["ChargeBee".to_string()];
        let text = "we use Charge B daily";
        let half = [false, false, true, false, false];
        assert_eq!(
            apply_custom_words(text, &words, 0.5, Some(&half), &[]).0,
            text
        );
        let both = [false, false, true, true, false];
        assert_eq!(
            apply_custom_words(text, &words, 0.5, Some(&both), &[]).0,
            "we use ChargeBee daily"
        );
    }

    #[test]
    fn fuzzy_skips_blocked_pairs() {
        let words = vec!["PostgreSQL".to_string()];
        let blocked = [swap("postgress", "PostgreSQL")];
        let (text, changes) =
            apply_custom_words("we use postgress daily", &words, 0.18, None, &blocked);
        assert_eq!(text, "we use postgress daily");
        assert!(changes.is_empty());
    }

    #[test]
    fn a_compound_word_splits_at_punctuation_inside_it() {
        assert_eq!(split_compound("kestral.md"), ("kestral", ".md"));
        assert_eq!(split_compound("(notes.md)."), ("(notes", ".md)."));
        assert_eq!(split_compound("example.com/x"), ("example", ".com/x"));
        assert_eq!(split_compound("moth-coat"), ("moth-coat", ""));
        assert_eq!(split_compound("Rover's"), ("Rover's", ""));
        assert_eq!(split_compound("done."), ("done.", ""));
        assert_eq!(split_compound("U.S."), ("U.S.", ""));
    }

    #[test]
    fn letters_spelled_out_one_by_one_are_recognized() {
        assert!(is_spelled_out("K-E-S-T-R-A-L"));
        assert!(is_spelled_out("U.N.R.A.Y.E.D."));
        assert!(is_spelled_out("(V-E-X-A),"));
        assert!(!is_spelled_out("A"));
        assert!(!is_spelled_out("X-ray"));
        assert!(!is_spelled_out("T-shirt"));
        assert!(!is_spelled_out("1-2"));
    }

    #[test]
    fn a_correction_keeps_what_follows_the_word() {
        let words = vec!["Kestrel".to_string()];
        for (input, expected) in [
            ("open kestrel.md now", "open Kestrel.md now"),
            ("open kestral.md now", "open Kestrel.md now"),
            ("see (kestral.md).", "see (Kestrel.md)."),
        ] {
            assert_eq!(fuzzy(input, &words, 0.18), expected, "{input}");
        }
        // ".md" ends a phrase: "notes" is not joined to the next word.
        let words = vec!["ChargeBee".to_string()];
        assert_eq!(fuzzy("charge.md b daily", &words, 0.5), "charge.md b daily");

        let aliases = [alias("Kestrel", &["kestral"])];
        assert_eq!(
            apply_word_aliases("edit kestral.md please", &aliases, &[], None).0,
            "edit Kestrel.md please"
        );
    }

    #[test]
    fn spelled_out_letters_are_never_corrected() {
        let words = vec!["Kestrel".to_string()];
        for text in [
            "it is K-E-S-T-R-A-L",
            "it is U.N.R.A.Y.E.D.",
            "it is U-N-R-A-I-D",
        ] {
            assert_eq!(fuzzy(text, &words, 0.18), text);
        }
        let heard = [alias("Kestrel", &["kestral"])];
        let (text, _) = close_with_heard("say K-E-S-T-R-A-L", &["Kestrel"], &heard, None, &[]);
        assert_eq!(text, "say K-E-S-T-R-A-L");
        assert_eq!(
            apply_word_aliases("say K-E-S-T-R-A-L", &heard, &[], None).0,
            "say K-E-S-T-R-A-L"
        );
        // A heard phrase spelled out the same way is the person's own rule.
        let vexa = [alias("VEXA", &["V-E-X-A"])];
        assert_eq!(
            apply_word_aliases("hi V-E-X-A", &vexa, &[], None).0,
            "hi VEXA"
        );
    }

    fn close_with_heard(
        text: &str,
        words: &[&str],
        heard: &[WordAlias],
        eligible: Option<&[bool]>,
        blocked: &[BlockedSwap],
    ) -> (String, Vec<WordChange>) {
        let words: Vec<String> = words.iter().map(|w| w.to_string()).collect();
        apply_close_matches(text, &words, heard, 0.18, eligible, blocked)
    }

    #[test]
    fn close_match_compares_against_heard_phrases() {
        let heard = [alias("Moss Code", &["moth code"])];
        let (text, changes) =
            close_with_heard("moth-coat artifacts", &["Moss Code"], &heard, None, &[]);
        assert_eq!(text, "Moss Code artifacts");
        assert_eq!(
            changes,
            vec![WordChange {
                from: "moth-coat".to_string(),
                to: "Moss Code".to_string(),
                kind: ChangeKind::CloseMatch,
                at: None,
            }]
        );
        // An entry with no word of its own in the list works the same.
        assert_eq!(
            close_with_heard("moth-coat artifacts", &[], &heard, None, &[]).0,
            "Moss Code artifacts"
        );
        // A heard phrase's letters run together are matched here: only its
        // exact words are left to the alias pass.
        let post = [alias("PostgreSQL", &["post gress"])];
        assert_eq!(
            close_with_heard(
                "we run postgress on two nodes",
                &["PostgreSQL"],
                &post,
                None,
                &[]
            )
            .0,
            "we run PostgreSQL on two nodes"
        );
        // And the dictionary word still matches by itself.
        assert_eq!(
            close_with_heard("we use moss-code daily", &["Moss Code"], &heard, None, &[]).0,
            "we use Moss Code daily"
        );
    }

    #[test]
    fn heard_phrase_matches_follow_the_eligibility_flags() {
        let heard = [alias("Moss Code", &["moth code"])];
        let words = ["Moss Code"];
        let text = "moth-coat artifacts";
        assert_eq!(
            close_with_heard(text, &words, &heard, Some(&[false, true]), &[]).0,
            text
        );
        assert_eq!(
            close_with_heard(text, &words, &heard, Some(&[true, false]), &[]).0,
            "Moss Code artifacts"
        );
    }

    #[test]
    fn heard_phrase_matches_leave_everyday_text_and_exact_phrases_alone() {
        let heard = [alias("Postgres", &["post grass"])];
        // Every word is an ordinary one, so this is ordinary text.
        let text = "the post glass broke";
        assert_eq!(close_with_heard(text, &[], &heard, None, &[]).0, text);
        // An exact heard phrase belongs to the alias pass and its rules.
        let exact = "we say post grass daily";
        assert_eq!(close_with_heard(exact, &[], &heard, None, &[]).0, exact);
        // Nor a word that already holds the term, which would lose the rest.
        let sequel = [alias("PostgreSQL", &["postgres sequel"])];
        let glued = "PostgreSQLServer needs a restart";
        assert_eq!(
            apply_close_matches(glued, &[], &sequel, 0.30, None, &[]).0,
            glued
        );
        // Nor everyday words close to a phrase, "a" included.
        let grafana = [alias("Grafana", &["graph fauna"])];
        let slide = "the graph on a slide was clear";
        assert_eq!(close_with_heard(slide, &[], &grafana, None, &[]).0, slide);
        // A phrase too short to compare safely is not used.
        let short = [alias("Pi", &["pie"])];
        assert_eq!(
            close_with_heard("a pie here", &[], &short, None, &[]).0,
            "a pie here"
        );
    }

    #[test]
    fn heard_phrase_matches_skip_blocked_pairs() {
        let heard = [alias("Moss Code", &["moth code"])];
        let blocked = [swap("moth-coat", "Moss Code")];
        let text = "moth-coat artifacts";
        let (out, changes) = close_with_heard(text, &["Moss Code"], &heard, None, &blocked);
        assert_eq!(out, text);
        assert!(changes.is_empty());
    }

    /// The names pass, then the close-match pass the way the pipeline runs
    /// them: eligible words are the unsure ones the context did not keep.
    fn names_then_close(text: &str, words: &[&str], unsure: bool) -> (String, NameContext) {
        let words: Vec<String> = words.iter().map(|w| w.to_string()).collect();
        let context = apply_names_by_context(text, &words, 0.18, &[]);
        let eligible: Vec<bool> = context.keep.iter().map(|keep| unsure && !keep).collect();
        let (fixed, _) = apply_custom_words(&context.text, &words, 0.18, Some(&eligible), &[]);
        (fixed, context)
    }

    const NAMES: [&str; 2] = ["Gollege", "Will"];

    #[test]
    fn person_cues_choose_the_name() {
        let cases = [
            (
                "my friend college is coming over",
                "my friend Gollege is coming over",
            ),
            ("college said he'd be late", "Gollege said he'd be late"),
            ("me and will went fishing", "me and Will went fishing"),
            ("hey will can you come", "hey Will can you come"),
            (
                "his name is will and he is nice",
                "his name is Will and he is nice",
            ),
            ("we met will yesterday", "we met Will yesterday"),
            (
                "my friend college's dog barked",
                "my friend Gollege's dog barked",
            ),
        ];
        for (input, expected) in cases {
            let (out, context) = names_then_close(input, &NAMES, false);
            assert_eq!(out, expected, "{input}");
            assert_eq!(context.text, expected, "{input}");
            assert_eq!(context.changes.len(), 1, "{input}");
            assert_eq!(context.changes[0].kind, ChangeKind::Name);
        }
    }

    #[test]
    fn word_cues_keep_the_everyday_word_even_when_unsure() {
        let cases = [
            "I went to college last year",
            "the college has a new campus",
            "he is in college now",
            "a community college near me",
        ];
        for input in cases {
            let (out, context) = names_then_close(input, &NAMES, true);
            assert_eq!(out, input, "{input}");
            assert!(context.changes.is_empty(), "{input}");
            assert!(context.keep.contains(&true), "{input}");
        }
    }

    #[test]
    fn word_cues_leave_a_dictionary_spelling_of_the_same_word() {
        let words = ["Slack"];
        let (out, context) = names_then_close("post it in the slack channel", &words, true);
        assert_eq!(out, "post it in the Slack channel");
        assert!(!context.keep.contains(&true));
    }

    #[test]
    fn a_tie_changes_nothing() {
        // Sure words with no cue either way: neither pass touches them.
        let cases = [
            "I will call you",
            "will you come tomorrow",
            "college",
            "I like college a lot",
            "I saw Will yesterday",
            "College is expensive these days.",
            "college's tuition went up",
            "he did it with will and grit",
        ];
        for input in cases {
            let (out, context) = names_then_close(input, &NAMES, false);
            assert_eq!(out, input, "{input}");
            assert!(context.changes.is_empty(), "{input}");
            assert!(!context.keep.contains(&true), "{input}");
        }
        // An unsure everyday word with no cue stays what it was heard as.
        for input in ["college", "I like college a lot"] {
            let (out, context) = names_then_close(input, &NAMES, true);
            assert_eq!(out, input, "{input}");
            assert!(context.changes.is_empty(), "{input}");
        }
    }

    #[test]
    fn names_by_context_needs_a_listed_word_and_a_plain_name() {
        let words: Vec<String> = ["Gollege", "NASA", "McDonald"]
            .iter()
            .map(|w| w.to_string())
            .collect();
        // Not an everyday word, so there is nothing to choose between.
        let heard = apply_names_by_context("my friend gollege is here", &words, 0.18, &[]);
        assert!(heard.changes.is_empty());
        // Names with inner capitals or all capitals are not chosen by context.
        let caps = apply_names_by_context("my friend nasa is here", &words, 0.18, &[]);
        assert!(caps.changes.is_empty());
        // No names at all.
        let none = apply_names_by_context("my friend college is here", &[], 0.18, &[]);
        assert_eq!(none.text, "my friend college is here");
    }

    #[test]
    fn names_by_context_skips_blocked_swaps_and_keeps_spacing() {
        let words = vec!["Gollege".to_string()];
        let blocked = [swap("college", "Gollege")];
        let text = "my friend college is coming";
        assert_eq!(
            apply_names_by_context(text, &words, 0.18, &blocked).text,
            text
        );
        let spaced = "my friend  college,\nis coming";
        let out = apply_names_by_context(spaced, &words, 0.18, &[]);
        assert_eq!(out.text, "my friend  Gollege,\nis coming");
    }

    fn token(text: &str, p: f32, word_index: i32) -> Token {
        Token {
            text: text.to_string(),
            p,
            word_index,
            ..Default::default()
        }
    }

    fn word(text: &str, first_token: i32, n_tokens: i32) -> Word {
        Word {
            text: text.to_string(),
            first_token,
            n_tokens,
            ..Default::default()
        }
    }

    fn conf(key: &str, p: f32) -> WordConfidence {
        WordConfidence {
            key: key.to_string(),
            p,
        }
    }

    #[test]
    fn word_confidence_is_the_lowest_token_probability() {
        let tokens = vec![
            token(" post", 0.9, 0),
            token("gress", 0.3, 0),
            token(" daily", 0.95, 1),
        ];
        let words = vec![word("postgress", 0, 2), word("daily.", 2, 1)];
        let out = word_confidences(&words, &tokens);
        assert_eq!(out, vec![conf("postgress", 0.3), conf("daily", 0.95)]);
    }

    #[test]
    fn word_confidence_is_nan_when_any_token_has_none() {
        let tokens = vec![token("a", 0.9, 0), token("b", f32::NAN, 0)];
        let out = word_confidences(&[word("ab", 0, 2)], &tokens);
        assert_eq!(out.len(), 1);
        assert!(out[0].p.is_nan());
        // A word pointing outside the tokens is unknown, not a panic.
        let out = word_confidences(&[word("zz", 5, 2)], &tokens);
        assert!(out[0].p.is_nan());
    }

    #[test]
    fn word_confidence_groups_tokens_without_word_rows() {
        let tokens = vec![
            token(" post", 0.8, 0),
            token("gress", 0.2, 0),
            token(" daily", 0.9, 1),
        ];
        let out = word_confidences(&[], &tokens);
        assert_eq!(out, vec![conf("postgress", 0.2), conf("daily", 0.9)]);
        assert!(word_confidences(&[], &[]).is_empty());
    }

    #[test]
    fn alignment_pairs_words_in_order() {
        let c = [conf("we", 0.9), conf("use", 0.8), conf("postgress", 0.2)];
        let got = align_confidences(&["We", "use", "postgress."], &c);
        assert_eq!(got, vec![Some(0.9), Some(0.8), Some(0.2)]);
    }

    #[test]
    fn alignment_marks_misaligned_and_nan_words_unknown() {
        // The text gained a word the model never wrote ("Kubernetes").
        let c = [conf("we", 0.9), conf("run", f32::NAN), conf("daily", 0.7)];
        let got = align_confidences(&["we", "run", "Kubernetes", "daily"], &c);
        assert_eq!(got, vec![Some(0.9), None, None, Some(0.7)]);
        // Nothing to align with.
        assert_eq!(align_confidences(&["a", "b"], &[]), vec![None, None]);
        // Punctuation-only words are unknown and do not consume a row.
        assert_eq!(
            align_confidences(&["--", "ok"], &[conf("ok", 0.4)]),
            vec![None, Some(0.4)]
        );
    }

    #[test]
    fn unsure_flags_follow_confidence_and_prompting() {
        let c = [conf("we", 0.95), conf("use", 0.2)];
        // Known confidences decide, whether or not the model was prompted.
        assert_eq!(unsure_word_flags("we use", &c, true), vec![false, true]);
        assert_eq!(unsure_word_flags("we use", &c, false), vec![false, true]);
        // Unknown words are checked only when the model was not prompted.
        assert_eq!(unsure_word_flags("we use", &[], true), vec![false, false]);
        assert_eq!(unsure_word_flags("we use", &[], false), vec![true, true]);
    }
}

#[cfg(test)]
mod term_spelling_tests {
    use super::*;

    fn terms(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    #[test]
    fn spaced_words_take_the_terms_spelling() {
        let (out, ch) = apply_term_spelling("night owl labs", &terms(&["Night Owl Labs"]), &[]);
        assert_eq!(out, "Night Owl Labs");
        assert_eq!(ch.len(), 1);
        assert_eq!(ch[0].kind, ChangeKind::Spelling);
    }

    #[test]
    fn joined_word_and_trailing_punctuation() {
        let (out, _) = apply_term_spelling("nightowl labs.", &terms(&["Night Owl Labs"]), &[]);
        assert_eq!(out, "Night Owl Labs.");
    }

    #[test]
    fn common_word_left_alone() {
        let (out, ch) = apply_term_spelling("the signal was weak", &terms(&["Signal"]), &[]);
        assert_eq!(out, "the signal was weak");
        assert!(ch.is_empty());
    }

    #[test]
    fn internal_capital_term_applies() {
        let (out, _) = apply_term_spelling("my iphone", &terms(&["iPhone"]), &[]);
        assert_eq!(out, "my iPhone");
    }

    #[test]
    fn already_correct_records_nothing() {
        let (out, ch) = apply_term_spelling("We use Kubernetes.", &terms(&["Kubernetes"]), &[]);
        assert_eq!(out, "We use Kubernetes.");
        assert!(ch.is_empty());
    }

    #[test]
    fn an_undone_term_with_marks_stays_undone() {
        let (_, made) = apply_term_spelling("I wrote c++ code", &terms(&["C++"]), &[]);
        let blocked = [BlockedSwap {
            heard: made[0].from.clone(),
            word: made[0].to.clone(),
        }];
        let (out, again) = apply_term_spelling("I wrote c++ code", &terms(&["C++"]), &blocked);
        assert_eq!(out, "I wrote c++ code");
        assert!(again.is_empty());
    }

    #[test]
    fn blocked_swap_respected() {
        let blocked = vec![BlockedSwap {
            heard: "kubernetes".to_string(),
            word: "Kubernetes".to_string(),
        }];
        let (out, ch) = apply_term_spelling("kubernetes", &terms(&["Kubernetes"]), &blocked);
        assert_eq!(out, "kubernetes");
        assert!(ch.is_empty());
    }

    #[test]
    fn only_matching_words_inside_a_phrase_change() {
        let (out, _) = apply_term_spelling(
            "we met at night owl labs yesterday, ok",
            &terms(&["Night Owl Labs"]),
            &[],
        );
        assert_eq!(out, "we met at Night Owl Labs yesterday, ok");
    }
}

#[cfg(test)]
mod split_merged_words_tests {
    use super::*;

    fn keep(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    #[test]
    fn splits_two_glued_words() {
        let (out, ch) = split_merged_words("The BookRed Archive stalled", &[], &[]);
        assert_eq!(out, "The Book Red Archive stalled");
        assert_eq!(ch.len(), 1);
        assert_eq!(ch[0].from, "BookRed");
        assert_eq!(ch[0].to, "Book Red");
    }

    #[test]
    fn leaves_brands_and_kept_words() {
        for (text, k) in [
            ("Watch it on YouTube.", vec![]),
            ("I use QuillDesk", keep(&["QuillDesk"])),
            ("BookRed", keep(&["BookRed"])),
            ("BookRed", keep(&["Book Red"])),
        ] {
            let (out, ch) = split_merged_words(text, &k, &[]);
            assert_eq!(out, text);
            assert!(ch.is_empty());
        }
    }

    #[test]
    fn leaves_other_shapes() {
        let text = "iPhone WebRTC JavaFX snake_case ZorbRed Book2Red";
        let (out, ch) = split_merged_words(text, &[], &[]);
        assert_eq!(out, text);
        assert!(ch.is_empty());
    }

    #[test]
    fn keeps_punctuation() {
        let (out, _) = split_merged_words("(BookRed),", &[], &[]);
        assert_eq!(out, "(Book Red),");
    }

    #[test]
    fn respects_blocked_swaps() {
        let blocked = vec![BlockedSwap {
            heard: "BookRed".to_string(),
            word: "Book Red".to_string(),
        }];
        let (out, ch) = split_merged_words("The BookRed Archive", &[], &blocked);
        assert_eq!(out, "The BookRed Archive");
        assert!(ch.is_empty());
    }

    #[test]
    fn brand_list_is_sorted() {
        assert!(CAMEL_CASE_BRANDS.windows(2).all(|w| w[0] < w[1]));
    }
}

#[cfg(test)]
mod fragment_period_tests {
    use super::strip_fragment_period as strip;

    #[test]
    fn a_fragment_loses_its_period() {
        assert_eq!(strip("Comfy UI."), "Comfy UI");
        assert_eq!(strip("Thanks."), "Thanks");
        assert_eq!(strip("Kubernetes cluster."), "Kubernetes cluster");
        assert_eq!(
            strip("The Harbor Fitness Center."),
            "The Harbor Fitness Center"
        );
    }

    #[test]
    fn a_sentence_keeps_its_period() {
        assert_eq!(strip("I agree."), "I agree.");
        assert_eq!(strip("It works."), "It works.");
        assert_eq!(strip("Dogs are loud."), "Dogs are loud.");
        assert_eq!(strip("That one."), "That one.");
        assert_eq!(strip("Don't."), "Don't.");
        assert_eq!(strip("Sam's car."), "Sam's car.");
        assert_eq!(strip("Sam\u{2019}s car."), "Sam\u{2019}s car.");
        assert_eq!(strip("Make coffee."), "Make coffee.");
    }

    #[test]
    fn other_endings_and_long_text_are_untouched() {
        assert_eq!(strip("Yes?"), "Yes?");
        assert_eq!(strip("Wow!"), "Wow!");
        assert_eq!(strip("Well..."), "Well...");
        assert_eq!(strip("Well\u{2026}"), "Well\u{2026}");
        assert_eq!(strip("Comfy UI"), "Comfy UI");
        assert_eq!(
            strip("Notes from the weekly design meeting."),
            "Notes from the weekly design meeting."
        );
        assert_eq!(strip("Hello. Thanks."), "Hello. Thanks.");
        assert_eq!(strip("Really? Thanks."), "Really? Thanks.");
        assert_eq!(strip("."), ".");
        assert_eq!(strip(""), "");
    }

    #[test]
    fn a_decimal_or_acronym_is_not_a_sentence_end() {
        assert_eq!(strip("Version 3.5."), "Version 3.5");
        assert_eq!(strip("Python 3.12 docs."), "Python 3.12 docs");
    }

    #[test]
    fn a_trailing_space_stays_after_the_text() {
        assert_eq!(strip("Comfy UI. "), "Comfy UI ");
        assert_eq!(strip("I agree. "), "I agree. ");
    }
}

#[cfg(test)]
mod restart_removal_tests {
    use super::remove_restarts;
    use crate::settings::RestartRemoval::{Careful, Off, Thorough};

    /// (input, careful output, thorough output)
    const CASES: &[(&str, &str, &str)] = &[
        (
            "I wouldn't share it with you if I didn't, if I wouldn't be willing to accept the PR.",
            "I wouldn't share it with you if I wouldn't be willing to accept the PR.",
            "I wouldn't share it with you if I wouldn't be willing to accept the PR.",
        ),
        (
            "If you can, if you want to come, that's great.",
            "If you can, if you want to come, that's great.",
            "If you can, if you want to come, that's great.",
        ),
        (
            "I came, I saw, I conquered.",
            "I came, I saw, I conquered.",
            "I came, I saw, I conquered.",
        ),
        (
            "Come on, come on, let's go.",
            "Come on, come on, let's go.",
            "Come on, come on, let's go.",
        ),
        (
            "I was, I was going to call you.",
            "I was going to call you.",
            "I was going to call you.",
        ),
        (
            "We should, we could try it tomorrow.",
            "We could try it tomorrow.",
            "We could try it tomorrow.",
        ),
        (
            "Put it in the, in the top drawer.",
            "Put it in the top drawer.",
            "Put it in the top drawer.",
        ),
        (
            "It's on the, it's on the left side.",
            "It's on the left side.",
            "It's on the left side.",
        ),
        (
            "I think, I think that's right.",
            "I think that's right.",
            "I think that's right.",
        ),
        ("Yes, yes, yes.", "Yes, yes, yes.", "Yes, yes, yes."),
        (
            "For the kids, for the parents, for everyone.",
            "For the kids, for the parents, for everyone.",
            "For the kids, for the parents, for everyone.",
        ),
        (
            "If it rains, if it snows, we stay home.",
            "If it rains, if it snows, we stay home.",
            "If it rains, if it snows, we stay home.",
        ),
        (
            "I don't know, I don't care.",
            "I don't know, I don't care.",
            "I don't know, I don't care.",
        ),
        (
            "You can, you should come with us.",
            "You should come with us.",
            "You should come with us.",
        ),
        (
            "She said that, she said it twice.",
            "She said that, she said it twice.",
            "She said it twice.",
        ),
        (
            "The more you know, the more you grow.",
            "The more you know, the more you grow.",
            "The more you know, the more you grow.",
        ),
        (
            "We went to the, we went to the store yesterday.",
            "We went to the store yesterday.",
            "We went to the store yesterday.",
        ),
        (
            "I love you, I love you so much.",
            "I love you so much.",
            "I love you so much.",
        ),
        (
            "To be honest, to be fair, it was fine.",
            "To be honest, to be fair, it was fine.",
            "To be honest, to be fair, it was fine.",
        ),
        (
            "Not now, not ever.",
            "Not now, not ever.",
            "Not now, not ever.",
        ),
        (
            "Let me, let me check that for you.",
            "Let me check that for you.",
            "Let me check that for you.",
        ),
    ];

    #[test]
    fn careful_matches_every_case() {
        for (input, careful, _) in CASES {
            assert_eq!(remove_restarts(input, Careful), *careful, "{input}");
        }
    }

    #[test]
    fn thorough_matches_every_case() {
        for (input, _, thorough) in CASES {
            assert_eq!(remove_restarts(input, Thorough), *thorough, "{input}");
        }
    }

    #[test]
    fn off_returns_the_input_unchanged() {
        for (input, _, _) in CASES {
            assert_eq!(remove_restarts(input, Off), *input);
        }
    }

    #[test]
    fn text_without_a_comma_is_unchanged() {
        let text = "I was I was going to call you.";
        assert_eq!(remove_restarts(text, Careful), text);
        assert_eq!(remove_restarts(text, Thorough), text);
    }

    #[test]
    fn line_breaks_are_preserved() {
        let text = "I was, I was going to call you.\nThanks.\nBye.";
        assert_eq!(
            remove_restarts(text, Careful),
            "I was going to call you.\nThanks.\nBye."
        );
    }

    #[test]
    fn the_next_word_is_capitalized_when_the_cut_started_a_sentence() {
        assert_eq!(
            remove_restarts("Fine. we should, we could try it tomorrow.", Careful),
            "Fine. We could try it tomorrow."
        );
    }

    #[test]
    fn curly_apostrophes_match_straight_ones() {
        assert_eq!(
            remove_restarts("It\u{2019}s on the, it's on the left side.", Careful),
            "It's on the left side."
        );
    }
}

#[cfg(test)]
mod review_tests {
    use super::*;
    use crate::settings::AliasReplace;

    #[test]
    fn a_long_unbroken_word_is_checked_at_once() {
        let started = std::time::Instant::now();
        for word in ["off".repeat(21), "a".repeat(60) + "qz", "off".repeat(4000)] {
            is_listed_english_word(&word);
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
        assert!(!is_listed_english_word(&"off".repeat(4000)));
    }

    #[test]
    fn terms_that_differ_only_in_their_marks_stay_apart() {
        for order in [["C++", "C#"], ["C#", "C++"]] {
            let terms = order.map(str::to_string);
            for (said, want) in [
                ("write c# today", "write C# today"),
                ("write C#, then c++.", "write C#, then C++."),
                ("write C++ today", "write C++ today"),
            ] {
                assert_eq!(apply_term_spelling(said, &terms, &[]).0, want, "{order:?}");
            }
        }
        // A term that isn't in the list is left as it was heard.
        let only = ["C++".to_string()];
        assert_eq!(apply_term_spelling("in C# now", &only, &[]).0, "in C# now");
        assert_eq!(
            apply_custom_words("in C# now", &only, 0.3, None, &[]).0,
            "in C# now"
        );
        // The close-match pass runs on the spelled text and keeps it.
        for order in [["C++", "C#"], ["C#", "C++"]] {
            let terms = order.map(str::to_string);
            for said in ["write C# today", "write C#, then C++."] {
                assert_eq!(
                    apply_custom_words(said, &terms, 0.3, None, &[]).0,
                    said,
                    "{order:?}"
                );
            }
        }
    }

    #[test]
    fn a_heard_phrase_is_not_found_in_a_term_with_marks_of_its_own() {
        let entry = |heard: &str, word: &str| WordAlias {
            word: word.into(),
            heard: vec![heard.into()],
            replace: Some(AliasReplace::Always),
            only_with: Vec::new(),
        };
        let aliases = [entry("C", "C++"), entry("zorp", "Zorp#")];
        for (said, want) in [
            ("write C# today", "write C# today"),
            ("write C#/F# today", "write C#/F# today"),
            ("write C today", "write C++ today"),
            ("write C, then C++.", "write C++, then C++."),
            ("try zorp++ now", "try zorp++ now"),
            ("try zorp, now", "try Zorp#, now"),
            ("try zorp# now", "try Zorp# now"),
        ] {
            assert_eq!(
                apply_word_aliases(said, &aliases, &[], None).0,
                want,
                "{said}"
            );
        }

        // A phrase with marks is that term, and they go with it.
        let aliases = [
            entry("C++", "CPP"),
            entry("F#", "F Sharp"),
            entry("q+", "Q"),
        ];
        for (said, want) in [
            ("use C++ and C", "use CPP and C"),
            ("use c++, then C#.", "use CPP, then C#."),
            ("use (C++)/F# now", "use (CPP)/F# now"),
            ("use F# or f", "use F Sharp or f"),
            ("a Q+ here", "a Q here"),
        ] {
            assert_eq!(
                apply_word_aliases(said, &aliases, &[], None).0,
                want,
                "{said}"
            );
        }
        let (_, changes) = apply_word_aliases("use C++ now", &aliases, &[], None);
        assert_eq!((&*changes[0].from, &*changes[0].to), ("C++", "CPP"));
        let undone = [BlockedSwap {
            heard: "C++".into(),
            word: "CPP".into(),
        }];
        let kept = apply_word_aliases("use C++ now", &aliases, &undone, None);
        assert_eq!(kept.0, "use C++ now");

        // Nor is a word close to it a near miss of it.
        let aliases = [entry("Notepad++", "NPP"), entry("quillbert", "Quilbert")];
        let said = "two notepads and quillbart";
        let close = apply_close_matches(said, &[], &aliases, 0.3, None, &[]).0;
        assert_eq!(close, "two notepads and Quilbert");
    }

    #[test]
    fn a_term_with_marks_is_not_written_into_a_longer_one() {
        let close = |said: &str, terms: &[&str]| {
            let terms: Vec<String> = terms.iter().map(|t| t.to_string()).collect();
            apply_close_matches(said, &terms, &[], 0.3, None, &[]).0
        };
        assert_eq!(close("use C++/CLI now", &["C++"]), "use C++/CLI now");
        assert_eq!(close("use c++ now", &["C++"]), "use C++ now");
        assert_eq!(close("a kestral+hawk", &["Kestrel"]), "a Kestrel+hawk");
    }

    #[test]
    fn a_term_with_its_own_ending_is_not_given_a_second_one() {
        let terms = ["paperplane.js".to_string()];
        for said in ["open paperplane.js now", "open paperplane.js, then stop."] {
            assert_eq!(apply_custom_words(said, &terms, 0.3, None, &[]).0, said);
        }
    }

    #[test]
    fn terms_that_differ_only_in_an_inner_mark_stay_apart() {
        for order in [["AB", "A/B"], ["A/B", "AB"]] {
            let terms = order.map(str::to_string);
            for (said, want) in [
                ("an A/B test", "an A/B test"),
                ("an a/b, then ab.", "an A/B, then AB."),
            ] {
                assert_eq!(apply_term_spelling(said, &terms, &[]).0, want, "{order:?}");
                assert_eq!(
                    apply_custom_words(want, &terms, 0.3, None, &[]).0,
                    want,
                    "{order:?}"
                );
            }
        }
    }

    #[test]
    fn heard_phrases_are_compared_the_way_they_are_matched() {
        assert!(same_heard("blue tooth", "Blue-Tooth"));
        assert!(same_heard("it's here", "its  here"));
        assert!(!same_heard("bluetooth", "blue tooth"));
        assert!(!same_heard("+", "#"));
        assert!(same_heard(" + ", "+"));
        assert!(!same_heard("C", "C++"));
        assert!(!same_heard("C#", "c++"));
        assert!(same_heard("C++ ", "c++"));
        assert!(!same_heard("1,5", "15"));
        assert!(same_heard("Take 1,5.", "take-1,5"));
    }

    #[test]
    fn a_term_with_punctuation_replaces_it_without_doubling() {
        for term in ["C++", "C#", ".NET", "Joomla!"] {
            let terms = [term.to_string()];
            let lower = term.to_lowercase();
            for (said, want) in [
                (format!("we use {lower} now"), format!("we use {term} now")),
                (format!("we use {term} now"), format!("we use {term} now")),
                (
                    format!("we use ({lower}), now"),
                    format!("we use ({term}), now"),
                ),
            ] {
                assert_eq!(apply_term_spelling(&said, &terms, &[]).0, want, "{said}");
            }
        }
    }

    #[test]
    fn a_term_with_its_own_ending_never_gets_it_twice() {
        let alias = |word: &str, heard: &[&str]| WordAlias {
            word: word.to_string(),
            heard: heard.iter().map(|h| h.to_string()).collect(),
            replace: Some(AliasReplace::Always),
            only_with: Vec::new(),
        };
        let term = "Project Paperplane.js".to_string();
        let terms = [term.clone(), "paperplane.js".to_string()];
        let fuzzy = |text: &str| apply_custom_words(text, &terms, 0.18, None, &[]).0;
        for (said, want) in [
            (
                "open Project Paperplane.js now",
                "open Project Paperplane.js now",
            ),
            (
                "open project paperplane.js, now",
                "open Project Paperplane.js, now",
            ),
            (
                "open Project Paperplan.js now",
                "open Project Paperplane.js now",
            ),
            ("open paperplane.js now", "open paperplane.js now"),
        ] {
            assert_eq!(fuzzy(said), want, "{said}");
        }

        // The same for a phrase it is heard as, in one word and in several.
        for word in ["paperplane.js", "Project Paperplane.js"] {
            let aliases = [alias(word, &["paperplane"])];
            let said = format!("open {word}, then paperplane");
            let (text, changes) = apply_word_aliases(&said, &aliases, &[], None);
            assert_eq!(text, format!("open {word}, then {word}"));
            assert_eq!(changes.len(), 1);
        }
        let aliases = [alias("Paperplane.js", &["paper plane"])];
        let (text, _) = apply_word_aliases("open paper plane.js.", &aliases, &[], None);
        assert_eq!(text, "open Paperplane.js.");
        // Undone there, with its ending, it stays undone.
        let undo = |from: &str| BlockedSwap {
            heard: from.to_string(),
            word: "Paperplane.js".to_string(),
        };
        let said = "open paper plane.js now";
        let (_, changes) = apply_word_aliases(said, &aliases, &[], None);
        let blocked = [undo(&changes[0].from)];
        assert_eq!(apply_word_aliases(said, &aliases, &blocked, None).0, said);
        let terms = ["Paperplane.js".to_string()];
        let said = "open Paperplan.js now";
        let (text, changes) = apply_custom_words(said, &terms, 0.18, None, &[]);
        assert_eq!(text, "open Paperplane.js now");
        let blocked = [undo(&changes[0].from)];
        assert_eq!(
            apply_custom_words(said, &terms, 0.18, None, &blocked).0,
            said
        );
        // The ending keeps the dictionary's case.
        let terms = ["README.md", "CONTRIBUTING.md", "notebook.js"].map(String::from);
        for (said, want) in [
            ("open README.md now", "open README.md now"),
            ("open readme.md now", "open README.md now"),
            ("open CONTRIBUTNG.md now", "open CONTRIBUTING.md now"),
            ("Notebook.js is open", "Notebook.js is open"),
            ("NOTEBOOK.js is open", "Notebook.js is open"),
        ] {
            let (text, _) = apply_custom_words(said, &terms, 0.18, None, &[]);
            assert_eq!(text, want, "{said}");
        }
        // More after the ending stays, and the ending is not doubled.
        let aliases = [alias("paperplane.org", &["paperplane"])];
        for said in [
            "see paperplane.org/docs now",
            "see paperplane.org.uk, now",
            "see (paperplane.org/docs).",
        ] {
            assert_eq!(apply_word_aliases(said, &aliases, &[], None).0, said);
        }
        let aliases = [alias("Paperplane.org", &["paper plane"])];
        let said = "see paper plane.org/docs now";
        let (text, changes) = apply_word_aliases(said, &aliases, &[], None);
        assert_eq!(text, "see Paperplane.org/docs now");
        let blocked = [BlockedSwap {
            heard: changes[0].from.clone(),
            word: changes[0].to.clone(),
        }];
        assert_eq!(apply_word_aliases(said, &aliases, &blocked, None).0, said);

        // A longer phrase that begins with another entry's word is heard.
        let aliases = [
            alias("Blue River", &["blue rivet"]),
            alias("BRT", &["blue river transit"]),
            alias("Tide", &["river"]),
        ];
        let (text, _) = apply_word_aliases(
            "take blue river transit by the Blue River now",
            &aliases,
            &[],
            None,
        );
        assert_eq!(text, "take BRT by the Blue River now");

        // Heard for itself, it still takes the entry's spelling.
        let aliases = [alias("Paper Plane", &["paper plane"])];
        let (text, _) = apply_word_aliases("open paper plane now", &aliases, &[], None);
        assert_eq!(text, "open Paper Plane now");
    }
}
