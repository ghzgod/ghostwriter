//! Quote cues the person taught by wrapping words in quotes in the pill. A cue
//! is the one or two words before the quote ("the word"); once it has been
//! confirmed often enough and rarely enough taken back, the words after it
//! are quoted on their own. Nothing here knows any language: the cue words
//! are whatever the person's own edits used.

use super::store::QuoteRow;
use crate::audio_toolkit::word_spans;
use std::collections::HashMap;
use std::sync::RwLock;

/// Confirmations a cue needs before it is applied.
const MIN_CONFIRMED: i64 = 2;

/// One learned cue, ready to apply.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuoteRule {
    /// One or two lowercased words, joined by a space.
    pub cue: String,
    pub open: char,
    pub close: char,
    /// How many words after the cue go inside the quotes.
    pub span: usize,
    pub confirmed: i64,
    pub rejected: i64,
}

impl QuoteRule {
    /// Confirmed at least twice, and more than twice as often as rejected.
    pub fn is_active(&self) -> bool {
        self.confirmed >= MIN_CONFIRMED && self.confirmed > 2 * self.rejected
    }
}

static RULES: RwLock<Vec<QuoteRule>> = RwLock::new(Vec::new());

/// Replaces the cached rules from the stored rows. Rows with an unreadable
/// mark are dropped.
pub fn set_rules(rows: Vec<QuoteRow>) {
    let rules = rows
        .into_iter()
        .filter_map(|r| {
            Some(QuoteRule {
                open: single_char(&r.open)?,
                close: single_char(&r.close)?,
                cue: r.cue,
                span: r.span.clamp(1, 3),
                confirmed: r.confirmed,
                rejected: r.rejected,
            })
        })
        .collect();
    *RULES.write().unwrap_or_else(|e| e.into_inner()) = rules;
}

/// The cached rules.
pub fn rules() -> Vec<QuoteRule> {
    RULES.read().unwrap_or_else(|e| e.into_inner()).clone()
}

fn single_char(s: &str) -> Option<char> {
    let mut chars = s.chars();
    let c = chars.next()?;
    chars.next().is_none().then_some(c)
}

fn is_quote(c: char) -> bool {
    matches!(
        c,
        '"' | '\u{201C}'
            | '\u{201D}'
            | '\u{201E}'
            | '\u{00AB}'
            | '\u{00BB}'
            | '\''
            | '\u{2018}'
            | '\u{2019}'
    )
}

fn is_terminator(c: char) -> bool {
    matches!(
        c,
        '.' | '?' | '!' | '\u{2026}' | '\u{3002}' | '\u{FF1F}' | '\u{FF01}'
    )
}

/// A word of the text: its place, its lowercase letters, and the marks on
/// either side.
struct Word<'a> {
    /// Byte offset where the first letter or digit starts.
    core_start: usize,
    /// Byte offset just after the last letter or digit.
    core_end: usize,
    key: String,
    lead: &'a str,
    trail: &'a str,
}

fn split_words(text: &str) -> Vec<Word<'_>> {
    word_spans(text)
        .into_iter()
        .filter_map(|(from, to)| {
            let word = &text[from..to];
            let first = word.char_indices().find(|(_, c)| c.is_alphanumeric())?.0;
            let (last, lc) = word
                .char_indices()
                .rev()
                .find(|(_, c)| c.is_alphanumeric())?;
            let end = last + lc.len_utf8();
            Some(Word {
                core_start: from + first,
                core_end: from + end,
                key: word[first..end].to_lowercase(),
                lead: &word[..first],
                trail: &word[end..],
            })
        })
        .collect()
}

