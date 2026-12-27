//! Saving an edit made on the Dictionary page to a dictionary that may have
//! changed since the page read it, as when a correction is learned meanwhile.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use specta::Type;

use super::{AppSettings, DictionaryFolder, SuggestedSwap, WordAlias, WordMeta};

/// One list as the page showed it and as the edit leaves it.
#[derive(Clone, Debug, Serialize, Deserialize, Type)]
pub struct Edited<T> {
    pub before: Vec<T>,
    pub after: Vec<T>,
}

/// The lists an edit touches.
#[derive(Clone, Debug, Default, Serialize, Deserialize, Type)]
pub struct DictionaryEdit {
    #[serde(default)]
    pub words: Option<Edited<String>>,
    #[serde(default)]
    pub aliases: Option<Edited<WordAlias>>,
    #[serde(default)]
    pub meta: Option<Edited<WordMeta>>,
    #[serde(default)]
    pub folders: Option<Edited<DictionaryFolder>>,
    /// The entry the words this edit takes out were merged into.
    #[serde(default)]
    pub merged_into: Option<String>,
    /// Corrections learned for a word this edit takes out that are still a
    /// question, because another entry has their phrase: they wait for an
    /// answer under the word that takes its place.
    #[serde(default)]
    pub questions: Vec<SuggestedSwap>,
}

/// An entry of one of the lists.
trait Entry: Clone + PartialEq {
    /// What makes two versions the same entry.
    fn key(&self) -> String;

    /// This entry with what the edit from `before` to `after` changed.
    fn edited(&self, before: &Self, after: &Self) -> Self;

    /// What is left of this entry when the edit removed it as `before`: the
    /// part the edit never saw.
    fn unseen(&self, _before: &Self) -> Option<Self> {
        None
    }

    /// This entry with the one the edit added under the same key.
    fn joined(&self, added: &Self) -> Self {
        added.clone()
    }
}

/// The edited value where the edit changed it, else the current one.
fn pick<T: Clone + PartialEq>(now: &T, before: &T, after: &T) -> T {
    if before == after { now } else { after }.clone()
}

impl Entry for String {
    fn key(&self) -> String {
        self.to_lowercase()
    }

    fn edited(&self, before: &Self, after: &Self) -> Self {
        pick(self, before, after)
    }
}

impl Entry for WordAlias {
    fn key(&self) -> String {
        self.word.to_lowercase()
    }

    fn edited(&self, before: &Self, after: &Self) -> Self {
        Self {
            word: pick(&self.word, &before.word, &after.word),
            heard: merge(&self.heard, &before.heard, &after.heard),
            replace: pick(&self.replace, &before.replace, &after.replace),
            only_with: merge(&self.only_with, &before.only_with, &after.only_with),
        }
    }

    fn unseen(&self, before: &Self) -> Option<Self> {
        let heard = merge(&self.heard, &before.heard, &[]);
        (!heard.is_empty()).then(|| Self {
            heard,
            ..self.clone()
        })
    }

    fn joined(&self, added: &Self) -> Self {
        Self {
            heard: merge(&self.heard, &[], &added.heard),
            only_with: merge(&self.only_with, &[], &added.only_with),
            ..added.clone()
        }
    }
}

impl Entry for WordMeta {
    fn key(&self) -> String {
        self.word.to_lowercase()
    }

    fn edited(&self, before: &Self, after: &Self) -> Self {
        Self {
            word: pick(&self.word, &before.word, &after.word),
            priority: pick(&self.priority, &before.priority, &after.priority),
            origin: pick(&self.origin, &before.origin, &after.origin),
            added_at: pick(&self.added_at, &before.added_at, &after.added_at),
        }
    }
}

impl Entry for DictionaryFolder {
    fn key(&self) -> String {
        self.name.to_lowercase()
    }

    fn edited(&self, before: &Self, after: &Self) -> Self {
        Self {
            name: pick(&self.name, &before.name, &after.name),
            words: merge(&self.words, &before.words, &after.words),
            collapsed: pick(&self.collapsed, &before.collapsed, &after.collapsed),
            priority: pick(&self.priority, &before.priority, &after.priority),
            icon: pick(&self.icon, &before.icon, &after.icon),
        }
    }

    fn joined(&self, added: &Self) -> Self {
        Self {
            words: merge(&self.words, &[], &added.words),
            ..added.clone()
        }
    }
}

