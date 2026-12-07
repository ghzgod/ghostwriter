//! Merges the user's edit of the live preview text with the final decode.
//!
//! While recording, the user can click the preview and type. The edit was made
//! against `base`, the preview text at the moment of the click. When the
//! recording ends the final decode (`final_text`) covers the whole recording,
//! so the part of it that lies beyond what `base` covered is the speech the
//! user never saw (or saw only as a later preview). The result keeps the
//! user's edited text and appends that tail.

use crate::audio_toolkit::{build_match_key, word_spans};

/// A word of the text: its comparison key and where it starts in the original.
struct Word {
    key: String,
    start: usize,
}

/// Lowercase alphanumerics of each whitespace word. Words with no alphanumerics
/// (a lone dash) carry no speech and are skipped.
fn words(text: &str) -> Vec<Word> {
    word_spans(text)
        .into_iter()
        .filter_map(|(from, to)| {
            let key = build_match_key(&text[from..to]);
            (!key.is_empty()).then_some(Word { key, start: from })
        })
        .collect()
}

/// Byte offset in `final_text` where the speech beyond `base` begins: the start
/// of word `j`, where `j` minimises the word-level edit distance between all of
/// `base`'s words and the first `j` words of `final_text` (the larger `j` on a
/// tie). `final_text.len()` when the final text has nothing beyond `base`.
fn tail_start(base: &str, final_text: &str) -> usize {
    let base_words = words(base);
    let final_words = words(final_text);
    let (n, m) = (base_words.len(), final_words.len());

    // `row[j]` is the distance between base[..i] and final[..j].
    let mut row: Vec<usize> = (0..=m).collect();
    for i in 1..=n {
        let mut diagonal = row[0];
        row[0] = i;
        for j in 1..=m {
            let up = row[j];
            let cost = usize::from(base_words[i - 1].key != final_words[j - 1].key);
            row[j] = (diagonal + cost).min(up + 1).min(row[j - 1] + 1);
            diagonal = up;
        }
    }

    let best = row.iter().copied().min().unwrap_or(0);
    let j = row.iter().rposition(|&d| d == best).unwrap_or(0);
    final_words
        .get(j)
        .map_or(final_text.len(), |word| word.start)
}

/// The user's edited text followed by whatever of `final_text` comes after the
/// part `base` covered. See the module docs.
pub fn merge_edit(base: &str, edited: &str, final_text: &str) -> String {
    let tail = final_text[tail_start(base, final_text)..].trim();
    let head = edited.trim_end();
    match (head.is_empty(), tail.is_empty()) {
        (_, true) => head.to_string(),
        (true, false) => tail.to_string(),
        (false, false) => format!("{head} {tail}"),
    }
}

/// A small fix the user typed over words the pill showed: `heard` is what the
/// pill said, `meant` what they wrote instead. `first_word..end_word` are word
/// indices into the pill text (`crate::audio_toolkit::word_spans` order).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WordSwap {
    pub heard: String,
    pub meant: String,
    pub first_word: usize,
    pub end_word: usize,
}

/// The longest run of words, on either side, that counts as a word fix.
const MAX_SWAP_WORDS: usize = 3;
/// More replaced runs than this means the text was rewritten, not fixed.
const MAX_SWAPS: usize = 3;

fn raw_words(text: &str) -> Vec<&str> {
    word_spans(text)
        .into_iter()
        .map(|(a, b)| &text[a..b])
        .collect()
}

fn swap_key(word: &str) -> String {
    crate::unsure::strip_edge_punctuation(word).to_lowercase()
}

/// The letters and digits of `text`, case kept: what a punctuation-only change
/// leaves alone.
fn letters_only(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).collect()
}

fn join_run(words: &[&str]) -> String {
    crate::unsure::strip_edge_punctuation(&words.join(" ")).to_string()
}

