//! Quotes a phrase that is spoken about without a comma before it: `when I say
//! "red tokens", I mean the ones on the board`, `say things like "route this to
//! my manager", it knows who that is`. English only.
//!
//! [`super::quote_direct_speech`] needs a comma and a capital letter after the
//! speaking word. Speech models write neither for these, so the cue has to be
//! the words around "say":
//!
//! * `when I say X, ...` (also "if", "whenever"), up to the comma that opens
//!   the main clause,
//! * `say things like X`, up to that comma, "and it ..." or the sentence end,
//! * `to say X and it ...`, `you can say X`, where X is a command ("send",
//!   "turn", "open"),
//! * `the part where I said X`.
//!
//! Indirect speech ("when he says he's late"), pointers ("when you say that")
//! and plain objects ("when you say nice things") are left alone. A comma or
//! question mark that belongs to the sentence stays outside the quote.

use super::direct_speech::{ends_in_comma, ends_sentence, speaking_word_at, QUOTE_MARKS};
use super::text::{lower_word, word_spans};

/// The longest phrase quoted, in words.
const MAX_WORDS: usize = 24;

const SAY: &[&str] = &["say", "says", "said", "saying"];

const SUBJECTS: &[&str] = &[
    "i", "you", "he", "she", "we", "they", "someone", "somebody", "anyone", "people", "users",
];

const CONDITIONS: &[&str] = &["when", "whenever", "if", "once", "time", "anytime"];

/// Words between the subject and "say".
const ADVERBS: &[&str] = &["just", "actually", "only", "simply"];

/// Words before "say" that leave the phrase open: "to say", "can say".
const OPENERS: &[&str] = &["to", "can", "could", "should", "might", "must"];

/// Words before "to say" that make it an opinion ("I have to say").
const OPINIONS: &[&str] = &[
    "have", "had", "has", "got", "trying", "going", "fair", "hate",
];

/// What "say ... like" can hold: "say things like".
const HOLDERS: &[&str] = &["things", "stuff", "something", "anything", "phrases"];

/// First words that point at something or open indirect speech.
const POINTERS: &[&str] = &[
    "that",
    "so",
    "it",
    "this",
    "these",
    "those",
    "anything",
    "something",
    "nothing",
    "everything",
    "whatever",
    "what",
    "how",
    "why",
    "whether",
    "who",
    "which",
    "things",
    "stuff",
    "him",
    "her",
    "them",
    "me",
    "us",
    "to",
    "again",
    "too",
    "out",
    "more",
    "much",
    "less",
    "enough",
    "like",
    "one",
];

/// First words after "things like" that make it a comparison.
const COMPARED: &[&str] = &[
    "that", "this", "it", "these", "those", "him", "her", "them", "me", "us", "so", "he", "she",
    "they", "a", "an", "the",
];

const PRONOUNS: &[&str] = &[
    "i", "you", "he", "she", "we", "they", "it", "there", "someone", "somebody", "everyone",
    "nobody", "people",
];

/// Determiners and prepositions: a plain object ("say the wrong thing"), unless
/// the sentence goes on to say what it means.
const PLAIN_STARTS: &[&str] = &[
    "a", "an", "the", "my", "your", "his", "our", "their", "its", "some", "any", "no", "another",
    "in", "on", "at", "about", "with", "by", "from", "of", "for", "all", "every",
];

/// Last words of a plain object: "say nice things".
const PLAIN_ENDS: &[&str] = &[
    "thing", "things", "stuff", "word", "words", "shit", "crap", "nonsense", "lies", "jokes",
    "names", "prayers", "grace", "aloud", "loud", "much", "enough", "more", "less",
];

/// One-word replies nobody quotes: "if you say yes, we go".
const REPLIES: &[&str] = &[
    "yes",
    "no",
    "yeah",
    "hi",
    "hello",
    "hey",
    "bye",
    "goodbye",
    "goodnight",
    "thanks",
    "sorry",
    "please",
    "okay",
    "ok",
];