/// `now` with the edit from `before` to `after`. Entries the page had not seen
/// stay as they are.
fn merge<T: Entry>(now: &[T], before: &[T], after: &[T]) -> Vec<T> {
    if now == before {
        return after.to_vec();
    }
    let find = |list: &[T], key: &str| list.iter().find(|item| item.key() == key).cloned();
    let mut merged: Vec<T> = now
        .iter()
        .filter_map(|item| {
            let key = item.key();
            match (find(before, &key), find(after, &key)) {
                (Some(before), Some(after)) => Some(item.edited(&before, &after)),
                (Some(before), None) => item.unseen(&before),
                (None, Some(after)) => Some(item.joined(&after)),
                (None, None) => Some(item.clone()),
            }
        })
        .collect();
    for item in after {
        let key = item.key();
        if find(before, &key).is_none() && find(now, &key).is_none() {
            merged.push(item.clone());
        }
    }
    merged
}

fn apply_to<T: Entry>(list: &mut Vec<T>, edit: Option<&Edited<T>>) {
    if let Some(edit) = edit {
        *list = merge(list, &edit.before, &edit.after);
    }
}

impl DictionaryEdit {
    pub fn apply(&self, settings: &mut AppSettings) {
        let earlier = settings.clone();
        let unseen = self.unseen_phrases(&settings.word_aliases);
        apply_to(&mut settings.custom_words, self.words.as_ref());
        apply_to(&mut settings.word_aliases, self.aliases.as_ref());
        // With its word gone from the dictionary, an entry goes whole, also
        // what was learned since the page read the list.
        let (gone, new) = self.replaced_words();
        let words = &settings.custom_words;
        settings.word_aliases.retain(|alias| {
            let key = alias.key();
            !gone.contains(&key) || words.iter().any(|w| w.key() == key)
        });
        // What was learned meanwhile for an entry merged into another goes with
        // it. One entry out and one in is a new spelling, which is the same.
        let to = match (&self.merged_into, gone.as_slice(), new.as_slice()) {
            (Some(kept), _, _) => Some(kept.clone()),
            (None, [_], [spelling]) => Some(spelling.clone()),
            _ => None,
        };
        if let Some(to) = to {
            let key = to.key();
            let spelled = words.iter().find(|w| w.key() == key).cloned();
            let waiting = std::mem::take(&mut settings.suggested_swaps);
            for swap in waiting.iter().chain(&self.questions) {
                let word = if gone.contains(&swap.word.trim().to_lowercase()) {
                    spelled.as_ref().unwrap_or(&to)
                } else {
                    &swap.word
                };
                crate::unsure::add_suggestion(settings, &swap.heard, word);
            }
            let words = &settings.custom_words;
            for learned in unseen {
                let from = learned.key();
                if from == key || !gone.contains(&from) || words.iter().any(|w| w.key() == from) {
                    continue;
                }
                match settings.word_aliases.iter_mut().find(|a| a.key() == key) {
                    Some(alias) => alias.heard = merge(&alias.heard, &[], &learned.heard),
                    None => settings.word_aliases.push(WordAlias {
                        word: spelled.clone().unwrap_or_else(|| to.clone()),
                        ..learned
                    }),
                }
            }
        }
        apply_to(&mut settings.dictionary_meta, self.meta.as_ref());
        apply_to(&mut settings.dictionary_folders, self.folders.as_ref());
        crate::unsure::drop_answered_suggestions(settings);
        crate::unsure::unblock_new_rules(settings, &earlier);
    }

    /// The phrases in `now` that the page had not seen.
    fn unseen_phrases(&self, now: &[WordAlias]) -> Vec<WordAlias> {
        let shown = self.aliases.as_ref().map_or(&[][..], |edit| &edit.before);
        now.iter()
            .filter_map(
                |alias| match shown.iter().find(|before| before.key() == alias.key()) {
                    Some(before) => alias.unseen(before),
                    None => Some(alias.clone()),
                },
            )
            .collect()
    }

    /// The words the edit takes out of the dictionary, and those it brings in.
    fn replaced_words(&self) -> (Vec<String>, Vec<String>) {
        let mut before = BTreeSet::new();
        let mut after = BTreeSet::new();
        if let Some(words) = &self.words {
            before.extend(words.before.iter().map(Entry::key));
            after.extend(words.after.iter().map(Entry::key));
        }
        if let Some(aliases) = &self.aliases {
            before.extend(aliases.before.iter().map(Entry::key));
            after.extend(aliases.after.iter().map(Entry::key));
        }
        (
            before.difference(&after).cloned().collect(),
            after.difference(&before).cloned().collect(),
        )
    }