/// The word fixes the user typed: `edited` against `base`, both the pill's
/// own text. Only what the person typed counts; nothing the app changed
/// afterwards (the final decode, text rules) is ever compared here.
///
/// Words are aligned (longest common run, ignoring case and the marks around
/// a word); each stretch that was replaced by 1 to 3 words on both sides is a
/// swap. A change of capitals alone is a swap; a change of marks alone is not.
/// Pure insertions and deletions are ignored. Empty when the text reads as a
/// rewrite: base under two words, more than three replaced stretches, or fewer
/// than half of base's words left as they were.
pub fn word_swaps(base: &str, edited: &str) -> Vec<WordSwap> {
    let old = raw_words(base);
    let new = raw_words(edited);
    let (n, m) = (old.len(), new.len());
    if n < 2 {
        return Vec::new();
    }
    let old_keys: Vec<String> = old.iter().map(|w| swap_key(w)).collect();
    let new_keys: Vec<String> = new.iter().map(|w| swap_key(w)).collect();

    // lcs[i][j]: common words of old[i..] and new[j..].
    let mut lcs = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if old_keys[i] == new_keys[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    // Words kept as they were: matched and also written the same way.
    let mut kept: Vec<(usize, usize)> = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if old_keys[i] == new_keys[j] {
            if crate::unsure::strip_edge_punctuation(old[i])
                == crate::unsure::strip_edge_punctuation(new[j])
            {
                kept.push((i, j));
            }
            i += 1;
            j += 1;
        } else if lcs[i + 1][j] >= lcs[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    if kept.len() * 2 < n {
        return Vec::new();
    }

    // The stretches between kept words.
    let mut runs: Vec<(usize, usize, usize, usize)> = Vec::new();
    let (mut oi, mut nj) = (0, 0);
    for &(ki, kj) in kept.iter().chain(std::iter::once(&(n, m))) {
        if ki > oi && kj > nj {
            runs.push((oi, ki, nj, kj));
        }
        oi = ki + 1;
        nj = kj + 1;
    }
    if runs.len() > MAX_SWAPS {
        return Vec::new();
    }
    runs.into_iter()
        .filter(|&(a, b, c, d)| {
            (1..=MAX_SWAP_WORDS).contains(&(b - a)) && (1..=MAX_SWAP_WORDS).contains(&(d - c))
        })
        .map(|(a, b, c, d)| WordSwap {
            heard: join_run(&old[a..b]),
            meant: join_run(&new[c..d]),
            first_word: a,
            end_word: b,
        })
        .filter(|swap| {
            !swap.heard.is_empty()
                && !swap.meant.is_empty()
                && letters_only(&swap.heard) != letters_only(&swap.meant)
        })
        .collect()
}

/// Quote marks that open or close a double-quoted span.
const DOUBLE_QUOTES: &[char] = &[
    '"', '\u{201C}', '\u{201D}', '\u{201E}', '\u{00AB}', '\u{00BB}',
];
/// Quote marks that open or close a single-quoted span. An apostrophe inside a
/// word never sits at a word's edge, so it is not read as one.
const SINGLE_QUOTES: &[char] = &['\'', '\u{2018}', '\u{2019}'];
/// The longest run of words that counts as a quoted word or phrase.
const MAX_QUOTE_WORDS: usize = 3;

/// A quote pair around 1 to 3 words that the user added (or removed) in the
/// pill, with the words before it that cued it. The cue words are lowercased
/// with the marks around them stripped; nothing about them is language
/// specific.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuoteCue {
    /// The one word right before the opening quote.
    pub cue1: String,
    /// The two words right before it, when there are two.
    pub cue2: Option<String>,
    /// How many words sit inside the quotes.
    pub words: usize,
    /// The opening mark as written.
    pub open: char,
    /// The closing mark as written.
    pub close: char,
}

/// A quote pair the user wrapped around words.
pub type QuoteAdd = QuoteCue;
/// A quote pair the user took off words.
pub type QuoteRemove = QuoteCue;

/// A word with the marks around it split off.
struct QuoteToken<'a> {
    lead: &'a str,
    key: String,
    trail: &'a str,
}

