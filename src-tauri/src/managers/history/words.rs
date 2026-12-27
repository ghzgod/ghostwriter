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

/// Whether `c` right after a word makes it another one: "C++", "C#", "R&D".
fn goes_on(c: char) -> bool {
    is_word_char(c) || matches!(c, '+' | '#' | '&')
}

/// Byte spans of `needle` in `text` where it is not part of a longer word,
/// ignoring case.
fn occurrences(text: &str, needle: &str) -> Vec<(usize, usize)> {
    if needle.trim().is_empty() {
        return Vec::new();
    }
    let Ok(pattern) = Regex::new(&format!("(?i){}", regex::escape(needle))) else {
        return Vec::new();
    };
    pattern
        .find_iter(text)
        .filter(|hit| {
            !text[..hit.start()]
                .chars()
                .next_back()
                .is_some_and(|c| is_word_char(c) || c == '&')
                && !text[hit.end()..].chars().next().is_some_and(goes_on)
        })
        .map(|hit| (hit.start(), hit.end()))
        .collect()
}

/// Which occurrence of `to` in `text` starts at byte `start`.
pub fn occurrence_at(text: &str, to: &str, start: usize) -> Option<u32> {
    let hits = occurrences(text, to);
    let at = hits.iter().position(|hit| hit.0 == start)?;
    u32::try_from(at).ok()
}

/// The words of `text` with their byte offsets, without outer punctuation.
fn words_of(text: &str) -> Vec<(usize, &str)> {
    text.split_whitespace()
        .map(|w| {
            let start = w.as_ptr() as usize - text.as_ptr() as usize;
            (start, w.trim_matches(|c| !is_word_char(c)))
        })
        .collect()
}

/// For each word of `text`, whether a mark stands between it and the next one.
fn marks_after(text: &str) -> Vec<bool> {
    let marked = |c: Option<char>| c.is_some_and(|c| !is_word_char(c));
    let words: Vec<&str> = text.split_whitespace().collect();
    (0..words.len())
        .map(|i| {
            marked(words[i].chars().next_back())
                || marked(words.get(i + 1).and_then(|next| next.chars().next()))
        })
        .collect()
}

/// How far ahead the alignment looks for the next word both texts share.
/// Rewrites are short, and a whole file's text must stay cheap.
const ALIGN_WINDOW: usize = 24;

/// For each word of `before`, the word of `after` it survived as.
fn align(before: &[(usize, &str)], after: &[(usize, &str)]) -> Vec<Option<usize>> {
    let lower = |words: &[(usize, &str)]| -> Vec<String> {
        words.iter().map(|w| w.1.to_lowercase()).collect()
    };
    let (old, new) = (lower(before), lower(after));
    let same = |i: usize, j: usize| old.get(i).is_some() && old.get(i) == new.get(j);
    let mut out = vec![None; before.len()];
    let (mut i, mut j) = (0, 0);
    while i < before.len() && j < after.len() {
        if same(i, j) {
            out[i] = Some(j);
            (i, j) = (i + 1, j + 1);
            continue;
        }
        // Nearest first, and a word for a word before a shift.
        let next = (1..ALIGN_WINDOW).find_map(|d| {
            std::iter::once((d, d))
                .chain((0..d).flat_map(|k| [(k, d), (d, k)]))
                .find(|&(k, l)| same(i + k, j + l))
        });
        (i, j) = match next {
            Some((k, l)) => (i + k, j + l),
            None => (i + 1, j + 1),
        };
    }
    out
}

/// Indices of the words a byte span touches.
fn words_in(words: &[(usize, &str)], (start, end): (usize, usize)) -> std::ops::Range<usize> {
    let first = words.partition_point(|w| w.0 <= start).saturating_sub(1);
    first..words.partition_point(|w| w.0 < end)
}

fn backwards<'a>(words: &[(usize, &'a str)]) -> Vec<(usize, &'a str)> {
    words.iter().rev().copied().collect()
}

