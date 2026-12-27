//! Spoken punctuation: "comma", "new line" or "quote ... unquote" typed as the
//! marks they name, symbol names such as "slash" or "at sign", plus the
//! person's own phrases.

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
    Brace,
    Backtick,
}

/// How a named symbol sits, and so what has to stand around its name for it
/// to be the symbol and not an ordinary word.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fit {
    /// Joins the words on both sides ("and/or").
    Between,
    /// Joins numbers and single letters ("4-2"), starts a command's option
    /// ("--all"), and stands between spaces elsewhere.
    Dash,
    /// Joins the word after ("@kit").
    Leads,
    /// Stands between spaces ("2 + 2").
    Alone,
    /// Joins the number before ("70\u{b0}").
    AfterNumber,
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
    /// Opens the pair, or closes it when it is open.
    Toggles(Pair),
    /// A symbol, typed only where its name can't be an ordinary word.
    Symbol(Fit),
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

/// The English symbol names, listed and switched apart from punctuation.
const SYMBOL_MARKS: &[(&str, &str, Kind)] = &[
    ("slash", "/", Kind::Symbol(Fit::Between)),
    ("forward slash", "/", Kind::Symbol(Fit::Between)),
    ("backslash", "\\", Kind::Symbol(Fit::Between)),
    ("hyphen", "-", Kind::Symbol(Fit::Between)),
    ("dash", "-", Kind::Symbol(Fit::Dash)),
    ("underscore", "_", Kind::Symbol(Fit::Between)),
    ("at sign", "@", Kind::Symbol(Fit::Leads)),
    ("hashtag", "#", Kind::Symbol(Fit::Leads)),
    ("number sign", "#", Kind::Symbol(Fit::Leads)),
    ("dollar sign", "$", Kind::Symbol(Fit::Leads)),
    ("tilde", "~", Kind::Symbol(Fit::Leads)),
    ("percent sign", "%", Kind::Symbol(Fit::AfterNumber)),
    ("degree sign", "\u{b0}", Kind::Symbol(Fit::AfterNumber)),
    ("ampersand", "&", Kind::Symbol(Fit::Alone)),
    ("asterisk", "*", Kind::Symbol(Fit::Alone)),
    ("plus sign", "+", Kind::Symbol(Fit::Alone)),
    ("minus sign", "-", Kind::Symbol(Fit::Alone)),
    ("equals sign", "=", Kind::Symbol(Fit::Alone)),
    ("equal sign", "=", Kind::Symbol(Fit::Alone)),
    ("greater than sign", ">", Kind::Symbol(Fit::Alone)),
    ("less than sign", "<", Kind::Symbol(Fit::Alone)),
    ("vertical bar", "|", Kind::Symbol(Fit::Alone)),
    ("backtick", "`", Kind::Toggles(Pair::Backtick)),
    ("open brace", "{", Kind::Opens(Pair::Brace)),
    ("close brace", "}", Kind::Closes(Pair::Brace)),
];

/// Other ways people say a symbol's name or speech models write it.
const SYMBOL_SPELLINGS: &[(&str, &str)] = &[
    ("backslash", "back slash"),
    ("at sign", "at symbol"),
    ("hashtag", "hash tag"),
    ("underscore", "under score"),
    ("ampersand", "ampas and"),
    ("asterisk", "asterix"),
    ("backtick", "back tick"),
    ("backtick", "backtic"),
    ("backtick", "backtik"),
    ("close brace", "closed brace"),
];