/// Wraps the words after each active cue in the learned marks. Skips a cue
/// that ends a sentence, one with fewer than `span` words after it, and words
/// that already carry a quote. A two-word cue is preferred to a one-word cue,
/// and a two-word cue that has been rejected stops the one-word cue too.
pub fn apply_quote_cues(text: &str, rules: &[QuoteRule]) -> String {
    if rules.is_empty() || text.is_empty() {
        return text.to_string();
    }
    // The best-confirmed rule for each cue.
    let mut by_cue: HashMap<&str, &QuoteRule> = HashMap::new();
    for rule in rules {
        let slot = by_cue.entry(rule.cue.as_str()).or_insert(rule);
        if rule.confirmed > slot.confirmed {
            *slot = rule;
        }
    }
    let words = split_words(text);
    let mut inserts: Vec<(usize, char)> = Vec::new();
    let mut i = 0;
    while i < words.len() {
        // A one-word cue only counts when it opens a sentence; elsewhere the
        // two words the person actually used must match, so a cue word in an
        // unrelated phrase ("by word of mouth") is left alone.
        let starts_sentence = i == 0 || words[i - 1].trail.chars().any(is_terminator);
        let rule = if starts_sentence {
            by_cue.get(words[i].key.as_str())
        } else {
            by_cue.get(format!("{} {}", words[i - 1].key, words[i].key).as_str())
        }
        .filter(|r| r.is_active());
        let Some(rule) = rule else {
            i += 1;
            continue;
        };
        let (a, b) = (i + 1, i + rule.span);
        let cue_ends_sentence = words[i].trail.chars().any(is_terminator);
        if b >= words.len()
            || cue_ends_sentence
            || words[i].trail.chars().any(is_quote)
            || words[a].lead.chars().any(is_quote)
            || words[b].trail.chars().any(is_quote)
            || (a..b).any(|k| words[k].trail.chars().any(is_terminator))
        {
            i += 1;
            continue;
        }
        inserts.push((words[a].core_start, rule.open));
        inserts.push((words[b].core_end, rule.close));
        i = b + 1;
    }
    let mut out = text.to_string();
    for (at, mark) in inserts.into_iter().rev() {
        out.insert(at, mark);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(cue: &str, span: usize, confirmed: i64, rejected: i64) -> QuoteRule {
        QuoteRule {
            cue: cue.into(),
            open: '"',
            close: '"',
            span,
            confirmed,
            rejected,
        }
    }

    #[test]
    fn a_confirmed_cue_wraps_the_next_word() {
        let rules = [rule("the word", 1, 2, 0)];
        assert_eq!(
            apply_quote_cues("I hate the word unfortunately", &rules),
            "I hate the word \"unfortunately\""
        );
    }

    #[test]
    fn the_closing_mark_goes_before_trailing_punctuation() {
        let rules = [rule("the word", 1, 3, 0)];
        assert_eq!(
            apply_quote_cues("I hate the word unfortunately, truly.", &rules),
            "I hate the word \"unfortunately\", truly."
        );
    }

    #[test]
    fn a_two_word_span_and_the_learned_marks_are_used() {
        let mut r = rule("das wort", 2, 2, 0);
        r.open = '\u{201E}';
        r.close = '\u{201C}';
        assert_eq!(
            apply_quote_cues("ich hasse Das Wort leider immer", &[r]),
            "ich hasse Das Wort \u{201E}leider immer\u{201C}"
        );
    }

    #[test]
    fn a_cue_with_too_little_evidence_does_nothing() {
        let text = "I hate the word unfortunately";
        assert_eq!(apply_quote_cues(text, &[rule("the word", 1, 1, 0)]), text);
        assert_eq!(apply_quote_cues(text, &[rule("the word", 1, 4, 2)]), text);
        assert_eq!(
            apply_quote_cues(text, &[rule("the word", 1, 5, 2)]),
            "I hate the word \"unfortunately\""
        );
    }

    #[test]
    fn quoted_text_and_a_last_word_cue_are_left_alone() {
        let rules = [rule("the word", 1, 3, 0)];
        let quoted = "the word \"never\" again";
        assert_eq!(apply_quote_cues(quoted, &rules), quoted);
        assert_eq!(
            apply_quote_cues("that is the word", &rules),
            "that is the word"
        );
        assert_eq!(
            apply_quote_cues("that is the word. Then more", &rules),
            "that is the word. Then more"
        );
    }

    #[test]
    fn a_rejected_two_word_cue_beats_the_one_word_cue() {
        let rules = [rule("word", 1, 5, 0), rule("the word", 1, 2, 3)];
        let text = "I hate the word unfortunately";
        assert_eq!(apply_quote_cues(text, &rules), text);
    }

    #[test]
    fn a_one_word_cue_only_applies_at_a_sentence_start() {
        let rules = [rule("word", 1, 5, 0)];
        let phrase = "I heard it by word of mouth";
        assert_eq!(apply_quote_cues(phrase, &rules), phrase);
        assert_eq!(
            apply_quote_cues("Fine. Word alpha", &rules),
            "Fine. Word \"alpha\""
        );
    }

    #[test]
    fn several_cues_in_one_text() {
        let rules = [rule("the word", 1, 3, 0)];
        assert_eq!(
            apply_quote_cues("the word alpha and the word beta", &rules),
            "the word \"alpha\" and the word \"beta\""
        );
    }
}
