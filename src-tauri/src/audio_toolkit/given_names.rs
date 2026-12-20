//! Quotes the name something is given: "they want to call it The Phantom of
//! the Opera" becomes `they want to call it "The Phantom of the Opera"`.
//! English only.
//!
//! A cue names a thing, not a person: "call it", "named it", "it's called",
//! "titled", or a kind of work or thing followed by "called", "named" or
//! "titled" ("a movie called", "the app named"). After it, the name is the run
//! of capitalized words, with the small words a title keeps lowercase ("of",
//! "the", "and") allowed inside but never at the end, at most eight words.
//!
//! Left alone: a person named or phoned ("I called Mike", "a guy named Bob"),
//! a name already in quotes, a lowercase word after the cue, "I" after it, and
//! a name on the next line. A period or comma after the name goes inside the
//! closing quote, American style; any other mark stays outside.

use super::text::{lower_word, word_spans};

/// Two-word cues: the verb, then "it".
const VERB_IT: &[&str] = &[
    "call", "calls", "calling", "called", "name", "names", "naming", "named", "title", "titles",
    "titling", "titled", "dub", "dubbed",
];

/// Words that make the next "called", "named" or "titled" a cue.
const BEFORE_CALLED: &[&str] = &[
    "is",
    "was",
    "were",
    "are",
    "be",
    "been",
    "being",
    "it's",
    "that's",
    "it’s",
    "that’s",
    // Kinds of work or thing.
    "movie",
    "film",
    "book",
    "song",
    "show",
    "series",
    "album",
    "game",
    "app",
    "podcast",
    "episode",
    "play",
    "novel",
    "article",
    "video",
    "channel",
    "company",
    "band",
    "project",
    "product",
    "website",
    "site",
    "tool",
    "feature",
    "brand",
    "restaurant",
    "bar",
    "store",
    "shop",
    "boat",
    "folder",
    "file",
    "document",
    "doc",
    "playlist",
    "chapter",
    "story",
    "poem",
    "painting",
    "course",
    "class",
    "event",
    "conference",
    "team",
    "group",
    "thing",
    "something",
    "one",
    "place",
    "town",
    "street",
    "hotel",
    "café",
    "cafe",
    "studio",
    "startup",
    "repo",
    "library",
    "plugin",
    "extension",
    "script",
    "model",
    "newsletter",
    "blog",
    "magazine",
    "paper",
    "report",
    "talk",
    "speech",
    "musical",
    "opera",
    "concert",
    "tour",
    "exhibit",
];

/// "titled" and "entitled" name a work on their own.
const ALONE: &[&str] = &["titled", "entitled"];

/// Lowercase words a title keeps inside it.
const SMALL: &[&str] = &[
    "of", "the", "a", "an", "and", "or", "in", "on", "at", "to", "for", "with", "from", "by", "vs",
    "vs.", "de", "la", "le", "von", "van", "du",
];

/// The longest name quoted.
const MAX_WORDS: usize = 8;

const QUOTE_MARKS: &[char] = &[
    '"', '\u{201C}', '\u{201D}', '\u{201E}', '\u{00AB}', '\u{00BB}',
];

fn is_capitalized(word: &str) -> bool {
    word.chars()
        .find(|c| c.is_alphanumeric())
        .is_some_and(|c| c.is_uppercase() || c.is_ascii_digit())
}

/// The word holds no letters after its first mark, so punctuation ends it.
fn trailing_mark(word: &str) -> Option<char> {
    word.chars()
        .next_back()
        .filter(|c| !c.is_alphanumeric() && *c != '\'' && *c != '\u{2019}')
}

/// Whether word `i` ends a cue: the name may start at `i + 1`.
fn ends_cue(words: &[&str], i: usize) -> bool {
    let word = lower_word(words[i]);
    // "call it", "named it": the verb before an unpunctuated "it".
    if word == "it" && i >= 1 && !words[i - 1].ends_with([',', '.', ';', ':']) {
        return VERB_IT.contains(&lower_word(words[i - 1]).as_str());
    }
    if ALONE.contains(&word.as_str()) {
        return true;
    }
    if matches!(word.as_str(), "called" | "named" | "titled") && i >= 1 {
        let prev = words[i - 1].to_lowercase();
        let prev = prev.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'' && c != '’');
        return BEFORE_CALLED.contains(&prev);
    }
    false
}

