//! Puts High-priority dictionary words back exactly as spelled after Ghost
//! Edit. The prompt asks the model to leave them alone; this makes it so on
//! every path, including the built-in completion model, which takes no prompt
//! lines at all.

use regex::Regex;

/// Rewrites, in `cleaned`, every whole-phrase occurrence of each protected
/// word to the dictionary spelling, for the words that `raw` (the text before
/// Ghost Edit) contains. Matching ignores case and treats a space and a hyphen
/// as the same, so "grid sync" and "Grid-Sync" both become "grid-sync".
pub(crate) fn restore_protected_spellings(
    raw: &str,
    cleaned: &str,
    protected: &[String],
) -> String {
    // Every match of every word the input had, then the longest first at each
    // spot, so a phrase wins over a shorter word inside it and nothing is
    // rewritten twice.
    let mut found: Vec<(std::ops::Range<usize>, &String)> = Vec::new();
    for word in protected {
        let Some(pattern) = phrase_pattern(word) else {
            continue;
        };
        if whole_matches(&pattern, raw).next().is_none() {
            continue;
        }
        found.extend(whole_matches(&pattern, cleaned).map(|range| (range, word)));
    }
    found.sort_by_key(|(range, _)| (range.start, std::cmp::Reverse(range.end)));
    let mut out = String::with_capacity(cleaned.len());
    let mut last = 0;
    for (range, word) in found {
        if range.start < last {
            continue;
        }
        out.push_str(&cleaned[last..range.start]);
        out.push_str(word);
        last = range.end;
    }
    out.push_str(&cleaned[last..]);
    out
}

/// A case-insensitive pattern for `word` where each space or hyphen matches
/// either.
fn phrase_pattern(word: &str) -> Option<Regex> {
    let parts: Vec<String> = word
        .trim()
        .split([' ', '-'])
        .filter(|p| !p.is_empty())
        .map(regex::escape)
        .collect();
    if parts.is_empty() {
        return None;
    }
    Regex::new(&format!("(?i){}", parts.join("[ -]"))).ok()
}

/// Matches of `pattern` in `text` that are not part of a longer word.
fn whole_matches<'a>(
    pattern: &'a Regex,
    text: &'a str,
) -> impl Iterator<Item = std::ops::Range<usize>> + 'a {
    pattern.find_iter(text).filter_map(move |m| {
        let before = text[..m.start()].chars().next_back();
        let after = text[m.end()..].chars().next();
        let starts_word = text[m.start()..]
            .chars()
            .next()
            .is_some_and(char::is_alphanumeric);
        let ends_word = text[..m.end()]
            .chars()
            .next_back()
            .is_some_and(char::is_alphanumeric);
        let joined_before = starts_word && before.is_some_and(char::is_alphanumeric);
        let joined_after = ends_word && after.is_some_and(char::is_alphanumeric);
        (!joined_before && !joined_after).then(|| m.range())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(|w| w.to_string()).collect()
    }

    #[test]
    fn recases_and_respells_whole_phrases() {
        let high = words(&["Kubernetes", "grid-sync", "PostgreSQL"]);
        let raw = "Kubernetes and grid-sync talk to PostgreSQL";
        let cleaned = "kubernetes and grid sync talk to postgresql.";
        assert_eq!(
            restore_protected_spellings(raw, cleaned, &high),
            "Kubernetes and grid-sync talk to PostgreSQL."
        );
    }

    #[test]
    fn leaves_words_the_input_never_had() {
        let high = words(&["Kubernetes"]);
        assert_eq!(
            restore_protected_spellings("hello there", "kubernetes is mentioned", &high),
            "kubernetes is mentioned"
        );
    }

    #[test]
    fn does_not_touch_longer_words() {
        let high = words(&["Go"]);
        assert_eq!(
            restore_protected_spellings("write Go code", "write go code, goal, Gopher", &high),
            "write Go code, goal, Gopher"
        );
    }

    #[test]
    fn handles_punctuation_in_the_word_and_a_phrase_with_a_space() {
        let high = words(&["C++", "S1 Mini"]);
        assert_eq!(
            restore_protected_spellings("C++ on S1 Mini", "c++ on s1-mini.", &high),
            "C++ on S1 Mini."
        );
    }

    #[test]
    fn longer_phrase_wins_over_a_word_inside_it() {
        let high = words(&["Open Gate", "gate"]);
        assert_eq!(
            restore_protected_spellings("Open Gate and gate", "open gate and GATE", &high),
            "Open Gate and gate"
        );
    }

    #[test]
    fn no_protected_words_changes_nothing() {
        assert_eq!(restore_protected_spellings("a", "b  c", &[]), "b  c");
    }
}
