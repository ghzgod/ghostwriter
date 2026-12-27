//! Quotes the words a speaker repeats from someone: speech models write
//! "and say, Hey, can I have some money?" with no marks, and this writes
//! `and say, "Hey, can I have some money?"`. English only.
//!
//! A cue is a speaking word, with at most one object ("told him", "asked
//! Sarah"), then a comma, then a word that starts with a capital letter. The
//! quote runs from that word through the first `.`, `?` or `!` that ends a
//! sentence, or to the end of the line. It uses the straight `"` the spoken
//! punctuation feature writes for "quote ... unquote".
//!
//! Cases left alone: a cue after "as" or "like" ("As I said, Monday works"),
//! a speaking word used as a noun ("a shout, Tom"), indirect speech (no comma),
//! text the person already quoted, a span holding a quote mark, a span that
//! opens with "I" and does not end in "?" or "!" ("I said, I think we
//! should"), a weekday or month, a capitalized name followed by a comma ("I
//! said, Sarah, come here"; a word in the English list such as "Hey," does
//! count), a list of names ("asked Sarah, Tom, and Bob"), and a lone name or
//! title that ends the sentence ("I told him, Doctor.").
//!
//! "Text", "reply", "message" and "answer" are not cues: they are nouns far
//! more often ("sorry for the long text, Doctor"). Their past forms are.

use super::text::{is_listed_english_word, lower_word, word_spans};

/// Words that introduce speech.
const SPEAKING: &[&str] = &[
    "say",
    "says",
    "said",
    "saying",
    "ask",
    "asks",
    "asked",
    "tell",
    "tells",
    "told",
    "texted",
    "replied",
    "answered",
    "yell",
    "yells",
    "yelled",
    "shout",
    "shouts",
    "shouted",
    "whisper",
    "whispers",
    "whispered",
    "write",
    "writes",
    "wrote",
    "messaged",
];

/// Speaking words that are also ordinary nouns ("a text", "the answer").
const NOUN_LIKE: &[&str] = &[
    "say", "ask", "yell", "yells", "shout", "shouts", "whisper", "whispers",
];

/// Ranks and titles a person is addressed by. One alone at the end of a
/// sentence ("Sorry I missed you, Doc.") is an address, not speech.
const TITLES: &[&str] = &[
    "chief",
    "sir",
    "ma'am",
    "boss",
    "captain",
    "cap",
    "sergeant",
    "sarge",
    "major",
    "colonel",
    "general",
    "lieutenant",
    "commander",
    "admiral",
    "officer",
    "doc",
    "doctor",
    "coach",
    "professor",
    "detective",
    "corporal",
    "private",
    "gunny",
    "skipper",
    "chef",
    "madam",
];

/// Words before a noun-like speaking word that make it a noun.
const DETERMINERS: &[&str] = &[
    "a", "an", "the", "this", "that", "these", "those", "my", "your", "his", "her", "our", "their",
    "its", "some", "any", "no", "another", "one",
];

/// Prepositions that make a noun-like speaking word a noun, except "say" and
/// "ask" ("in reply, Tom" but "to say, Hey").
const PREPOSITIONS: &[&str] = &["of", "in", "for", "by", "with"];

/// The quotative "go": "and then he goes, What?"
const QUOTATIVE_GO: &[&str] = &["go", "goes", "went"];

/// The subjects a quotative "go" follows.
const GO_SUBJECTS: &[&str] = &["i", "he", "she", "we", "they", "you"];

/// Words before the subject that make "go" a plain verb ("when I go, We").
const GO_CONDITIONS: &[&str] = &[
    "if", "when", "unless", "until", "as", "before", "after", "once", "whenever", "while", "where",
];

/// Pronouns that can sit between a speaking word and its comma.
const OBJECT_PRONOUNS: &[&str] = &["me", "him", "her", "them", "us", "you", "it"];

/// Forms of "be" before the quotative "like".
const BE_FORMS: &[&str] = &["am", "is", "are", "was", "were", "be", "been"];

/// Words that may sit between "be" and the quotative "like" ("was all like,").
const BE_FILLERS: &[&str] = &["just", "all", "so", "really"];

