//! Spoken punctuation: "comma", "new line" or "quote ... unquote" typed as the
//! marks they name, plus the person's own phrases.

use std::cmp::Reverse;
use std::collections::HashSet;

use super::text::push_restoring_capital;
use crate::settings::{BuiltinMarkEdit, CustomMark, MarkSpacing};
use serde::Serialize;
use specta::Type;

/// The marks a model's own guess at punctuation leaves on the word before a
/// spoken mark. The spoken mark replaces them.
const GUESSED_MARKS: [char; 6] = [',', '.', ';', ':', '!', '?'];

/// Words after which a mark name is an ordinary word: "add a comma", "which
/// word". Pair openers are exempt, since their closer is the evidence.
const WORD_BEFORE_GUARD: &[&str] = &[
    "a", "an", "the", "this", "that", "these", "those", "another", "each", "every", "no", "one",
    "my", "your", "his", "her", "our", "their", "its", "any", "some", "which", "what", "word",
];

/// The pairs that wrap words.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pair {
    Quote,
    Paren,
    Bracket,
}

/// What a recognized phrase does to the text around it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Joins the word before.
    Before,
    /// Joins the word before, but only where a clause ends ("period").
    ClauseEnd,
    /// Joins the word after.
    After,
    /// Stands as a word of its own.
    Spaced,
    /// Breaks the line; the next word starts a sentence.
    LineBreak,
    /// Opens a pair; only valid with a closer further on.
    Opens(Pair),
    /// Closes the open pair.
    Closes(Pair),
}

impl From<MarkSpacing> for Kind {
    fn from(spacing: MarkSpacing) -> Self {
        match spacing {
            MarkSpacing::Before => Kind::Before,
            MarkSpacing::After => Kind::After,
            MarkSpacing::Spaced => Kind::Spaced,
        }
    }
}

/// The English marks: what is said, what is typed, how it sits.
const BUILTIN_MARKS: &[(&str, &str, Kind)] = &[
    ("comma", ",", Kind::Before),
    ("colon", ":", Kind::Before),
    ("semicolon", ";", Kind::Before),
    ("question mark", "?", Kind::Before),
    ("exclamation mark", "!", Kind::Before),
    ("exclamation point", "!", Kind::Before),
    ("dot dot dot", "\u{2026}", Kind::Before),
    ("ellipsis", "\u{2026}", Kind::Before),
    ("period", ".", Kind::ClauseEnd),
    ("full stop", ".", Kind::ClauseEnd),
    ("new line", "\n", Kind::LineBreak),
    ("new paragraph", "\n\n", Kind::LineBreak),
    ("quote", "\"", Kind::Opens(Pair::Quote)),
    ("open quote", "\"", Kind::Opens(Pair::Quote)),
    ("begin quote", "\"", Kind::Opens(Pair::Quote)),
    ("unquote", "\"", Kind::Closes(Pair::Quote)),
    ("end quote", "\"", Kind::Closes(Pair::Quote)),
    ("close quote", "\"", Kind::Closes(Pair::Quote)),
    ("open paren", "(", Kind::Opens(Pair::Paren)),
    ("open parenthesis", "(", Kind::Opens(Pair::Paren)),
    ("close paren", ")", Kind::Closes(Pair::Paren)),
    ("close parenthesis", ")", Kind::Closes(Pair::Paren)),
    ("open bracket", "[", Kind::Opens(Pair::Bracket)),
    ("close bracket", "]", Kind::Closes(Pair::Bracket)),
];

/// One phrase to catch.
struct Rule {
    /// The phrase as lowercase words without punctuation.
    said: Vec<String>,
    typed: String,
    kind: Kind,
}

/// A word without the punctuation around it, lowercased, for matching.
fn core(word: &str) -> String {
    super::text::core_word(word).to_lowercase()
}

/// What a token carries after its last letter or digit.
fn trailing_marks(word: &str) -> &str {
    &word[word.trim_end_matches(|c: char| !c.is_alphanumeric()).len()..]
}