/// Words of `text` that carry letters or digits, with their edges split off.
fn quote_tokens(text: &str) -> Vec<QuoteToken<'_>> {
    raw_words(text)
        .into_iter()
        .filter_map(|word| {
            let first = word.char_indices().find(|(_, c)| c.is_alphanumeric())?.0;
            let (last, lc) = word
                .char_indices()
                .rev()
                .find(|(_, c)| c.is_alphanumeric())?;
            let end = last + lc.len_utf8();
            Some(QuoteToken {
                lead: &word[..first],
                key: word[first..end].to_lowercase(),
                trail: &word[end..],
            })
        })
        .collect()
}

/// The quote pair `tokens[a..=b]` is wrapped in, as (open, close), if any.
/// The opener must sit in the lead of word `a` and the closer in the trail of
/// word `b`, both from the same family of marks.
fn pair_around(tokens: &[QuoteToken], a: usize, b: usize) -> Option<(char, char)> {
    for family in [DOUBLE_QUOTES, SINGLE_QUOTES] {
        let open = tokens[a].lead.chars().rev().find(|c| family.contains(c));
        let close = tokens[b].trail.chars().find(|c| family.contains(c));
        if let (Some(open), Some(close)) = (open, close) {
            return Some((open, close));
        }
    }
    None
}

/// Whether a mark of either family sits at the edge of word `a` (its lead) or
/// word `b` (its trail), so the span already has some quoting.
fn has_edge_quote(tokens: &[QuoteToken], a: usize, b: usize) -> bool {
    let quote = |c: char| DOUBLE_QUOTES.contains(&c) || SINGLE_QUOTES.contains(&c);
    tokens[a].lead.chars().any(quote) || tokens[b].trail.chars().any(quote)
}