/// The last word of the name starting at `first`, or `None` when no name
/// starts there.
fn name_end(text: &str, spans: &[(usize, usize)], words: &[&str], first: usize) -> Option<usize> {
    let word = words[first];
    if !is_capitalized(word) || lower_word(word) == "i" {
        return None;
    }
    if text[spans[first - 1].1..spans[first].0].contains('\n') {
        return None;
    }
    // Inside a quote already: an odd count of marks before the name.
    let marks_before = text[..spans[first].0]
        .chars()
        .filter(|c| QUOTE_MARKS.contains(c))
        .count();
    if marks_before % 2 == 1 {
        return None;
    }
    let mut end = first;
    let mut j = first;
    while j < words.len() && j - first < MAX_WORDS {
        let w = words[j];
        if w.chars().any(|c| QUOTE_MARKS.contains(&c)) {
            return None;
        }
        let small = SMALL.contains(&w.to_lowercase().as_str());
        if j > first {
            if text[spans[j - 1].1..spans[j].0].contains('\n') {
                break;
            }
            if !is_capitalized(w) && !small {
                break;
            }
        }
        if is_capitalized(w) {
            end = j;
        }
        // Punctuation closes the name.
        if trailing_mark(w).is_some() {
            break;
        }
        j += 1;
    }
    Some(end)
}

/// Writes quote marks around the name a thing is given. The caller decides
/// whether the text is English.
pub fn quote_given_names(text: &str) -> String {
    let spans = word_spans(text);
    let words: Vec<&str> = spans.iter().map(|&(s, e)| &text[s..e]).collect();
    let mut out = String::with_capacity(text.len() + 8);
    let mut copied = 0;
    let mut i = 0;
    while i + 1 < words.len() {
        if ends_cue(&words, i) && trailing_mark(words[i]).is_none() {
            if let Some(end) = name_end(text, &spans, &words, i + 1) {
                let (start, stop) = (spans[i + 1].0, spans[end].1);
                let last = &text[spans[end].0..stop];
                // American style: a period or comma goes inside the quote.
                let close_at = match trailing_mark(last) {
                    Some('.') | Some(',') | None => stop,
                    Some(mark) => stop - mark.len_utf8(),
                };
                out.push_str(&text[copied..start]);
                out.push('"');
                out.push_str(&text[start..close_at]);
                out.push('"');
                copied = close_at;
                i = end + 1;
                continue;
            }
        }
        i += 1;
    }
    out.push_str(&text[copied..]);
    out
}

#[cfg(test)]
mod tests {
    use super::quote_given_names as q;

    #[test]
    fn the_name_a_thing_is_given_is_quoted() {
        assert_eq!(
            q("The movie started, and they want to call it The Phantom of the Opera. Isn't that crazy?"),
            "The movie started, and they want to call it \"The Phantom of the Opera.\" Isn't that crazy?"
        );
        assert_eq!(
            q("I watched a movie called Inside Out yesterday"),
            "I watched a movie called \"Inside Out\" yesterday"
        );
        assert_eq!(
            q("We named it Ghost Bar, which I like"),
            "We named it \"Ghost Bar,\" which I like"
        );
        assert_eq!(
            q("the song is titled Here Comes the Sun"),
            "the song is titled \"Here Comes the Sun\""
        );
        assert_eq!(q("It's called Rover?"), "It's called \"Rover\"?");
        assert_eq!(
            q("an album entitled Songs of Love and Hate"),
            "an album entitled \"Songs of Love and Hate\""
        );
    }

    #[test]
    fn small_words_stay_inside_but_never_end_the_name() {
        assert_eq!(
            q("call it Lord of the Rings of the year"),
            "call it \"Lord of the Rings\" of the year"
        );
    }

    #[test]
    fn people_and_look_alikes_are_left_alone() {
        for text in [
            "I called Mike yesterday",
            "Mom called Sarah about it",
            "a guy named Bob showed up",
            "she named her dog Rover",
            "call it what you want",
            "I'd call it a day",
            "call it I guess",
            "they called it \"The Thing\" before",
            "a movie called\nInside Out",
            "call it, Monday works",
        ] {
            assert_eq!(q(text), text, "{text}");
        }
    }
}