/// How much of the text before and after two equal words is the same: the words
/// in a row, and an end of the text where both have one.
fn shared(
    before: &[(usize, &str)],
    after: &[(usize, &str)],
    at: usize,
    to: usize,
) -> (usize, usize) {
    let same = |a: &(usize, &str), b: &(usize, &str)| a.1.to_lowercase() == b.1.to_lowercase();
    let left = before[..at]
        .iter()
        .rev()
        .zip(after[..to].iter().rev())
        .take_while(|(a, b)| same(a, b))
        .count();
    let right = before[at + 1..]
        .iter()
        .zip(&after[to + 1..])
        .take_while(|(a, b)| same(a, b))
        .count();
    let starts = left == at && left == to;
    let ends = at + 1 + right == before.len() && to + 1 + right == after.len();
    (left + usize::from(starts), right + usize::from(ends))
}

/// Whether the words around `at` in `before` and `landed` in `after` match
/// better than around any other equal word of either text, and on neither side
/// worse: words that went over to another equal word say that it is that one.
fn only_match(before: &[(usize, &str)], after: &[(usize, &str)], at: usize, landed: usize) -> bool {
    let word = before[at].1.to_lowercase();
    let others = |words: &[(usize, &str)], own: usize| -> Vec<usize> {
        (0..words.len())
            .filter(|&i| i != own && words[i].1.to_lowercase() == word)
            .collect()
    };
    let best = shared(before, after, at, landed);
    let worse = |other: (usize, usize)| {
        other.0 <= best.0 && other.1 <= best.1 && other.0 + other.1 < best.0 + best.1
    };
    others(after, landed)
        .into_iter()
        .all(|to| worse(shared(before, after, at, to)))
        && others(before, at)
            .into_iter()
            .all(|from| worse(shared(before, after, from, landed)))
}

/// The word of `after` that word `at` of `before` survived as. `None` when
/// which of two equal words was removed can't be told: reading from the end
/// gives another answer, or one of them is gone and the words beside this one
/// aren't the same any more or stand beside another equal word too.
fn survivor(before: &[(usize, &str)], after: &[(usize, &str)], at: usize) -> Option<usize> {
    let landed = align(before, after).get(at).copied().flatten()?;
    let from_end = align(&backwards(before), &backwards(after))
        .get(before.len() - 1 - at)
        .copied()
        .flatten()?;
    if after.len() - 1 - from_end != landed {
        return None;
    }
    if !only_match(before, after, at, landed) {
        return None;
    }
    let word = before[at].1.to_lowercase();
    let count = |words: &[(usize, &str)]| {
        let equal = words.iter().filter(|w| w.1.to_lowercase() == word);
        equal.count()
    };
    let beside = |words: &[(usize, &str)], i: usize| {
        let near = |j: Option<usize>| j.and_then(|j| words.get(j)).map(|w| w.1.to_lowercase());
        (near(i.checked_sub(1)), near(Some(i + 1)))
    };
    let (left, right) = beside(before, at);
    let others = |words: &[(usize, &str)], own: usize| -> Vec<_> {
        (0..words.len())
            .filter(|&i| i != own && words[i].1.to_lowercase() == word)
            .map(|i| beside(words, i))
            .collect()
    };
    if count(before) == count(after) {
        // A neighbor that now stands beside another equal word, or came from
        // beside one, says that the words traded places.
        let now = beside(after, landed);
        let moved = |old: &Option<String>,
                     new: &Option<String>,
                     was: Vec<&Option<String>>,
                     is: Vec<&Option<String>>| {
            old != new
                && (new.is_some() && was.contains(&new) || old.is_some() && is.contains(&old))
        };
        let (was, is) = (others(before, at), others(after, landed));
        let traded = moved(
            &left,
            &now.0,
            was.iter().map(|b| &b.0).collect(),
            is.iter().map(|b| &b.0).collect(),
        ) || moved(
            &right,
            &now.1,
            was.iter().map(|b| &b.1).collect(),
            is.iter().map(|b| &b.1).collect(),
        );
        return (!traded).then_some(landed);
    }
    // "blue tea" and "green tea" both rewritten to "green tea" look the same
    // from the right, so the one that is left can be either.
    let alone = others(before, at)
        .iter()
        .all(|other| (left.is_none() || other.0 != left) && (right.is_none() || other.1 != right));
    (alone && beside(after, landed) == (left, right)).then_some(landed)
}