impl Rule {
    /// `None` when `said` has no words, or a word that is only punctuation.
    fn new(said: &str, typed: &str, kind: Kind) -> Option<Self> {
        let said: Vec<String> = said.split_whitespace().map(core).collect();
        (!said.is_empty() && said.iter().all(|word| !word.is_empty())).then(|| Rule {
            said,
            typed: typed.to_string(),
            kind,
        })
    }
}

/// The person's rules, then the built-in ones; longer phrases first within
/// each group, so "open quote" wins over "quote".
fn rule_table(builtin: bool, custom: &[CustomMark], edits: &[BuiltinMarkEdit]) -> Vec<Rule> {
    let longest_first = |mut rules: Vec<Rule>| {
        rules.sort_by_key(|rule| Reverse(rule.said.len()));
        rules
    };
    let mut table = longest_first(
        custom
            .iter()
            .filter_map(|m| Rule::new(&m.said, &m.typed, m.spacing.into()))
            .collect(),
    );
    if builtin {
        table.extend(longest_first(
            BUILTIN_MARKS
                .iter()
                .filter_map(|&(said, typed, kind)| {
                    match edits.iter().find(|edit| edit.id == said) {
                        Some(edit) if !edit.enabled => None,
                        Some(edit) => Rule::new(&edit.said, &edit.typed, kind),
                        None => Rule::new(said, typed, kind),
                    }
                })
                .collect(),
        ));
    }
    table
}

/// The words of one transcript and the rules to find in them.
struct Speech<'a> {
    words: Vec<&'a str>,
    cores: Vec<String>,
    rules: Vec<Rule>,
}

impl<'a> Speech<'a> {
    fn new(text: &'a str, rules: Vec<Rule>) -> Self {
        let words: Vec<&str> = text.split_whitespace().collect();
        let cores = words.iter().map(|word| core(word)).collect();
        Speech {
            words,
            cores,
            rules,
        }
    }

    /// Whether the word before `at` makes a mark name an ordinary word.
    fn follows_guard_word(&self, at: usize) -> bool {
        at > 0 && WORD_BEFORE_GUARD.contains(&self.cores[at - 1].as_str())
    }

    /// The rule whose phrase starts at `at`, unless the word before it says
    /// the phrase is meant as words.
    fn phrase_at(&self, at: usize) -> Option<&Rule> {
        let rule = self
            .rules
            .iter()
            .find(|rule| self.cores[at..].starts_with(&rule.said))?;
        let opens = matches!(rule.kind, Kind::Opens(_));
        (opens || !self.follows_guard_word(at)).then_some(rule)
    }

    /// Whether a closer for `pair` stands at `from` or later.
    fn closer_from(&self, from: usize, pair: Pair) -> bool {
        (from..self.words.len()).any(|at| {
            self.phrase_at(at)
                .is_some_and(|rule| rule.kind == Kind::Closes(pair))
        })
    }

    /// Whether the clause ends after the phrase at `at..at + len`: it is the
    /// last word, a capital follows, a line break is spoken next ("period new
    /// line"), or the model punctuated the phrase.
    fn clause_ends_after(&self, at: usize, len: usize) -> bool {
        let line_break_next = self
            .phrase_at(at + len)
            .is_some_and(|rule| rule.kind == Kind::LineBreak);
        let capital_next = self.words.get(at + len).is_none_or(|word| {
            word.chars()
                .find(|c| c.is_alphanumeric())
                .is_some_and(char::is_uppercase)
        });
        capital_next || line_break_next || !trailing_marks(self.words[at + len - 1]).is_empty()
    }

    /// The rule to apply at `at`, given the pairs already open.
    fn mark_at(&self, at: usize, open: &[Pair]) -> Option<&Rule> {
        let rule = self.phrase_at(at)?;
        let len = rule.said.len();
        let applies = match rule.kind {
            Kind::Before => at > 0,
            Kind::ClauseEnd => at > 0 && self.clause_ends_after(at, len),
            Kind::Opens(pair) => self.closer_from(at + len + 1, pair),
            Kind::Closes(pair) => open.last() == Some(&pair),
            Kind::After | Kind::Spaced | Kind::LineBreak => true,
        };
        applies.then_some(rule)
    }
}