/// Words that make a symbol name before them an ordinary word: "slash the
/// budget", "underscore how", "the slash key".
const WORD_AFTER_SYMBOL: &[&str] = &[
    "a",
    "an",
    "the",
    "this",
    "that",
    "these",
    "those",
    "my",
    "your",
    "his",
    "her",
    "our",
    "their",
    "its",
    "it",
    "them",
    "in",
    "on",
    "at",
    "of",
    "to",
    "for",
    "from",
    "by",
    "with",
    "through",
    "across",
    "into",
    "onto",
    "over",
    "under",
    "out",
    "off",
    "back",
    "down",
    "up",
    "around",
    "toward",
    "towards",
    "and",
    "or",
    "but",
    "so",
    "because",
    "when",
    "where",
    "how",
    "why",
    "what",
    "who",
    "which",
    "then",
    "than",
    "not",
    "as",
    "if",
    "instead",
    "is",
    "are",
    "was",
    "were",
    "be",
    "been",
    "has",
    "have",
    "had",
    "means",
    "key",
    "keys",
    "button",
    "command",
    "commands",
    "character",
    "characters",
    "symbol",
    "symbols",
    "mark",
    "marks",
    "cam",
    "cams",
    "camera",
    "cameras",
    "board",
    "boards",
    "should",
    "will",
    "would",
    "can",
    "could",
    "must",
    "may",
    "might",
    "does",
    "doesn't",
    // What people slash: "stores slash prices".
    "prices",
    "costs",
    "jobs",
    "spending",
    "funding",
    "rates",
    "taxes",
];

/// Words that make a joining symbol's name after them an ordinary word: "they
/// slash prices", "to dash home", "a mad dash".
const WORD_BEFORE_JOINER: &[&str] = &[
    "i", "you", "he", "she", "it", "we", "they", "who", "to", "will", "would", "can", "could",
    "should", "must", "might", "may", "shall", "did", "do", "does", "don't", "didn't", "not",
    "never", "and", "or", "but", "then", "just", "also", "let's", "please", "help", "helps",
    "percent", "mad", "quick", "final", "meter", "metre", "yard", "trailing", "leading", "double",
    "single", "extra", "missing", "closing", "opening", "escaped", "soft", "em", "en", "first",
    "second", "last", "with", "without", "before", "after", "between", "using", "than",
];

/// Pairs of little words that people do join: "and slash or".
const JOINED_PAIRS: &[(&str, &str)] = &[
    ("and", "or"),
    ("a", "b"),
    ("i", "o"),
    ("he", "she"),
    ("she", "he"),
    ("he", "him"),
    ("she", "her"),
    ("him", "her"),
    ("her", "him"),
    ("his", "her"),
    ("his", "hers"),
    ("her", "his"),
    ("they", "them"),
    ("on", "off"),
    ("in", "out"),
    ("up", "down"),
    ("to", "from"),
    ("from", "to"),
    ("this", "that"),
    ("first", "last"),
    ("before", "after"),
    ("with", "without"),
];

/// Words after which "sign" is what people do: "50 percent sign up".
const WORD_AFTER_VERB_SIGN: &[&str] = &[
    "up",
    "ups",
    "in",
    "on",
    "off",
    "over",
    "out",
    "away",
    "the",
    "a",
    "an",
    "this",
    "that",
    "these",
    "those",
    "it",
    "them",
    "my",
    "your",
    "his",
    "her",
    "our",
    "their",
    "its",
    "each",
    "every",
    "contracts",
    "petitions",
    "leases",
    "language",
];

/// Verbs that ask for a command by its name: "run slash compact".
const COMMAND_VERBS: &[&str] = &["run", "type", "enter", "use", "try"];

/// One phrase to catch.
struct Rule {
    /// The phrase as lowercase words without punctuation.
    said: Vec<String>,
    typed: String,
    kind: Kind,
}

/// The table's word for a spoken one: models write "plus sine" for "plus sign".
fn table_word(word: &str) -> &str {
    if word == "sine" {
        "sign"
    } else {
        word
    }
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

/// Which built-in marks run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BuiltinMarks {
    pub punctuation: bool,
    pub symbols: bool,
}