/// The marks right before byte `start` of `text` that make the word there
/// another one: ".NET", "@kit", "$5". A quote, a bracket or "..." doesn't.
fn mark_before(text: &str, start: usize) -> String {
    let marks: String = text[..start]
        .chars()
        .rev()
        .take_while(|c| !c.is_whitespace() && !is_word_char(*c))
        .filter(|c| ".@#$\u{A2}\u{A3}\u{A5}\u{20AC}+-/~\\".contains(*c))
        .collect();
    if marks.contains("..") {
        String::new()
    } else {
        marks
    }
}

/// The marks right after byte `end` of `text` that say something themselves:
/// "2%", "5\u{20AC}". The end of a sentence or a quote doesn't.
fn mark_after(text: &str, end: usize) -> String {
    text[end..]
        .chars()
        .take_while(|c| !c.is_whitespace() && !is_word_char(*c))
        .filter(|c| "%\u{2030}\u{B0}$\u{A2}\u{A3}\u{A5}\u{20AC}+#&=/\\@".contains(*c))
        .collect()
}

/// Which occurrence of `to` in `after` is occurrence `at` of `before`.
fn carried(before: &str, after: &str, to: &str, at: usize) -> Option<usize> {
    if before == after {
        return (at < occurrences(after, to).len()).then_some(at);
    }
    let span = *occurrences(before, to).get(at)?;
    let (old, new) = (words_of(before), words_of(after));
    let first = words_in(&old, span).start;
    let landed = survivor(&old, &new, first)?;
    let hits = occurrences(after, to);
    let at = hits
        .iter()
        .position(|&hit| words_in(&new, hit).contains(&landed))?;
    let hit = hits[at];
    // "phase 2" stands in "phase 2.1" too, where its last word is another one.
    let last = |words: &[(usize, &str)], span| {
        words_in(words, span)
            .next_back()
            .map(|i| words[i].1.to_lowercase())
    };
    let same = last(&old, span) == last(&new, hit)
        && mark_before(before, span.0) == mark_before(after, hit.0)
        && mark_after(before, span.1) == mark_after(after, hit.1);
    same.then_some(at)
}

/// A change's two sides as words, to find the place where one became the other.
struct Sides {
    from: Vec<String>,
    to: Vec<String>,
    /// Where `from` has a mark between two of its words.
    marks: Vec<bool>,
}

impl Sides {
    fn of(change: &WordChange) -> Self {
        let words = |text: &str| words_of(text).iter().map(|w| w.1.to_lowercase()).collect();
        Self {
            from: words(&change.from),
            to: words(&change.to),
            marks: marks_after(&change.from),
        }
    }

    /// Whether nothing but spaces parts the words of `from` at word `i` of the
    /// text `marks` is from, except where `from` has a mark itself: "new, file"
    /// is not the phrase "new file".
    fn unbroken(&self, marks: &[bool], i: usize) -> bool {
        (1..self.from.len()).all(|k| {
            let own = self.marks.get(k - 1).copied().unwrap_or_default();
            own || !marks.get(i + k - 1).copied().unwrap_or_default()
        })
    }