/// Capitalized words that open a plain sentence, not speech.
const CALENDAR_WORDS: &[&str] = &[
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
    "january",
    "february",
    "april",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

/// Words ending in a period that do not end a sentence.
const ABBREVIATIONS: &[&str] = &[
    "mr", "mrs", "ms", "dr", "st", "vs", "etc", "jr", "sr", "prof", "inc", "ltd", "e.g", "i.e",
    "a.m", "p.m", "u.s", "u.k", "approx", "dept", "mt", "gen", "sen", "rep", "gov", "capt", "sgt",
    "lt", "col",
];

/// Every kind of double quote mark.
pub(super) const QUOTE_MARKS: &[char] = &[
    '"', '\u{201C}', '\u{201D}', '\u{201E}', '\u{00AB}', '\u{00BB}',
];

fn is_capitalized(word: &str) -> bool {
    word.chars().next().is_some_and(char::is_uppercase)
}

pub(super) fn ends_in_comma(word: &str) -> bool {
    word.ends_with(',')
}

/// "I", "I'm", "I'll": the speaker talking about themselves.
fn is_first_person(word: &str) -> bool {
    let word: String = word
        .replace('\u{2019}', "'")
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '\'')
        .collect();
    word == "I" || (word.starts_with("I'") && word.chars().count() > 2)
}

/// Whether a word closes a sentence: it ends in "?" or "!", or in "." and is
/// not an abbreviation or an initial.
pub(super) fn ends_sentence(word: &str) -> bool {
    match word.chars().next_back() {
        Some('?') | Some('!') => true,
        Some('.') => {
            let core = lower_word(word);
            if ABBREVIATIONS.contains(&core.as_str()) {
                return false;
            }
            let initial = core.chars().count() == 1 && is_capitalized(word);
            !initial
        }
        _ => false,
    }
}

/// The lowercase word `back` places before index `i`, or "".
fn before(words: &[&str], i: usize, back: usize) -> String {
    if i >= back {
        lower_word(words[i - back])
    } else {
        String::new()
    }
}

/// Whether the speaking word at `index` introduces speech here.
pub(super) fn speaking_word_at(words: &[&str], index: usize) -> bool {
    let word = lower_word(words[index]);
    let prev = before(words, index, 1);
    // "As I said," and "Like you said," are asides, not quotes.
    if before(words, index, 1) == "as"
        || before(words, index, 1) == "like"
        || before(words, index, 2) == "as"
        || before(words, index, 2) == "like"
    {
        return false;
    }
    // "That said," "having said that," "needless to say," "that is to say,".
    if word == "said" && matches!(prev.as_str(), "that" | "having") {
        return false;
    }
    if word == "say"
        && prev == "to"
        && matches!(
            before(words, index, 2).as_str(),
            "needless" | "suffice" | "it" | "is" | "so" | "safe"
        )
    {
        return false;
    }
    if SPEAKING.contains(&word.as_str()) {
        if NOUN_LIKE.contains(&word.as_str()) {
            if DETERMINERS.contains(&prev.as_str()) {
                return false;
            }
            if PREPOSITIONS.contains(&prev.as_str()) && word != "say" && word != "ask" {
                return false;
            }
        }
        return true;
    }
    if QUOTATIVE_GO.contains(&word.as_str()) {
        return GO_SUBJECTS.contains(&prev.as_str())
            && !GO_CONDITIONS.contains(&before(words, index, 2).as_str());
    }
    false
}

/// Whether the word at `i`, which ends in a comma, ends a speech cue.
fn ends_speech_cue(words: &[&str], i: usize) -> bool {
    let word = words[i];
    if !ends_in_comma(word) {
        return false;
    }
    let core = lower_word(word);

    // "was like," "she's like," "they were all like,"
    if core == "like" {
        let mut back = 1;
        if BE_FILLERS.contains(&before(words, i, back).as_str()) {
            back += 1;
        }
        if i < back {
            return false;
        }
        let holder = words[i - back].replace('\u{2019}', "'").to_lowercase();
        let holder = holder.trim_matches(|c: char| matches!(c, '.' | ',' | '!' | '?'));
        return BE_FORMS.contains(&holder)
            || holder.ends_with("'s")
            || holder.ends_with("'re")
            || holder.ends_with("'m");
    }

    // "he said," "and then he goes,"
    if speaking_word_at(words, i) {
        return true;
    }

    // "told him," "asked Sarah,": one object word carries the comma.
    let object_ok =
        OBJECT_PRONOUNS.contains(&core.as_str()) || (is_capitalized(word) && core != "i");
    object_ok
        && i >= 1
        && SPEAKING.contains(&before(words, i, 1).as_str())
        && speaking_word_at(words, i - 1)
}