/// Verbs that make the phrase a clause of its own, so indirect speech.
const FINITE: &[&str] = &[
    "is", "are", "was", "were", "am", "will", "would", "has", "have", "had", "can", "could",
    "should", "isn't", "aren't", "wasn't", "won't", "can't", "doesn't", "didn't", "does", "did",
];

/// Words a spoken command opens with.
const COMMANDS: &[&str] = &[
    "send",
    "route",
    "forward",
    "email",
    "text",
    "call",
    "message",
    "open",
    "close",
    "turn",
    "play",
    "pause",
    "set",
    "remind",
    "write",
    "create",
    "add",
    "delete",
    "remove",
    "start",
    "stop",
    "show",
    "find",
    "make",
    "put",
    "give",
    "tell",
    "ask",
    "check",
    "schedule",
    "book",
    "order",
    "search",
    "run",
    "read",
    "type",
    "move",
    "copy",
    "paste",
    "save",
    "print",
    "cancel",
    "skip",
    "translate",
    "summarize",
    "fix",
    "change",
    "update",
    "upload",
    "download",
    "share",
    "log",
    "launch",
    "bring",
    "pull",
    "push",
    "hey",
    "please",
    "don't",
    "let's",
];

/// Words that open the main clause after the phrase's comma.
const CLAUSE_STARTS: &[&str] = &[
    "i", "you", "he", "she", "we", "they", "it", "that", "the", "there", "this", "then", "my",
    "your", "people", "everyone", "nobody", "do", "does", "don't", "what", "why", "how", "which",
    "so", "but", "because",
];

/// Subjects that end the phrase after "and": "and it sends it".
const AND_SUBJECTS: &[&str] = &["it", "he", "she", "they"];

#[derive(Clone, Copy, PartialEq)]
enum Stop {
    /// The comma that opens the main clause.
    Comma,
    /// Before "and it ...".
    And,
    /// The end of the sentence, the line or the text.
    Sentence,
}

/// The lowercase word without its contraction: "it'll" is "it".
fn stem(word: &str) -> String {
    let word = lower_word(word);
    match word.as_str() {
        "don't" | "let's" => word,
        _ => word.split('\'').next().unwrap_or_default().to_string(),
    }
}

fn is(list: &[&str], word: &str) -> bool {
    list.contains(&word)
}

/// Whether the words after the phrase explain it: ", I mean the red ones".
fn explains(words: &[&str], next: usize) -> bool {
    let at = |k: usize| words.get(next + k).map_or(String::new(), |w| lower_word(w));
    let (a, b, c) = (at(0), at(1), at(2));
    match (a.as_str(), b.as_str()) {
        ("i" | "you" | "they" | "we" | "it" | "that", "mean" | "means" | "meant") => c != "it",
        ("do" | "did", "you") => c == "mean",
        ("i'm" | "i" | "they're", _) => {
            is(&["talking", "referring"], &b) || is(&["talking", "referring"], &c)
        }
        _ => false,
    }
}

/// Whether "and" at `k` goes on with the main sentence: "and then it sends it".
fn opens_and_clause(words: &[&str], k: usize) -> bool {
    let then = words.get(k + 1).is_some_and(|w| lower_word(w) == "then");
    let subject = words.get(k + 1 + usize::from(then));
    lower_word(words[k]) == "and" && subject.is_some_and(|w| is(AND_SUBJECTS, &stem(w)))
}