/// The built-in rules of one table with the person's edits, and the other
/// spellings of the names they left alone.
fn builtin_rules(table: &[(&str, &str, Kind)], edits: &[BuiltinMarkEdit]) -> Vec<Rule> {
    table
        .iter()
        .flat_map(|&(id, typed, kind)| {
            let edit = edits.iter().find(|edit| edit.id == id);
            let (said, typed) = match edit {
                Some(edit) if !edit.enabled => return Vec::new(),
                Some(edit) => (edit.said.as_str(), edit.typed.as_str()),
                None => (id, typed),
            };
            let spellings = SYMBOL_SPELLINGS
                .iter()
                .filter(|(name, _)| *name == id && said.eq_ignore_ascii_case(id))
                .map(|&(_, spelling)| spelling);
            std::iter::once(said)
                .chain(spellings)
                .filter_map(|said| Rule::new(said, typed, kind))
                .collect()
        })
        .collect()
}

/// The person's rules, then the built-in ones; longer phrases first within
/// each group, so "open quote" wins over "quote".
fn rule_table(
    builtin: BuiltinMarks,
    custom: &[CustomMark],
    edits: &[BuiltinMarkEdit],
) -> Vec<Rule> {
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
    let mut built_in = Vec::new();
    if builtin.punctuation {
        built_in.extend(builtin_rules(BUILTIN_MARKS, edits));
    }
    if builtin.symbols {
        built_in.extend(builtin_rules(SYMBOL_MARKS, edits));
    }
    table.extend(longest_first(built_in));
    table
}

/// Whether `sign`, said after a percentage, is what people do ("50 percent sign
/// up"), from the word after it.
fn is_verb_sign(sign: &str, after: Option<String>) -> bool {
    trailing_marks(sign).is_empty()
        && after.is_some_and(|word| WORD_AFTER_VERB_SIGN.contains(&word.as_str()))
}

/// "50% sign", which is how "fifty percent sign" can arrive, with the name in
/// words again for its rule to find.
fn with_percent_sign_apart(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let pieces: Vec<&str> = text.split_inclusive(char::is_whitespace).collect();
    for (i, piece) in pieces.iter().enumerate() {
        let word = piece.trim_end();
        let names_it = pieces.get(i + 1).is_some_and(|next| {
            next.starts_with(['s', 'S'])
                && table_word(&core(next)) == "sign"
                && !is_verb_sign(next.trim_end(), pieces.get(i + 2).map(|word| core(word)))
        });
        match word.strip_suffix('%') {
            Some(number) if names_it && number.ends_with(|c: char| c.is_ascii_digit()) => {
                out.push_str(number);
                out.push_str(" percent");
                out.push_str(&piece[word.len()..]);
            }
            _ => out.push_str(piece),
        }
    }
    out
}