/// Writes quote marks around the words a speaker repeats from someone. The
/// caller decides whether the text is English.
pub fn quote_direct_speech(text: &str) -> String {
    let spans = word_spans(text);
    let words: Vec<&str> = spans.iter().map(|&(s, e)| &text[s..e]).collect();
    let n = words.len();

    let mut out = String::with_capacity(text.len() + 8);
    let mut copied = 0;
    let mut i = 0;
    while i < n {
        if i + 1 < n && ends_speech_cue(&words, i) {
            if let Some(end) = quoted_span_end(text, &spans, &words, i) {
                let first = i + 1;
                out.push_str(&text[copied..spans[first].0]);
                out.push('"');
                out.push_str(&text[spans[first].0..spans[end].1]);
                out.push('"');
                copied = spans[end].1;
                i = end + 1;
                continue;
            }
        }
        i += 1;
    }
    out.push_str(&text[copied..]);
    out
}

/// The last word of the quote that follows the cue ending at word `cue`, or
/// `None` when what follows is not speech.
fn quoted_span_end(
    text: &str,
    spans: &[(usize, usize)],
    words: &[&str],
    cue: usize,
) -> Option<usize> {
    let n = words.len();
    let first = cue + 1;
    let word = words[first];
    if !is_capitalized(word) || text[spans[cue].1..spans[first].0].contains('\n') {
        return None;
    }
    // Inside a quote the person already dictated.
    let marks_before = text[..spans[cue].0]
        .chars()
        .filter(|c| QUOTE_MARKS.contains(c))
        .count();
    if marks_before % 2 == 1 {
        return None;
    }
    let lowered = lower_word(word);
    if CALENDAR_WORDS.contains(&lowered.as_str()) {
        return None;
    }

    // The end: the first sentence mark, the end of the line, or the text.
    let mut end = n - 1;
    for k in first..n {
        if k > first && text[spans[k - 1].1..spans[k].0].contains('\n') {
            end = k - 1;
            break;
        }
        if ends_sentence(words[k]) {
            end = k;
            break;
        }
    }
    let span = &text[spans[first].0..spans[end].1];
    if span.chars().any(|c| QUOTE_MARKS.contains(&c)) {
        return None;
    }
    if ends_in_comma(word) {
        // A name ("Sarah,") is an address, and "Tom, and Bob" a list.
        if !is_listed_english_word(&lowered) {
            return None;
        }
        if first + 1 < n && matches!(lower_word(words[first + 1]).as_str(), "and" | "or" | "nor") {
            return None;
        }
    }
    // A lone name or title closing the sentence ("I told him, Doctor.") is
    // the person being addressed. A lone reply ("He said, Hi.") still counts.
    if end == first && !span.ends_with(['?', '!']) {
        let core = lowered.replace('\u{2019}', "'");
        if TITLES.contains(&core.as_str()) || !is_listed_english_word(&core) {
            return None;
        }
    }
    // "I said, I think we should go." is as likely a thought as speech.
    if is_first_person(word) && !span.ends_with(['?', '!']) {
        return None;
    }
    Some(end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_brief_example_is_quoted() {
        assert_eq!(
            quote_direct_speech(
                "Do you just send him a text and say, Hey, can I have some money? I'm genuinely curious."
            ),
            "Do you just send him a text and say, \"Hey, can I have some money?\" I'm genuinely curious."
        );
    }

    #[test]
    fn speech_is_quoted_after_every_kind_of_cue() {
        let cases = [
            (
                "I was like, Are you serious? That is wild.",
                "I was like, \"Are you serious?\" That is wild.",
            ),
            (
                "She's like, No way. Then we left.",
                "She's like, \"No way.\" Then we left.",
            ),
            (
                "They were like, We should go! It was late.",
                "They were like, \"We should go!\" It was late.",
            ),
            (
                "When they put a face on it, people are like, How do I use this? So they send an engineer.",
                "When they put a face on it, people are like, \"How do I use this?\" So they send an engineer.",
            ),
            (
                "He told me, Please call back soon. Okay.",
                "He told me, \"Please call back soon.\" Okay.",
            ),
            (
                "I texted her, Where are you? She never answered.",
                "I texted her, \"Where are you?\" She never answered.",
            ),
            (
                "Then he goes, What did you say? And I froze.",
                "Then he goes, \"What did you say?\" And I froze.",
            ),
            (
                "She asked Sarah, Can you come tomorrow? Sarah said yes.",
                "She asked Sarah, \"Can you come tomorrow?\" Sarah said yes.",
            ),
            (
                "He said, Thanks for everything",
                "He said, \"Thanks for everything\"",
            ),
            ("I said, I really mean it!", "I said, \"I really mean it!\""),
            (
                "Tell him, Hey, I will be late. Thanks.",
                "Tell him, \"Hey, I will be late.\" Thanks.",
            ),
            (
                "He whispered, Do not move. Then silence.",
                "He whispered, \"Do not move.\" Then silence.",
            ),
            (
                "She replied, Dr. Smith is out today. Ok.",
                "She replied, \"Dr. Smith is out today.\" Ok.",
            ),
            (
                "I wrote, Are we still on? Nobody replied.",
                "I wrote, \"Are we still on?\" Nobody replied.",
            ),
            ("He said, No.", "He said, \"No.\""),
            ("She asked, Sarah?", "She asked, \"Sarah?\""),
            ("He yelled, Coach!", "He yelled, \"Coach!\""),
            (
                "She messaged me, Running late. Sorry.",
                "She messaged me, \"Running late.\" Sorry.",
            ),
            (
                "He replied, Sounds good, Coach.",
                "He replied, \"Sounds good, Coach.\"",
            ),
            ("He said, Hi.\nNext line.", "He said, \"Hi.\"\nNext line."),
            (
                "I want to say, Hey, hold on. Then I left.",
                "I want to say, \"Hey, hold on.\" Then I left.",
            ),
            (
                "He said, Hi. She said, Hello there.",
                "He said, \"Hi.\" She said, \"Hello there.\"",
            ),
        ];
        for (input, expected) in cases {
            assert_eq!(quote_direct_speech(input), expected, "{input}");
        }
    }

    #[test]
    fn asides_indirect_speech_and_look_alikes_are_left_alone() {
        let cases = [
            "As I said, Monday works.",
            "Like you said, The plan is fine.",
            "As he told me, Everything is set.",
            "He said that we should go.",
            "He said, I think, that we should go.",
            "I said, I think we should go.",
            "He said, \"Hello there.\" Then left.",
            "He said, Hello \"there\" friend.",
            "She said \"Hi, Hey, Are you here?\" and left.",
            "I said, Sarah, come here.",
            "He asked Sarah, Tom, and Bob to come.",
            "I'll text you, Monday works for me.",
            "I sent a text, Tom replied later.",
            "That was my answer, The end.",
            "When I go, We can leave.",
            "If he goes, They will follow.",
            "it looks like, The best option.",
            "In reply, Tom was fine.",
            "Sorry for the long text, Doctor.",
            "Sorry for the long text, doctor.",
            "Thanks for the quick reply, Sarah.",
            "Got your last message, Tom.",
            "Here is my final answer, Boss.",
            "Text her, Running late.",
            "I told him, Doctor.",
            "He said, Sarah",
            "I asked, Sir.",
            "That was my say, The end.",
            "no speaking words here, Truly.",
            "He said, the rest is lowercase.",
            "He said: \"Wow, Are you sure?\" Fine, as I said, Monday.",
            "That said, We should go.",
            "Needless to say, The plan failed.",
            "That is to say, The plan failed.",
        ];
        for input in cases {
            assert_eq!(quote_direct_speech(input), input, "{input}");
        }
    }
}
