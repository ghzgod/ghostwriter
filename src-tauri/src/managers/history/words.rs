//! Dictionary rewrites stored with an entry, and the text helpers built on
//! them.

use super::model::WordCount;
use crate::audio_toolkit::{build_match_key, ChangeKind, WordChange};
use regex::Regex;
use std::collections::HashSet;

/// The `word_changes` column: JSON, or nothing when there are no rewrites.
pub fn encode(changes: &[WordChange]) -> Option<String> {
    if changes.is_empty() {
        return None;
    }
    serde_json::to_string(changes).ok()
}

/// Reads the column back; anything unreadable counts as no rewrites.
pub fn decode(raw: Option<String>) -> Vec<WordChange> {
    raw.as_deref()
        .and_then(|j| serde_json::from_str(j).ok())
        .unwrap_or_default()
}

/// The reason to show for a stored rewrite. Entries saved before the reasons
/// were told apart call every one but an alias a close match; one that kept
/// the same letters was a spelling fix if the dictionary has the word, and
/// joined words split apart if not.
pub fn reason(change: &WordChange, dictionary: &HashSet<String>) -> ChangeKind {
    let to = build_match_key(&change.to);
    if change.kind != ChangeKind::CloseMatch || to != build_match_key(&change.from) {
        change.kind
    } else if dictionary.contains(&to) {
        ChangeKind::Spelling
    } else {
        ChangeKind::Split
    }
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric()
}

/// Byte span of the first occurrence of `needle` in `text` that is not part
/// of a longer word, ignoring case.
fn first_standalone(text: &str, needle: &str) -> Option<(usize, usize)> {
    if needle.trim().is_empty() {
        return None;
    }
    let pattern = Regex::new(&format!("(?i){}", regex::escape(needle))).ok()?;
    for hit in pattern.find_iter(text) {
        let left_clear = !text[..hit.start()]
            .chars()
            .next_back()
            .is_some_and(is_word_char);
        let right_clear = !text[hit.end()..].chars().next().is_some_and(is_word_char);
        if left_clear && right_clear {
            return Some((hit.start(), hit.end()));
        }
    }
    None
}

/// `text` with the first standalone `to` swapped back to `from`.
pub fn revert(text: &str, from: &str, to: &str) -> Option<String> {
    let (start, end) = first_standalone(text, to)?;
    let mut out = String::with_capacity(text.len() + from.len());
    out.push_str(&text[..start]);
    out.push_str(from);
    out.push_str(&text[end..]);
    Some(out)
}

/// A pattern that matches `word` bounded by non-letters, non-digits or the
/// ends of the text.
fn standalone_pattern(word: &str) -> Option<Regex> {
    let edge = r"[^\p{L}\p{N}]";
    Regex::new(&format!(
        "(?i)(?:^|{edge}){}(?:$|{edge})",
        regex::escape(word)
    ))
    .ok()
}

/// Per distinct dictionary word (case-insensitive, first spelling wins):
/// how many rewrites produced it and how many entry texts contain it.
pub fn tally(words: &[String], entries: &[(String, Vec<WordChange>)]) -> Vec<WordCount> {
    let mut claimed = HashSet::new();
    let tracked: Vec<(&str, String, Option<Regex>)> = words
        .iter()
        .map(|w| w.trim())
        .filter(|w| !w.is_empty())
        .filter_map(|w| {
            let key = w.to_lowercase();
            claimed
                .insert(key.clone())
                .then(|| (w, key, standalone_pattern(w)))
        })
        .collect();

    tracked
        .iter()
        .map(|(word, key, pattern)| {
            let mut seen = 0u32;
            let mut replaced = 0u32;
            for (text, changes) in entries {
                if pattern.as_ref().is_some_and(|p| p.is_match(text)) {
                    seen += 1;
                }
                replaced += changes
                    .iter()
                    .filter(|c| c.to.trim().to_lowercase() == *key)
                    .count() as u32;
            }
            WordCount {
                word: (*word).to_string(),
                replaced,
                seen,
            }
        })
        .collect()
}