/// "well-hyphen known", which is how "well hyphen known" can arrive, with the
/// name as a word of its own.
fn with_hyphen_apart(text: &str) -> String {
    text.split(' ')
        .map(|word| {
            word.replace("-hyphen-", " hyphen ")
                .strip_suffix("-hyphen")
                .map(|start| format!("{start} hyphen"))
                .unwrap_or_else(|| word.replace("-hyphen-", " hyphen "))
        })
        .collect::<Vec<_>>()
        .join(" ")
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
        let rule = self.rules.iter().find(|rule| self.said_at(at, rule))?;
        // A pair has its closer as evidence, a symbol the words around it.
        let judged_later = matches!(
            rule.kind,
            Kind::Opens(_) | Kind::Toggles(_) | Kind::Symbol(_)
        );
        (judged_later || !self.follows_guard_word(at)).then_some(rule)
    }

    /// Whether `rule`'s phrase starts at `at`.
    fn said_at(&self, at: usize, rule: &Rule) -> bool {
        let built_in_symbol = matches!(rule.kind, Kind::Symbol(_));
        self.cores
            .get(at..at + rule.said.len())
            .is_some_and(|spoken| {
                spoken.iter().zip(&rule.said).all(|(spoken, said)| {
                    spoken == said || (built_in_symbol && table_word(spoken) == said)
                })
            })
    }

    /// How the symbol named at `at..at + len` sits here, or `None` where the
    /// name is an ordinary word.
    fn symbol_fit(&self, at: usize, rule: &Rule, fit: Fit) -> Option<Fit> {
        let end = at + rule.said.len();
        let before = at.checked_sub(1).map(|i| self.cores[i].as_str());
        let after = self.cores.get(end).map(String::as_str);
        let ends_sentence = |i: usize| trailing_marks(self.words[i]).contains(['.', '!', '?']);
        let listed = |word: Option<&str>, list: &[&str]| word.is_some_and(|w| list.contains(&w));
        let joined_pair = before
            .zip(after)
            .is_some_and(|pair| JOINED_PAIRS.contains(&pair));
        let ordinary =
            !joined_pair && (self.follows_guard_word(at) || listed(after, WORD_AFTER_SYMBOL));
        match fit {
            Fit::AfterNumber => before
                .is_some_and(|word| word.ends_with(|c: char| c.is_ascii_digit()))
                .then_some(fit)
                .filter(|_| {
                    rule.said != ["percent", "sign"]
                        || !is_verb_sign(self.words[end - 1], after.map(str::to_string))
                }),
            Fit::Alone => (!ordinary).then_some(fit),
            Fit::Leads => (after.is_some() && !ends_sentence(end - 1) && !ordinary).then_some(fit),
            Fit::Dash => self.dash_fit(at, rule, ordinary),
            Fit::Between => {
                after?;
                if ends_sentence(end - 1) {
                    return None;
                }
                // "at slash users slash shared": a second one makes it a path.
                let same_again = self
                    .rules
                    .iter()
                    .any(|other| other.typed == rule.typed && self.said_at(end + 1, other));
                let starts_here = before.is_none() || ends_sentence(at - 1);
                let after_function_word = self.follows_guard_word(at)
                    || listed(before, WORD_AFTER_SYMBOL)
                    || listed(before, WORD_BEFORE_JOINER);
                if !joined_pair
                    && rule.typed == "/"
                    && same_again
                    && !listed(after, WORD_AFTER_SYMBOL)
                    && (starts_here || after_function_word)
                {
                    return Some(Fit::Leads);
                }
                if starts_here || ordinary {
                    return None;
                }
                if self.command_verb(at - 1) {
                    return Some(Fit::Leads);
                }
                // A name set off by commas on both sides is an item in a list.
                let set_off = self.words[at - 1].ends_with(',')
                    && self.words[end - 1].ends_with(',')
                    && !matches!(before, Some("and"));
                let verb = !joined_pair && listed(before, WORD_BEFORE_JOINER);
                (!set_off && !verb).then_some(fit)
            }
        }
    }

    /// How the dash named at `at` sits. `ordinary` is whether the little words
    /// around it say it is a word.
    fn dash_fit(&self, at: usize, rule: &Rule, ordinary: bool) -> Option<Fit> {
        let end = at + rule.said.len();
        let is_dash = |i: Option<usize>| i.is_some_and(|i| self.said_at(i, rule));
        let step = rule.said.len();
        let after = self.words.get(end)?;
        if trailing_marks(self.words[end - 1]).contains(['.', '!', '?']) {
            return None;
        }
        // "dash dash all": both start the option.
        if is_dash(Some(end)) || is_dash(at.checked_sub(step)) {
            return Some(Fit::Leads);
        }
        let before = &self.cores[at.checked_sub(1)?];
        // "dash dash all dash namespaces": the option goes on.
        let mut word = at - 1;
        while is_dash(word.checked_sub(step)) {
            if is_dash(word.checked_sub(2 * step)) {
                return Some(Fit::Between);
            }
            match word.checked_sub(step + 1) {
                Some(earlier) => word = earlier,
                None => break,
            }
        }
        let code = |word: &str| {
            word.contains(|c: char| c.is_ascii_digit())
                || (word.chars().count() == 1 && word != "i" && word != "a")
        };
        let short_option = after.trim_end_matches(GUESSED_MARKS);
        let short_option = short_option.chars().all(|c| c.is_ascii_lowercase())
            && (short_option.len() == 1 && short_option != "a"
                || short_option.len() == 2 && !super::text::is_listed_english_word(short_option));
        if short_option && !code(before) && !["a", "the"].contains(&before.as_str()) {
            return Some(Fit::Leads);
        }
        if ordinary || WORD_BEFORE_JOINER.contains(&before.as_str()) {
            return None;
        }
        Some(if code(before) || code(&self.cores[end]) {
            Fit::Between
        } else {
            Fit::Alone
        })
    }

    /// Whether the word at `at` tells someone to run or type something.
    fn command_verb(&self, at: usize) -> bool {
        COMMAND_VERBS.contains(&self.cores[at].as_str())
            && at.checked_sub(1).is_none_or(|before| {
                WORD_BEFORE_JOINER.contains(&self.cores[before].as_str())
                    || !trailing_marks(self.words[before]).is_empty()
            })
    }

    /// Whether a closer for `pair` stands at `from` or later.
    fn closer_from(&self, from: usize, pair: Pair) -> bool {
        (from..self.words.len()).any(|at| {
            self.phrase_at(at)
                .is_some_and(|rule| [Kind::Closes(pair), Kind::Toggles(pair)].contains(&rule.kind))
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

    /// The rule to apply at `at` and how it applies there, given the pairs
    /// already open.
    fn mark_at(&self, at: usize, open: &[Pair]) -> Option<(&Rule, Kind)> {
        let rule = self.phrase_at(at)?;
        let len = rule.said.len();
        let kind = match rule.kind {
            Kind::Symbol(fit) => Kind::Symbol(self.symbol_fit(at, rule, fit)?),
            Kind::Toggles(pair) if open.last() == Some(&pair) => Kind::Closes(pair),
            Kind::Toggles(pair) => Kind::Opens(pair),
            kind => kind,
        };
        let applies = match kind {
            Kind::Before => at > 0,
            Kind::ClauseEnd => at > 0 && self.clause_ends_after(at, len),
            Kind::Opens(pair) => self.closer_from(at + len + 1, pair),
            Kind::Closes(pair) => open.last() == Some(&pair),
            Kind::After | Kind::Spaced | Kind::LineBreak | Kind::Symbol(_) | Kind::Toggles(_) => {
                true
            }
        };
        applies.then_some((rule, kind))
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

    /// Takes the model's guessed punctuation off the word before.
    fn drop_guessed_marks(&mut self) {
        if self.after_word {
            let kept = self.out.trim_end_matches(GUESSED_MARKS).len();
            self.out.truncate(kept);
        }
    }

    /// Typed text that attaches to the word before, replacing its guessed
    /// punctuation.
    fn join_before(&mut self, typed: &str) {
        self.drop_guessed_marks();
        self.out.push_str(typed);
        self.glued = false;
    }

    /// Writes `rule`'s text as `kind` has it sit. `kept` is the punctuation
    /// the model put on the spoken phrase. A closing mark keeps it, and a
    /// symbol keeps the end of a sentence.
    fn mark(&mut self, rule: &Rule, kind: Kind, kept: &str) {
        match kind {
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
            // `symbol_fit` has settled a dash into one of the others.
            Kind::Symbol(Fit::Between | Fit::Dash) => {
                self.join_before(&rule.typed);
                self.glued = true;
            }
            Kind::Symbol(fit @ (Fit::Alone | Fit::AfterNumber)) => {
                if fit == Fit::AfterNumber {
                    self.join_before(&rule.typed);
                } else {
                    self.drop_guessed_marks();
                    self.piece(&rule.typed);
                }
                if fit == Fit::AfterNumber || kept.starts_with(['.', '!', '?']) {
                    self.out.push_str(kept);
                }
            }
            Kind::After | Kind::Symbol(Fit::Leads) => {
                self.piece(&rule.typed);
                self.glued = true;
            }
            // `mark_at` has settled it into an opener or a closer.
            Kind::Toggles(_) => {}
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
/// built-ins, of which `builtin` says which run. A mark name stays a word
/// after "a", "the" and the like, so "add a comma" is left alone. Returns
/// `text` unchanged when nothing matched.
pub fn apply_spoken_marks(
    text: &str,
    builtin: BuiltinMarks,
    custom: &[CustomMark],
    edits: &[BuiltinMarkEdit],
) -> String {
    // Only for the phrase as it comes: a changed one is found as it is said.
    let runs = |id: &str| {
        let edit = edits.iter().find(|edit| edit.id == id);
        builtin.symbols
            && edit.is_none_or(|edit| edit.enabled && edit.said.trim().eq_ignore_ascii_case(id))
    };
    let mut spoken = text.to_string();
    if runs("percent sign") {
        spoken = with_percent_sign_apart(&spoken);
    }
    if runs("hyphen") {
        spoken = with_hyphen_apart(&spoken);
    }
    let speech = Speech::new(&spoken, rule_table(builtin, custom, edits));
    let mut writer = Writer::default();
    let mut at = 0;
    while at < speech.words.len() {
        match speech.mark_at(at, &writer.open) {
            Some((rule, kind)) => {
                let end = at + rule.said.len();
                writer.mark(rule, kind, trailing_marks(speech.words[end - 1]));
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
    /// Whether it is a symbol, listed and switched apart from punctuation.
    pub symbol: bool,
}

/// The built-in marks in table order, punctuation first.
pub fn builtin_marks() -> Vec<BuiltinMark> {
    [(BUILTIN_MARKS, false), (SYMBOL_MARKS, true)]
        .into_iter()
        .flat_map(|(table, symbol)| {
            table.iter().map(move |&(said, typed, _)| BuiltinMark {
                id: said.to_string(),
                typed: typed.to_string(),
                symbol,
            })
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
            let (_, default_typed, _) = BUILTIN_MARKS
                .iter()
                .chain(SYMBOL_MARKS)
                .find(|m| m.0 == edit.id)?;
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

    const ALL: BuiltinMarks = BuiltinMarks {
        punctuation: true,
        symbols: true,
    };
    const NONE: BuiltinMarks = BuiltinMarks {
        punctuation: false,
        symbols: false,
    };

    fn say(text: &str) -> String {
        apply_spoken_marks(text, ALL, &[], &[])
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
            apply_spoken_marks("thanks Smiley see you", ALL, &custom, &[]),
            "thanks :) see you"
        );
    }

    #[test]
    fn a_custom_mark_joins_the_word_after() {
        let custom = [mark("at sign", "@", MarkSpacing::After)];
        assert_eq!(
            apply_spoken_marks("email at sign kit", NONE, &custom, &[]),
            "email @kit"
        );
    }

    #[test]
    fn a_custom_mark_overrides_a_built_in_phrase() {
        let custom = [mark("comma", "\u{FF0C}", MarkSpacing::Before)];
        assert_eq!(
            apply_spoken_marks("yes comma no", ALL, &custom, &[]),
            "yes\u{FF0C} no"
        );
    }

    #[test]
    fn custom_marks_work_without_the_built_ins() {
        let custom = [mark("coma", ",", MarkSpacing::Before)];
        assert_eq!(
            apply_spoken_marks("si coma no", NONE, &custom, &[]),
            "si, no"
        );
    }

    #[test]
    fn built_in_words_stay_when_built_ins_are_off() {
        let text = "I went home period new line ok";
        assert_eq!(apply_spoken_marks(text, NONE, &[], &[]), text);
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
            apply_spoken_marks("yes comma no", ALL, &[], &edits),
            "yes; no"
        );
    }

    #[test]
    fn an_edited_built_in_is_caught_by_its_new_phrase_only() {
        let edits = [edit("comma", "kama", ",", true)];
        assert_eq!(
            apply_spoken_marks("yes kama no", ALL, &[], &edits),
            "yes, no"
        );
        assert_eq!(
            apply_spoken_marks("yes comma no", ALL, &[], &edits),
            "yes comma no"
        );
    }

    #[test]
    fn a_disabled_built_in_stays_words() {
        let edits = [edit("comma", "comma", ",", false)];
        assert_eq!(
            apply_spoken_marks("yes comma no", ALL, &[], &edits),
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
        assert_eq!(marks.len(), BUILTIN_MARKS.len() + SYMBOL_MARKS.len());
        assert_eq!(marks[0].id, "comma");
    }

    /// Each line is said and typed, or said and left alone when the second
    /// is empty.
    fn check(cases: &[(&str, &str)]) {
        for (said, typed) in cases {
            let want = if typed.is_empty() { said } else { typed };
            assert_eq!(say(said), *want, "said: {said}");
        }
    }

    #[test]
    fn a_joining_symbol_takes_both_words() {
        check(&[
            (
                "This is a function slash API call.",
                "This is a function/API call.",
            ),
            (
                "It runs on Mac slash Windows slash Linux.",
                "It runs on Mac/Windows/Linux.",
            ),
            ("It runs on Mac, slash Windows.", "It runs on Mac/Windows."),
            ("either and slash or both", "either and/or both"),
            ("ask if he slash she can come", "ask if he/she can come"),
            ("an A slash B test", "an A/B test"),
            ("the before slash after photos", "the before/after photos"),
            ("open 24 slash 7", "open 24/7"),
            ("name it user underscore ID", "name it user_ID"),
            ("a well hyphen known problem", "a well-known problem"),
            ("A well-hyphen known problem.", "A well-known problem."),
            ("A well-hyphen-known problem.", "A well-known problem."),
            ("the x dash ray room", "the x-ray room"),
            ("chapter 4 dash 2", "chapter 4-2"),
            ("example.com slash pricing", "example.com/pricing"),
            (
                "the path is c colon backslash temp back slash logs",
                "the path is c:\\temp\\logs",
            ),
            ("https colon slash slash example.com", "https://example.com"),
        ]);
    }

    #[test]
    fn a_symbol_name_used_as_a_word_stays_a_word() {
        check(&[
            ("They slash prices every winter.", ""),
            ("we have to slash costs", ""),
            ("Slash the budget.", ""),
            ("stores slash prices in January", ""),
            ("a trailing slash would pass", ""),
            ("use an em dash here", ""),
            ("The second dash should parse", ""),
            ("the board voted. Slash costs first.", ""),
            ("a 20 percent slash in the budget", ""),
            ("change the word slash to a forward slash", ""),
            ("How come it did not change slash?", ""),
            ("use slash commands here", ""),
            ("the slash key", ""),
            ("Use slash, then go", ""),
            ("cut, slash, burn", ""),
            ("a slash and burn plan", ""),
            ("a dash of salt", ""),
            ("he made a mad dash home", ""),
            ("she ran the 100 meter dash", ""),
            ("a new dash cam", ""),
            ("dash to the door", ""),
            ("the results underscore the need", ""),
            ("what is a good hashtag", ""),
            ("the hashtag is new", ""),
            ("the at sign is missing", ""),
            ("add an asterisk", ""),
            ("a plus sign", ""),
            ("a dollar sign", ""),
            ("a backtick", ""),
        ]);
    }

    #[test]
    fn a_command_or_a_path_starts_with_its_slash() {
        check(&[
            ("run slash compact", "run /compact"),
            ("then type slash help", "then type /help"),
            ("the file type slash format", "the file type/format"),
            (
                "Open the file at forward slash users forward slash shared.",
                "Open the file at /users/shared.",
            ),
            ("Type tilde slash documents.", "Type ~/documents."),
        ]);
    }

    #[test]
    fn a_dash_starts_an_option_or_stands_between_words() {
        check(&[
            (
                "git commit dash m and then push",
                "git commit -m and then push",
            ),
            (
                "the flag is dash dash verbose or dash v",
                "the flag is --verbose or -v",
            ),
            (
                "get pods dash dash all dash namespaces",
                "get pods --all-namespaces",
            ),
            ("add dash dash no dash cache dash dir", "add --no-cache-dir"),
            (
                "three items dash apples dash pears",
                "three items - apples - pears",
            ),
            ("I went home dash I was tired", "I went home - I was tired"),
            ("I went home dash it was late", ""),
        ]);
    }

    #[test]
    fn a_leading_symbol_joins_the_word_after() {
        check(&[
            ("send it to at sign zarnik", "send it to @zarnik"),
            ("send it to at symbol zarnik", "send it to @zarnik"),
            ("post it with hashtag Monday", "post it with #Monday"),
            ("post it with hash tag Monday", "post it with #Monday"),
            ("That costs dollar sign 500.", "That costs $500."),
            ("see number sign 12", "see #12"),
        ]);
    }

    #[test]
    fn a_symbol_that_stands_alone_keeps_the_sentence_end() {
        check(&[
            ("made by Smith Ampersand Sons.", "made by Smith & Sons."),
            ("2 plus sine 2 equals sine 4.", "2 + 2 = 4."),
            ("The price is 10 asterisk.", "The price is 10 *."),
            ("x greater than sign y", "x > y"),
            ("choose cats vertical bar dogs", "choose cats | dogs"),
        ]);
    }

    #[test]
    fn a_symbol_after_a_number_joins_it() {
        check(&[
            ("It is 70 degree sign outside.", "It is 70\u{b0} outside."),
            ("About 50% sign of them.", "About 50% of them."),
            ("It is 50% sign.", "It is 50%."),
            ("the percent sign key", ""),
            ("a sale of 50% signs", ""),
            ("It is 50% sign, or less.", "It is 50%, or less."),
            // What people do, not the symbol.
            ("We had 50% sign up.", ""),
            ("We had 50 percent sign up.", ""),
            ("only 20% sign the lease", ""),
            (
                "We had 50% sign up comma so far",
                "We had 50% sign up, so far",
            ),
        ]);
        let typed = [edit("percent sign", "percent sign", " pct", true)];
        assert_eq!(
            apply_spoken_marks("It is 50% sign now.", ALL, &[], &typed),
            "It is 50 pct now."
        );
        let renamed = [edit("percent sign", "per hundred", "%", true)];
        assert_eq!(
            apply_spoken_marks("50% sign and 5 per hundred", ALL, &[], &renamed),
            "50% sign and 5%"
        );
    }

    #[test]
    fn backticks_and_braces_wrap_the_words_between() {
        check(&[
            (
                "run backtick git status backtick now",
                "run `git status` now",
            ),
            (
                "Run backtic git status backtik now.",
                "Run `git status` now.",
            ),
            ("put open brace name closed brace here", "put {name} here"),
            ("one backtick only here", ""),
        ]);
    }

    #[test]
    fn symbols_and_punctuation_switch_apart() {
        let said = "red slash blue comma green";
        let punctuation = BuiltinMarks {
            symbols: false,
            ..ALL
        };
        let symbols = BuiltinMarks {
            punctuation: false,
            ..ALL
        };
        assert_eq!(
            apply_spoken_marks(said, punctuation, &[], &[]),
            "red slash blue, green"
        );
        assert_eq!(
            apply_spoken_marks(said, symbols, &[], &[]),
            "red/blue comma green"
        );
        assert_eq!(apply_spoken_marks("50% sign", NONE, &[], &[]), "50% sign");
    }

    #[test]
    fn a_symbol_can_be_edited_or_switched_off() {
        let off = [edit("slash", "slash", "/", false)];
        assert_eq!(
            apply_spoken_marks("red slash blue", ALL, &[], &off),
            "red slash blue"
        );
        let renamed = [edit("backslash", "whack", "\\", true)];
        assert_eq!(
            apply_spoken_marks("red whack blue back slash green", ALL, &[], &renamed),
            "red\\blue back/green"
        );
        assert_eq!(clean_builtin_mark_edits(off.to_vec()), off);
    }
}