/// Builds the output as marks and words arrive.
#[derive(Default)]
struct Writer {
    out: String,
    /// The next piece attaches without a space.
    glued: bool,
    /// The next word opens a sentence.
    capital_owed: bool,
    /// The last thing written was a word, so its trailing punctuation is the
    /// model's guess.
    after_word: bool,
    open: Vec<Pair>,
    marks: usize,
}

impl Writer {
    fn piece(&mut self, text: &str) {
        if !self.out.is_empty() && !self.glued {
            self.out.push(' ');
        }
        self.glued = false;
        push_restoring_capital(&mut self.out, text, &mut self.capital_owed);
    }

    fn word(&mut self, word: &str) {
        self.piece(word);
        self.after_word = true;
    }

    /// Typed text that attaches to the word before, replacing its guessed
    /// punctuation.
    fn join_before(&mut self, typed: &str) {
        if self.after_word {
            let kept = self.out.trim_end_matches(GUESSED_MARKS).len();
            self.out.truncate(kept);
        }
        self.out.push_str(typed);
        self.glued = false;
    }

    /// Writes `rule`'s text. `kept` is the punctuation the model put on the
    /// spoken phrase, which only a closing mark keeps.
    fn mark(&mut self, rule: &Rule, kept: &str) {
        match rule.kind {
            Kind::Before | Kind::ClauseEnd => self.join_before(&rule.typed),
            Kind::Closes(_) => {
                self.open.pop();
                self.join_before(&rule.typed);
                self.out.push_str(kept);
            }
            Kind::Opens(pair) => {
                self.open.push(pair);
                self.piece(&rule.typed);
                self.glued = true;
            }
            Kind::After => {
                self.piece(&rule.typed);
                self.glued = true;
            }
            Kind::Spaced => self.piece(&rule.typed),
            Kind::LineBreak => {
                self.out.push_str(&rule.typed);
                self.glued = true;
                self.capital_owed = true;
            }
        }
        self.after_word = false;
        self.marks += 1;
        if rule.typed.ends_with(['.', '?', '!']) {
            self.capital_owed = true;
        }
    }
}

/// Types the marks named in `text`.
///
/// `custom` phrases apply in any language and are checked before the English
/// built-ins, which run only when `builtin` is set. A mark name stays a word
/// after "a", "the" and the like, so "add a comma" is left alone. Returns
/// `text` unchanged when nothing matched.
pub fn apply_spoken_marks(
    text: &str,
    builtin: bool,
    custom: &[CustomMark],
    edits: &[BuiltinMarkEdit],
) -> String {
    let speech = Speech::new(text, rule_table(builtin, custom, edits));
    let mut writer = Writer::default();
    let mut at = 0;
    while at < speech.words.len() {
        match speech.mark_at(at, &writer.open) {
            Some(rule) => {
                let end = at + rule.said.len();
                writer.mark(rule, trailing_marks(speech.words[end - 1]));
                at = end;
            }
            None => {
                writer.word(speech.words[at]);
                at += 1;
            }
        }
    }
    if writer.marks == 0 {
        text.to_string()
    } else {
        writer.out
    }
}

/// The marks worth saving: phrase and text trimmed, none empty, one entry per
/// phrase without regard to case (the first wins). Line breaks in the typed
/// text are kept.
pub fn clean_custom_marks(marks: Vec<CustomMark>) -> Vec<CustomMark> {
    let mut seen = HashSet::new();
    marks
        .into_iter()
        .filter_map(|mark| {
            let said = mark.said.trim().to_string();
            let typed = mark.typed.trim_matches([' ', '\t']).to_string();
            let keep = !said.is_empty() && !typed.is_empty() && seen.insert(said.to_lowercase());
            keep.then_some(CustomMark {
                said,
                typed,
                spacing: mark.spacing,
            })
        })
        .collect()
}

/// One built-in mark as the settings page lists it.
#[derive(Clone, Debug, Type, Serialize)]
pub struct BuiltinMark {
    /// The default phrase, which is also the key for edits.
    pub id: String,
    /// The text typed by default.
    pub typed: String,
}