/// Where the phrase starting at `first` ends, and what ends it.
fn phrase_end(
    text: &str,
    spans: &[(usize, usize)],
    words: &[&str],
    first: usize,
    after_condition: bool,
) -> Option<(usize, Stop)> {
    let n = words.len();
    let mut commas = Vec::new();
    let mut found = None;
    for k in first..n {
        if k - first >= MAX_WORDS {
            break;
        }
        if words[k].contains(QUOTE_MARKS) {
            return None;
        }
        if k > first && opens_and_clause(words, k) {
            return Some((k - 1, Stop::And));
        }
        let last = k + 1 == n || text[spans[k].1..spans[k + 1].0].contains('\n');
        if last || ends_sentence(words[k]) {
            found = Some((k, Stop::Sentence));
            break;
        }
        if ends_in_comma(words[k]) {
            // "if they say yes, great, if they say no, stop": the reply ends
            // at its own comma, and so does a phrase before another "if".
            let reply = k == first && is(REPLIES, &stem(words[k]));
            if after_condition && (reply || is(CONDITIONS, &stem(words[k + 1]))) {
                return Some((k, Stop::Comma));
            }
            if is(CLAUSE_STARTS, &stem(words[k + 1])) || opens_and_clause(words, k + 1) {
                return Some((k, Stop::Comma));
            }
            commas.push(k);
        }
    }
    // "When I say go, run.": the only comma is the one that ends the phrase.
    match commas[..] {
        [only] if after_condition && found.is_some() => Some((only, Stop::Comma)),
        _ => found,
    }
}

/// The first and last word of the phrase that "say" at `i` introduces.
fn mention_at(
    text: &str,
    spans: &[(usize, usize)],
    words: &[&str],
    i: usize,
) -> Option<(usize, usize)> {
    let bare = |k: usize| {
        words
            .get(k)
            .is_some_and(|w| w.ends_with(|c: char| c.is_alphanumeric()))
    };
    if !is(SAY, &lower_word(words[i])) || !bare(i) || !speaking_word_at(words, i) {
        return None;
    }
    let word = |k: usize| words.get(k).map_or(String::new(), |w| lower_word(w));
    let holds = is(HOLDERS, &word(i + 1)) && bare(i + 1) && word(i + 2) == "like";
    let first = if holds { i + 3 } else { i + 1 };
    if first >= words.len() || text[spans[i].1..spans[first].0].contains('\n') {
        return None;
    }

    let back = |k: usize| i.checked_sub(k).map_or(String::new(), word);
    let skip = usize::from(is(ADVERBS, &back(1)));
    let (one, two) = (back(1 + skip), back(2 + skip));
    let subject = is(SUBJECTS, &one);
    let condition = subject && is(CONDITIONS, &two);
    let place = subject && two == "where";
    let open = is(OPENERS, &one) && !(one == "to" && is(OPINIONS, &two));

    let (end, stop) = phrase_end(text, spans, words, first, condition)?;
    let (opening, closing) = (stem(words[first]), word(end));
    let length = end - first + 1;

    let fits = if holds {
        !is(COMPARED, &opening)
    } else if is(COMMANDS, &word(first)) && length > 1 && (condition || place || open) {
        // "say type instead of kind" swaps one word for another.
        // With a comma inside, a command that runs to the sentence end has
        // no telling where it stops.
        let unclear = stop == Stop::Sentence && (first..end).any(|k| ends_in_comma(words[k]));
        !unclear && !(first + 1..end).any(|k| word(k) == "instead")
    } else if !(condition && stop == Stop::Comma || place)
        || is(POINTERS, &opening)
        || is(PRONOUNS, &opening)
        || is(PLAIN_ENDS, &closing)
        || (length == 1 && is(REPLIES, &opening))
    {
        false
    } else {
        let clause = (first + 1..=end).any(|k| is(FINITE, &word(k)));
        !clause && (!is(PLAIN_STARTS, &opening) || (condition && explains(words, end + 1)))
    };
    fits.then_some((first, end))
}