/// Quote pairs `to` has around words that are the same words in `from` but
/// carry no quote there. Cue words come from `to`.
fn gained_quotes(from: &str, to: &str) -> Vec<QuoteCue> {
    let old = quote_tokens(from);
    let new = quote_tokens(to);
    let (n, m) = (old.len(), new.len());
    if n == 0 || m == 0 {
        return Vec::new();
    }
    // lcs[i][j]: common words of old[i..] and new[j..].
    let mut lcs = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if old[i].key == new[j].key {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    // For each word of `to`, the word of `from` it lines up with.
    let mut partner: Vec<Option<usize>> = vec![None; m];
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if old[i].key == new[j].key {
            partner[j] = Some(i);
            i += 1;
            j += 1;
        } else if lcs[i + 1][j] >= lcs[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }

    let mut found = Vec::new();
    let mut a = 0;
    while a < m {
        let opens = new[a]
            .lead
            .chars()
            .any(|c| DOUBLE_QUOTES.contains(&c) || SINGLE_QUOTES.contains(&c));
        if !opens {
            a += 1;
            continue;
        }
        // The closest word that closes a pair opened at `a`.
        let hit = (a..m.min(a + MAX_QUOTE_WORDS))
            .find_map(|b| pair_around(&new, a, b).map(|pair| (b, pair)));
        let Some((b, (open, close))) = hit else {
            a += 1;
            continue;
        };
        let span = b - a + 1;
        // Every word the same word in `from`, in a row, and unquoted there.
        let first = partner[a];
        let same = first.is_some_and(|f| {
            (0..span).all(|k| partner[a + k] == Some(f + k))
                && !has_edge_quote(&old, f, f + span - 1)
        });
        if same && a >= 1 {
            found.push(QuoteCue {
                cue1: new[a - 1].key.clone(),
                cue2: (a >= 2).then(|| format!("{} {}", new[a - 2].key, new[a - 1].key)),
                words: span,
                open,
                close,
            });
        }
        a = b + 1;
    }
    found
}

/// Quote pairs the user wrapped around 1 to 3 words the pill already showed,
/// unchanged as words. `base` is the pill text before the edit. Marks used as
/// an apostrophe (inside a word, or a trailing one with no opener) are not
/// pairs; a span with no word before it is skipped.
pub fn added_quotes(base: &str, edited: &str) -> Vec<QuoteAdd> {
    gained_quotes(base, edited)
}

/// Quote pairs `base` had around 1 to 3 words that the user took off,
/// leaving the words alone. The cue is read from `base`, where the quotes
/// were.
pub fn removed_quotes(base: &str, edited: &str) -> Vec<QuoteRemove> {
    gained_quotes(edited, base)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn swap(heard: &str, meant: &str, first: usize, end: usize) -> WordSwap {
        WordSwap {
            heard: heard.into(),
            meant: meant.into(),
            first_word: first,
            end_word: end,
        }
    }

    #[test]
    fn a_single_word_fix_is_a_swap() {
        assert_eq!(
            word_swaps(
                "please send the report tomorrow",
                "please send the repport tomorrow"
            ),
            vec![swap("report", "repport", 3, 4)]
        );
    }

    #[test]
    fn two_words_fixed_into_one() {
        assert_eq!(
            word_swaps(
                "deploy it on cooper nettys today",
                "deploy it on Kubernetes today"
            ),
            vec![swap("cooper nettys", "Kubernetes", 3, 5)]
        );
    }

    #[test]
    fn a_change_of_capitals_alone_is_a_swap() {
        assert_eq!(
            word_swaps("push it to github now", "push it to GitHub now"),
            vec![swap("github", "GitHub", 3, 4)]
        );
    }

    #[test]
    fn a_change_of_marks_alone_is_not_a_swap() {
        assert!(word_swaps("hello there my friend", "hello, there my friend.").is_empty());
        assert!(word_swaps("wait what now", "wait - what now").is_empty());
    }

    #[test]
    fn a_rewrite_yields_nothing() {
        assert!(word_swaps("the quick brown fox jumps", "a slow green turtle crawls").is_empty());
    }

    #[test]
    fn insertions_and_deletions_alone_yield_nothing() {
        assert!(word_swaps("send the report today", "send the very report today").is_empty());
        assert!(word_swaps("send the very report today", "send the report today").is_empty());
    }

    #[test]
    fn more_than_three_swaps_is_a_rewrite() {
        assert!(word_swaps("a b c d e f g h i j k l", "a x c y e z g w i j k l").is_empty());
        assert_eq!(
            word_swaps("a b c d e f g h i j", "a x c y e z g h i j").len(),
            3
        );
    }

    #[test]
    fn a_short_base_yields_nothing() {
        assert!(word_swaps("hello", "world").is_empty());
    }

    #[test]
    fn swaps_come_only_from_the_pill_edit_never_the_final_text() {
        // No human edit: the pill text is unchanged, however much the final
        // decode or the app's own rules later rewrite it.
        let base = "we need one two apples";
        assert!(word_swaps(base, base).is_empty());
        assert_eq!(
            merge_edit(base, base, "We need 12 apples."),
            "we need one two apples"
        );
    }

    #[test]
    fn no_new_speech_keeps_the_edit_alone() {
        assert_eq!(
            merge_edit("the quick brown", "the quick red", "the quick brown."),
            "the quick red"
        );
    }

    #[test]
    fn new_speech_after_the_edit_is_appended() {
        assert_eq!(
            merge_edit(
                "the quick brown",
                "the very quick brown",
                "The quick brown fox jumps over."
            ),
            "the very quick brown fox jumps over."
        );
    }

    #[test]
    fn a_word_the_final_decode_revised_is_not_duplicated() {
        assert_eq!(
            merge_edit(
                "get some content",
                "get some context",
                "get some context and more"
            ),
            "get some context and more"
        );
    }

    #[test]
    fn numbers_written_differently_in_the_final_are_not_duplicated() {
        assert_eq!(merge_edit("one two", "one two", "12"), "one two");
        // "one two" against "12 apples" is as close at two words as at none, so
        // the longer match wins and the final text adds nothing.
        assert_eq!(
            merge_edit("we need one two", "we need one two", "We need 12 apples"),
            "we need one two"
        );
    }

    #[test]
    fn an_emptied_edit_leaves_only_the_new_speech() {
        assert_eq!(
            merge_edit("red green", "", "red green blue yellow"),
            "blue yellow"
        );
        assert_eq!(merge_edit("red green", "  ", "red green"), "");
    }

    #[test]
    fn an_empty_base_appends_the_whole_final_text() {
        assert_eq!(
            merge_edit("", "hello", "Red green blue."),
            "hello Red green blue."
        );
    }

    #[test]
    fn the_tail_keeps_its_casing_and_punctuation() {
        assert_eq!(
            merge_edit("alpha beta", "alpha beta", "Alpha, beta. Gamma, Delta!"),
            "alpha beta Gamma, Delta!"
        );
    }

    #[test]
    fn trailing_whitespace_in_the_edit_is_dropped() {
        assert_eq!(
            merge_edit("one two", "one two  \n", "one two three"),
            "one two three"
        );
    }

    #[test]
    fn empty_final_text_returns_the_edit() {
        assert_eq!(merge_edit("one two", "one 2", ""), "one 2");
    }

    fn cue(c1: &str, c2: Option<&str>, words: usize, open: char, close: char) -> QuoteCue {
        QuoteCue {
            cue1: c1.into(),
            cue2: c2.map(Into::into),
            words,
            open,
            close,
        }
    }

    #[test]
    fn a_quote_pair_the_user_added_is_found_with_its_cues() {
        assert_eq!(
            added_quotes(
                "I hate the word unfortunately",
                "I hate the word \"unfortunately\""
            ),
            vec![cue("word", Some("the word"), 1, '"', '"')]
        );
    }

    #[test]
    fn a_german_curly_pair_around_one_word_is_found() {
        assert_eq!(
            added_quotes(
                "ich hasse das Wort leider",
                "ich hasse das Wort \u{201E}leider\u{201C}"
            ),
            vec![cue("wort", Some("das wort"), 1, '\u{201E}', '\u{201C}')]
        );
    }

    #[test]
    fn a_guillemet_pair_around_a_phrase_and_trailing_marks() {
        assert_eq!(
            added_quotes(
                "le mot tout de suite est long",
                "le mot \u{00AB}tout de suite\u{00BB} est long"
            ),
            vec![cue("mot", Some("le mot"), 3, '\u{00AB}', '\u{00BB}')]
        );
        assert_eq!(
            added_quotes("say the word never now", "say the word \"never\", now").len(),
            1
        );
    }

    #[test]
    fn a_single_word_cue_when_only_one_word_comes_before() {
        assert_eq!(
            added_quotes("word unfortunately", "word 'unfortunately'"),
            vec![cue("word", None, 1, '\'', '\'')]
        );
    }

    #[test]
    fn apostrophes_are_not_quote_pairs() {
        assert!(added_quotes("it is the dogs bone", "it is the dogs' bone").is_empty());
        assert!(added_quotes("we don t know the dogs", "we don't know the dogs").is_empty());
        assert!(added_quotes("the dogs bone", "the dog's bone").is_empty());
    }

    #[test]
    fn quotes_that_were_already_there_or_a_span_too_long_do_not_count() {
        assert!(added_quotes("say \"hello\" now", "say \"hello\" now").is_empty());
        assert!(added_quotes(
            "say one two three four now",
            "say \"one two three four\" now"
        )
        .is_empty());
    }

    #[test]
    fn a_quote_with_no_word_before_it_is_skipped() {
        assert!(added_quotes("hello there friend", "\"hello\" there friend").is_empty());
    }

    #[test]
    fn changed_words_inside_the_quotes_do_not_count() {
        assert!(added_quotes("the word unfortunate", "the word \"unfortunately\"").is_empty());
    }

    #[test]
    fn removed_quotes_are_found_with_cues_from_base() {
        let base = "I hate the word \"unfortunately\"";
        let edited = "I hate the word unfortunately";
        assert_eq!(
            removed_quotes(base, edited),
            vec![cue("word", Some("the word"), 1, '"', '"')]
        );
        assert!(added_quotes(base, edited).is_empty());
    }
}