    /// Whether `from` starts at word `i` of `before` and `to` at `j` of `after`.
    fn meet(&self, before: &[(usize, &str)], i: usize, after: &[(usize, &str)], j: usize) -> bool {
        let part = |words: &[(usize, &str)], at: usize, len: usize| {
            words.get(at..at + len).map(|part| {
                let plain: Vec<String> = part.iter().map(|w| w.1.to_string()).collect();
                plain
            })
        };
        let (Some(old), Some(new)) = (
            part(before, i, self.from.len()),
            part(after, j, self.to.len()),
        ) else {
            return false;
        };
        let is = |text: &[String], side: &[String]| {
            !side.is_empty() && text.iter().zip(side).all(|(a, b)| a.to_lowercase() == *b)
        };
        // A rewrite of the case alone shows only in the spelling.
        is(&old, &self.from) && is(&new, &self.to) && (self.from != self.to || old != new)
    }
}

/// The word of `after` where each change that has no position yet wrote its
/// `to`, reading both texts side by side.
fn written_at(text: &str, after: &[(usize, &str)], changes: &[WordChange]) -> Vec<Option<usize>> {
    let (before, marks) = (words_of(text), marks_after(text));
    let before = before.as_slice();
    let sides: Vec<Option<Sides>> = changes
        .iter()
        .map(|c| c.at.is_none().then(|| Sides::of(c)))
        .collect();
    let mut found = vec![None; changes.len()];
    let same = |i: usize, j: usize| match (before.get(i), after.get(j)) {
        (Some(a), Some(b)) => a.1.to_lowercase() == b.1.to_lowercase(),
        _ => false,
    };
    let (mut i, mut j) = (0, 0);
    while i < before.len() && j < after.len() {
        let rewrite = |found: &[Option<usize>], i: usize, j: usize| {
            (0..sides.len())
                .filter(|&n| found[n].is_none())
                .filter_map(|n| sides[n].as_ref().map(|s| (n, s)))
                .filter(|(_, s)| s.unbroken(&marks, i) && s.meet(before, i, after, j))
                .max_by_key(|(n, s)| (s.from.len(), std::cmp::Reverse(*n)))
                .map(|(n, s)| (n, s.from.len(), s.to.len()))
        };
        if let Some((n, old, new)) = rewrite(&found, i, j) {
            found[n] = Some(j);
            (i, j) = (i + old, j + new);
            continue;
        }
        if same(i, j) {
            (i, j) = (i + 1, j + 1);
            continue;
        }
        let next = (1..ALIGN_WINDOW).find_map(|d| {
            std::iter::once((d, d))
                .chain((0..d).flat_map(|k| [(k, d), (d, k)]))
                .find(|&(k, l)| same(i + k, j + l) || rewrite(&found, i + k, j + l).is_some())
        });
        (i, j) = match next {
            Some((k, l)) => (i + k, j + l),
            None => (i + 1, j + 1),
        };
    }
    found
}

/// The position of a change whose words were edited away or can't be told
/// apart: no occurrence is it. Unlike no position at all, which older entries
/// have, it is never guessed.
const LOST: u32 = u32::MAX;

/// Keeps every change's position in step with a text that went from `before`
/// to `after`, and finds the position of the ones that have none yet.
pub fn place(before: &str, after: &str, changes: &mut [WordChange]) {
    if changes.is_empty() {
        return;
    }
    let new = words_of(after);
    let written = written_at(before, &new, changes);
    for (change, written) in changes.iter_mut().zip(written) {
        change.at = match change.at {
            Some(at) => carried(before, after, &change.to, at as usize),
            None => {
                let hits = occurrences(after, &change.to);
                match written {
                    Some(word) => hits
                        .into_iter()
                        .position(|hit| words_in(&new, hit).start == word),
                    // The only one there is, and it was not there before.
                    None if hits.len() == 1 && occurrences(before, &change.to).is_empty() => {
                        Some(0)
                    }
                    None => None,
                }
            }
        }
        .map_or(Some(LOST), |at| Some(at as u32));
    }
}

/// Moves positions past the earlier paragraphs of a long transcription.
pub fn offset(earlier: &[String], changes: &mut [WordChange]) {
    for change in changes {
        change.at = change.at.map(|at| {
            if at == LOST {
                return LOST;
            }
            let before: usize = earlier
                .iter()
                .map(|text| occurrences(text, &change.to).len())
                .sum();
            at + before as u32
        });
    }
}

