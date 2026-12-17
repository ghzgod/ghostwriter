//! What the Dictionary's priorities and conflicts mean for matching.
//!
//! An entry is one written word with the phrases heard for it. Two entries
//! conflict when one's heard phrase is the other's word (each would rewrite
//! the other's output), or when their words differ only in case, spaces or
//! hyphens. The Dictionary page refuses to create a conflict and learning
//! skips one; a conflict that is already stored is settled here, at apply
//! time, in favor of the higher priority.

use super::dictionary::{AliasReplace, WordAlias, WordMeta, WordOrigin, WordPriority};
use super::schema::AppSettings;
use std::collections::HashMap;

/// Whole-phrase comparison: ignoring case, outer space and runs of space.
fn same_phrase(a: &str, b: &str) -> bool {
    phrase_key(a) == phrase_key(b)
}

fn phrase_key(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// A word with case, spaces and hyphens taken out: "Sun Dial" and
/// "sun-dial" share one.
fn word_key(word: &str) -> String {
    word.chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .flat_map(char::to_lowercase)
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictKind {
    /// `heard` of the entry `entry` is the word of the entry `other`.
    HeardIsWord,
    /// The two words are the same apart from case, spaces or hyphens.
    SameWord,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DictionaryConflict {
    pub kind: ConflictKind,
    /// The word of the entry holding the clashing phrase (or the first word
    /// of a same-word pair).
    pub entry: String,
    /// The word of the entry it clashes with.
    pub other: String,
    /// The clashing phrase, for [`ConflictKind::HeardIsWord`].
    pub heard: Option<String>,
}

impl DictionaryConflict {
    /// The same conflict reads the same however the lists are ordered.
    fn identity(&self) -> String {
        match self.kind {
            ConflictKind::HeardIsWord => format!(
                "h|{}|{}|{}",
                phrase_key(&self.entry),
                phrase_key(&self.other),
                phrase_key(self.heard.as_deref().unwrap_or(""))
            ),
            ConflictKind::SameWord => {
                let (mut a, mut b) = (phrase_key(&self.entry), phrase_key(&self.other));
                if a > b {
                    std::mem::swap(&mut a, &mut b);
                }
                format!("s|{a}|{b}")
            }
        }
    }
}

/// Every entry word once, in list order: custom words, then alias words.
fn entry_words<'a>(custom_words: &'a [String], aliases: &'a [WordAlias]) -> Vec<&'a str> {
    let mut words: Vec<&str> = Vec::new();
    for word in custom_words
        .iter()
        .map(String::as_str)
        .chain(aliases.iter().map(|a| a.word.as_str()))
    {
        let word = word.trim();
        if !word.is_empty() && !words.iter().any(|w| same_phrase(w, word)) {
            words.push(word);
        }
    }
    words
}

/// Every conflict in the two lists, each once.
pub fn find_conflicts(custom_words: &[String], aliases: &[WordAlias]) -> Vec<DictionaryConflict> {
    let words = entry_words(custom_words, aliases);
    let mut found: Vec<DictionaryConflict> = Vec::new();
    let mut push = |conflict: DictionaryConflict| {
        if !found.iter().any(|c| c.identity() == conflict.identity()) {
            found.push(conflict);
        }
    };
    for alias in aliases {
        for heard in &alias.heard {
            for word in &words {
                if !same_phrase(word, &alias.word) && same_phrase(word, heard) {
                    push(DictionaryConflict {
                        kind: ConflictKind::HeardIsWord,
                        entry: alias.word.trim().to_string(),
                        other: (*word).to_string(),
                        heard: Some(heard.trim().to_string()),
                    });
                }
            }
        }
    }
    for (i, a) in words.iter().enumerate() {
        for b in &words[i + 1..] {
            let key = word_key(a);
            if !key.is_empty() && key == word_key(b) {
                push(DictionaryConflict {
                    kind: ConflictKind::SameWord,
                    entry: (*a).to_string(),
                    other: (*b).to_string(),
                    heard: None,
                });
            }
        }
    }
    found
}

/// The conflicts in `after` that `before` did not already have.
pub fn new_conflicts(
    before: (&[String], &[WordAlias]),
    after: (&[String], &[WordAlias]),
) -> Vec<DictionaryConflict> {
    let old: Vec<String> = find_conflicts(before.0, before.1)
        .iter()
        .map(DictionaryConflict::identity)
        .collect();
    find_conflicts(after.0, after.1)
        .into_iter()
        .filter(|c| !old.contains(&c.identity()))
        .collect()
}

/// The lists matching reads, with priorities and conflicts settled.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EffectiveDictionary {
    /// Words for the speech engine, term spelling and Fix Close Matches:
    /// High first, then Medium; Low words are left out. A word that is the
    /// same as a higher one apart from case, spaces or hyphens is left out.
    /// On a tie in a close match the earlier word wins, so this order is the
    /// ranking.
    pub words: Vec<String>,
    /// The "heard as" entries, minus phrases that lose a conflict, each
    /// written in the winning spelling of its word.
    pub aliases: Vec<WordAlias>,
    /// The "heard as" entries Fix Close Matches also compares against: the
    /// aliases of every word that is not Low, High first, so on a tie the
    /// higher priority wins.
    pub heard: Vec<WordAlias>,
}

impl AppSettings {
    /// A word's priority: its own, else its folder's default, else Medium.
    pub fn priority_of(&self, word: &str) -> WordPriority {
        self.dictionary_meta
            .iter()
            .find(|m| same_phrase(&m.word, word))
            .and_then(|m| m.priority)
            .or_else(|| {
                self.dictionary_folders
                    .iter()
                    .find(|f| f.words.iter().any(|w| same_phrase(w, word)))
                    .and_then(|f| f.priority)
            })
            .unwrap_or_default()
    }

    /// Records where an entry came from, unless that is already known.
    pub fn note_origin(&mut self, word: &str, origin: WordOrigin, now_ms: i64) {
        if let Some(meta) = self
            .dictionary_meta
            .iter_mut()
            .find(|m| same_phrase(&m.word, word))
        {
            if meta.origin.is_none() {
                meta.origin = Some(origin);
                meta.added_at = Some(now_ms);
            }
            return;
        }
        self.dictionary_meta.push(WordMeta {
            word: word.trim().to_string(),
            priority: None,
            origin: Some(origin),
            added_at: Some(now_ms),
        });
    }

    /// Whether the Dictionary has an entry for `word`.
    pub fn has_entry(&self, word: &str) -> bool {
        entry_words(&self.custom_words, &self.word_aliases)
            .iter()
            .any(|w| same_phrase(w, word))
    }

    /// The words Ghost Edit must leave as they are: every High entry.
    pub fn protected_words(&self) -> Vec<String> {
        entry_words(&self.custom_words, &self.word_aliases)
            .into_iter()
            .filter(|w| self.priority_of(w) == WordPriority::High)
            .map(String::from)
            .collect()
    }

    /// The dictionary as matching should read it.
    pub fn effective_dictionary(&self) -> EffectiveDictionary {
        let entries = entry_words(&self.custom_words, &self.word_aliases);
        let priority = |word: &str| self.priority_of(word);

        // Of words that differ only in case, spaces or hyphens, the highest
        // priority is the spelling; on a tie, the first listed.
        let mut winner: HashMap<String, &str> = HashMap::new();
        for word in &entries {
            let key = word_key(word);
            winner
                .entry(key)
                .and_modify(|best| {
                    if priority(word).rank() < priority(best).rank() {
                        *best = word;
                    }
                })
                .or_insert(word);
        }
        let spelling = |word: &str| -> String {
            winner
                .get(&word_key(word))
                .map_or_else(|| word.trim().to_string(), |w| (*w).to_string())
        };

        let mut words: Vec<String> = Vec::new();
        for word in self.custom_words.iter().map(|w| w.trim()) {
            if word.is_empty() || priority(word) == WordPriority::Low {
                continue;
            }
            let written = spelling(word);
            if !words.iter().any(|w| same_phrase(w, &written)) {
                words.push(written);
            }
        }
        // Stable, so equal priorities keep their listed order.
        words.sort_by_key(|w| priority(w).rank());

        let aliases: Vec<WordAlias> = self
            .word_aliases
            .iter()
            .map(|alias| {
                let mine = priority(&alias.word);
                let heard = alias
                    .heard
                    .iter()
                    .filter(|phrase| {
                        // A phrase that is another entry's word is kept only
                        // by an entry of strictly higher priority.
                        !entries.iter().any(|word| {
                            !same_phrase(word, &alias.word)
                                && same_phrase(word, phrase)
                                && mine.rank() >= priority(word).rank()
                        })
                    })
                    .cloned()
                    .collect();
                WordAlias {
                    word: spelling(&alias.word),
                    heard,
                    // A High entry means every phrase, however ordinary, so an
                    // entry that never chose a rule replaces always. A chosen
                    // rule still wins; Medium and Low keep `replace_for`.
                    replace: alias
                        .replace
                        .or_else(|| (mine == WordPriority::High).then_some(AliasReplace::Always)),
                    only_with: alias.only_with.clone(),
                }
            })
            .collect();
        // A phrase tied to a context word, or to the sentence's meaning, is
        // left to its exact match or to Proofreading; a close match would
        // write it anywhere.
        let mut heard: Vec<WordAlias> = aliases
            .iter()
            .filter(|alias| {
                priority(&alias.word) != WordPriority::Low
                    && alias.only_with.is_empty()
                    && alias.replace != Some(AliasReplace::ByContext)
            })
            .cloned()
            .collect();
        heard.sort_by_key(|alias| priority(&alias.word).rank());
        EffectiveDictionary {
            words,
            aliases,
            heard,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio_toolkit::{apply_custom_words, apply_term_spelling, apply_word_aliases};
    use crate::settings::{get_default_settings, DictionaryFolder};

    fn alias(word: &str, heard: &[&str]) -> WordAlias {
        WordAlias {
            word: word.into(),
            heard: heard.iter().map(|h| (*h).into()).collect(),
            // Everyday phrases such as "post grass" would otherwise wait for doubt.
            replace: Some(AliasReplace::Always),
            only_with: Vec::new(),
        }
    }

    fn meta(word: &str, priority: WordPriority) -> WordMeta {
        WordMeta {
            word: word.into(),
            priority: Some(priority),
            origin: None,
            added_at: None,
        }
    }

    /// The owner's stored entries: each rewrote the other's word.
    fn loop_settings() -> AppSettings {
        let mut s = get_default_settings();
        s.custom_words = vec!["post grass".into(), "Postgres".into()];
        s.word_aliases = vec![
            alias("post grass", &["Postgres"]),
            alias("Postgres", &["Post Grass"]),
        ];
        s
    }

    fn dictate(s: &AppSettings, text: &str) -> String {
        let dictionary = s.effective_dictionary();
        let (text, _) = apply_word_aliases(text, &dictionary.aliases, &[], None);
        let (text, _) = apply_term_spelling(&text, &dictionary.words, &[]);
        text
    }

    #[test]
    fn priority_is_own_then_folder_then_medium() {
        let mut s = get_default_settings();
        s.custom_words = vec!["Alpha".into(), "Beta".into(), "Gamma".into()];
        s.dictionary_folders = vec![DictionaryFolder {
            name: "Tech".into(),
            words: vec!["beta".into(), "Gamma".into()],
            collapsed: false,
            priority: Some(WordPriority::Low),
            icon: None,
        }];
        s.dictionary_meta = vec![meta("gamma", WordPriority::High)];
        assert_eq!(s.priority_of("Alpha"), WordPriority::Medium);
        assert_eq!(s.priority_of("Beta"), WordPriority::Low);
        assert_eq!(s.priority_of("Gamma"), WordPriority::High);
    }

    #[test]
    fn the_post_grass_loop_is_a_conflict_both_ways() {
        let s = loop_settings();
        let found = find_conflicts(&s.custom_words, &s.word_aliases);
        assert_eq!(found.len(), 2);
        assert!(found.iter().all(|c| c.kind == ConflictKind::HeardIsWord));
        assert!(found
            .iter()
            .any(|c| c.entry == "post grass" && c.other == "Postgres"));
        assert!(found
            .iter()
            .any(|c| c.entry == "Postgres" && c.other == "post grass"));
    }

    #[test]
    fn words_that_differ_only_in_spacing_or_hyphens_conflict() {
        let words = vec!["Sun Dial".to_string(), "Sun-Dial".to_string()];
        let found = find_conflicts(&words, &[]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].kind, ConflictKind::SameWord);
        // The same word in another case is one entry, not a conflict.
        assert!(find_conflicts(&["Rust".into(), "rust".into()], &[]).is_empty());
        // A heard phrase equal to its own word does nothing.
        assert!(find_conflicts(&["Rust".into()], &[alias("Rust", &["rust"])]).is_empty());
    }

    #[test]
    fn a_heard_phrase_that_matches_a_custom_word_conflicts() {
        let found = find_conflicts(&["Kubernetes".into()], &[alias("Siobhan", &["kubernetes"])]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].entry, "Siobhan");
    }

    #[test]
    fn only_conflicts_that_were_not_there_are_new() {
        let s = loop_settings();
        let (w, a) = (&s.custom_words, &s.word_aliases);
        assert!(new_conflicts((w, a), (w, a)).is_empty());
        let mut more = a.clone();
        more.push(alias("Zed", &["Postgres"]));
        assert_eq!(new_conflicts((w, a), (w, &more)).len(), 1);
    }

    #[test]
    fn a_stored_loop_is_settled_by_priority() {
        let mut s = loop_settings();
        // Equal priority: neither rewrites the other, so what was said stays.
        assert_eq!(dictate(&s, "open Postgres now"), "open Postgres now");
        // Postgres High: "Post Grass" becomes it and it is never undone.
        s.dictionary_meta = vec![meta("Postgres", WordPriority::High)];
        assert_eq!(dictate(&s, "open Postgres now"), "open Postgres now");
        assert_eq!(dictate(&s, "open post grass now"), "open Postgres now");
        // The other way round, "post grass" wins and "Postgres" is rewritten.
        s.dictionary_meta = vec![meta("post grass", WordPriority::High)];
        assert_eq!(dictate(&s, "open Postgres now"), "open post grass now");
    }

    /// Dictates `text` with every word the model was sure of.
    fn dictate_sure(s: &AppSettings, text: &str) -> String {
        let dictionary = s.effective_dictionary();
        let sure = vec![false; text.split_whitespace().count()];
        apply_word_aliases(text, &dictionary.aliases, &[], Some(&sure)).0
    }

    fn everyday_entry(replace: Option<AliasReplace>) -> AppSettings {
        let mut s = get_default_settings();
        s.custom_words = vec!["Postgres".into()];
        s.word_aliases = vec![WordAlias {
            word: "Postgres".into(),
            heard: vec!["sea glass".into()],
            replace,
            only_with: Vec::new(),
        }];
        s
    }

    #[test]
    fn a_high_entry_replaces_its_everyday_phrases_when_the_model_is_sure() {
        let text = "open sea glass now";
        let mut s = everyday_entry(None);
        // Medium keeps the rule: an everyday phrase waits for doubt.
        assert_eq!(dictate_sure(&s, text), text);
        s.dictionary_meta = vec![meta("Postgres", WordPriority::High)];
        assert_eq!(dictate_sure(&s, text), "open Postgres now");
        // Low keeps it too.
        s.dictionary_meta = vec![meta("Postgres", WordPriority::Low)];
        assert_eq!(dictate_sure(&s, text), text);
    }

    #[test]
    fn a_folder_default_of_high_makes_its_words_replace_always() {
        let text = "open sea glass now";
        let mut s = everyday_entry(None);
        s.dictionary_folders = vec![DictionaryFolder {
            name: "Tech".into(),
            words: vec!["Postgres".into()],
            collapsed: false,
            priority: Some(WordPriority::High),
            icon: None,
        }];
        assert_eq!(dictate_sure(&s, text), "open Postgres now");
    }

    #[test]
    fn a_chosen_rule_beats_the_high_override() {
        let text = "open sea glass now";
        let mut s = everyday_entry(Some(AliasReplace::WhenUnsure));
        s.dictionary_meta = vec![meta("Postgres", WordPriority::High)];
        assert_eq!(dictate_sure(&s, text), text);
        // It still fires once the model doubted those words.
        let dictionary = s.effective_dictionary();
        let doubted = [false, true, true, false];
        assert_eq!(
            apply_word_aliases(text, &dictionary.aliases, &[], Some(&doubted)).0,
            "open Postgres now"
        );
    }

    #[test]
    fn the_higher_priority_spelling_wins_a_same_word_pair() {
        let mut s = get_default_settings();
        s.custom_words = vec!["Sun Dial".into(), "Sun-Dial".into()];
        s.word_aliases = vec![alias("Sun-Dial", &["son dial"])];
        s.dictionary_meta = vec![meta("Sun-Dial", WordPriority::High)];
        let dictionary = s.effective_dictionary();
        assert_eq!(dictionary.words, vec!["Sun-Dial"]);
        assert_eq!(dictionary.aliases[0].word, "Sun-Dial");
        s.dictionary_meta = vec![meta("Sun Dial", WordPriority::High)];
        let dictionary = s.effective_dictionary();
        assert_eq!(dictionary.words, vec!["Sun Dial"]);
        assert_eq!(dictionary.aliases[0].word, "Sun Dial");
    }

    #[test]
    fn heard_phrases_for_close_matches_are_high_first_and_leave_low_out() {
        let mut s = get_default_settings();
        s.word_aliases = vec![
            alias("Midway", &["mid way"]),
            alias("Lowly", &["lowley"]),
            alias("Topmost", &["top most"]),
        ];
        s.dictionary_meta = vec![
            meta("Lowly", WordPriority::Low),
            meta("Topmost", WordPriority::High),
        ];
        let heard: Vec<String> = s
            .effective_dictionary()
            .heard
            .into_iter()
            .map(|alias| alias.word)
            .collect();
        assert_eq!(heard, vec!["Topmost", "Midway"]);
    }

    #[test]
    fn vocabulary_is_high_first_and_leaves_low_out() {
        let mut s = get_default_settings();
        s.custom_words = vec![
            "Mid1".into(),
            "Lowly".into(),
            "Top".into(),
            "Mid2".into(),
            "Top2".into(),
        ];
        s.dictionary_folders = vec![DictionaryFolder {
            name: "Pinned".into(),
            words: vec!["Top2".into()],
            collapsed: false,
            priority: Some(WordPriority::High),
            icon: None,
        }];
        s.dictionary_meta = vec![
            meta("Lowly", WordPriority::Low),
            meta("Top", WordPriority::High),
        ];
        assert_eq!(
            s.effective_dictionary().words,
            vec!["Top", "Top2", "Mid1", "Mid2"]
        );
        assert_eq!(s.protected_words(), vec!["Top", "Top2"]);
    }

    #[test]
    fn close_matches_rank_by_priority_and_never_snap_to_low() {
        let mut s = get_default_settings();
        // Both are one letter from "Bravi": a tie on score.
        s.custom_words = vec!["Brava".into(), "Bravo".into()];
        let pick = |s: &AppSettings| {
            let words = s.effective_dictionary().words;
            apply_custom_words("Bravi", &words, 0.5, None, &[]).0
        };
        assert_eq!(pick(&s), "Brava");
        s.dictionary_meta = vec![meta("Bravo", WordPriority::High)];
        assert_eq!(pick(&s), "Bravo");
        s.dictionary_meta = vec![
            meta("Bravo", WordPriority::Low),
            meta("Brava", WordPriority::Low),
        ];
        assert_eq!(pick(&s), "Bravi");
    }

    #[test]
    fn a_low_word_still_changes_text_through_its_heard_phrases() {
        let mut s = get_default_settings();
        s.custom_words = vec!["Siobhan".into()];
        s.word_aliases = vec![alias("Siobhan", &["shiv on"])];
        s.dictionary_meta = vec![meta("Siobhan", WordPriority::Low)];
        assert_eq!(dictate(&s, "ask shiv on"), "ask Siobhan");
        assert_eq!(dictate(&s, "ask siobhan"), "ask siobhan");
    }

    #[test]
    fn note_origin_keeps_the_first_origin_and_the_priority() {
        let mut s = get_default_settings();
        s.dictionary_meta = vec![meta("Ada", WordPriority::High)];
        s.note_origin("ada", WordOrigin::Edits, 5);
        s.note_origin("ADA", WordOrigin::Ask, 9);
        s.note_origin("Grace", WordOrigin::Ask, 7);
        assert_eq!(s.dictionary_meta.len(), 2);
        assert_eq!(s.dictionary_meta[0].priority, Some(WordPriority::High));
        assert_eq!(s.dictionary_meta[0].origin, Some(WordOrigin::Edits));
        assert_eq!(s.dictionary_meta[0].added_at, Some(5));
        assert_eq!(s.dictionary_meta[1].origin, Some(WordOrigin::Ask));
    }
}
