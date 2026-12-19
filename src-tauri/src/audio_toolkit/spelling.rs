//! Writes English dictation in American spelling: "honoured" becomes
//! "honored". The speech models sometimes type British forms.
//!
//! The pairs live in `british_american.txt`, one "british american" per line,
//! every inflection listed. Words that are also ordinary American words with
//! another meaning ("tire", "check", "program") are never a British form here.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

const PAIRS: &str = include_str!("british_american.txt");

fn table() -> &'static HashMap<&'static str, &'static str> {
    static TABLE: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    TABLE.get_or_init(|| {
        PAIRS
            .lines()
            .filter_map(|line| {
                let mut words = line.split_whitespace();
                Some((words.next()?, words.next()?))
            })
            .collect()
    })
}

fn is_apostrophe(c: char) -> bool {
    c == '\'' || c == '\u{2019}'
}

/// Gives `american` the casing of `word`: lowercase, Capitalized or ALL CAPS.
/// Any other mix of case is left alone (`None`).
fn match_case(word: &str, american: &str) -> Option<String> {
    let letters: Vec<char> = word.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.iter().all(|c| c.is_lowercase()) {
        return Some(american.to_string());
    }
    if letters.len() > 1 && letters.iter().all(|c| c.is_uppercase()) {
        return Some(american.to_uppercase());
    }
    let mut chars = word.chars();
    let first = chars.next()?;
    if first.is_uppercase() && chars.all(|c| !c.is_uppercase()) {
        let mut out: String = american.chars().next()?.to_uppercase().collect();
        out.push_str(&american[american.chars().next()?.len_utf8()..]);
        return Some(out);
    }
    None
}

/// Rewrites one run of letters and apostrophes, or returns `None` to keep it.
fn americanize_word(run: &str, keep: &HashSet<String>) -> Option<String> {
    let trimmed = run.trim_matches(is_apostrophe);
    if trimmed.is_empty() {
        return None;
    }
    let lead = &run[..run.find(trimmed)?];
    let tail = &run[lead.len() + trimmed.len()..];

    // "colour's" is "colour" plus a possessive.
    let (base, possessive) = {
        let mut cut = trimmed.len();
        let mut rest = trimmed.char_indices().rev();
        if let (Some((_, 's' | 'S')), Some((at, quote))) = (rest.next(), rest.next()) {
            if is_apostrophe(quote) {
                cut = at;
            }
        }
        trimmed.split_at(cut)
    };
    if base.chars().any(is_apostrophe) {
        return None;
    }
    let lower = base.to_lowercase();
    if keep.contains(&lower) {
        return None;
    }
    let american = table().get(lower.as_str())?;
    let cased = match_case(base, american)?;
    Some(format!("{lead}{cased}{possessive}{tail}"))
}

/// Replaces British spellings with American ones, whole words only.
///
/// Case is kept: lowercase, Capitalized and ALL CAPS follow the original;
/// other mixes are left alone. A word whose lowercase form is in `keep`
/// (the person's own dictionary) is never touched. Text with nothing to
/// change comes back byte-identical.
pub fn americanize_spelling(text: &str, keep: &HashSet<String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut run_start: Option<usize> = None;
    let flush = |out: &mut String, start: usize, end: usize| {
        let run = &text[start..end];
        match americanize_word(run, keep) {
            Some(changed) => out.push_str(&changed),
            None => out.push_str(run),
        }
    };
    for (index, c) in text.char_indices() {
        if c.is_alphabetic() || is_apostrophe(c) {
            run_start.get_or_insert(index);
        } else {
            if let Some(start) = run_start.take() {
                flush(&mut out, start, index);
            }
            out.push(c);
        }
    }
    if let Some(start) = run_start {
        flush(&mut out, start, text.len());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none() -> HashSet<String> {
        HashSet::new()
    }

    #[test]
    fn data_file_is_well_formed() {
        let mut seen = HashSet::new();
        let mut lines = 0;
        for line in PAIRS.lines() {
            lines += 1;
            let words: Vec<&str> = line.split_whitespace().collect();
            assert_eq!(words.len(), 2, "line {line:?}");
            for word in &words {
                assert!(
                    word.chars().all(|c| c.is_ascii_lowercase()),
                    "not lowercase letters: {line:?}"
                );
            }
            assert_ne!(words[0], words[1], "maps to itself: {line:?}");
            assert!(
                seen.insert(words[0]),
                "duplicate British key {:?}",
                words[0]
            );
        }
        assert!(lines > 300, "only {lines} pairs");
    }

    #[test]
    fn ambiguous_words_are_never_a_key() {
        const EXCLUDED: &[&str] = &[
            "tire",
            "check",
            "program",
            "advise",
            "rise",
            "wise",
            "precise",
            "exercise",
            "surprise",
            "compromise",
            "enterprise",
            "revise",
            "televise",
            "supervise",
            "advertise",
            "despise",
            "comprise",
            "franchise",
            "merchandise",
            "expertise",
            "premise",
            "promise",
            "noise",
            "poise",
            "cruise",
            "raise",
            "praise",
            "otherwise",
            "likewise",
            "devise",
            "chastise",
            "improvise",
            "storey",
            "kerb",
            "draught",
            "tonne",
            "dialogue",
            "analogue",
            "analyses",
            "paralyses",
        ];
        let table = table();
        for word in EXCLUDED {
            assert!(!table.contains_key(word), "{word} must not be a key");
        }
    }

    #[test]
    fn spells_the_american_way() {
        let cases = [
            ("I'm honoured", "I'm honored"),
            ("Colour", "Color"),
            ("COLOUR", "COLOR"),
            ("the neighbourhood centre", "the neighborhood center"),
            ("organised.", "organized."),
            ("colour's", "color's"),
            ("\"honoured\"", "\"honored\""),
            ("'colour'", "'color'"),
            ("Organisation, organisations", "Organization, organizations"),
        ];
        for (input, expected) in cases {
            assert_eq!(americanize_spelling(input, &none()), expected, "{input}");
        }
    }

    #[test]
    fn leaves_other_words_alone() {
        for input in [
            "I advise you to raise the stakes",
            "Colour",
            "coLour",
            "check the tire program",
            "analyses of the data",
            "",
            "plain text, no change!",
        ] {
            let out = americanize_spelling(input, &none());
            if input == "Colour" {
                assert_eq!(out, "Color");
            } else {
                assert_eq!(out, input);
            }
        }
    }

    #[test]
    fn keep_set_is_respected() {
        let keep: HashSet<String> = ["honoured".to_string()].into();
        assert_eq!(
            americanize_spelling("Honoured and coloured", &keep),
            "Honoured and colored"
        );
    }
}