/// Writes quote marks around phrases that are spoken about. The caller decides
/// whether the text is English.
pub fn quote_mentions(text: &str) -> String {
    let spans = word_spans(text);
    let words: Vec<&str> = spans.iter().map(|&(s, e)| &text[s..e]).collect();
    let mut out = String::with_capacity(text.len() + 8);
    let mut copied = 0;
    let mut marks = 0;
    let mut i = 0;
    while i + 1 < words.len() {
        marks += words[i].matches(QUOTE_MARKS).count();
        // An odd count is inside a quote that is already there.
        let found = (marks % 2 == 0)
            .then(|| mention_at(text, &spans, &words, i))
            .flatten();
        let Some((first, end)) = found else {
            i += 1;
            continue;
        };
        let phrase = &text[spans[first].0..spans[end].1];
        let phrase = phrase.trim_end_matches([',', '?', ';', ':']);
        out.push_str(&text[copied..spans[first].0]);
        out.push('"');
        out.push_str(phrase);
        out.push('"');
        copied = spans[first].0 + phrase.len();
        i = end + 1;
    }
    out.push_str(&text[copied..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phrase_spoken_about_is_quoted() {
        let cases = [
            (
                "For example, when I say red tokens, I'm obviously talking about the game.",
                "For example, when I say \"red tokens\", I'm obviously talking about the game.",
            ),
            (
                "So when you say things like route this to my manager or route this to my editor, it understands who that is.",
                "So when you say things like \"route this to my manager or route this to my editor\", it understands who that is.",
            ),
            (
                "The last thing I want is for someone to say send an email to the baker and it sends it to the wrong baker.",
                "The last thing I want is for someone to say \"send an email to the baker\" and it sends it to the wrong baker.",
            ),
            (
                "Why are there no quotes in that part where I said when I say? It should have them.",
                "Why are there no quotes in that part where I said \"when I say\"? It should have them.",
            ),
            (
                "You can say things like turn on the lights.",
                "You can say things like \"turn on the lights.\"",
            ),
            (
                "You can just say turn on the lights and then it does it.",
                "You can just say \"turn on the lights\" and then it does it.",
            ),
            ("When I say jump, run.", "When I say \"jump\", run."),
            (
                "If I say red, blue, green, how does it know that is a list?",
                "If I say \"red, blue, green\", how does it know that is a list?",
            ),
            (
                "I don't want people to say send an email to the baker, and it goes to the wrong one.",
                "I don't want people to say \"send an email to the baker\", and it goes to the wrong one.",
            ),
            (
                "You can say things like, play some music, which is nice.",
                "You can say things like, \"play some music\", which is nice.",
            ),
            (
                "When I say the team, I mean everyone.",
                "When I say \"the team\", I mean everyone.",
            ),
            (
                "When you say by Friday, do you mean this week?",
                "When you say \"by Friday\", do you mean this week?",
            ),
            (
                "He says stuff like I need a ride and it gets old.",
                "He says stuff like \"I need a ride\" and it gets old.",
            ),
            (
                "If someone says open the garage, it opens.\nNext.",
                "If someone says \"open the garage\", it opens.\nNext.",
            ),
        ];
        for (input, expected) in cases {
            assert_eq!(quote_mentions(input), expected, "{input}");
            assert_eq!(quote_mentions(expected), expected, "twice: {input}");
        }
    }

    #[test]
    fn ordinary_speech_is_left_alone() {
        let cases = [
            "Add more if they say yes, great, if they say no, let me keep picking.",
            "When you say that, I believe you.",
            "If you say so, we can go.",
            "If you say yes, we can go.",
            "When he says he's late, I wait.",
            "When she says dinner is ready, we eat.",
            "When you say nice things, people smile.",
            "When you say the wrong thing, people notice.",
            "When I say I'm tired, I mean it.",
            "I love it when you say pretty please.",
            "He said go ahead.",
            "I have to say make it simple.",
            "I'd say open the window.",
            "Let's say send it tomorrow.",
            "This should say type instead of kind.",
            "You could say call the office, maybe tomorrow.",
            "Don't say things like that, it hurts.",
            "He says stuff like a pirate.",
            "I wanted to say thanks and it felt good.",
            "You can say what you want and it types it.",
            "The part where he said he was leaving, I cried.",
            "As you say, it works.",
            "When I say \"jump\", run.",
            "She wrote \"when I say jump, run\" on the board.",
            "say",
            "",
        ];
        for input in cases {
            assert_eq!(quote_mentions(input), input, "{input}");
        }
    }
}