    /// Whether the lists were not what the page showed, so it has to read them
    /// again.
    pub fn is_stale(&self, now: &AppSettings) -> bool {
        fn moved<T: PartialEq>(now: &[T], edit: Option<&Edited<T>>) -> bool {
            edit.is_some_and(|edit| edit.before != now)
        }
        moved(&now.custom_words, self.words.as_ref())
            || moved(&now.word_aliases, self.aliases.as_ref())
            || moved(&now.dictionary_meta, self.meta.as_ref())
            || moved(&now.dictionary_folders, self.folders.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alias(word: &str, heard: &[&str]) -> WordAlias {
        WordAlias {
            word: word.into(),
            heard: heard.iter().map(|h| h.to_string()).collect(),
            replace: None,
            only_with: Vec::new(),
        }
    }

    #[test]
    fn removing_the_last_phrase_shown_keeps_one_learned_meanwhile() {
        let mut settings = AppSettings {
            custom_words: vec!["Kestrel".into()],
            word_aliases: vec![alias("Kestrel", &["kes trell", "castrol"])],
            ..Default::default()
        };
        let shown = vec![alias("Kestrel", &["kes trell"])];
        let emptied = DictionaryEdit {
            aliases: Some(Edited {
                before: shown.clone(),
                after: Vec::new(),
            }),
            ..Default::default()
        };
        let mut kept = settings.clone();
        emptied.apply(&mut kept);
        assert_eq!(kept.word_aliases, [alias("Kestrel", &["castrol"])]);

        // Deleting the word itself takes both.
        let deleted = DictionaryEdit {
            words: Some(Edited {
                before: vec!["Kestrel".into()],
                after: Vec::new(),
            }),
            ..emptied
        };
        deleted.apply(&mut settings);
        assert!(settings.word_aliases.is_empty() && settings.custom_words.is_empty());
    }

    #[test]
    fn adding_a_replacement_lifts_its_earlier_dismissal() {
        let blocked = |heard: &str| crate::settings::BlockedSwap {
            heard: heard.into(),
            word: "Kestrel".into(),
        };
        let mut settings = AppSettings {
            custom_words: vec!["Kestrel".into()],
            word_aliases: vec![alias("Kestrel", &["kes trell"])],
            blocked_swaps: vec![blocked("castrol"), blocked("kes trell"), blocked("other")],
            ..Default::default()
        };
        let edit = DictionaryEdit {
            aliases: Some(Edited {
                before: settings.word_aliases.clone(),
                after: vec![alias("Kestrel", &["kes trell", "Castrol"])],
            }),
            ..Default::default()
        };
        edit.apply(&mut settings);
        // The one stopped with Undo was in the Dictionary before.
        assert_eq!(
            settings.blocked_swaps,
            [blocked("kes trell"), blocked("other")]
        );
    }

    fn words(before: &[&str], after: &[&str]) -> Option<Edited<String>> {
        let list = |words: &[&str]| words.iter().map(|w| w.to_string()).collect();
        Some(Edited {
            before: list(before),
            after: list(after),
        })
    }

    #[test]
    fn deleting_a_word_takes_a_first_phrase_learned_meanwhile() {
        let mut settings = AppSettings {
            custom_words: vec!["Kestrel".into(), "Zibbo".into()],
            word_aliases: vec![alias("Kestrel", &["castrol"]), alias("Zibbo", &["zip oh"])],
            ..Default::default()
        };
        // The page showed no phrases for the word, so it sends no aliases.
        let edit = DictionaryEdit {
            words: words(&["Kestrel", "Zibbo"], &["Zibbo"]),
            ..Default::default()
        };
        edit.apply(&mut settings);
        assert_eq!(settings.word_aliases, [alias("Zibbo", &["zip oh"])]);
    }

    #[test]
    fn a_phrase_learned_while_a_word_was_renamed_goes_with_it() {
        let learned = AppSettings {
            custom_words: vec!["Kestrel".into()],
            word_aliases: vec![alias("Kestrel", &["kes trell", "castrol"])],
            ..Default::default()
        };
        let renamed = |before: &[&str], after: &[&str]| {
            let list = |word, heard: &[&str]| match heard {
                [] => Vec::new(),
                heard => vec![alias(word, heard)],
            };
            let mut settings = learned.clone();
            DictionaryEdit {
                words: words(&["Kestrel"], &["Kestrelle"]),
                aliases: Some(Edited {
                    before: list("Kestrel", before),
                    after: list("Kestrelle", after),
                }),
                ..Default::default()
            }
            .apply(&mut settings);
            assert_eq!(settings.custom_words, ["Kestrelle"]);
            settings.word_aliases
        };
        assert_eq!(
            renamed(&["kes trell"], &["kes trell"]),
            [alias("Kestrelle", &["kes trell", "castrol"])]
        );
        // Its last shown phrase was taken out in the same edit.
        assert_eq!(
            renamed(&["kes trell"], &[]),
            [alias("Kestrelle", &["castrol"])]
        );
    }

    #[test]
    fn an_open_question_follows_a_word_to_its_new_name() {
        let swap = |heard: &str, word: &str| SuggestedSwap {
            heard: heard.into(),
            word: word.into(),
        };
        let mut settings = AppSettings {
            custom_words: vec!["Kestrel".into(), "Castro".into()],
            word_aliases: vec![alias("Castro", &["castrol", "kes trell"])],
            suggested_swaps: vec![swap("kes trell", "Kestrel"), swap("zip oh", "Zibbo")],
            ..Default::default()
        };
        DictionaryEdit {
            words: words(&["Kestrel", "Castro"], &["Kestrelle", "Castro"]),
            questions: vec![swap("castrol", "Kestrelle")],
            ..Default::default()
        }
        .apply(&mut settings);
        assert_eq!(
            settings.suggested_swaps,
            [
                swap("kes trell", "Kestrelle"),
                swap("zip oh", "Zibbo"),
                swap("castrol", "Kestrelle"),
            ]
        );
    }

    #[test]
    fn a_phrase_learned_while_a_word_was_merged_goes_with_it() {
        let merged = |shown: Vec<WordAlias>, after: Vec<WordAlias>, into: Option<&str>| {
            let mut settings = AppSettings {
                custom_words: vec!["Kestrel".into(), "Zibbo".into()],
                word_aliases: vec![alias("Kestrel", &["castrol"]), alias("Zibbo", &["zip oh"])],
                ..Default::default()
            };
            DictionaryEdit {
                words: words(&["Kestrel", "Zibbo"], &["Zibbo"]),
                aliases: Some(Edited {
                    before: shown,
                    after,
                }),
                merged_into: into.map(Into::into),
                ..Default::default()
            }
            .apply(&mut settings);
            assert_eq!(settings.custom_words, ["Zibbo"]);
            settings.word_aliases
        };
        let shown = || vec![alias("Zibbo", &["zip oh"])];
        let after = || vec![alias("Zibbo", &["zip oh", "Kestrel"])];
        assert_eq!(
            merged(shown(), after(), Some("Zibbo")),
            [alias("Zibbo", &["zip oh", "Kestrel", "castrol"])]
        );
        // A deleted word leaves nothing behind.
        assert_eq!(merged(shown(), shown(), None), shown());
    }

    #[test]
    fn a_correction_learned_meanwhile_survives_an_edit() {
        let before = vec![alias("Kestrel", &["kes trell"])];
        let mut settings = AppSettings {
            word_aliases: vec![
                alias("Kestrel", &["kes trell", "castrol"]),
                alias("Moss Code", &["moth coat"]),
            ],
            ..Default::default()
        };
        let edit = DictionaryEdit {
            aliases: Some(Edited {
                before,
                after: vec![
                    alias("Kestrel", &["kess trull"]),
                    alias("Zibbo", &["zip oh"]),
                ],
            }),
            ..Default::default()
        };
        assert!(edit.is_stale(&settings));
        edit.apply(&mut settings);
        assert_eq!(
            settings.word_aliases,
            [
                alias("Kestrel", &["castrol", "kess trull"]),
                alias("Moss Code", &["moth coat"]),
                alias("Zibbo", &["zip oh"]),
            ]
        );
    }

    #[test]
    fn an_edit_of_what_the_page_showed_is_saved_as_it_is() {
        let words = |list: &[&str]| list.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        let mut settings = AppSettings {
            custom_words: words(&["Kestrel", "Zibbo"]),
            ..Default::default()
        };
        let edit = DictionaryEdit {
            words: Some(Edited {
                before: words(&["Kestrel", "Zibbo"]),
                after: words(&["Zibbo", "Kestrel"]),
            }),
            ..Default::default()
        };
        assert!(!edit.is_stale(&settings));
        edit.apply(&mut settings);
        assert_eq!(settings.custom_words, ["Zibbo", "Kestrel"]);
        assert!(settings.word_aliases.is_empty());
    }

    #[test]
    fn a_phrase_learned_while_the_first_one_was_typed_is_kept() {
        let mut settings = AppSettings {
            word_aliases: vec![alias("Kestrel", &["castrol"])],
            ..Default::default()
        };
        let edit = DictionaryEdit {
            aliases: Some(Edited {
                before: Vec::new(),
                after: vec![alias("Kestrel", &["kess trull", "Castrol"])],
            }),
            ..Default::default()
        };
        edit.apply(&mut settings);
        assert_eq!(
            settings.word_aliases,
            [alias("Kestrel", &["Castrol", "kess trull"])]
        );
    }

    #[test]
    fn a_deleted_entry_stays_deleted() {
        let mut settings = AppSettings {
            word_aliases: vec![alias("Kestrel", &["castrol"]), alias("Zibbo", &["zip oh"])],
            ..Default::default()
        };
        let edit = DictionaryEdit {
            aliases: Some(Edited {
                before: vec![alias("Kestrel", &[]), alias("Zibbo", &["zip oh"])],
                after: vec![alias("Zibbo", &["zip oh"])],
            }),
            ..Default::default()
        };
        edit.apply(&mut settings);
        assert_eq!(settings.word_aliases, [alias("Zibbo", &["zip oh"])]);
    }
}
