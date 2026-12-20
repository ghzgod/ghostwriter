//! Writes English dictation in the spelling of the English the person speaks:
//! American ("honoured" becomes "honored") or British ("color" becomes
//! "colour"). The speech models mix the two.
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

/// American words a British writer also uses, with another meaning or in
/// another sense ("check", "tire", a computer "program", a verb "license").
const NOT_BRITISHIZED: &[&str] = &[
    "check",
    "checks",
    "checkered",
    "tire",
    "tires",
    "program",
    "programs",
    "meter",
    "meters",
    "license",
    "licenses",
    "practice",
    "practiced",
    "practices",
    "practicing",
    "gram",
    "grams",
    "kilogram",
    "kilograms",
    "eon",
    "eons",
];

/// American to British: the table read backwards, without the words above.
fn reverse_table() -> &'static HashMap<&'static str, &'static str> {
    static TABLE: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut reverse = HashMap::new();
        for line in PAIRS.lines() {
            let mut words = line.split_whitespace();
            if let (Some(british), Some(american)) = (words.next(), words.next()) {
                if !NOT_BRITISHIZED.contains(&american) {
                    // The first British form listed wins ("judgement").
                    reverse.entry(american).or_insert(british);
                }
            }
        }
        reverse
    })
}

/// Which way English is spelled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spelling {
    American,
    British,
}

/// Regions that write British spelling.
const BRITISH_REGIONS: &[&str] = &["gb", "uk", "au", "nz", "ie", "za"];

/// The spelling of the first English among `spoken` that names a region
/// ("en-GB": British), or American when none does.
pub fn spelling_for(spoken: &[String]) -> Spelling {
    let region = spoken
        .iter()
        .filter(|code| crate::languages::is_english(code))
        .find_map(|code| code.split(['-', '_']).skip(1).find(|tag| tag.len() == 2))
        .map(str::to_ascii_lowercase);
    match region {
        Some(r) if BRITISH_REGIONS.contains(&r.as_str()) => Spelling::British,
        _ => Spelling::American,
    }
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
fn respell_word(
    run: &str,
    keep: &HashSet<String>,
    table: &HashMap<&'static str, &'static str>,
) -> Option<String> {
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
    let respelled = table.get(lower.as_str())?;
    let cased = match_case(base, respelled)?;
    Some(format!("{lead}{cased}{possessive}{tail}"))
}

/// Replaces British spellings with American ones, whole words only.
///
/// Case is kept: lowercase, Capitalized and ALL CAPS follow the original;
/// other mixes are left alone. A word whose lowercase form is in `keep`
/// (the person's own dictionary) is never touched. Text with nothing to
/// change comes back byte-identical.
pub fn americanize_spelling(text: &str, keep: &HashSet<String>) -> String {
    respell(text, keep, table())
}

/// Replaces American spellings with British ones, whole words only, the same
/// way.
pub fn britishize_spelling(text: &str, keep: &HashSet<String>) -> String {
    respell(text, keep, reverse_table())
}

fn respell(
    text: &str,
    keep: &HashSet<String>,
    table: &HashMap<&'static str, &'static str>,
) -> String {
    let mut out = String::with_capacity(text.len());
    let mut run_start: Option<usize> = None;
    let flush = |out: &mut String, start: usize, end: usize| {
        let run = &text[start..end];
        match respell_word(run, keep, table) {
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
    fn british_english_writes_british_spelling() {
        assert_eq!(
            britishize_spelling("My favorite color, organized.", &none()),
            "My favourite colour, organised."
        );
        assert_eq!(britishize_spelling("Color", &none()), "Colour");
        // An American word with a British sense of its own stays.
        assert_eq!(
            britishize_spelling("check the program and the tire", &none()),
            "check the program and the tire"
        );
    }

    #[test]
    fn the_spelling_follows_the_english_spoken() {
        let codes = |c: &[&str]| c.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(spelling_for(&codes(&["en-GB"])), Spelling::British);
        assert_eq!(spelling_for(&codes(&["es", "en-AU"])), Spelling::British);
        assert_eq!(spelling_for(&codes(&["en-US"])), Spelling::American);
        assert_eq!(spelling_for(&codes(&["en"])), Spelling::American);
        assert_eq!(spelling_for(&codes(&[])), Spelling::American);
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