/// An entry's texts and rewrites with one rewrite taken back.
pub struct Reverted {
    /// False when it cannot be told which occurrence was replaced: the
    /// texts are then as they were.
    pub restored: bool,
    pub text: String,
    pub cleaned: Option<String>,
    pub changes: Vec<WordChange>,
}

fn replaced(text: &str, (start, end): (usize, usize), with: &str) -> String {
    format!("{}{with}{}", &text[..start], &text[end..])
}

/// The one hit it can only be: the sole one, or the sole one spelled exactly
/// like `to`, which is how a rewrite writes it.
fn only_hit(text: &str, hits: &[(usize, usize)], to: &str) -> Option<usize> {
    if hits.len() == 1 {
        return Some(0);
    }
    let mut exact = (0..hits.len()).filter(|i| text[hits[*i].0..hits[*i].1] == *to.trim());
    exact.next().filter(|_| exact.next().is_none())
}

/// Both texts with `from` back where this rewrite wrote `to`, and where that
/// was in `text`.
fn restore(
    text: &str,
    cleaned: Option<&str>,
    stored: Option<usize>,
    from: &str,
    to: &str,
) -> Option<(String, Option<String>, (usize, usize))> {
    let hits = occurrences(text, to);
    let at = match stored {
        Some(at) => Some(at).filter(|at| *at < hits.len()),
        None => only_hit(text, &hits, to),
    }?;
    let new_text = replaced(text, hits[at], from);

    let cleaned = match cleaned {
        None => None,
        Some(cleaned) => {
            let hits = occurrences(cleaned, to);
            if hits.is_empty() {
                Some(cleaned.to_string())
            } else {
                // A place known in the text but not found here is never guessed:
                // the word that is left can be one nobody replaced.
                let at = carried(text, cleaned, to, at).or_else(|| match stored {
                    Some(_) => None,
                    None => only_hit(cleaned, &hits, to),
                })?;
                Some(replaced(cleaned, hits[at], from))
            }
        }
    };
    Some((new_text, cleaned, hits[at]))
}

/// Which occurrence of `to` in `after` is occurrence `at` of `before`, when the
/// stretch `gone` became `len` bytes long and this occurrence lies outside it.
fn outside(
    before: &str,
    after: &str,
    to: &str,
    at: usize,
    (gone, len): ((usize, usize), usize),
) -> Option<usize> {
    let (start, end) = *occurrences(before, to).get(at)?;
    let landed = if end <= gone.0 {
        start
    } else if start >= gone.1 {
        start - gone.1 + gone.0 + len
    } else {
        return None;
    };
    occurrences(after, to)
        .into_iter()
        .position(|hit| hit.0 == landed)
}