/// The built-in marks in table order.
pub fn builtin_marks() -> Vec<BuiltinMark> {
    BUILTIN_MARKS
        .iter()
        .map(|&(said, typed, _)| BuiltinMark {
            id: said.to_string(),
            typed: typed.to_string(),
        })
        .collect()
}

/// The edits worth saving: known built-ins only, one per id (the first wins),
/// phrase and text non-empty, and none that equal the default.
pub fn clean_builtin_mark_edits(edits: Vec<BuiltinMarkEdit>) -> Vec<BuiltinMarkEdit> {
    let mut seen = HashSet::new();
    edits
        .into_iter()
        .filter_map(|edit| {
            let (_, default_typed, _) = BUILTIN_MARKS.iter().find(|m| m.0 == edit.id)?;
            if !seen.insert(edit.id.clone()) {
                return None;
            }
            let said = edit.said.trim().to_string();
            let typed = edit.typed.trim_matches([' ', '\t']).to_string();
            if said.is_empty() || typed.is_empty() {
                return None;
            }
            if edit.enabled && said.to_lowercase() == edit.id && typed == *default_typed {
                return None;
            }
            Some(BuiltinMarkEdit {
                id: edit.id,
                said,
                typed,
                enabled: edit.enabled,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn say(text: &str) -> String {
        apply_spoken_marks(text, true, &[], &[])
    }

    fn mark(said: &str, typed: &str, spacing: MarkSpacing) -> CustomMark {
        CustomMark {
            said: said.into(),
            typed: typed.into(),
            spacing,
        }
    }

    #[test]
    fn quote_unquote_wraps_the_words_between() {
        assert_eq!(
            say("I want to show them how the other ones do it on the quote campus unquote"),
            "I want to show them how the other ones do it on the \"campus\""
        );
    }

    #[test]
    fn a_closing_quote_keeps_the_models_punctuation() {
        assert_eq!(
            say("it is on the quote campus unquote."),
            "it is on the \"campus\"."
        );
    }

    #[test]
    fn a_mark_name_after_a_guard_word_stays_a_word() {
        assert_eq!(say("I added a comma as well"), "I added a comma as well");
        assert_eq!(say("get a quote"), "get a quote");
    }

    #[test]
    fn an_opener_without_a_closer_stays_words() {
        assert_eq!(say("he said quote hello"), "he said quote hello");
    }

    #[test]
    fn quote_unquote_with_nothing_between_stays_words() {
        assert_eq!(say("he said quote unquote"), "he said quote unquote");
    }

    #[test]
    fn period_needs_a_clause_end() {
        assert_eq!(say("the trial period ended"), "the trial period ended");
        assert_eq!(say("I went home period"), "I went home.");
        assert_eq!(
            say("I went home period Then I slept"),
            "I went home. Then I slept"
        );
        assert_eq!(say("I went home period. then"), "I went home. Then");
    }

    #[test]
    fn period_before_a_spoken_line_break_ends_the_clause() {
        assert_eq!(
            say("end of the first paragraph period new line start of the second"),
            say(&say(
                "end of the first paragraph period new line start of the second"
            )),
        );
        assert!(say("first period new line second").starts_with("first.\n"));
    }

    #[test]
    fn the_models_guess_at_punctuation_gives_way() {
        assert_eq!(
            say("I went home, comma then left"),
            "I went home, then left"
        );
        assert_eq!(say("I went home, comma"), "I went home,");
    }

    #[test]
    fn a_question_mark_capitalizes_the_next_word() {
        assert_eq!(
            say("where is it question mark it is here"),
            "where is it? It is here"
        );
    }

    #[test]
    fn new_line_and_paragraph_break_without_spaces() {
        assert_eq!(say("dear Sam new line thanks"), "dear Sam\nThanks");
        assert_eq!(say("done new paragraph next part"), "done\n\nNext part");
    }

    #[test]
    fn parentheses_and_brackets_wrap_the_words_between() {
        assert_eq!(
            say("see open paren the notes close paren now"),
            "see (the notes) now"
        );
        assert_eq!(say("item open bracket seven close bracket"), "item [seven]");
    }

    #[test]
    fn longer_phrases_win_and_ellipsis_joins_the_word_before() {
        assert_eq!(say("well open quote hi end quote"), "well \"hi\"");
        assert_eq!(say("hmm dot dot dot ok"), "hmm\u{2026} ok");
    }

    #[test]
    fn a_spaced_custom_mark_stands_as_its_own_word() {
        let custom = [mark("smiley", ":)", MarkSpacing::Spaced)];
        assert_eq!(
            apply_spoken_marks("thanks Smiley see you", true, &custom, &[]),
            "thanks :) see you"
        );
    }

    #[test]
    fn a_custom_mark_joins_the_word_after() {
        let custom = [mark("at sign", "@", MarkSpacing::After)];
        assert_eq!(
            apply_spoken_marks("email at sign kit", false, &custom, &[]),
            "email @kit"
        );
    }

    #[test]
    fn a_custom_mark_overrides_a_built_in_phrase() {
        let custom = [mark("comma", "\u{FF0C}", MarkSpacing::Before)];
        assert_eq!(
            apply_spoken_marks("yes comma no", true, &custom, &[]),
            "yes\u{FF0C} no"
        );
    }

    #[test]
    fn custom_marks_work_without_the_built_ins() {
        let custom = [mark("coma", ",", MarkSpacing::Before)];
        assert_eq!(
            apply_spoken_marks("si coma no", false, &custom, &[]),
            "si, no"
        );
    }

    #[test]
    fn built_in_words_stay_when_built_ins_are_off() {
        let text = "I went home period new line ok";
        assert_eq!(apply_spoken_marks(text, false, &[], &[]), text);
    }

    #[test]
    fn cleaning_trims_drops_empties_and_dedupes_by_phrase() {
        let cleaned = clean_custom_marks(vec![
            mark("  smiley ", " :) ", MarkSpacing::Spaced),
            mark("SMILEY", ":-)", MarkSpacing::Spaced),
            mark("", "x", MarkSpacing::Before),
            mark("blank", "  ", MarkSpacing::Before),
            mark("break", "\n", MarkSpacing::Before),
        ]);
        assert_eq!(
            cleaned,
            vec![
                mark("smiley", ":)", MarkSpacing::Spaced),
                mark("break", "\n", MarkSpacing::Before),
            ]
        );
    }

    fn edit(id: &str, said: &str, typed: &str, enabled: bool) -> BuiltinMarkEdit {
        BuiltinMarkEdit {
            id: id.into(),
            said: said.into(),
            typed: typed.into(),
            enabled,
        }
    }

    #[test]
    fn an_edited_built_in_types_its_new_text() {
        let edits = [edit("comma", "comma", ";", true)];
        assert_eq!(
            apply_spoken_marks("yes comma no", true, &[], &edits),
            "yes; no"
        );
    }

    #[test]
    fn an_edited_built_in_is_caught_by_its_new_phrase_only() {
        let edits = [edit("comma", "kama", ",", true)];
        assert_eq!(
            apply_spoken_marks("yes kama no", true, &[], &edits),
            "yes, no"
        );
        assert_eq!(
            apply_spoken_marks("yes comma no", true, &[], &edits),
            "yes comma no"
        );
    }

    #[test]
    fn a_disabled_built_in_stays_words() {
        let edits = [edit("comma", "comma", ",", false)];
        assert_eq!(
            apply_spoken_marks("yes comma no", true, &[], &edits),
            "yes comma no"
        );
    }

    #[test]
    fn cleaning_built_in_edits_drops_defaults_and_unknown_ids() {
        let cleaned = clean_builtin_mark_edits(vec![
            edit("comma", "Comma", ",", true),
            edit("nonsense", "x", "y", true),
            edit("colon", " kolon ", " : ", true),
            edit("colon", "other", ":", true),
            edit("period", "", ".", true),
            edit("semicolon", "semicolon", ";", false),
        ]);
        assert_eq!(
            cleaned,
            vec![
                edit("colon", "kolon", ":", true),
                edit("semicolon", "semicolon", ";", false),
            ]
        );
    }

    #[test]
    fn the_built_in_list_follows_the_table() {
        let marks = builtin_marks();
        assert_eq!(marks.len(), BUILTIN_MARKS.len());
        assert_eq!(marks[0].id, "comma");
    }
}