/// Takes one rewrite back, named by its words and its `at`: it leaves the
/// list, and `from` goes back in the texts when the occurrence can be told.
pub fn revert(
    text: &str,
    cleaned: Option<&str>,
    changes: &[WordChange],
    (from, to, at): (&str, &str, Option<u32>),
) -> Reverted {
    let index = changes
        .iter()
        .position(|c| c.from == from && c.to == to && c.at == at);
    let stored = index.and_then(|i| changes[i].at).map(|at| at as usize);
    // A change that is no longer listed was taken back already.
    let done = index.and_then(|_| restore(text, cleaned, stored, from, to));
    let restored = done.is_some();
    let gone = done.as_ref().map(|(_, _, gone)| (*gone, from.len()));
    let (new_text, cleaned) = done
        .map(|(text, cleaned, _)| (text, cleaned))
        .unwrap_or_else(|| (text.to_string(), cleaned.map(str::to_string)));

    let mut remaining = changes.to_vec();
    if let Some(index) = index {
        remaining.remove(index);
    }
    // Only positions already known move; none are guessed here.
    for change in remaining.iter_mut() {
        let Some((at, gone)) = change.at.zip(gone) else {
            continue;
        };
        let moved = outside(text, &new_text, &change.to, at as usize, gone)
            .or_else(|| carried(text, &new_text, &change.to, at as usize));
        change.at = Some(moved.map_or(LOST, |at| at as u32));
    }
    Reverted {
        restored,
        text: new_text,
        cleaned,
        changes: remaining,
    }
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

#[cfg(test)]
mod position_tests {
    use super::*;

    fn change(from: &str, to: &str, at: Option<u32>) -> WordChange {
        WordChange {
            from: from.into(),
            to: to.into(),
            kind: ChangeKind::Alias,
            at,
        }
    }

    #[test]
    fn a_phrase_that_went_on_is_another_one() {
        for after in ["use phase 2.1", "use phase 2-b", "use phase 2% now"] {
            assert_eq!(carried("use phase 2", after, "phase 2", 0), None, "{after}");
        }
        for after in ["use phase 2.", "we use phase 2, now", "use \"phase 2\""] {
            assert_eq!(
                carried("use phase 2", after, "phase 2", 0),
                Some(0),
                "{after}"
            );
        }
        assert_eq!(carried("we use 2", "we use 2%", "2", 0), None);
    }

    #[test]
    fn a_word_that_may_be_the_removed_one_is_not_followed() {
        assert_eq!(
            carried("green apples and green pears", "green pears", "green", 0),
            None
        );
        assert_eq!(
            carried("green green today", "green today", "green", 0),
            None
        );
        // Either phrase can be the one that was removed.
        let (before, after) = ("green tea and green tea", "green tea and black tea");
        assert_eq!(carried(before, after, "green", 0), None);
        assert_eq!(carried(before, after, "green", 1), None);
        // As many as before, but not the same ones.
        let (typed, edited) = (
            "green apples and green pears",
            "green pears and green grapes",
        );
        assert_eq!(carried(typed, edited, "green", 0), None);
        assert_eq!(
            carried(typed, "green apples and green plums", "green", 0),
            Some(0)
        );
        assert_eq!(
            carried(typed, "green apples and green plums", "green", 1),
            Some(1)
        );
        let changes = [change("blue", "green", Some(0))];
        let undone = revert(
            before,
            Some(after),
            &changes,
            ("blue", "green", changes[0].at),
        );
        assert!(!undone.restored);
        assert_eq!(undone.cleaned.as_deref(), Some(after));
        assert_eq!(
            carried("a green leaf today", "the green leaf", "green", 0),
            Some(0)
        );
        assert_eq!(
            carried(
                "green apples and green pears",
                "green apples and red pears",
                "green",
                0
            ),
            Some(0)
        );
    }

    #[test]
    fn a_phrase_deleted_before_another_like_it_was_added_is_not_followed() {
        let before = "green tea today and green tea tomorrow";
        let after = "green tea tomorrow and green tea tonight";
        for at in 0..2 {
            assert_eq!(carried(before, after, "green tea", at), None, "{at}");
            assert_eq!(carried(before, before, "green tea", at), Some(at));
        }
        // The words after it went over to the first one.
        let before = "please bring green tea today and green tea tomorrow";
        let after = "please bring green tea tomorrow and green tea tonight";
        for at in 0..2 {
            assert_eq!(carried(before, after, "green tea", at), None, "{at}");
        }
        let before = "green tea today and green tea tomorrow";
        let edited = "green tea tonight and green tea tomorrow";
        for at in 0..2 {
            assert_eq!(carried(before, edited, "green tea", at), Some(at));
        }
    }

    #[test]
    fn a_phrase_rewritten_next_to_its_own_result_is_placed_and_undone() {
        let (before, after) = ("blue sky green today", "green green today");
        let mut changes = [change("blue sky", "green", None)];
        place(before, after, &mut changes);
        assert_eq!(changes[0].at, Some(0));
        let undone = revert(after, None, &changes, ("blue sky", "green", changes[0].at));
        assert_eq!(undone.text, before);
    }

    #[test]
    fn a_phrase_parted_by_a_mark_is_not_the_one_rewritten() {
        let before = "select new, file the report, then select new file";
        let after = "select new, file the report, then select new";
        let mut changes = [change("new file", "new", None)];
        place(before, after, &mut changes);
        assert_eq!(changes[0].at, Some(1));
        let undone = revert(after, None, &changes, ("new file", "new", changes[0].at));
        assert_eq!(undone.text, before);
        // Marked the same way itself, it is that one.
        let mut changes = [change("new, file", "new", None)];
        place("select new, file it", "select new it", &mut changes);
        assert_eq!(changes[0].at, Some(0));
    }

    #[test]
    fn a_new_rewrite_records_the_occurrence_it_made() {
        let mut changes = [change("blue", "green", None)];
        place("green then blue", "Green then green.", &mut changes);
        assert_eq!(changes[0].at, Some(1));
        let mut changes = [change("blue", "green", None)];
        place("blue green", "green green", &mut changes);
        assert_eq!(changes[0].at, Some(0));
    }

    #[test]
    fn one_of_two_equal_words_replaced_by_another_is_not_followed() {
        // Said "blue green tea", heard as "green green tea".
        let (before, after) = ("green green tea", "green iced tea");
        assert_eq!(carried(before, after, "green", 0), None);
        assert_eq!(carried(before, after, "green", 1), None);
        // The words beside it settle which one is left.
        let (before, after) = ("a green cup and green tea", "a green cup and tea");
        assert_eq!(carried(before, after, "green", 0), Some(0));
    }

    #[test]
    fn undo_changes_the_occurrence_that_was_replaced() {
        let changes = [change("blue", "green", Some(1))];
        let done = revert(
            "green then green",
            Some("Green, then green."),
            &changes,
            ("blue", "green", changes[0].at),
        );
        assert!(done.restored);
        assert_eq!(done.text, "green then blue");
        assert_eq!(done.cleaned.as_deref(), Some("Green, then blue."));
        assert!(done.changes.is_empty());
    }

    #[test]
    fn undoing_one_rewrite_keeps_the_place_of_the_next() {
        let text = "new file and new folder";
        let changes = [
            change("draft", "new file", Some(0)),
            change("directory", "new folder", Some(0)),
        ];
        let first = revert(text, None, &changes, ("draft", "new file", Some(0)));
        assert_eq!(first.text, "draft and new folder");
        assert_eq!(first.changes[0].at, Some(0));
        let second = revert(
            &first.text,
            None,
            &first.changes,
            ("directory", "new folder", Some(0)),
        );
        assert_eq!(second.text, "draft and directory");

        // The words that come back hold the next one's own word.
        let text = "new file";
        let changes = [
            change("new file", "new", Some(0)),
            change("document", "file", Some(0)),
        ];
        let first = revert(text, None, &changes, ("new file", "new", Some(0)));
        assert_eq!(first.text, "new file file");
        let at = first.changes[0].at;
        let second = revert(&first.text, None, &first.changes, ("document", "file", at));
        assert_eq!(second.text, "new file document");
    }

    #[test]
    fn undo_leaves_a_word_alone_that_proofreading_put_elsewhere() {
        let changes = [change("blue", "green", Some(1))];
        let done = revert(
            "green then green",
            Some("Green then red."),
            &changes,
            ("blue", "green", changes[0].at),
        );
        assert!(!done.restored);
        assert_eq!(done.text, "green then green");
        assert_eq!(done.cleaned.as_deref(), Some("Green then red."));
    }

    #[test]
    fn undo_without_a_position_needs_a_single_occurrence() {
        let changes = [change("blue", "green", None)];
        for (text, cleaned) in [
            ("green then green", Some("Green then green.")),
            ("then", None),
        ] {
            let done = revert(text, cleaned, &changes, ("blue", "green", changes[0].at));
            assert!(!done.restored);
            assert_eq!(done.text, text);
            assert_eq!(done.cleaned.as_deref(), cleaned);
            assert!(done.changes.is_empty(), "the rewrite still leaves");
        }
        let done = revert(
            "then green",
            None,
            &changes,
            ("blue", "green", changes[0].at),
        );
        assert!(done.restored);
        assert_eq!(done.text, "then blue");
    }

    #[test]
    fn a_word_edited_into_another_one_is_left_alone() {
        for (typed, edited) in [
            ("we use C here", "we use C++ here"),
            ("we use C here", "we use C# here"),
            ("we use C here", "we use C&A here"),
            ("we use C here", "we use A&C here"),
        ] {
            let mut changes = [change("sea", "C", Some(0))];
            place(typed, edited, &mut changes);
            let done = revert(edited, None, &changes, ("sea", "C", changes[0].at));
            assert!(!done.restored, "{edited}");
            assert_eq!(done.text, edited);
        }
        // A mark in front makes it another word too.
        for (typed, edited) in [
            ("we use NET", "we use .NET"),
            ("ask NET", "ask @NET"),
            ("pay NET", "pay ($NET)"),
        ] {
            let mut changes = [change("nett", "NET", Some(0))];
            place(typed, edited, &mut changes);
            let done = revert(edited, None, &changes, ("nett", "NET", changes[0].at));
            assert!(!done.restored, "{edited}");
            assert_eq!(done.text, edited);
        }
        for (typed, edited, undone) in [
            ("we use NET", "we use \"NET\"", "we use \"nett\""),
            ("we use NET", "we use ...NET", "we use ...nett"),
            ("ask @NET now", "ask @NET today", "ask @nett today"),
        ] {
            let mut changes = [change("nett", "NET", Some(0))];
            place(typed, edited, &mut changes);
            let done = revert(edited, None, &changes, ("nett", "NET", changes[0].at));
            assert_eq!(done.text, undone);
        }
        let mut changes = [change("sea", "C", Some(1))];
        place("C and C", "C++ and C.", &mut changes);
        assert_eq!(changes[0].at, Some(0));
    }

    #[test]
    fn a_rewrite_edited_away_never_takes_another_word_with_it() {
        let mut changes = [change("blue", "green", None)];
        place("green then blue", "green then green", &mut changes);
        assert_eq!(changes[0].at, Some(1));
        place("green then green", "green then red", &mut changes);
        let mut direct = [change("blue", "green", None)];
        place("green then blue", "green then red", &mut direct);
        for changes in [&changes, &direct] {
            let done = revert(
                "green then red",
                None,
                changes,
                ("blue", "green", changes[0].at),
            );
            assert!(!done.restored);
            assert_eq!(done.text, "green then red");
        }
        // Asked twice: the second finds nothing to take back.
        let done = revert("then green", None, &[], ("blue", "green", None));
        assert!(!done.restored);
        let mut later = changes;
        offset(&["green".into()], &mut later);
        assert_eq!(later[0].at, Some(LOST));
    }

    #[test]
    fn positions_follow_later_edits_and_paragraphs() {
        let changes = [
            change("blue", "green", Some(0)),
            change("teal", "green", Some(1)),
        ];
        let done = revert(
            "green and green",
            None,
            &changes,
            ("blue", "green", changes[0].at),
        );
        assert_eq!(done.text, "blue and green");
        assert_eq!(done.changes[0].at, Some(0));

        let mut later = [change("blue", "green", Some(0))];
        offset(&["green green".into()], &mut later);
        assert_eq!(later[0].at, Some(2));
    }

    #[test]
    fn of_two_equal_rewrites_the_named_one_is_taken_back() {
        let changes = [
            change("blue", "green", Some(0)),
            change("blue", "green", Some(1)),
        ];
        let text = "send green apples and green pears";
        let done = revert(text, None, &changes, ("blue", "green", Some(1)));
        assert!(done.restored);
        assert_eq!(done.text, "send green apples and blue pears");
        assert_eq!(done.changes, [change("blue", "green", Some(0))]);
    }
}
