//! Merges the user's edit of the live preview text with the final text.
//!
//! While recording, the user can click the preview and type. The edit was made
//! against `base`, the preview text at the moment of the click. When the
//! recording ends the final decode covers the whole recording, so the part of
//! it that lies beyond what `base` covered is the speech the user never saw (or
//! saw only as a later preview). The result keeps the user's edited text and
//! appends that tail.
//!
//! The text rules (dictionary, numbers, spoken punctuation) can write several
//! words as one, so the cut is made in the words as the model gave them
//! ([`cut`]) and each side goes through the same rules by itself
//! ([`EditSplit`]). What the final text has for the second side is the tail.

use crate::audio_toolkit::chunking::is_unspaced;
use crate::audio_toolkit::{build_match_key, word_spans};
use regex::Regex;
use std::collections::{HashMap, VecDeque};
use std::ops::RangeInclusive;
use std::sync::LazyLock;

/// The most [`longest_word`] allows.
const LONGEST_RUN: usize = 12;

/// A word of the text: its comparison key and where it starts in the original.
struct Word {
    key: String,
    /// What a number is worth, however it is written: "5000" for "5k" and
    /// "5,000". The key of any other word.
    amount: String,
    /// The word in it that says how much of a number there is: "million".
    scale: Option<String>,
    start: usize,
    /// Whether a mark ends a sentence or a part of one right before it.
    begins: bool,
    /// How many characters of a script written without spaces stand in a row up
    /// to and with this one, as many as one word can have; 0 for a spaced word.
    run: usize,
    /// How many of them a spaced word can turn into. More could be speech that
    /// came after it, and losing that is worse than repeating a character.
    taken: usize,
    /// Whether it has a sign, a space between them or not: "20%", "20 \u{20AC}".
    signed: bool,
}

/// The longest run of such characters that can be one word: a katakana word is
/// long, a Chinese one is not.
fn longest_word(c: char) -> usize {
    match c {
        '\u{30A0}'..='\u{30FF}' | '\u{FF66}'..='\u{FF9F}' => 12,
        '\u{0E00}'..='\u{0EFF}' | '\u{1000}'..='\u{109F}' | '\u{1780}'..='\u{17FF}' => 6,
        _ => 3,
    }
}

/// The letters that say whose currency it is: "US$20".
const COUNTRIES: [&str; 27] = [
    "US", "C", "CA", "A", "AU", "NZ", "HK", "NT", "S", "SG", "R", "MX", "CN", "JP", "UK", "BR",
    "CL", "CO", "AR", "TT", "J", "JM", "RD", "FJ", "B", "BZ", "Z",
];

/// Where such letters start that end at the end of `text`, if they are a word by
/// themselves.
fn country_at(text: &str) -> Option<usize> {
    let in_word = |c: char| (c.is_alphabetic() || !c.is_ascii() && !is_mark(c)) && !is_unspaced(c);
    let bare = text.trim_end_matches(in_word);
    let country = &text[bare.len()..];
    let is_word = !bare.ends_with(char::is_numeric);
    (is_word && COUNTRIES.contains(&country)).then_some(bare.len())
}

/// `word` without the country of its amount: "$20" for "US$20", and "$" for the
/// "US$" of "US$ 20" where `is_spaced`.
fn without_country(word: &str, is_spaced: bool) -> String {
    let mut signs = word.char_indices().filter(|&(_, c)| is_currency(c));
    let found = signs.find_map(|(at, c)| {
        let rest = &word[at + c.len_utf8()..];
        let is_amount = if is_spaced {
            rest.is_empty()
        } else {
            rest.starts_with(char::is_numeric)
        };
        let start = country_at(&word[..at]).filter(|_| is_amount)?;
        Some([&word[..start], &word[at..]].concat())
    });
    found.unwrap_or_else(|| word.to_string())
}

/// `from..to` of `text` cut where the sign of an amount begins a word of its own:
/// "Pay$50" is "Pay" and "$50", and "US$50" is one word.
fn amounts(text: &str, (from, to): (usize, usize)) -> Vec<(usize, usize)> {
    static AMOUNT: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(&["[\\p{L}\\p{M}]([", CURRENCIES, "])\\p{N}"].concat()).ok());
    let mut out = Vec::new();
    let mut start = from;
    for found in AMOUNT.iter().flat_map(|a| a.captures_iter(&text[from..to])) {
        let sign = found.get(1).map(|sign| sign.start());
        if let Some(sign) = sign.filter(|&at| country_at(&text[start..from + at]).is_none()) {
            out.push((start, from + sign));
            start = from + sign;
        }
    }
    out.push((start, to));
    out
}

/// The words of `text`. A character of a script written without spaces is one
/// by itself.
fn units(text: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    for (from, to) in word_spans(text)
        .into_iter()
        .flat_map(|span| amounts(text, span))
    {
        let mut start = from;
        for (at, c) in text[from..to].char_indices().map(|(i, c)| (from + i, c)) {
            if is_alone(c) {
                if at > start {
                    // "draft(" before a character: the mark opens that one.
                    let marks = text[start..at]
                        .char_indices()
                        .rev()
                        .take_while(|(_, c)| opens(c.encode_utf8(&mut [0; 4]), false))
                        .last()
                        .map_or(at, |(i, _)| start + i);
                    if marks > start {
                        out.push((start, marks));
                    }
                    if marks < at {
                        out.push((marks, at));
                    }
                }
                start = at + c.len_utf8();
                out.push((at, start));
            }
        }
        if start < to {
            out.push((start, to));
        }
    }
    out
}

/// Whether `mark` opens what comes after it. A straight quote does where
/// nothing stands before it.
fn opens(mark: &str, first: bool) -> bool {
    mark.chars().all(|c| {
        matches!(
            c,
            '(' | '['
                | '{'
                | '\u{AB}'
                | '\u{BF}'
                | '\u{A1}'
                | '\u{2018}'
                | '\u{201C}'
                | '\u{201E}'
                | '\u{3008}'
                | '\u{300A}'
                | '\u{300C}'
                | '\u{300E}'
                | '\u{3010}'
                | '\u{3014}'
                | '\u{3016}'
                | '\u{3018}'
                | '\u{301D}'
                | '\u{FF08}'
                | '\u{FF3B}'
                | '\u{FF5B}'
                | '\u{FF62}'
        ) || (first && matches!(c, '"' | '\''))
    })
}

/// Currency signs, as a regex class has them (mirrors `is_currency`).
const CURRENCIES: &str = "$\u{A2}-\u{A5}\u{58F}\u{60B}\u{9F2}\u{9F3}\u{E3F}\u{17DB}\u{20A0}-\u{20CF}\u{FDFC}\u{FE69}\u{FF04}\u{FFE0}\u{FFE1}\u{FFE5}\u{FFE6}";
/// The percent, per mille and degree signs of every script.
const UNITS: &str =
    "%\u{2030}\u{B0}\u{609}\u{60A}\u{66A}\u{2103}\u{2109}\u{FE6A}\u{FF05}\u{FDD0}\u{FDD1}";

/// "\u{B0}C" and "\u{B0}F" are signs too, not words. Each stands as one
/// character while texts are compared, as long as what it stands for, so every
/// place in the text stays the same. No text has these two: Unicode keeps them
/// for use inside a program.
const DEGREES: [(&str, &str); 2] = [("\u{B0}C", "\u{FDD0}"), ("\u{B0}F", "\u{FDD1}")];

/// A number and the word that says how much of it there is are one word too: "2
/// million" is "2M" or "2,300,000" in the final text. A character no text has
/// stands for the space between them, as long as that is.
const HELD: char = '\u{1}';

/// Those words and the power of ten each stands for (mirrors `SCALE_WORDS` in
/// overlayEdit.ts). "Point" begins what the final text has in the number: "3
/// point" is "3.14".
const SCALE_WORDS: [(usize, &str); 15] = [
    (2, "hundred hundreds"),
    (0, "point"),
    (3, "thousand thousands tausend duizend tusen tusind tuhat tuhatta"),
    (3, "mil mille mila mii mie"),
    (3, "\u{442}\u{44B}\u{441}\u{44F}\u{447}\u{430} \u{442}\u{44B}\u{441}\u{44F}\u{447}\u{438} \u{442}\u{44B}\u{441}\u{44F}\u{447} \u{442}\u{438}\u{441}\u{44F}\u{447}\u{430} \u{442}\u{438}\u{441}\u{44F}\u{447}\u{456} \u{442}\u{438}\u{441}\u{44F}\u{447}"),
    (6, "million millions millionen miljoen miljoner miljon millioner mn mio"),
    (6, "mill\u{F3}n millones milione milioni milh\u{E3}o milh\u{F5}es milion miliony milion\u{F3}w"),
    (6, "mili\u{F3}n mili\u{F3}ny mili\u{F3}n\u{16F} milionu miljoona miljoonaa milyon milli\u{F3} milioane"),
    (6, "\u{43C}\u{438}\u{43B}\u{43B}\u{438}\u{43E}\u{43D} \u{43C}\u{438}\u{43B}\u{43B}\u{438}\u{43E}\u{43D}\u{430} \u{43C}\u{438}\u{43B}\u{43B}\u{438}\u{43E}\u{43D}\u{43E}\u{432} \u{43C}\u{456}\u{43B}\u{44C}\u{439}\u{43E}\u{43D} \u{43C}\u{456}\u{43B}\u{44C}\u{439}\u{43E}\u{43D}\u{438} \u{43C}\u{456}\u{43B}\u{44C}\u{439}\u{43E}\u{43D}\u{456}\u{432} \u{43C}\u{43B}\u{43D} mln \u{5DE}\u{5D9}\u{5DC}\u{5D9}\u{5D5}\u{5DF}"),
    (9, "billion billions milliard milliards milliarde milliarden miliardo miliardi"),
    (9, "miljard miljarder milliarder miliard miliardy miliard\u{F3}w miliarda miliard\u{16F}"),
    (9, "bilh\u{E3}o bilh\u{F5}es milyar \u{43C}\u{438}\u{43B}\u{43B}\u{438}\u{430}\u{440}\u{434} \u{43C}\u{438}\u{43B}\u{43B}\u{438}\u{430}\u{440}\u{434}\u{430} \u{43C}\u{438}\u{43B}\u{43B}\u{438}\u{430}\u{440}\u{434}\u{43E}\u{432} \u{43C}\u{456}\u{43B}\u{44C}\u{44F}\u{440}\u{434} \u{43C}\u{456}\u{43B}\u{44C}\u{44F}\u{440}\u{434}\u{438}"),
    (9, "\u{43C}\u{456}\u{43B}\u{44C}\u{44F}\u{440}\u{434}\u{456}\u{432} \u{43C}\u{43B}\u{440}\u{434} \u{5DE}\u{5D9}\u{5DC}\u{5D9}\u{5D0}\u{5E8}\u{5D3} mrd mld bn"),
    (12, "trillion trillions trilh\u{E3}o trilh\u{F5}es trilyon \u{442}\u{440}\u{438}\u{43B}\u{43B}\u{438}\u{43E}\u{43D} \u{442}\u{440}\u{438}\u{43B}\u{43B}\u{438}\u{43E}\u{43D}\u{430}"),
    (12, "\u{442}\u{440}\u{438}\u{43B}\u{43B}\u{438}\u{43E}\u{43D}\u{43E}\u{432} tn"),
];

fn power_of(word: &str) -> Option<usize> {
    static POWERS: LazyLock<HashMap<&str, usize>> = LazyLock::new(|| {
        let of =
            |&(power, list): &(usize, &'static str)| list.split(' ').map(move |word| (word, power));
        SCALE_WORDS.iter().flat_map(of).collect()
    });
    POWERS.get(&*word.to_lowercase()).copied()
}

/// `text` with [`HELD`] between a number and such a word, and between one and the
/// letter of "$5 M". "5 m" is five meters.
fn with_held(mut text: String) -> String {
    static AFTER: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r"\x20([\p{L}\p{M}\p{N}'\x{2019}&-]+)").ok());
    let is_held = |found: &regex::Captures| {
        let (at, said) = (found.get(0)?.start(), found.get(1)?.as_str());
        let word = said.split('&').next().unwrap_or_default();
        let is_scale = matches!(said, "k" | "K" | "M" | "B") || power_of(word).is_some();
        (is_scale && text[..at].ends_with(char::is_numeric)).then_some(at)
    };
    let words = AFTER.iter().flat_map(|after| after.captures_iter(&text));
    let held: Vec<usize> = words.filter_map(|found| is_held(&found)).collect();
    for at in held {
        text.replace_range(at..=at, HELD.encode_utf8(&mut [0; 4]));
    }
    text
}

/// Whether `c` makes a word of the letter before it: "20\u{B0}C" ends there in
/// "20\u{B0}C\u{3067}\u{3059}".
fn is_latin(c: char) -> bool {
    c.is_ascii_alphanumeric()
        || matches!(c, '\u{C0}'..='\u{D6}' | '\u{D8}'..='\u{F6}' | '\u{F8}'..='\u{24F}')
}

fn folded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('\u{B0}') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let sign = DEGREES.iter().find(|(sign, _)| {
            rest.strip_prefix(sign)
                .is_some_and(|after| !after.starts_with(is_latin))
        });
        let (len, sign) = sign.map_or(('\u{B0}'.len_utf8(), "\u{B0}"), |(sign, one)| {
            (sign.len(), one)
        });
        out.push_str(sign);
        rest = &rest[len..];
    }
    with_held(out + rest)
}

fn unfolded(text: &str) -> String {
    let text = text.replace(HELD, " ");
    DEGREES
        .iter()
        .fold(text, |text, (sign, one)| text.replace(one, sign))
}

/// Whether `c` is a sign that says more than a "\u{B0}" does.
fn is_scale(c: char) -> bool {
    matches!(c, '\u{2103}' | '\u{2109}' | '\u{FDD0}' | '\u{FDD1}')
}

/// Whether `c` is a word by itself. A sign never is, nor is a digit:
/// "\u{FFE5}21" is one word, as "$21" is.
fn is_alone(c: char) -> bool {
    is_unspaced(c) && !is_sign(c) && !matches!(c, '\u{FF10}'..='\u{FF19}')
}

/// Where a spoken symbol joins two words ("function/API", "20%+$5"): the letter
/// before it, an amount's sign and the marks that close a pair, and the symbol.
static JOINT: LazyLock<Option<Regex>> = LazyLock::new(|| {
    let pattern = [
        "[\\p{L}\\p{N}\\p{M}][",
        CURRENCIES,
        UNITS,
        "]?[)\\]}\"'\u{2018}\u{2019}\u{201C}\u{201D}\u{AB}\u{BB}\u{FF09}\u{300D}\u{300F}]*[/\\\\_\\-.@+=&#*|~:<>\u{D7}\u{F7}\u{2212}]+",
    ];
    Regex::new(&pattern.concat()).ok()
});
/// Whether `c` is one of those that close a pair, whichever way around a language
/// has its quotes.
fn closes(c: char) -> bool {
    matches!(
        c,
        ')' | ']'
            | '}'
            | '"'
            | '\''
            | '\u{2018}'
            | '\u{2019}'
            | '\u{201C}'
            | '\u{201D}'
            | '\u{AB}'
            | '\u{BB}'
            | '\u{FF09}'
            | '\u{300D}'
            | '\u{300F}'
    )
}
/// What comes right after one.
static AFTER_JOINT: LazyLock<Option<Regex>> = LazyLock::new(|| {
    let pattern = [
        "^[(\\[{\"'\u{2018}\u{2019}\u{201A}\u{201C}\u{201D}\u{201E}\u{AB}\u{BB}\u{BF}\u{A1}\u{FF08}\u{300C}\u{300E}]*[",
        CURRENCIES,
        UNITS,
        "]?[\\p{L}\\p{N}]",
    ];
    Regex::new(&pattern.concat()).ok()
});

/// `from..to` of `text` as its words, each with the symbol that joins it to the
/// next ("function/API"). A number stays whole ("2.5", "3:30"), but not a sum
/// ("5+2"), and so does "p.m.".
fn split_joined(text: &str, (from, to): (usize, usize)) -> Vec<(usize, usize)> {
    static DOTTED_HALF: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r"(?i)^[^\p{L}]*[ap]\.m(?:\.[^\p{L}\p{N}]*)?$").ok());
    if DOTTED_HALF
        .as_ref()
        .is_some_and(|half| half.is_match(&text[from..to]))
    {
        return vec![(from, to)];
    }
    let mut out = Vec::new();
    let mut start = from;
    if let (Some(joint), Some(after)) = (JOINT.as_ref(), AFTER_JOINT.as_ref()) {
        for found in joint.find_iter(&text[from..to]) {
            let (said, end) = (found.as_str(), from + found.end());
            let rest = &text[end..to];
            let in_number = said.starts_with(char::is_numeric)
                && said
                    .chars()
                    .skip(1)
                    .all(|c| matches!(c, '.' | ':' | '/' | '-'))
                && rest.starts_with(char::is_numeric);
            if !in_number && after.is_match(rest) {
                out.push((start, end));
                start = end;
            }
        }
    }
    out.push((start, to));
    out
}

/// A symbol that can be said between two words to join them.
fn joins_words(c: char) -> bool {
    matches!(
        c,
        '/' | '\\'
            | '_'
            | '-'
            | '.'
            | '@'
            | '+'
            | '='
            | '&'
            | '#'
            | '*'
            | '|'
            | '~'
            | ':'
            | '<'
            | '>'
            | '\u{D7}'
            | '\u{F7}'
            | '\u{2212}'
    )
}

/// The words of `text` for a cut in it, which can fall between two that a
/// symbol joins: the second of them can be new speech.
fn cut_words(text: &str) -> Vec<Word> {
    let parts = units(text).into_iter();
    words_of(text, parts.flat_map(|unit| split_joined(text, unit)))
}

fn words(text: &str) -> Vec<Word> {
    words_of(text, units(text))
}

/// The digits of "2 million", "2.3M" or "$2.5 million" in full, as those of
/// "2,300,000" are.
fn in_full(unit: &str) -> Option<String> {
    static SCALED: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::new(concat!(
            r"^[^\p{L}\p{N}]*([0-9]+)(?:[.,]([0-9]+))?",
            r"(\x01\p{L}+|M|B|T|[mbt]n)(?:[^\p{L}\p{N}]|$)",
        ))
        .ok()
    });
    let found = SCALED.as_ref()?.captures(unit)?;
    let part = |at: usize| found.get(at).map_or("", |part| part.as_str());
    let (digits, tail, scale) = (part(1), part(2), scale_of(part(3)));
    (scale > 0 && tail.len() <= scale).then(|| format!("{digits}{tail:0<scale$}"))
}

/// Lowercase alphanumerics of each word. Words with no alphanumerics (a lone
/// dash) carry no speech and are skipped; marks that open a word go with it.
fn words_of(text: &str, parts: impl IntoIterator<Item = (usize, usize)>) -> Vec<Word> {
    let mut out: Vec<Word> = Vec::new();
    // Where the word before ends, and how long one like it can be.
    let mut last = (0, 0);
    // Opening marks right before this word: where they start and end.
    let mut open: Option<(usize, usize)> = None;
    // Whether a sign by itself stands right before this word.
    let mut sign_before = false;
    for (from, to) in parts {
        let rest = &text[to..];
        let next = rest.trim_start_matches(|c: char| c.is_whitespace() && c != '\n');
        let is_spaced = next.len() < rest.len() && next.starts_with(char::is_numeric);
        let said = without_country(&text[from..to], is_spaced);
        let key = in_full(&said).unwrap_or_else(|| build_match_key(&said));
        let joined = open.take().filter(|&(_, end)| end == from);
        if key.is_empty() {
            let first = joined.is_some()
                || text[..from]
                    .chars()
                    .next_back()
                    .is_none_or(char::is_whitespace);
            if opens(&text[from..to], first) {
                open = Some((joined.map_or(from, |(start, _)| start), to));
            }
            sign_before = text[from..to].contains(is_sign);
            if let Some(said) = out.last_mut().filter(|_| sign_before) {
                said.signed = true;
            }
            continue;
        }
        let longest = text[from..to]
            .chars()
            .next()
            .filter(|&c| is_alone(c))
            .map_or(0, longest_word);
        let before = match out.last() {
            Some(word) if last == (from, longest) => word.run,
            _ => 0,
        };
        let run = (before + 1).min(longest);
        let start = joined.map_or(from, |(start, _)| start);
        let scale = said.split_once(HELD).map(|(_, scale)| {
            let end = scale.find(|c: char| !c.is_alphabetic());
            scale[..end.unwrap_or(scale.len())].to_lowercase()
        });
        out.push(Word {
            amount: amount_of(&said).unwrap_or_else(|| key.clone()),
            key,
            scale,
            start,
            begins: begins_clause(text, start),
            run,
            taken: run.min(longest * 2 / 3),
            signed: sign_before || text[from..to].contains(is_sign),
        });
        sign_before = false;
        last = (to, longest);
    }
    out
}

/// The word-level edit distance between all of `old` and the first `j` words of
/// `new`, for every `j`. A word of a script written without spaces is several of
/// `words`: put down as one spaced word, or the other way around, it is one
/// revised word. So is a number in digits for the words it was said in, and
/// "web site" for "website" is none.
fn distances(olds: &[Word], news: &[Word]) -> Vec<usize> {
    let m = news.len();
    // `rows[k][j]` is the distance between old[..i - k] and new[..j]; only the
    // rows a run of characters can reach back to are kept.
    let mut rows: VecDeque<Vec<usize>> = VecDeque::from([(0..=m).collect()]);
    let (olds_in, news_in) = (in_numbers(olds), in_numbers(news));
    let ends = |within: &[usize], i: usize| {
        within[i] > 0 && within.get(i + 1).is_none_or(|&next| next <= within[i])
    };
    let length = |within: usize| within.min(LONGEST_RUN - 1);
    let digits_in = |list: &[Word], within: usize, i: usize| -> Vec<String> {
        let lengths = 0..length(within);
        lengths.map(|n| digits_of(&list[i - n..=i])).collect()
    };
    let new_digits: Vec<Vec<String>> = (0..m).map(|j| digits_in(news, news_in[j], j)).collect();
    for (i, old) in olds.iter().enumerate() {
        let old_digits = digits_in(olds, olds_in[i], i);
        let mut row = vec![i + 1; m + 1];
        for j in 1..=m {
            let new = &news[j - 1];
            let cost = usize::from(old.key != new.key);
            let mut least = (rows[0][j - 1] + cost)
                .min(rows[0][j] + 1)
                .min(row[j - 1] + 1);
            if new.run == 0 {
                for k in 2..=old.run {
                    least = least.min(rows[k - 1][j - 1] + 1);
                }
            } else if old.run == 0 && !is_half(&old.key) {
                for k in 2..=new.taken {
                    least = least.min(rows[0][j - k] + 1);
                }
            }
            if new.run == 0 && old.run == 0 {
                // "5k today" for "5 today": the unit isn't still there after it.
                let still = news.get(j).is_some_and(|next| next.key == old.key);
                let before = i.checked_sub(1).filter(|_| !still);
                if let Some(both) = before.and_then(|k| with_unit(&olds[k], old, new)) {
                    least = least.min(rows[1][j - 1] + both);
                }
                // One number is the same however it is written, and another one
                // where all of it was revised.
                for (k, digits) in old_digits.iter().enumerate() {
                    // The "dollars" after "25" are new where "twenty five" had
                    // none.
                    if is_part_only(&new.key) && !has_part(&olds[i - k..=i]) {
                        continue;
                    }
                    for (n, said) in new_digits[j - 1].iter().enumerate() {
                        if !digits.is_empty() && digits == said {
                            least = least.min(rows[k][j - 1 - n]);
                        }
                    }
                }
                if ends(&olds_in, i) && ends(&news_in, j - 1) {
                    let (k, n) = (length(olds_in[i]), length(news_in[j - 1]));
                    least = least.min(rows[k - 1][j - n] + 1);
                }
                for (a, b) in speeds_at(&olds[..=i], &news[..j]) {
                    least = least.min(rows[a - 1][j - b]);
                }
                if i > 0 && are_short_for(&olds[i - 1], old, new) {
                    least = least.min(rows[1][j - 1]);
                }
                if j > 1 && are_short_for(&news[j - 2], new, old) {
                    least = least.min(rows[0][j - 2]);
                }
                let said_in = new.most_said_in();
                for k in 2..=MOST_JOINED.max(said_in).min(i + 1) {
                    let said = &olds[i + 1 - k..=i];
                    if k <= MOST_JOINED && spells(said, &new.key) {
                        least = least.min(rows[k - 1][j - 1]);
                    } else if k <= said_in
                        && !is_next(&news[j..], k, &old.key)
                        && said.iter().all(Word::has_no_digit)
                    {
                        least = least.min(rows[k - 1][j - 1] + 1);
                    }
                }
                // And the other way around, with more after it to tell where it
                // ends.
                let most_in = if i + 1 < olds.len() {
                    old.most_said_in()
                } else {
                    0
                };
                for k in 2..=most_in.min(j) {
                    if !is_next(&olds[i + 1..], k, &new.key)
                        && news[j - k..j].iter().all(Word::has_no_digit)
                    {
                        least = least.min(rows[0][j - k] + 1);
                    }
                }
                for k in 2..=MOST_PARTS.min(i + 1) {
                    if are_parts_of(&olds[i + 1 - k..=i], new) {
                        least = least.min(rows[k - 1][j - 1] + 1);
                    }
                }
                for k in 2..=MOST_JOINED.min(j) {
                    if spells(&news[j - k..j], &old.key) {
                        least = least.min(rows[0][j - k]);
                    }
                }
            }
            row[j] = least;
        }
        rows.push_front(row);
        rows.truncate(LONGEST_RUN);
    }
    rows.pop_front().unwrap_or_default()
}

/// The words that are a number by themselves, with it in digits.
const NUMERALS: [(&str, &str); 30] = [
    ("zero", "0"),
    ("one", "1"),
    ("two", "2"),
    ("three", "3"),
    ("four", "4"),
    ("five", "5"),
    ("six", "6"),
    ("seven", "7"),
    ("eight", "8"),
    ("nine", "9"),
    ("ten", "10"),
    ("eleven", "11"),
    ("twelve", "12"),
    ("thirteen", "13"),
    ("fourteen", "14"),
    ("fifteen", "15"),
    ("sixteen", "16"),
    ("seventeen", "17"),
    ("eighteen", "18"),
    ("nineteen", "19"),
    ("twenty", "20"),
    ("thirty", "30"),
    ("forty", "40"),
    ("fifty", "50"),
    ("sixty", "60"),
    ("seventy", "70"),
    ("eighty", "80"),
    ("ninety", "90"),
    // "Five and a half" is "5.5".
    ("half", "5"),
    ("oh", "0"),
];
/// The others that a number in digits can still be said in.
const NUMBER_PARTS: [&str; 22] = [
    "and", "a", "an", "to", "quarter", "point", "minus", "hundred", "thousand", "million",
    "billion", "trillion", "dollar", "dollars", "cent", "cents", "euro", "euros", "pound",
    "pounds", "percent", "degrees",
];
/// The most of them.
const MOST_PARTS: usize = 8;

/// Whether `parts` are the number `whole` as it was put down before all of it was
/// said: "2 million 300" of "2,300,000", "5 30" of "5:30", "5 dollars and 25" of
/// "$5.25".
fn are_parts_of(parts: &[Word], whole: &Word) -> bool {
    let digits_of = |key: &str| key.len() - key.trim_start_matches(char::is_numeric).len();
    let digits = &whole.key[..digits_of(&whole.key)];
    if digits.is_empty() || whole.run != 0 || parts.len() < 2 {
        return false;
    }
    let mut left = digits;
    for (i, part) in parts.iter().enumerate() {
        if part.run != 0 || part.begins && i > 0 {
            return false;
        }
        let (typed, letters) = part.key.split_at(digits_of(&part.key));
        let numeral = NUMERALS.iter().find(|(word, _)| *word == letters);
        if !letters.is_empty() && numeral.is_none() && !NUMBER_PARTS.contains(&letters) {
            return false;
        }
        let number = match typed {
            "" => numeral.map_or("", |(_, digits)| digits),
            typed => typed,
        };
        if number.is_empty() {
            if i == 0 {
                return false;
            }
            continue;
        }
        if i == 0 && number.chars().count() > digits.chars().count() {
            return false;
        }
        // The zeros of "300" give way to what comes next.
        let said = match number.trim_end_matches('0') {
            "" => "0",
            said => said,
        };
        let Some(at) = left.find(said).filter(|&at| i > 0 || at == 0) else {
            return false;
        };
        left = &left[at + said.len()..];
    }
    true
}

/// The rest of what a number is said in: what each word puts after the digits
/// before it, or nothing for one that only parts them.
const SAID_WITH: [(&str, &str); 27] = [
    ("first", "1"),
    ("second", "2"),
    ("third", "3"),
    ("fourth", "4"),
    ("fifth", "5"),
    ("sixth", "6"),
    ("seventh", "7"),
    ("eighth", "8"),
    ("ninth", "9"),
    ("tenth", "10"),
    ("quarter", "25"),
    ("point", ""),
    ("minus", ""),
    ("plus", ""),
    ("times", ""),
    ("percent", ""),
    ("degrees", ""),
    ("dollar", ""),
    ("dollars", ""),
    ("cent", ""),
    ("cents", ""),
    ("euro", ""),
    ("euros", ""),
    ("pound", ""),
    ("pounds", ""),
    ("am", ""),
    ("pm", ""),
];

/// Those that stand in a number only between two of its words.
fn is_link(key: &str) -> bool {
    matches!(key, "and" | "a" | "an")
}

/// What an "and" goes on with: "20 dollars and 25 cents", "2 and a half".
fn is_part(key: &str) -> bool {
    matches!(key, "half" | "quarter" | "cent" | "cents")
}

/// What `key` says in digits, "" for a word that only parts them.
fn said_digits(key: &str) -> Option<&'static str> {
    let mut words = NUMERALS.iter().chain(&SAID_WITH);
    words
        .find(|(word, _)| *word == key)
        .map(|(_, digits)| *digits)
}

/// Whether `key` only parts a number or ends one: "point" or "dollars".
fn is_part_only(key: &str) -> bool {
    SAID_WITH.contains(&(key, ""))
}

/// Whether `words` have a sign or a word for one.
fn has_part(words: &[Word]) -> bool {
    let is_lettered = |key: &str| {
        let mut pairs = key.chars().zip(key.chars().skip(1));
        pairs.any(|(a, b)| a.is_numeric() && b.is_alphabetic())
    };
    let has = |word: &Word| word.signed || is_part_only(&word.key) || is_lettered(&word.key);
    words.iter().any(has)
}

/// Whether `key` begins a number, or goes on with one.
fn is_of_number(key: &str) -> bool {
    key.starts_with(char::is_numeric) || said_digits(key).is_some() || power_of(key).is_some()
}

/// For each of `list`, how many words of one number stand up to and with it, 0
/// for a word of none: 1 and 2 for "five hundred".
fn in_numbers(list: &[Word]) -> Vec<usize> {
    let mut out: Vec<usize> = Vec::with_capacity(list.len());
    let key = |at: usize| list.get(at).map_or("", |word| word.key.as_str());
    for (i, word) in list.iter().enumerate() {
        let before = match word.begins || word.run != 0 {
            true => 0,
            false => out.last().copied().unwrap_or_default(),
        };
        let is_in = word.run == 0
            && (is_of_number(&word.key)
                || before > 0 && is_link(&word.key) && {
                    let (last, next, later) = (key(i - 1), key(i + 1), key(i + 2));
                    // "Ten dollars and twenty five cents" is one amount.
                    let mut number = list[i + 1..]
                        .iter()
                        .take_while(|word| is_of_number(&word.key));
                    let is_halved =
                        is_part(next) || is_part(later) || number.any(|word| is_part(&word.key));
                    // "5 and 7 more" is two of them, "a hundred and 7" is one.
                    is_halved || power_of(last).is_some() && is_of_number(next)
                });
        out.push(if is_in { before + 1 } else { 0 });
    }
    out
}

/// More than anyone says, and little enough to count with.
const MOST_COUNTED: u128 = 1_000_000_000_000_000;

/// The digits `words` are written in, the same for a number however it is said:
/// "2025" for "$20.25" and "twenty dollars and 25 cents".
fn digits_of(words: &[Word]) -> String {
    /// The number so far: what is over, its last part, and how much can be added.
    #[derive(Default)]
    struct Number {
        whole: u128,
        part: u128,
        room: u128,
        typed: String,
    }
    let flush = |number: &mut Number, out: &mut String| {
        let Number {
            whole, part, typed, ..
        } = std::mem::take(number);
        if !typed.is_empty() {
            out.push_str(&typed);
        } else if whole + part > 0 {
            out.push_str(&(whole + part).to_string());
        }
    };
    let mut out = String::new();
    let mut number = Number::default();
    for word in words {
        let key = word.key.as_str();
        if number.whole + number.part > MOST_COUNTED {
            return String::new();
        }
        if key.starts_with(char::is_numeric) {
            let digits: String = word.amount.chars().filter(|c| c.is_numeric()).collect();
            let Ok(part) = digits.parse::<u128>() else {
                return String::new();
            };
            if number.whole == 0 || number.part > 0 || digits.len() > 3 {
                flush(&mut number, &mut out);
                number.typed = digits;
            }
            number.part = part;
            number.room = 0;
        } else if let Some(power) = power_of(key).filter(|&power| power > 0) {
            let times = 10u128.pow(power as u32);
            number.typed.clear();
            let part = number.part.max(1) * times;
            if power == 2 {
                (number.part, number.room) = (part, 100);
            } else {
                (number.whole, number.part, number.room) = (number.whole + part, 0, times);
            }
        } else if let Some(said) = said_digits(key).filter(|said| !said.is_empty()) {
            let is_fraction = matches!(key, "half" | "quarter");
            let value: u128 = said.parse().unwrap_or_default();
            if is_fraction || value >= number.room || value == 0 {
                flush(&mut number, &mut out);
                if value == 0 {
                    out.push('0');
                }
            }
            if is_fraction {
                out.push_str(said);
            } else {
                number.part += value;
            }
            number.room = if value >= 20 { 10 } else { 0 };
        } else if !is_link(key) {
            flush(&mut number, &mut out);
        }
    }
    flush(&mut number, &mut out);
    out
}

/// The most words one word is written as ("web site").
const MOST_JOINED: usize = 3;

impl Word {
    /// The most words a number in digits is said in, 0 for another word: "25"
    /// is "twenty five", "125" is "one hundred and twenty five".
    fn most_said_in(&self) -> usize {
        if !self.key.chars().all(char::is_numeric) {
            return 0;
        }
        let digits = self.key.chars().count();
        let most = if digits > 2 { 2 * digits - 1 } else { digits };
        // And the word that is its sign now: "twenty five percent".
        (most + usize::from(self.signed)).min(LONGEST_RUN - 1)
    }

    fn has_no_digit(&self) -> bool {
        self.run == 0 && !self.key.chars().any(char::is_numeric)
    }
}

/// "Thousand" as the languages with a "k" for it say it.
fn says_thousand(key: &str) -> bool {
    const WORDS: [&str; 18] = [
        "k",
        "grand",
        "thousand",
        "thousands",
        "tausend",
        "duizend",
        "tusen",
        "tusind",
        "mil",
        "mill",
        "mille",
        "mila",
        "mii",
        "mie",
        "tuhat",
        "tuhatta",
        "ezer",
        "bin",
    ];
    const STARTS: [&str; 5] = [
        "tis\u{ED}c",
        "tysi",
        "\u{442}\u{44B}\u{441}\u{44F}\u{447}",
        "\u{442}\u{438}\u{441}\u{44F}\u{447}",
        "\u{445}\u{438}\u{43B}\u{44F}\u{434}",
    ];
    WORDS.contains(&key) || STARTS.iter().any(|start| key.starts_with(start))
}

/// Whether `key` is a unit written with `letters`, or with others that start the
/// same: "5 kilometers" is "5K" as well as "5km", and "5 pounds" is "5lb".
fn is_unit_of(key: &str, letters: &str) -> bool {
    const KILO: [&str; 7] = [
        "km",
        "kil",
        "quil",
        "chil",
        "\u{43A}\u{43C}",
        "\u{43A}\u{456}\u{43B}",
        "\u{43A}\u{438}\u{43B}",
    ];
    let is_kilo = KILO.iter().any(|start| key.starts_with(start));
    if letters == "k" {
        return says_thousand(key) || is_kilo;
    }
    match letters.chars().next() {
        Some('k') if is_kilo => true,
        Some('l') if key.starts_with("pound") => true,
        Some('x') if key.starts_with("times") => true,
        first => first.is_some_and(|first| key.starts_with(first)),
    }
}

/// Whether `heard` is what there was of `whole` before all of it was said: "mil",
/// "miles" or "m" of "million".
fn sounds_begun(heard: &str, whole: &str) -> bool {
    match heard.char_indices().nth(1) {
        None => whole.starts_with(heard),
        Some(_) => {
            let start = heard
                .char_indices()
                .nth(3)
                .map_or(heard.len(), |(at, _)| at);
            heard.chars().count() > 2 && whole.starts_with(&heard[..start])
        }
    }
}

/// How many words apart `word` is from the number `old` and the unit said after
/// it, when it is both of them: "20%" for "20 percent", "5km" for "5 kilometers",
/// "17:00" for "5 pm".
fn with_unit(old: &Word, unit: &Word, word: &Word) -> Option<usize> {
    let digits = |key: &str| !key.is_empty() && key.chars().all(char::is_numeric);
    let number = NUMERALS.iter().find(|(word, _)| *word == old.key);
    let number = number.map_or(old.key.as_str(), |(_, digits)| digits);
    if !digits(number) || !unit.has_no_digit() || !word.key.starts_with(char::is_numeric) {
        return None;
    }
    if is_half(&unit.key) {
        return Some(1);
    }
    // "Miles" was the start of "million".
    if (word.scale.as_ref()).is_some_and(|scale| sounds_begun(&unit.key, scale)) {
        return Some(1);
    }
    if word.signed && !old.signed && digits(&word.key) {
        return Some(usize::from(number != word.key));
    }
    let rest = word.key.strip_prefix(number)?;
    // "5km", or "5.5km" once more was said.
    let letters = rest.trim_start_matches(char::is_numeric);
    if !letters.is_empty() {
        let is_it = letters.chars().all(char::is_alphabetic) && is_unit_of(&unit.key, letters);
        return is_it.then_some(usize::from(rest != letters));
    }
    let zeros = rest.len() % 3 != 1 && rest.chars().all(|c| c == '0');
    (zeros && !rest.is_empty()).then_some(1)
}

/// Whether `key` is among the first `count` of `list`: still there after a
/// number, it is no part of it.
fn is_next(list: &[Word], count: usize, key: &str) -> bool {
    list.iter().take(count).any(|word| word.key == key)
}

/// Whether `parts` written as one word are `whole`.
fn spells(parts: &[Word], whole: &str) -> bool {
    let rest = parts.iter().try_fold(whole, |rest, part| {
        rest.strip_prefix(part.key.as_str())
            .filter(|_| part.run == 0)
    });
    rest == Some("")
}

/// The words written short on to the one before them, with how they are then.
const SHORT: [(&str, &str); 10] = [
    ("am", "m"),
    ("are", "re"),
    ("is", "s"),
    ("has", "s"),
    ("us", "s"),
    ("will", "ll"),
    ("have", "ve"),
    ("would", "d"),
    ("had", "d"),
    ("not", "nt"),
];

/// The words that two are written as when they are run together.
const FUSED: [(&str, (&str, &str)); 5] = [
    ("cant", ("can", "not")),
    ("wont", ("will", "not")),
    ("gonna", ("going", "to")),
    ("wanna", ("want", "to")),
    ("gotta", ("got", "to")),
];

/// Whether `one` and `other` are `short` written as one: "I am" for "I'm", "going
/// to" for "gonna".
fn are_short_for(one: &Word, other: &Word, short: &Word) -> bool {
    let end = SHORT.iter().find(|(word, _)| *word == other.key);
    let is_short = end.is_some_and(|(_, end)| {
        (short.key.strip_suffix(end)).is_some_and(|start| !start.is_empty() && start == one.key)
    });
    is_short || FUSED.contains(&(&short.key, (&one.key, &other.key)))
}

/// Whether one of `said` is `key` with another word written on to it: "it's" or
/// "can't".
fn can_be_short(key: &str, said: &[Word]) -> bool {
    // "A" and "all" of "N B A all season" are two words.
    if key != "i" && key.chars().count() == 1 {
        return false;
    }
    said.iter().any(|word| {
        let end = word.key.strip_prefix(key).unwrap_or_default();
        end == "not"
            || SHORT.iter().any(|(_, short)| *short == end)
            || FUSED.contains(&(&word.key, (key, "not")))
    })
}

fn is_numeral(key: &str) -> bool {
    NUMERALS.iter().any(|(word, _)| *word == key)
}

/// Whether `is` can't be the last of `old` revised: any word but a time where
/// "pm" stood. The "am" of "I am" is no time's.
fn is_over(old: &[Word], is: Option<&Word>) -> bool {
    let [.., time, half] = old else {
        return false;
    };
    let time = time.key.as_str();
    is_half(&half.key)
        && (time.starts_with(char::is_numeric) || time == "oclock" || is_numeral(time))
        && is.is_some_and(|is| !is_half(&is.key) && !is.key.contains(char::is_numeric))
}

/// The most words [`likeness`] compares.
const LAST_WORDS: usize = 8;

/// How many characters apart the last `changed` words of `old` are from the end
/// of `new`, when more of them are the same than not. It settles which of two
/// cuts as many words away it is: "web sight" became "website", not "website
/// opens". A number in digits is like any other in its place: "5" went on as
/// "5.50".
fn likeness(old: &[Word], new: &[Word], changed: usize) -> Option<usize> {
    if let (1, Some(was), Some(is)) = (changed, old.last(), new.last()) {
        if was.key.starts_with(char::is_numeric) && is.key.starts_with(char::is_numeric) {
            // It is that place only when no word is missing: "24" isn't the
            // "2024" before.
            return Some(if new.len() < old.len() {
                2
            } else {
                usize::from(!is.key.starts_with(&was.key))
            });
        }
    }
    // The word before it, there still, is no other form of it: "cat" of "what
    // cat".
    let key = |list: &[Word], back: usize| {
        let at = list.len().checked_sub(back);
        at.map(|at| list[at].key.clone())
    };
    let is = key(new, 1);
    if new.len() < old.len() && is.is_some() && is != key(old, 1) && is == key(old, 2) {
        return None;
    }
    if is_over(old, new.last()) {
        return None;
    }
    let last = &old[old.len() - changed.min(LAST_WORDS).min(old.len())..];
    let last: Vec<char> = last.iter().flat_map(|word| word.key.chars()).collect();
    let mut end: Vec<char> = new
        .iter()
        .rev()
        .flat_map(|word| word.key.chars().rev())
        .take(2 * last.len())
        .collect();
    end.reverse();
    let mut row = vec![0; end.len() + 1];
    for a in &last {
        let mut corner = row[0];
        row[0] += 1;
        for (j, b) in end.iter().enumerate() {
            let least = (corner + usize::from(a != b))
                .min(row[j + 1] + 1)
                .min(row[j] + 1);
            corner = std::mem::replace(&mut row[j + 1], least);
        }
    }
    row.last().copied().filter(|apart| 2 * apart < last.len())
}

/// Where word `j` starts in `text`, its end when there are fewer.
fn start_at(words: &[Word], j: usize, text: &str) -> usize {
    words.get(j).map_or(text.len(), |word| word.start)
}

/// Whether `c` is a mark or a symbol, and not part of a letter as the vowel
/// signs of some scripts are.
fn is_mark(c: char) -> bool {
    static MARK: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"^[\p{P}\p{S}]").ok());
    if c.is_alphanumeric() || c.is_whitespace() {
        return false;
    }
    c.is_ascii()
        || is_sign(c)
        || MARK
            .as_ref()
            .is_some_and(|mark| mark.is_match(c.encode_utf8(&mut [0; 4])))
}

/// The marks `text` ends in, without the signs of a number there.
fn ending(text: &str) -> String {
    let marks: Vec<char> = text
        .trim_end()
        .chars()
        .rev()
        .take_while(|&c| is_mark(c))
        .collect();
    marks.into_iter().rev().filter(|&c| !is_sign(c)).collect()
}

/// Whether a mark ends a sentence or a part of one right before the word at `at`.
fn begins_clause(text: &str, at: usize) -> bool {
    let before = text[..at].trim_end();
    let closers = |c: char| matches!(c, '"' | '\'' | ')' | ']' | '\u{2019}' | '\u{201D}');
    before.len() < at && before.trim_end_matches(closers).ends_with(is_guessed)
}

/// How unlikely the last of `now` is to be the last of `old` revised, for as many
/// words away: another word in its place is, "right" for "write". A script
/// written without spaces has no such places. A word that a mark stands before
/// now is new speech where none did, and so is any but a time where "pm" stood.
fn place_of(old: &[Word], now: &[Word], distance: usize) -> u8 {
    // "20 degrees" is still there before it is "20\u{B0}".
    if distance == 0 {
        let key = |list: &[Word]| list.last().map(|word| word.key.clone());
        return u8::from(now.len() != old.len() && key(now) != key(old));
    }
    if is_over(old, now.last()) {
        return 2;
    }
    if let (Some(was), Some(is)) = (old.last(), now.last()) {
        if is.run == 0 && was.key != is.key && is.begins && !was.begins {
            return 2;
        }
    }
    let in_run = now.last().is_some_and(|word| word.run > 0);
    u8::from(!in_run && now.len() != old.len())
}

/// Whether `text` ends in "p.m" with no point after it.
fn ends_in_dotted_half(text: &str) -> bool {
    static HALF: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r"(?i)(?:^|[^\p{L}\p{M}])[ap]\.m$").ok());
    HALF.as_ref().is_some_and(|half| half.is_match(text))
}

/// What stands after the last word of `text`, a dash after a space included.
fn after_words(text: &str) -> &str {
    let text = text.trim_end();
    let marks = text
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_mark(*c) || c.is_whitespace())
        .last()
        .map_or(text.len(), |(at, _)| at);
    // The last point of "5 p.m." is not among them.
    match text[marks..].strip_prefix('.') {
        Some(rest) if ends_in_dotted_half(&text[..marks]) => rest,
        _ => &text[marks..],
    }
}

fn is_currency(c: char) -> bool {
    matches!(
        c,
        '$' | '\u{A2}'..='\u{A5}'
            | '\u{58F}'
            | '\u{60B}'
            | '\u{9F2}'
            | '\u{9F3}'
            | '\u{E3F}'
            | '\u{17DB}'
            | '\u{20A0}'..='\u{20CF}'
            | '\u{FDFC}'
            | '\u{FE69}'
            | '\u{FF04}'
            | '\u{FFE0}'
            | '\u{FFE1}'
            | '\u{FFE5}'
            | '\u{FFE6}'
    )
}

/// Whether `c` says something by itself, as "$" and "%" do.
fn is_symbol(c: char) -> bool {
    is_sign(c) || matches!(c, '+' | '#' | '@' | '&' | '=' | '/' | '*' | '_')
}

/// Whether both have the same words and the same symbols.
fn says_the_same(a: &str, b: &str) -> bool {
    let symbols = |text: &str| text.chars().filter(|&c| is_symbol(c)).collect::<String>();
    build_match_key(a) == build_match_key(b) && symbols(a) == symbols(b)
}

/// How many words around the likeliest cut are tried as the preview shows them:
/// more than a dictionary entry adds or takes away.
const REACH: usize = 12;

/// The most words after a cut that are compared to find it.
const AHEAD: usize = 6;

/// Byte offset in `heard`, the words as the model gave them, where the speech
/// beyond `base` begins. The preview is those words too, or, with a model that
/// can't stream, what `shown` makes of them. The cut is where either comes
/// closest to `base`, ending in the same marks ("yes comma" is shown as "yes,").
/// Words that differ were revised since, so the last of several is taken. A
/// number said in words here and in digits there is found by `counted`, which
/// writes both in digits. `rest` is what `base` went on with, where it is only the
/// beginning of a text: that comes next.
pub fn cut(
    base: &str,
    heard: &str,
    rest: &str,
    shown: impl Fn(&str) -> String,
    counted: impl Fn(&str) -> String,
) -> usize {
    // "5 plus" is "5 +" now: the symbol is not new speech.
    let list = cut_words(&folded(base));
    if has_symbol(heard) {
        for count in names(&list) {
            let begun = &base[..list[list.len() - count].start];
            let at = cut_after(begun, heard, rest, &shown, &counted);
            if names_symbol(base, &list, count, heard.split_at(at)) {
                return at;
            }
        }
    }
    cut_after(base, heard, rest, &shown, &counted)
}

/// The most words the name of a symbol has: "greater than sign".
const MOST_IN_NAME: usize = 3;

/// How many of the last words of `list` can be the name of a symbol.
fn names(list: &[Word]) -> RangeInclusive<usize> {
    let is_divided = matches!(list, [.., a, b] if a.key == "divided" && b.key == "by");
    1 + usize::from(is_divided)..=list.len().min(MOST_IN_NAME)
}

/// Whether the last `count` words of `base`, which are `list`, are the name of
/// the symbol that the text before a cut ends in, and are not there now.
fn names_symbol(base: &str, list: &[Word], count: usize, (until, next): (&str, &str)) -> bool {
    let until = until.trim_end().trim_end_matches(is_guessed);
    let last = list.last().map_or("", |word| &word.key);
    if count == *names(list).start() && !symbols_of(last).is_empty() {
        return is_symbol_of(last, after_words(until));
    }
    let begun = &base[..list[list.len() - count].start];
    if !stands_apart(until) || stands_apart(begun) {
        return false;
    }
    let after = cut_words(&folded(next));
    let before = list.len().checked_sub(count + 1).map(|at| &list[at].key);
    before == cut_words(&folded(until)).last().map(|word| &word.key)
        && after.first().is_none_or(|word| word.key != last)
        && is_name_of(&list[list.len() - count..], until)
}

/// Whether `name` is what the symbol `until` ends in is called (mirrors
/// `isNameOf` in overlayEdit.ts).
fn is_name_of(name: &[Word], until: &str) -> bool {
    let Some(mark) = until.trim_end().chars().next_back() else {
        return false;
    };
    let names: &[&str] = match mark {
        '&' => &["ampersand", "ampas and"],
        '*' => &["asterisk", "asterix"],
        '+' => &["plus sign"],
        '-' | '\u{2013}' | '\u{2014}' => &["dash", "hyphen", "minus sign"],
        '=' => &["equals sign", "equal sign", "equal to", "is equal to"],
        '>' => &["greater than sign", "greater than", "is greater than"],
        '<' => &["less than sign", "less than", "is less than"],
        '|' => &["vertical bar"],
        '/' => &["slash", "forward slash"],
        '@' => &["at sign", "at symbol"],
        // One of the person's own marks: "\u{2665}" for "fancy heart". The sign of
        // an amount stands where it wants: "20 \u{20AC} at the" for "\u{20AC}20 at
        // the".
        _ => {
            static OWN: LazyLock<Option<Regex>> =
                LazyLock::new(|| Regex::new(r"^[\p{S}--\p{Sc}]$").ok());
            let is_own =
                (OWN.as_ref()).is_some_and(|own| own.is_match(mark.encode_utf8(&mut [0; 4])));
            return is_own && !name.iter().any(|word| is_of_number(&word.key));
        }
    };
    let said: Vec<&str> = name.iter().map(|word| word.key.as_str()).collect();
    names.contains(&&*said.join(" "))
}

/// Whether `text` has a symbol, or a mark with a space on either side.
fn has_symbol(text: &str) -> bool {
    let mut words = text.split_whitespace();
    text.contains(is_symbol) || words.any(|word| word.chars().all(is_mark))
}

/// Whether `text` ends in a symbol after a space: "bread & " and "red | ".
fn stands_apart(text: &str) -> bool {
    static APART: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::new(r#"[^\s\p{P}\p{S}]\s+[[\p{P}\p{S}]--[.,!?;:\x{2026}"'\x{2018}-\x{201F}]]\s*$"#)
            .ok()
    });
    APART.as_ref().is_some_and(|apart| apart.is_match(text))
}

fn cut_after(
    base: &str,
    heard: &str,
    rest: &str,
    shown: &dyn Fn(&str) -> String,
    counted: &dyn Fn(&str) -> String,
) -> usize {
    let (base, counted_base) = (&*folded(base), folded(&counted(base)));
    let shown = |text: &str| folded(&shown(text));
    let counted = |text: &str| folded(&counted(text));
    let new = cut_words(&folded(heard));
    let until = |j: usize| &heard[..start_at(&new, j, heard)];
    let is_numeral =
        |word: Option<&Word>| word.is_some_and(|word| word.key.starts_with(char::is_numeric));
    let rank = |distance: usize,
                ahead: usize,
                marks: bool,
                next: Option<&Word>,
                old: &[Word],
                now: &[Word],
                j: usize| {
        let later = if distance == 0 { j } else { new.len() - j };
        let like = likeness(old, now, distance).unwrap_or(usize::MAX);
        let place = place_of(old, now, distance);
        let in_run = now.last().is_some_and(|word| word.run > 0);
        let marks = marks && (distance == 0 || !in_run);
        // The number the text ended in is the one there now, not new speech.
        let leaves = is_numeral(old.last()) && !is_numeral(now.last()) && is_numeral(next);
        let total = distance.saturating_add(ahead);
        // All that was said on one side of the cut is there still: a word on
        // the other side is a new one.
        let lost = match (distance, ahead) {
            (_, 0) => 0,
            (0, _) => 1,
            _ => 2,
        };
        (total, lost, ahead, leaves, like, place, marks, later, j)
    };
    let old = cut_words(base);
    let row = distances(&old, &new);
    let least = row.iter().min().copied().unwrap_or_default();
    let ahead = |j: usize, distance: usize, rest: &[Word], write: &dyn Fn(&str) -> String| {
        if rest.is_empty() {
            return 0;
        }
        if distance > least + rest.len() {
            return usize::MAX;
        }
        let end = start_at(&new, j + 2 * AHEAD + LONGEST_RUN, heard);
        let next = cut_words(&write(&heard[start_at(&new, j, heard)..end]));
        let apart = distances(rest, &next).into_iter().min();
        apart.unwrap_or_default()
    };
    let ahead_of = |rest: &str| {
        let mut words = cut_words(rest);
        words.truncate(AHEAD);
        words
    };
    let next_words = ahead_of(&folded(rest));
    let nexts: Vec<usize> = (row.iter().enumerate())
        .map(|(j, &distance)| ahead(j, distance, &next_words, &|text| folded(text)))
        .collect();
    let totals = row.iter().zip(&nexts).map(|(a, b)| a.saturating_add(*b));
    let totals: Vec<usize> = totals.collect();
    let nearest = totals.iter().min().copied().unwrap_or_default();
    let plain = row
        .iter()
        .enumerate()
        .filter(|(j, _)| totals[*j] == nearest)
        .map(|(j, &distance)| {
            let marks = ending(&folded(until(j))) != ending(base);
            rank(distance, nexts[j], marks, new.get(j), &old, &new[..j], j)
        })
        // "5 dollars" for "$5", not "5".
        .min_by_key(|&(total, lost, ahead, leaves, like, place, marks, _, j)| {
            let later = new.len() - j;
            (total, lost, ahead, leaves, like, place, marks, later)
        })
        .unwrap_or_default();
    // "5pm" is "5:30 pm" now, or "5" is: the half of the day is the number's. So
    // is the unit that was written on to it: "5km" is "5.5 km".
    let end = |j: usize| {
        let digits = |key: &str| !key.is_empty() && key.chars().all(char::is_numeric);
        let key = |list: &[Word], at: usize| list.get(at).map_or("".into(), |w| w.key.clone());
        let was = key(&old, old.len().wrapping_sub(1));
        let unit = key(&new, j);
        let is_unit = digits(&key(&new, j.wrapping_sub(1)))
            && (is_unit_short(&was, &unit)
                || is_half(&unit) && (is_half(&was) || digits(&was))
                || unit.chars().all(char::is_alphabetic)
                    && !unit.is_empty()
                    && was.strip_suffix(&*unit).is_some_and(digits)
                || is_half(&unit)
                    && ["am", "pm"]
                        .iter()
                        .any(|half| was.strip_suffix(half).is_some_and(digits)));
        // "Salt &" is "salt and" now: the word is not new.
        let is_word = j > 0 && stands_apart(base) && is_symbol_of(&unit, after_words(base));
        start_at(&new, j + usize::from(is_unit || is_word), heard)
    };
    if (plain.0, plain.6) == (0, false) {
        return end(plain.8);
    }
    let near = |middle: usize| middle.saturating_sub(REACH)..=(middle + REACH).min(new.len());
    let closest = |base: &str, rest: &str, write: &dyn Fn(&str) -> String| {
        let old = cut_words(base);
        let next_words = ahead_of(rest);
        let near = near(plain.8);
        // With the one after them, for the word that comes next.
        let texts: Vec<String> = (*near.start()..=near.end() + 1)
            .map(|j| write(until(j)))
            .collect();
        near.zip(texts.windows(2))
            .map(|(j, texts)| {
                let text = &texts[0];
                let new = cut_words(text);
                let next = cut_words(&texts[1]);
                let distance = distances(&old, &new).last().copied();
                let distance = distance.unwrap_or(old.len());
                let ahead = ahead(j, row[j].min(distance), &next_words, write);
                let marks = ending(text) != ending(base);
                rank(distance, ahead, marks, next.last(), &old, &new, j)
            })
            .min()
    };
    let shown_best = closest(base, &folded(rest), &shown);
    let mut best = shown_best.map_or(plain, |other| other.min(plain));
    if best.0 > 0 {
        let numbers = closest(&counted_base, &counted(rest), &counted);
        best = numbers.map_or(best, |other| other.min(best));
    }
    end(best.8)
}

fn is_half(key: &str) -> bool {
    matches!(key, "am" | "pm")
}

/// The final transcription cut where the text the user edited ended, as the
/// text rules write it.
pub struct EditSplit {
    /// The text before the edit, as far as it is compared.
    pub base: String,
    /// All of it.
    pub whole: String,
    /// What the edited text covered, by itself.
    pub before: String,
    /// The marks the edited text ended in before the edit, written the same way.
    pub seen: String,
    /// The number the edited text ended in before the edit and what it is now,
    /// from [`number_went_on`].
    pub number: Option<(String, String)>,
    /// The same with the unit said after it, from [`number_with_unit`].
    pub with_unit: Option<(String, String)>,
    /// The speech after it, by itself.
    pub after: String,
    /// What stands between the two.
    pub gap: String,
    /// The words the edit left alone, which come next, as it has them.
    pub rest: String,
}

impl EditSplit {
    /// `text` cut by [`cut`] as it is, with no rules to apply.
    pub fn plain(base: &str, text: &str, rest: &str) -> Self {
        let text = &*with_sums(text, &[base, rest].concat());
        let at = cut(base, text, rest, str::to_string, str::to_string);
        Self {
            base: base.to_string(),
            whole: text.to_string(),
            before: two_numbers(&text[..at], base),
            with_unit: number_with_unit(base, &text[..at]),
            seen: marks_after(base),
            number: number_went_on(base, &text[..at], &text[..at], str::to_string),
            after: text[at..].to_string(),
            gap: gap_after(&text[..at]),
            rest: rest.to_string(),
        }
    }
}

/// The marks `written` ends in, for [`EditSplit::seen`].
pub fn marks_after(written: &str) -> String {
    unfolded(after_words(&folded(written)))
}

/// Where the currency sign with a space after it starts that the amount at `at`
/// has before it ("\u{20AC} 500"), its minus included, or `at`.
fn sign_before(text: &str, at: usize) -> usize {
    let amount = text[at..].trim_start_matches(|c: char| is_minus(c) || matches!(c, '.' | ','));
    let before = &text[..at];
    let sign = before.trim_end_matches(|c: char| c.is_whitespace() && c != '\n');
    if sign.len() == at || !amount.starts_with(char::is_numeric) {
        return at;
    }
    let Some(rest) = sign.strip_suffix(is_currency) else {
        return at;
    };
    let rest = &rest[..country_at(rest).unwrap_or(rest.len())];
    let rest = rest.strip_suffix(is_minus).unwrap_or(rest);
    // "500 \u{20AC} 20 times", where it is the first one's.
    if rest.ends_with(|c: char| c.is_alphabetic() && !is_unspaced(c) || is_currency(c))
        || rest.trim_end().ends_with(char::is_numeric)
    {
        return at;
    }
    rest.len()
}

/// The last `count` words of `text`, with a symbol on either side ("$20",
/// "20%", "\u{20AC} 20") and the minus or the leading point of a number (".5",
/// ",5"), but without the other marks around them.
fn last_words(text: &str, count: usize) -> Option<&str> {
    let all = words(text);
    let first = all.get(all.len().checked_sub(count)?)?;
    let other = |c: char| is_mark(c) && !is_symbol(c);
    let from = &text[first.start..];
    let bare = from.trim_start_matches(other);
    let marks = &from[..from.len() - bare.len()];
    let point = usize::from(
        ['.', ',']
            .iter()
            .any(|&point| marks.ends_with(point) && marks.matches(point).count() == 1)
            && bare.starts_with(|c: char| c.is_ascii_digit()),
    );
    let minus = marks[..marks.len() - point]
        .chars()
        .next_back()
        .filter(|&c| is_minus(c) && marks.matches(is_minus).count() == 1)
        .filter(|_| {
            let sign = bare.find(is_currency).unwrap_or(0);
            bare.starts_with(|c: char| c.is_numeric() || is_symbol(c))
                || COUNTRIES.contains(&&bare[..sign])
        })
        .map_or(0, char::len_utf8);
    let at = sign_before(text, first.start + marks.len() - point - minus);
    let plain_end = |c: char| other(c) || c.is_whitespace();
    let mut said = text[at..].trim_end_matches(plain_end);
    // "5 +" is a number with the start of what it is added to.
    loop {
        let rest = said.trim_end_matches(|c: char| is_mark(c) && !is_sign(c));
        if rest.len() == said.len() || !rest.ends_with(char::is_whitespace) {
            let bare = said.trim_end_matches(plain_end);
            let point = text[at + bare.len()..].starts_with('.') && ends_in_dotted_half(bare);
            return Some(&text[at..at + bare.len() + usize::from(point)]);
        }
        said = rest.trim_end();
    }
}

fn is_minus(c: char) -> bool {
    matches!(c, '-' | '\u{2212}')
}

/// How many words the number `text` ends in is written as: two for "3:30 PM"
/// and for "12 500", 0 when it ends in no number.
fn number_words(text: &str) -> usize {
    let all = words(text);
    let is_number = |word: &Word| word.key.starts_with(char::is_numeric);
    let digits = |text: &str| text.chars().take_while(char::is_ascii_digit).count();
    match all.as_slice() {
        [.., time, half] if is_number(time) && is_half(&half.key) => 2,
        [.., last] if is_number(last) => {
            let mut count = 1;
            let mut at = last.start;
            // Three digits after a space can be the thousands' next group.
            while digits(&text[at..]) == 3 && count < all.len() {
                let before = &all[all.len() - 1 - count];
                let mut group = text[before.start..at].chars();
                let spaced = group.next_back().is_some_and(char::is_whitespace);
                let group = group.as_str().trim_start_matches(is_mark);
                if !spaced || digits(group) != group.len() || !(1..=3).contains(&group.len()) {
                    break;
                }
                count += 1;
                at = before.start;
            }
            count
        }
        _ => 0,
    }
}

/// Whether the words around the cut can be of one spoken number: "a hundred and"
/// and "twenty".
pub fn is_inside_number(before: &str, after: &str) -> bool {
    let is_part = |word: Option<&str>| {
        word.map(str::to_lowercase).is_some_and(|word| {
            NUMBER_PARTS.contains(&word.as_str()) || NUMERALS.iter().any(|(own, _)| *own == word)
        })
    };
    is_part(before.split_whitespace().next_back()) && is_part(after.split_whitespace().next())
}

/// How many words `text` has, with "2 million" as one.
pub fn word_count(text: &str) -> usize {
    words(&folded(text)).len()
}

/// Whether `text` ends in a number, "2 million" and "$5" too.
pub fn ends_in_number(text: &str) -> bool {
    number_words(&folded(text)) > 0
}

/// The number `text` ends in, what was written on to it included ("3pm",
/// "3:30 PM", "21st").
fn last_number(text: &str) -> Option<&str> {
    match number_words(text) {
        0 => None,
        count => last_words(text, count),
    }
}

/// A number as compared: its letters and digits, and the marks that tell "2.5"
/// and "3:30" from "25" and "330". Those between thousands ("2,500") don't
/// count.
fn figure(number: &str) -> String {
    let chars: Vec<char> = number.chars().collect();
    let digits_at = |at: usize| chars[at..].iter().take_while(|c| c.is_numeric()).count();
    let mut out = String::new();
    for (i, &c) in chars.iter().enumerate() {
        if c.is_alphanumeric() {
            out.extend(c.to_lowercase());
        } else if matches!(c, '.' | ',')
            && digits_at(i + 1) > 0
            && (i == 0 || !chars[i - 1].is_numeric())
        {
            out.extend(['0', c]);
        } else if is_mark(c) && i > 0 && chars[i - 1].is_numeric() {
            let after = digits_at(i + 1);
            if after > 0 && !(after == 3 && matches!(c, ',' | '\'' | '\u{2019}')) {
                out.push(c);
            }
        }
    }
    out
}

/// The words `base` ends in that `before`, the same speech, has in digits: as
/// few as the word before them allows.
fn said_as<'a>(base: &'a str, before: &str) -> Option<&'a str> {
    let (old, new) = (words(base), words(before));
    let key_before_last = |list: &[Word], count: usize| {
        let at = list.len().checked_sub(count + 1);
        at.map(|at| list[at].key.clone())
    };
    let wanted = key_before_last(&new, number_words(before));
    (1..=old.len().min(LONGEST_RUN - 1))
        .take_while(|&count| old[old.len() - count].has_no_digit())
        .find(|&count| key_before_last(&old, count) == wanted)
        .and_then(|count| last_words(base, count))
}

/// The words `base` ends in that are the number `now`, put down in parts: "2
/// million 300" for "2,300,000".
fn in_parts<'a>(base: &'a str, now: &str) -> Option<&'a str> {
    let (old, now) = (words(base), words(now));
    let number = now.first()?;
    let count = (2..=MOST_PARTS.min(old.len()))
        .rev()
        .find(|&count| are_parts_of(&old[old.len() - count..], number))?;
    last_words(base, count).filter(|said| is_in_parts(said))
}

/// Whether the number `said` is put down in parts. "3:30 PM" and "12 500" aren't,
/// and neither is one in words.
fn is_in_parts(said: &str) -> bool {
    said.contains(char::is_numeric) && words(said).len() > number_words(said).max(1)
}

/// The number and the unit said after it that `base` ends in, where more was said
/// on to them and `before` has both in one, and that: "5 dollars" is "$5.25" now,
/// and "5 miles" is "5.5mi".
pub fn number_with_unit(base: &str, before: &str) -> Option<(String, String)> {
    let base = &*folded(base);
    let before = &*said_apart(&folded(before), base);
    let (old, now) = (words(base), words(before));
    let ([.., number, unit], Some(word)) = (&*old, now.last()) else {
        return None;
    };
    let rest = word.key.strip_prefix(number.key.as_str())?;
    if is_half(&unit.key) || !rest.starts_with(char::is_numeric) {
        return None;
    }
    with_unit(number, unit, word)?;
    Some((
        unfolded(last_words(base, 2)?),
        unfolded(last_number(before)?),
    ))
}

/// `text` with more space between the numbers it ends in, where `base` has them
/// as two: "12 500" is no 12,500 in "District 12 500" after "District 12 5".
pub fn two_numbers(text: &str, base: &str) -> String {
    unfolded(&said_apart(&folded(text), &folded(base)))
}

fn said_apart(text: &str, base: &str) -> String {
    let (now, old) = (words(text), words(base));
    let key = |list: &[Word]| list.len().checked_sub(2).map(|at| list[at].key.clone());
    match now.last() {
        Some(last)
            if number_words(text) > 1
                && last.key.starts_with(char::is_numeric)
                && number_words(base) == 1
                && old.len() == now.len()
                && key(&old) == key(&now) =>
        {
            format!("{} {}", &text[..last.start], &text[last.start..])
        }
        _ => text.to_string(),
    }
}

/// `text` with the unit it ends in written on to its number where the one `then`
/// has is: "5.5km" for "5.5 km", after "5km".
fn with_unit_on(text: &str, then: Option<&str>) -> String {
    let glued = || {
        let then = then?;
        let unit = &then[then.trim_end_matches(char::is_alphabetic).len()..];
        let is_on = then[..then.len() - unit.len()].ends_with(char::is_numeric);
        if unit.is_empty() || !is_on || is_half_of_day(unit) {
            return None;
        }
        let end = text.trim_end_matches(|c: char| c.is_whitespace() || is_mark(c) && !is_symbol(c));
        let at = end.len().checked_sub(unit.len())?;
        let (number, own) = (end.get(..at)?, end.get(at..)?);
        let bare = number.trim_end();
        let is_it = own.to_lowercase() == unit.to_lowercase();
        (is_it && bare.len() < number.len() && bare.ends_with(char::is_numeric))
            .then(|| format!("{bare}{unit}{}", &text[end.len()..]))
    };
    glued().unwrap_or_else(|| text.to_string())
}

/// The number `base` ends in and what the same speech in the final decode has
/// instead: `heard` as the model gave it, `written` as the text rules write it.
/// A number can go on after the edit began: "20" is "$20" once "dollars" was
/// said, and "25" once "five" was. One in words is told by `counted`, which
/// writes them in digits, and stays when it is the same number.
pub fn number_went_on(
    base: &str,
    heard: &str,
    written: &str,
    counted: impl Fn(&str) -> String,
) -> Option<(String, String)> {
    let (base, heard) = (&*folded(base), &*folded(heard));
    let counted = |text: &str| folded(&counted(&unfolded(text)));
    let (then, now) = went_on_from(base, heard, &folded(written), counted)?;
    Some((unfolded(&then), unfolded(&now)))
}

fn went_on_from(
    base: &str,
    heard: &str,
    written: &str,
    counted: impl Fn(&str) -> String,
) -> Option<(String, String)> {
    let unit_on = |text: &str| with_unit_on(&said_apart(text, base), last_number(base));
    let (heard, written) = (&*unit_on(heard), &*unit_on(written));
    let now = match last_number(written) {
        Some(now) => now.to_string(),
        None => last_number(&counted(heard))?.to_string(),
    };
    if let Some(then) = in_parts(base, &now) {
        return Some((then.to_string(), now));
    }
    if let Some(then) = last_number(base) {
        return (then != now).then(|| (then.to_string(), now));
    }
    last_number(heard)?;
    let then = said_as(base, heard)?;
    let count = counted(then);
    // "20kg" is more than "twenty", as "$20" is.
    let more = |c: char| (is_symbol(c) || is_minus(c)) && !count.contains(c);
    let another = figure(&now) != figure(&count) || now.chars().any(more);
    // The same number says its unit another way: "20%" for "twenty percent".
    let now = match another {
        true => now,
        false if says_unit(then, &now) => then.to_string(),
        false => return None,
    };
    // The "half an" of "half an hour" has no digits, but is a number too.
    let is_half = |word: &Word| matches!(&*word.key, "half" | "quarter");
    let is_number = count.contains(char::is_numeric) || cut_words(then).iter().any(is_half);
    is_number.then(|| (then.to_string(), now))
}

/// Whether `then`, a number in words, has the word that is its sign now: the
/// "dollars" of "twenty five dollars". An edit of it did away with that.
fn says_unit(then: &str, now: &str) -> bool {
    // A number that ends in one of its own words.
    static NUMBER: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?i)(?:^|[\s-])(?:zero|one|two|three|four|five|six|seven|eight|nine|ten|eleven",
            r"|twelve|(?:thir|four|fif|six|seven|eigh|nine)teen",
            r"|(?:twen|thir|for|fif|six|seven|eigh|nine)ty",
            r"|(?:hundred|thousand|(?:m|b|tr)illion)s?)$",
        ))
        .ok()
    });
    let is_number = NUMBER.as_ref().is_some_and(|number| number.is_match(then));
    if then.contains(char::is_numeric) || !now.contains(is_sign) || is_number {
        return false;
    }
    let digits = plain(parts_of(now).amount);
    let length = digits.chars().count();
    let said = digits.chars().filter(|&c| c != '0').count();
    let most = match length < 3 {
        true if said < 2 || digits.starts_with('1') => 1,
        true => said * 2 - 2,
        false => said * 2,
    };
    words(then).len() > most
}

/// Whether `c` belongs to the number beside it: "$20", "20%", "20\u{B0}".
fn is_sign(c: char) -> bool {
    is_currency(c) || UNITS.contains(c)
}

/// `number` after the signs before it, a country's letters and what `skips`
/// included.
fn after_signs(number: &str, skips: impl Fn(char) -> bool) -> &str {
    let mut bare = number;
    loop {
        let rest = bare.trim_start_matches(|c: char| is_sign(c) || skips(c));
        let end = rest.find(is_sign).unwrap_or(0);
        if !COUNTRIES.contains(&&rest[..end]) {
            return rest;
        }
        bare = &rest[end..];
    }
}

/// The number in "$500", "-$500", "500 \u{20AC}" or "20%".
fn without_sign(number: &str) -> String {
    let bare = number.trim_start_matches(is_minus);
    let minus = &number[..number.len() - bare.len()];
    let bare = after_signs(bare, char::is_whitespace);
    let bare = bare.trim_end_matches(|c: char| is_sign(c) || c.is_whitespace());
    format!("{minus}{bare}")
}

/// What the number `said` is worth, a sign aside: "2000000" for "2 million" and
/// "$2M", "5.5" for "5.50", "5" for "5:00". `None` for one with a unit.
fn amount_of(said: &str) -> Option<String> {
    if !said.contains(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let other = |c: char| is_mark(c) && !is_symbol(c);
    let parts = parts_of(
        said.trim_start_matches(other)
            .trim_end_matches(|c: char| other(c) || c.is_whitespace()),
    );
    let half = is_half_of_day(parts.letters);
    let is_plain = half || parts.letters.is_empty() || scale_of(parts.letters) > 0;
    if !is_plain || !parts.attached.is_empty() {
        return None;
    }
    let worth = worth_of(parts.amount, parts.letters)?;
    let mut rest = worth.cents();
    while worth.is_time() && rest.ends_with(":00") {
        rest = &rest[..rest.len() - 3];
    }
    let point = match rest.is_empty() || rest.starts_with(':') {
        true => "",
        false => ".",
    };
    let letters = match half {
        true => parts
            .letters
            .to_lowercase()
            .replace(|c: char| !c.is_alphabetic(), ""),
        false => String::new(),
    };
    Some(format!("{}{point}{rest}{letters}", worth.whole))
}

/// Whether both are the same number, a sign aside: "2 million" is "2,000,000",
/// and "5.50" isn't "550".
fn is_same_number(one: &str, other: &str) -> bool {
    one == other
        || without_sign(one) == without_sign(other)
        || amount_of(one).is_some_and(|amount| Some(amount) == amount_of(other))
            && parts_of(one).minus == parts_of(other).minus
}

/// A number in a text: how many words are ahead of it and the last of them.
struct Place<'a> {
    index: usize,
    word_before: Option<String>,
    said: &'a str,
}

/// Every place `text` has the number `then`, whatever its sign. "500" is in neither "1 500" nor "500 000", and "3" isn't in
/// "3 PM". One in words is found only at the end, since it can go on
/// ("twenty five").
fn places_of<'a>(text: &'a str, then: &str) -> Vec<Place<'a>> {
    let (all, wanted) = (words(text), words(then));
    let count = wanted.len();
    let up_to = |k: usize| &text[..all.get(k).map_or(text.len(), |word| word.start)];
    let first = if then.contains(char::is_numeric) {
        count
    } else {
        all.len().max(count)
    };
    (first..=all.len())
        .filter(|&k| {
            let said = &all[k - count..k];
            said.iter().zip(&wanted).all(|(a, b)| a.amount == b.amount)
        })
        .filter(|&k| number_words(up_to(k)) <= count)
        .filter(|&k| k == all.len() || number_words(up_to(k + 1)) <= count)
        .filter_map(|k| {
            let said = last_words(up_to(k), count)?;
            let word_before = (k - count).checked_sub(1).map(|at| all[at].key.clone());
            is_same_number(said, then).then_some(Place {
                index: k - count,
                word_before,
                said,
            })
        })
        .collect()
}

/// Where `edited` still has `then`, the number it began at the end of. That is
/// the last one after the same word as in `before`, the same speech, when there
/// is one more of those than were said earlier; else the one that stands where
/// the number stood; else the last one, when there is one more of them.
fn kept_number<'a>(
    edited: &'a str,
    then: &str,
    before: &str,
    with_its_unit: bool,
) -> Option<&'a str> {
    let places = places_of(edited, then);
    let all = words(before);
    let number_at = all.len() - number_words(before);
    let word_before = number_at.checked_sub(1).map(|at| &all[at].key);
    let old = words(before).into_iter().take(number_at);
    let old: Vec<Word> = old.chain(words(then)).collect();
    let stood = certain_place(&old, number_at, &words(edited));
    let there = places.iter().find(|place| Some(place.index) == stood);
    // An earlier "5 dollars" is "$5" in `before`, so only the place tells.
    if with_its_unit {
        return there.map(|place| place.said);
    }
    let earlier = all.get(number_at).map_or(before, |n| &before[..n.start]);
    let earlier = places_of(earlier, then);
    let after_same = |place: &&Place| place.word_before.as_ref() == word_before;
    if places.iter().filter(after_same).count() > earlier.iter().filter(after_same).count() {
        return places.iter().rfind(after_same).map(|place| place.said);
    }
    let more = places.len() > earlier.len() || !then.contains(char::is_numeric);
    there
        .or_else(|| places.last().filter(|_| more))
        .map(|place| place.said)
}

/// A number as its parts: "-$20.5k", "3:30 PM", "20 %OFF".
#[derive(Clone)]
struct NumberParts<'a> {
    minus: String,
    before: String,
    amount: &'a str,
    letters: &'a str,
    after: &'a str,
    attached: &'a str,
}

impl NumberParts<'_> {
    fn without_letters(&self) -> Self {
        Self {
            letters: "",
            ..self.clone()
        }
    }
}

fn parts_of(number: &str) -> NumberParts<'_> {
    let bare = after_signs(number, |c| is_minus(c) || c.is_whitespace());
    let start = &number[..number.len() - bare.len()];
    // One in words has no digit: all of it up to a sign.
    let plain = bare
        .find(|c: char| c.is_alphabetic() || is_sign(c))
        .unwrap_or(bare.len());
    let digits = bare[..plain].trim_end_matches(|c: char| !c.is_numeric());
    let up_to_sign = |text: &str| {
        text[..text.find(is_sign).unwrap_or(text.len())]
            .trim_end()
            .len()
    };
    let amount = match digits.len() {
        0 => &bare[..up_to_sign(bare)],
        len => &bare[..len],
    };
    let rest = &bare[amount.len()..];
    let (letters, rest) = match rest.contains(is_sign) {
        true => rest.split_at(up_to_sign(rest)),
        false => (rest, ""),
    };
    let mut signs = rest;
    while let Some(left) = signs.trim_start().strip_prefix(is_sign) {
        signs = left;
    }
    let attached = signs;
    // "6% PM" has its "PM" as "6 PM" does.
    let (letters, attached) = match letters.is_empty() && is_half_of_day(attached) {
        true => (attached, ""),
        false => (letters, attached),
    };
    NumberParts {
        minus: start.chars().filter(|&c| is_minus(c)).collect(),
        before: start.chars().filter(|&c| !is_minus(c)).collect(),
        amount,
        letters,
        after: &rest[..rest.len() - signs.len()],
        attached,
    }
}

/// `amount` without the marks between its thousands: "5000.50" for "5,000.50".
fn plain(amount: &str) -> String {
    let is_group = |at: usize| {
        let mut digits = amount[at..].chars();
        digits.by_ref().take(3).filter(|c| c.is_numeric()).count() == 3
            && !amount[at..].chars().nth(3).is_some_and(char::is_numeric)
    };
    amount
        .char_indices()
        .filter(|&(at, c)| !(groups_thousands(c) && is_group(at + c.len_utf8())))
        .map(|(_, c)| c)
        .collect()
}

fn groups_thousands(c: char) -> bool {
    matches!(c, ',' | '\'' | '\u{2019}') || c.is_whitespace()
}

/// What `amount` has after `start`, the same digits however either marks its
/// thousands, or `None` where they are others.
fn after<'a>(start: &str, amount: &'a str) -> Option<&'a str> {
    let wanted = plain(start);
    amount
        .char_indices()
        .map(|(at, c)| at + c.len_utf8())
        .find(|&end| plain(&amount[..end]) == wanted)
        .map(|end| &amount[end..])
}

/// Whether `rest` starts with the zeros of "hundred": "00", or "00000".
fn is_hundred(rest: &str) -> bool {
    let digits = rest.chars().take_while(|c| c.is_numeric()).count();
    digits % 3 == 2 && rest.chars().take(digits).all(|c| c == '0')
}

/// What was said on to `then` in `now`: ".5", ":30", ",000", or the zeros of
/// "hundred" and "thousand". "20" is not the start of "205" or "2000".
fn said_on<'a>(then: &str, now: &'a str) -> Option<&'a str> {
    let rest = after(then, now)?;
    if rest.is_empty() || rest.starts_with(|c: char| parts_number(c) || c.is_whitespace()) {
        return Some(rest);
    }
    let digits = rest.chars().take_while(|c| c.is_numeric()).count();
    (digits % 3 == 0 || is_hundred(rest) && !then.ends_with('0')).then_some(rest)
}

/// What the letters after an amount multiply it by, as a power of ten: 3 for
/// the "k" of "5k" and "5k PM". "5m" is five meters.
fn scale_of(letters: &str) -> usize {
    let unit = letters
        .rfind(char::is_whitespace)
        .filter(|&at| is_half_of_day(&letters[at..]))
        .map_or(letters, |at| &letters[..at])
        .trim();
    if let Some(power) = unit.strip_prefix(HELD).and_then(power_of) {
        return power;
    }
    match unit.trim_start_matches(HELD) {
        "k" | "K" => 3,
        "M" | "mn" => 6,
        "B" | "bn" => 9,
        "T" | "tn" => 12,
        _ => 0,
    }
}

/// Whether both multiply an amount by the same: "k" and "K", "M" and "mn".
fn is_same_scale(one: &str, other: &str) -> bool {
    scale_of(one) > 0
        && scale_of(one) == scale_of(other)
        && ![one, other]
            .iter()
            .any(|letters| letters.trim().contains(char::is_whitespace))
}

/// An amount as what it is worth, whole, and the part after that as written:
/// 6500 for "6.5k", 5 and ".50" for "5.50", 5 and ":30" for "5:30".
struct Worth {
    whole: u64,
    part: String,
}

const MOST_DIGITS: usize = 15;

/// `None` for an amount that isn't a plain number: "3/4", "six".
fn worth_of(amount: &str, letters: &str) -> Option<Worth> {
    let amount = plain(amount);
    let end = amount.find(|c: char| !c.is_ascii_digit());
    let (digits, part) = amount.split_at(end.unwrap_or(amount.len()));
    let is_digits = |text: &str| !text.is_empty() && text.chars().all(|c| c.is_ascii_digit());
    let cents = part.strip_prefix(['.', ',', '\u{66B}']);
    let minutes = part.strip_prefix(':');
    let is_time = minutes.is_some_and(|rest| {
        !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit() || c == ':')
    });
    let scale = scale_of(letters);
    if digits.is_empty()
        || !(part.is_empty() || is_time || cents.is_some_and(is_digits))
        || digits.len() + scale > MOST_DIGITS
    {
        return None;
    }
    if scale == 0 {
        let whole = digits.parse().ok()?;
        let part = part.to_string();
        return Some(Worth { whole, part });
    }
    let cents = cents.unwrap_or_default();
    if is_time || cents.len() > scale {
        return None;
    }
    let whole = format!("{digits}{cents:0<scale$}").parse().ok()?;
    let part = String::new();
    Some(Worth { whole, part })
}

impl Worth {
    fn is_time(&self) -> bool {
        self.part.starts_with(':')
    }

    /// Its cents or minutes, the same however they are written: none for ".00",
    /// and ".5" is ".50".
    fn cents(&self) -> &str {
        match self.part.strip_prefix(['.', ',', '\u{66B}']) {
            Some(cents) => cents.trim_end_matches('0'),
            None => &self.part,
        }
    }

    fn without_cents(&self) -> Self {
        let part = String::new();
        Self {
            whole: self.whole,
            part,
        }
    }

    /// What it is worth `power` places up: 6500 for "6.5" and 3. `None` where
    /// part of it is left ("6.5" and 0).
    fn raised(&self, power: u32) -> Option<u64> {
        let (cents, power) = (self.cents(), power as usize);
        if cents.len() > power {
            return None;
        }
        format!("{}{cents:0<power$}", self.whole).parse().ok()
    }
}

/// The place of the last digit that says something: 100 for 1500, 1 for 25.
fn last_place(whole: u64) -> u64 {
    let mut place = 1;
    while whole > 0 && whole.is_multiple_of(place * 10) {
        place *= 10;
    }
    place
}

/// How a number went on: by which power of ten, what more was said, and whether
/// its cents are still beside that.
struct SaidOn {
    power: u32,
    rest: u64,
    has_cents: bool,
}

/// How `is` goes on from `was`: by "hundred", "thousand" and up, by a number
/// smaller than its last place ("twenty" and "five"), or both. No number that
/// ends in a zero has hundreds: "20" and "2000" are two numbers.
fn said_on_by(was: &Worth, is: &Worth) -> Option<SaidOn> {
    let fits = |from: Option<u64>, power: u32| {
        let from = from?;
        let rest = is.whole.checked_sub(from)?;
        (rest < last_place(from)).then_some(SaidOn {
            power,
            rest,
            has_cents: false,
        })
    };
    // A number with cents goes on no more: "20.50" isn't the start of "25".
    let is_there = was.cents() == is.cents();
    let is_over = !is_there && !was.cents().is_empty() && was.whole != is.whole;
    let same = if is_over {
        None
    } else {
        fits(Some(was.whole), 0)
    };
    if same.is_some() || is.is_time() {
        return same;
    }
    [2, 3, 5, 6, 8, 9, 11, 12]
        .into_iter()
        .filter(|power: &u32| power.is_multiple_of(3) || !was.whole.is_multiple_of(10))
        .find_map(|power| {
            // Its cents are a part of what "thousand" makes of it, or are still
            // there.
            let raised = was.raised(power).filter(|&from| from > 0);
            let still = was.whole.checked_mul(10_u64.pow(power));
            let still = still.filter(|&from| is_there && from > 0);
            fits(raised, power).or_else(|| {
                let still = fits(still, power)?;
                Some(SaidOn {
                    has_cents: true,
                    ..still
                })
            })
        })
}

/// The mark `amount` has between its thousands.
fn group_mark(amount: &str) -> Option<char> {
    let chars: Vec<char> = amount.chars().collect();
    let is_digit = |at: usize| chars.get(at).is_some_and(char::is_ascii_digit);
    (1..chars.len())
        .find(|&at| {
            groups_thousands(chars[at])
                && is_digit(at - 1)
                && (1..4).all(|next| is_digit(at + next))
                && !is_digit(at + 4)
        })
        .map(|at| chars[at])
}

/// `whole` written as the amount `like` is: "6,500" for "5,500", "6.5" for the
/// "5.5" of "5.5k". One too short to have thousands leaves that to `mine`.
fn written_like(whole: u64, like: &NumberParts, mine: &NumberParts) -> String {
    let scale = scale_of(like.letters);
    let amount = plain(like.amount);
    if scale > 0 {
        let digits = format!("{whole:0>width$}", width = scale + 1);
        let (start, tail) = digits.split_at(digits.len() - scale);
        let mark = amount.chars().find(|c| matches!(c, '.' | ',' | '\u{66B}'));
        return match tail.trim_end_matches('0') {
            "" => start.to_string(),
            tail => format!("{start}{}{tail}", mark.unwrap_or('.')),
        };
    }
    let digits = whole.to_string();
    let is_long = amount
        .split(|c: char| !c.is_ascii_digit())
        .any(|run| run.len() > 3);
    let grouped = if is_long { like.amount } else { mine.amount };
    let Some(mark) = group_mark(grouped) else {
        return digits;
    };
    let mut out = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push(mark);
        }
        out.push(digit);
    }
    out
}

/// What the edit's amount is worth `power` places up, or `None` where it stays as
/// typed: "$6,000" and "$6k" typed over "$5" have the thousand already, and
/// "$50" and "$1,250" are amounts of their own.
fn own_raised(then: &Worth, own: &Worth, power: u32) -> Option<u64> {
    let times = 10_u64.pow(power);
    let length = |whole: u64| whole.to_string().len();
    let cents = then.cents().len() as u32;
    let has_it = own
        .whole
        .is_multiple_of(10_u64.pow(power.saturating_sub(cents)))
        && own.whole >= times
        && length(own.whole / times) == length(then.whole);
    if has_it {
        // The cents both have are a part of what "thousand" makes of it: "6000.5"
        // for "5.5" is 6500 once that is 5500.
        let both = own.whole.is_multiple_of(times) && own.cents() == then.cents();
        let cents = format!("{:0<width$}", own.cents(), width = power as usize);
        let more = if both { cents.parse().ok()? } else { 0 };
        return Some(own.whole + more);
    }
    let typed = own.whole.to_string();
    let zeros = typed
        .strip_prefix(&then.whole.to_string())
        .unwrap_or_default();
    let is_completed = !zeros.is_empty() && zeros.chars().all(|c| c == '0');
    let is_other = power % 3 == 2 && typed.len() != length(then.whole);
    if is_completed || is_other || own.whole >= 1000 {
        return None;
    }
    own.raised(power)
}

/// The amount of the edit with what was said on to it since, and the letters
/// that say what it is worth.
struct Since {
    amount: String,
    letters: String,
}

/// `None` where it stays as typed: nothing was said on to it, the speech has
/// another amount now, or the two can't be told apart.
fn amount_since(was: &NumberParts, mine: &NumberParts, is: &NumberParts) -> Option<Since> {
    let said = |amount: String, letters: &str| {
        let letters = letters.to_string();
        Some(Since { amount, letters })
    };
    let is_scaled = scale_of(mine.letters) > 0;
    if plain(was.amount) == plain(is.amount) && scale_of(was.letters) == scale_of(is.letters) {
        return None;
    }
    let worth = |parts: &NumberParts| worth_of(parts.amount, parts.letters);
    let (Some(then), Some(own), Some(now)) = (worth(was), worth(mine), worth(is)) else {
        // Not plain numbers: only what was written on to it counts.
        let more = said_on(was.amount, is.amount)?;
        let is_plain = |amount: &str| {
            amount.starts_with(char::is_numeric)
                && amount.chars().all(|c| c.is_numeric() || c.is_whitespace())
        };
        let is_rescaled = scale_of(mine.letters) != scale_of(was.letters);
        if is_rescaled || !is_plain(was.amount) || !is_plain(mine.amount) {
            return None;
        }
        return said(format!("{}{more}", mine.amount), is.letters);
    };
    // A time is one still, and only the hour of it was typed.
    let is_changed = own.cents() != then.cents();
    if (then.is_time() || own.is_time()) && (is_changed || !now.is_time()) {
        return None;
    }
    // And "6k" is none.
    if now.is_time() && is_scaled {
        return None;
    }
    // Said as it was typed.
    if own.whole == now.whole && own.part == now.part {
        return None;
    }
    let Some(SaidOn {
        power,
        rest,
        has_cents,
    }) = said_on_by(&then, &now)
    else {
        // It says what was typed, and more.
        let more = said_on_by(&own, &now).filter(|_| own.whole > 0);
        let is_its = own.cents().is_empty() || own.cents() == now.cents();
        if more.is_some_and(|more| more.power > 0 || is_its) {
            return said(is.amount.to_string(), is.letters);
        }
        // The "k" both had was taken back: "$20.5k" is "$20.5" again.
        let is_unscaled = is_scaled && was.letters == mine.letters && scale_of(is.letters) == 0;
        if !is_unscaled {
            return None;
        }
        if said_on_by(&worth_of(was.amount, "")?, &now)?.power > 2 {
            return None;
        }
        return amount_since(&was.without_letters(), &mine.without_letters(), is)
            .or_else(|| said(mine.amount.to_string(), is.letters));
    };
    let is_rescaled = is_scaled && scale_of(mine.letters) != scale_of(was.letters);
    let typed = worth_of(mine.amount, "").filter(|_| is_rescaled);
    if let Some(typed) = typed {
        let is_plain = plain(mine.amount) == mine.amount;
        let is_begun = is_plain && typed.cents() == then.cents();
        // "point five" said of a typed "6k" makes that "6.5k", not 6000 and a
        // half.
        if now.whole == then.whole && then.whole < 1000 {
            if !is_begun {
                return None;
            }
            let digits = now.part.trim_end_matches('0');
            let part = digits.trim_end_matches(|c: char| !c.is_ascii_digit());
            let end = mine.amount.len() - typed.part.len();
            let amount = format!("{}{part}", &mine.amount[..end]);
            return match amount == mine.amount {
                true => None,
                false => said(amount, mine.letters),
            };
        }
        // And they are cents once the thousand is said: "$6,000.50".
        if has_cents && is_begun && !typed.part.is_empty() {
            let whole = typed.whole * 10_u64.pow(scale_of(mine.letters) as u32);
            let amount = format!("{whole}{}", typed.part);
            let mut full = mine.without_letters();
            full.amount = &amount;
            return amount_since(was, &full, is)
                .or_else(|| said(written_like(whole, is, mine) + &now.part, is.letters));
        }
    }
    // "6pm" is no thousands, though "530 PM" goes on with it.
    if is_half_of_day(mine.letters) && (power > 2 || scale_of(is.letters) > 0) {
        return None;
    }
    // "30k" typed over "20" isn't 30,005 once "twenty five" was said.
    let is_other = power == 0 && own.whole >= 1000 && then.whole < 1000;
    let from = match power {
        0 => Some(own.whole),
        _ if has_cents => own_raised(&then.without_cents(), &own.without_cents(), power),
        _ => own_raised(&then, &own, power),
    };
    let raised = from;
    let from = from.filter(|_| own.whole != now.whole && !is_other);
    let fits = from.is_some_and(|from| rest < last_place(from));
    // "6.5" typed over "5" has the hundreds of "five thousand five hundred".
    let is_full = !fits && power > 0 && is_changed && !own.cents().is_empty();
    let whole = from.filter(|_| fits || is_full).unwrap_or(own.whole);
    // The cents or minutes are the edit's where it changed them.
    let is_own = match power {
        0 => is_changed,
        _ => !own.cents().is_empty(),
    };
    // "6.00" is still that where "5.00" is "5" now.
    let is_as_written = now.part.is_empty() && own.cents().is_empty();
    // A thousand that both have the cents of has taken them in: "5.5" is "5,500".
    let is_absorbed = power > 0 && raised.is_some() && !own.cents().is_empty() && !is_changed;
    let is_kept = match has_cents || is_absorbed {
        true => is_changed,
        false => whole == own.whole && (is_own || is_as_written),
    };
    let part = match is_kept {
        true => &own,
        false => &now,
    };
    let total = if fits { whole + rest } else { whole };
    // Zeros for cents are the speech's: they say nothing of another amount.
    let is_typed = match fits && power == 0 {
        true => part.part == own.part,
        false => part.cents() == own.cents(),
    };
    if total == own.whole && is_typed {
        return None;
    }
    let part = &*part.part;
    let is_in_letters = scale_of(is.letters) > 0;
    if total != own.whole || is_scaled {
        // With cents it is written in full: "6,050.00", never "6.05.00k".
        let like = match is_in_letters && !part.is_empty() {
            true => mine,
            false => is,
        };
        return said(written_like(total, like, mine) + part, like.letters);
    }
    // Written as the speech now has it where the edit had taken that over:
    // "$6000" for "$5000", which is "$5,000.50" now.
    let is_taken_over = group_mark(mine.amount).is_some() == group_mark(was.amount).is_some()
        && !is.amount.starts_with(was.amount)
        && !is_in_letters;
    let start = match is_taken_over {
        true => written_like(total, is, mine),
        false => {
            let end = mine.amount.len() - own.part.len();
            mine.amount.get(..end).unwrap_or(mine.amount).to_string()
        }
    };
    let letters = if is_in_letters {
        mine.letters
    } else {
        is.letters
    };
    said(start + part, letters)
}

/// The "pm" that `text` ends in.
fn half_of(text: &str) -> Option<&str> {
    static HALF: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r"(?i)(?:^|[\p{N}\s])([ap]\.?m\.?)$").ok());
    let found = HALF.as_ref()?.captures(text)?;
    found.get(1).map(|half| half.as_str())
}

/// Whether `now` is the unit `then` written short after a number: "lb" for
/// "pounds".
fn is_unit_short(then: &str, now: &str) -> bool {
    let shorts: &[&str] = match then {
        "pound" | "pounds" => &["lb", "lbs", "gbp"],
        "dollar" | "dollars" => &["usd"],
        "euro" | "euros" => &["eur"],
        "cent" | "cents" => &["ct", "cts"],
        _ => &[],
    };
    shorts.contains(&now)
}

/// How many words the same speed has at the end of `old` and of `new`: 3 and 1
/// for "miles per hour" and "mph" (mirrors `speedsAt` in overlayEdit.ts).
fn speeds_at(old: &[Word], new: &[Word]) -> Vec<(usize, usize)> {
    let last = |list: &[Word]| list.last().map(|word| word.key.clone()).unwrap_or_default();
    let is_end = |key: &str| matches!(key, "per" | "hour" | "mph" | "h" | "kmh" | "kph");
    let (was, is) = (last(old), last(new));
    if was == is || !is_end(&was) || !is_end(&is) {
        return Vec::new();
    }
    let ends = |list: &[Word], count: usize| {
        let from = list.len().saturating_sub(count);
        let keys: Vec<&str> = list[from..].iter().map(|word| &*word.key).collect();
        keys.join(" ")
    };
    let is_speed = |said: &str, short: &str| {
        let unit = said.strip_suffix(" hour").unwrap_or(said);
        match unit.strip_suffix(" per") {
            Some("mile" | "miles") => short == "mph",
            Some("kilometer" | "kilometers" | "kilometre" | "kilometres") => {
                matches!(short, "km h" | "kmh" | "kph")
            }
            _ => false,
        }
    };
    [(3, 1), (2, 1), (1, 3), (3, 2), (2, 2), (2, 3)]
        .into_iter()
        .filter(|&(a, b)| a <= old.len() && b <= new.len())
        .filter(|&(a, b)| {
            let (x, y) = (ends(old, a), ends(new, b));
            is_speed(&x, &y) || is_speed(&y, &x)
        })
        .collect()
}

/// Whether `letters` are the half of the day: "pm", " p.m.".
fn is_half_of_day(letters: &str) -> bool {
    let letters = letters.trim_start().to_lowercase();
    matches!(
        &*letters,
        "am" | "pm" | "a.m" | "p.m" | "am." | "pm." | "a.m." | "p.m."
    )
}

/// What can stand between the parts of a number: "5.50", "5/2", "4:30".
fn parts_number(c: char) -> bool {
    matches!(c, '.' | ',' | ':' | '/' | '\u{66B}' | '-')
}

/// Whether the edit has the time that `is` says "pm" of: "6am", "18:00", "18".
fn is_time(mine: &NumberParts, is: &NumberParts) -> bool {
    let end = mine.amount.find(|c: char| !c.is_ascii_digit());
    let hour = mine.amount[..end.unwrap_or(mine.amount.len())].parse::<u64>();
    let is_late = mine.amount.contains(':') || is.letters.contains(['p', 'P']);
    is_half_of_day(mine.letters) || is_late && hour.is_ok_and(|hour| (13..24).contains(&hour))
}

/// A time without its ":", written with one where `was`, which the edit changed,
/// is: "5:35" for the "535" or "5.35" that "5:30" became. "$5.35" is none.
fn as_time(was: &NumberParts, is: &NumberParts) -> Option<String> {
    if !is.before.is_empty() || !is.after.is_empty() {
        return None;
    }
    let is_digits = |text: &str| !text.is_empty() && text.chars().all(|c| c.is_ascii_digit());
    let (hour, minutes) = was.amount.split_once(':')?;
    if !is_digits(hour) || hour.len() > 2 || !is_digits(minutes) || minutes.len() != 2 {
        return None;
    }
    let (now, late) = is
        .amount
        .split_at_checked(is.amount.len().checked_sub(2)?)?;
    let now = now.strip_suffix('.').unwrap_or(now);
    let is_one = is_digits(now)
        && now.len() < 3
        && is_digits(late)
        && late < "60"
        && (now == hour || is_half_of_day(is.letters));
    is_one.then(|| format!("{now}:{late}"))
}

/// `own`, what the edit has where the speech had `then`, with what became of it
/// since: `now`. Each part stays as the edit changed it and is as said otherwise,
/// so the number has one sign.
fn number_since(then: &str, own: &str, now: &str) -> String {
    let (was, mine, mut is) = (parts_of(then), parts_of(own), parts_of(now));
    let time = as_time(&was, &is).filter(|_| mine.amount != was.amount);
    if let Some(time) = &time {
        is.amount = time;
    }
    let signed = mine.before != was.before || mine.after != was.after;
    // "20\u{B0}" is "20.5\u{B0}C" once that was said.
    let scaled = mine.after.trim() == "\u{B0}" && is.after.trim_start().starts_with(is_scale);
    // "5K" typed for "5k" is the same amount, written another way. "km" said
    // since is another unit, and the typed one stays.
    let is_other_unit =
        is.amount == was.amount && !is.letters.trim().is_empty() && scale_of(is.letters) == 0;
    let is_recased =
        mine.letters != was.letters && is_same_scale(mine.letters, was.letters) && !is_other_unit;
    let lettered = mine.letters != was.letters && !is_recased;
    let is_rescaled = scale_of(mine.letters) != scale_of(was.letters);
    let is_amount = mine.amount != was.amount || is_rescaled;
    let since = match is_amount {
        true => amount_since(&was, &mine, &is),
        false => None,
    };
    let has_more = since.is_some();
    let since = since.unwrap_or_else(|| Since {
        amount: (if is_amount { mine.amount } else { is.amount }).to_string(),
        letters: is.letters.to_string(),
    });
    let Since {
        amount,
        mut letters,
    } = since;
    if is_amount || lettered || is_recased {
        let is_heard = is_half_of_day(is.letters) && !is_half_of_day(was.letters);
        // The "pm" that is in the edit stays when the speech has none any more.
        let is_gone = is_half_of_day(was.letters) && is.letters.is_empty();
        // An amount as typed has the letters that say what it is worth.
        let is_scale = is_amount && !has_more && scale_of(is.letters) != scale_of(mine.letters);
        let ordinal = ["st", "nd", "rd", "th", "\u{AA}", "\u{BA}"];
        if is_heard && !is_time(&mine, &is) {
            // "6k AM radio stations": no time, so nothing takes its place.
            letters = match lettered {
                true => format!("{} {}", mine.letters, is.letters.trim()),
                false => is.letters.to_string(),
            };
        } else if lettered && !(is_rescaled && has_more)
            || is_scale
            || is_heard
            || is_gone
            // "6K" typed for "5k" is written that way still.
            || is_same_scale(&letters, mine.letters)
        {
            letters = mine.letters.to_string();
        } else if ordinal.contains(&&*letters.to_lowercase()) {
            // "21" for "20" is no "21th" once "20th" was said.
            letters.clear();
        }
    }
    let after = if signed && !scaled {
        mine.after
    } else {
        is.after
    };
    // A word after the sign, not in it: "6% AM".
    let rest = match !after.trim().is_empty() && is_half_of_day(&letters) {
        true => format!("{after} {}", letters.trim()),
        false => letters + after,
    };
    let parts: [&str; 5] = [
        if mine.minus == was.minus {
            &is.minus
        } else {
            &mine.minus
        },
        if signed { &mine.before } else { &is.before },
        &amount,
        &rest,
        if mine.attached == was.attached {
            is.attached
        } else {
            mine.attached
        },
    ];
    parts.concat()
}

/// The "million" said on to a number that the edit has other words for: "three"
/// or "several" typed over the "2" of "2 million".
fn scale_since<'a>(edited: &str, base: &str, number: Option<(&str, &'a str)>) -> &'a str {
    let digits = |then: &str| {
        let key = then.to_lowercase();
        let numeral = NUMERALS.iter().find(|(word, _)| *word == key);
        numeral.map_or(then.to_string(), |(_, digits)| digits.to_string())
    };
    // "Three million" typed over "2" has its own already.
    let is_own = (cut_words(edited).last()).is_some_and(|word| power_of(&word.key).is_some());
    number
        // An edit that deleted the number has another one there.
        .filter(|_| !base.starts_with(edited) && !is_own)
        .and_then(|(then, now)| now.strip_prefix(&*digits(then)))
        .filter(|scale| scale.starts_with(HELD) && scale[1..].chars().all(char::is_alphabetic))
        .unwrap_or_default()
}

/// `edited` with the number it began at the end of as it is now, wherever the
/// edit left it. A number the edit changed is that one only while the edit still
/// ends in it. `marks` lose the sign that is the number's ("20%", "500
/// \u{20AC}").
fn settle_number(
    edited: &str,
    base: &str,
    before: &str,
    number: Option<(&str, &str)>,
    with_unit: Option<(&str, &str)>,
    marks: &str,
) -> (String, String) {
    let before = &*with_unit_on(before, number.map(|(then, _)| then));
    // The unit is a part of it only where the edit left both.
    let whole = with_unit.and_then(|number| {
        let kept = kept_number(edited, number.0, before, true)?;
        Some((number, kept))
    });
    let unsigned = marks
        .trim_start()
        .strip_prefix(is_sign)
        .filter(|_| number_words(before) > 0)
        .unwrap_or(marks);
    // Only where the edit left all its parts do they become one number.
    let parts = number.filter(|(then, _)| is_in_parts(then));
    if let Some((then, now)) = parts {
        let head = match kept_number(edited, then, before, true) {
            Some(own) => {
                let at = own.as_ptr() as usize - edited.as_ptr() as usize;
                [&edited[..at], now, &edited[at + own.len()..]].concat()
            }
            None => edited.to_string(),
        };
        return (head, unsigned.to_string());
    }
    let (number, kept) = match whole {
        Some((number, kept)) => (Some(number), Some(kept)),
        None => (
            number,
            number.and_then(|(then, _)| kept_number(edited, then, before, false)),
        ),
    };
    // The rest compares every word.
    if unsigned == marks && number.is_none() {
        return (edited.to_string(), marks.to_string());
    }
    // A number that wasn't there before the edit has only a sign to give.
    let heard = last_number(before).unwrap_or_default();
    let bare = without_sign(heard);
    let (then, now) = number.unwrap_or((&bare, heard));
    let old = number.map(|(then, _)| then);
    let own = kept.or_else(|| changed_number(edited, before, old));
    let Some(own) = own else {
        // Nothing is left of the number to take a "pm" said since: "At five".
        let half = half_of(now).filter(|_| half_of(then).or(half_of(edited)).is_none());
        let head = match half {
            Some(half) => format!("{edited} {half}").trim_start().to_string(),
            None => edited.to_string() + scale_since(edited, base, number),
        };
        return (head, unsigned.to_string());
    };
    let (start, end) = edited.split_at(own.as_ptr() as usize - edited.as_ptr() as usize);
    let is_signed = start.trim_end().ends_with(is_currency) && !then.contains(is_sign)
        || own != then && says_unit(then, now);
    let since = if is_signed {
        number_since(then, own, &without_sign(now))
    } else {
        number_since(then, own, now)
    };
    let mut end = &end[own.len()..];
    // The last point of "6 p.m." ends the sentence too.
    if half_of(&since).is_some_and(|half| half.ends_with('.')) {
        end = end.strip_prefix('.').unwrap_or(end);
    }
    let head = format!("{start}{since}{end}");
    (head, unsigned.to_string())
}

/// The number `edited` ends in, where the one `before` ends in stood.
fn changed_number<'a>(edited: &'a str, before: &str, then: Option<&str>) -> Option<&'a str> {
    let (old, left) = (words(before), words(edited));
    let numbers = |list: &[Word]| {
        let is_number = |word: &&Word| word.key.starts_with(char::is_numeric);
        list.iter().filter(is_number).count()
    };
    let own = last_number(edited).filter(|_| numbers(&left) <= numbers(&old))?;
    // One the edit left as it was is another one: "Room 5" of "Room 5 costs 5".
    if then.is_some_and(|then| without_sign(own) == without_sign(then)) {
        return None;
    }
    // Deleted with all that followed it, it leaves nothing to another number.
    let number_at = old.len() - number_words(before);
    (certain_place(&old, number_at, &left) != Some(left.len())).then_some(own)
}

/// The space or new paragraph `before` ends in, "" in a script written without
/// spaces.
pub fn gap_after(before: &str) -> String {
    let space = &before[before.trim_end().len()..];
    let breaks = space.matches('\n').count();
    if before.trim().is_empty() {
        " ".to_string()
    } else if breaks > 0 {
        "\n".repeat(breaks)
    } else {
        " ".repeat(usize::from(!space.is_empty()))
    }
}

/// Changed words between all of `old` and the first `j` words of `new`, for
/// every `j`.
fn edits<'a>(
    old: impl Iterator<Item = &'a Word>,
    new: impl Iterator<Item = &'a Word>,
) -> Vec<usize> {
    let new: Vec<&Word> = new.collect();
    let mut row: Vec<usize> = (0..=new.len()).collect();
    for word in old {
        let mut corner = row[0];
        row[0] += 1;
        for j in 1..row.len() {
            let least = (corner + usize::from(word.amount != new[j - 1].amount))
                .min(row[j] + 1)
                .min(row[j - 1] + 1);
            corner = std::mem::replace(&mut row[j], least);
        }
    }
    row
}

/// Where in `new`, an edit of `old`, what follows the first `k` words of `old`
/// can begin: the places that are as likely as any other.
fn likely_places(old: &[Word], k: usize, new: &[Word]) -> Vec<usize> {
    let first = edits(old[..k].iter(), new.iter());
    let last = edits(old[k..].iter().rev(), new.iter().rev());
    let costs = first.iter().zip(last.iter().rev()).map(|(a, b)| a + b);
    let costs: Vec<usize> = costs.collect();
    let least = costs.iter().min();
    (0..costs.len())
        .filter(|&j| Some(&costs[j]) == least)
        .collect()
}

/// The one place of [`likely_places`], unless there are two.
fn certain_place(old: &[Word], k: usize, new: &[Word]) -> Option<usize> {
    match likely_places(old, k, new)[..] {
        [at] => Some(at),
        _ => None,
    }
}

/// How many words of `new` stand for the first `k` of `old`, both being the same
/// text: where the two parts of `old` together come closest. The fewest of
/// several, since a word repeated is better than one lost.
fn same_place(old: &[Word], k: usize, new: &[Word]) -> usize {
    let same = old.len() == new.len() && old.iter().zip(new).all(|(a, b)| a.key == b.key);
    if same {
        return k;
    }
    let first = edits(old[..k].iter(), new.iter());
    let last = edits(old[k..].iter().rev(), new.iter().rev());
    (0..=new.len())
        .min_by_key(|&j| (first[j] + last[new.len() - j], j))
        .unwrap_or(0)
}

/// The symbols that `key` is written as, "" for any other word.
fn symbols_of(key: &str) -> &'static str {
    match key {
        "plus" => "+",
        "minus" => "-\u{2013}\u{2212}",
        "times" => "*\u{D7}",
        "by" | "over" => "/\u{F7}",
        "equals" => "=",
        "slash" => "/",
        "and" => "&",
        "at" => "@",
        _ => "",
    }
}

/// Whether `marks` are the symbol that `key` is written as.
fn is_symbol_of(key: &str, marks: &str) -> bool {
    let mut marks = marks.trim().chars();
    marks
        .next()
        .is_some_and(|mark| symbols_of(key).contains(mark))
        && marks.next().is_none()
}

/// `text` with space around the symbol of each sum that `base` has in words:
/// "5-3" after "5 minus" is two numbers (mirrors `withSums` in overlayEdit.ts).
pub fn with_sums(text: &str, base: &str) -> String {
    let list = cut_words(&folded(base));
    let within = in_numbers(&list);
    let mut text = text.to_string();
    let mut done = 0;
    for (i, word) in list.iter().enumerate() {
        let symbols = symbols_of(&word.key);
        if symbols.is_empty() {
            continue;
        }
        let is_divided = word.key == "by" && i > 0 && list[i - 1].key == "divided";
        let end = i - usize::from(is_divided);
        // The number before it, not the one before that: "25 minus 5 plus".
        let from = (0..end)
            .rev()
            .take_while(|&at| within[at] > 0 && symbols_of(&list[at].key).is_empty())
            .last()
            .unwrap_or(end);
        let said = digits_of(&list[from..end]);
        if !said.is_empty() {
            if let Some((spaced, end)) = with_space_around(&text, done, symbols, &said) {
                (text, done) = (spaced, end);
            }
        }
    }
    text
}

/// `text` with space around the first of `symbols` after `from` that joins the
/// number `said` to another one, and where that one starts. One with space
/// around it already is done: the next one is another sum.
fn with_space_around(
    text: &str,
    mut from: usize,
    symbols: &str,
    said: &str,
) -> Option<(String, usize)> {
    static SUM: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::new(
            r"(\p{N}[\p{N}.,]*)(?: ([-+*/=\x{D7}\x{F7}\x{2013}\x{2212}]) |([-+*/=\x{D7}\x{F7}\x{2013}\x{2212}]))\p{N}",
        )
        .ok()
    });
    while let Some(sum) = SUM.as_ref()?.captures_at(text, from) {
        let (number, symbol) = (sum.get(1)?, sum.get(2).or(sum.get(3))?);
        if symbols.contains(symbol.as_str()) && number.as_str().replace(['.', ','], "") == said {
            let begun = format!("{} {} ", &text[..number.end()], symbol.as_str());
            let end = begun.len();
            return Some((begun + text[symbol.end()..].trim_start(), end));
        }
        from = symbol.end();
    }
    None
}

/// The speech of `final_text` after the edited text: the marks that weren't
/// there yet when the edit began ("yes" became "yes, and"), the space or new
/// paragraph before the words, and them.
fn new_speech(split: &EditSplit, final_text: &str) -> NewSpeech {
    let (whole, before, after) = (
        cut_words(&split.whole),
        cut_words(&split.before),
        cut_words(&split.after),
    );
    let at = |k: usize| start_at(&whole, k, &split.whole);
    let starts = |k: &usize| {
        let start = &split.whole[..at(*k)];
        // A symbol said after the edit joins what comes next to it ("a
        // function" and "/API"). A sign belongs to the number before it.
        let since = after_words(start);
        let joined = !since.contains(is_sign) && *k < whole.len();
        says_the_same(start, &split.before)
            || (joined
                && says_the_same(
                    &start[..start.trim_end().len() - since.len()],
                    &split.before,
                ))
    };
    let ends = |k: &usize| says_the_same(&split.whole[at(*k)..], &split.after);
    let found = Some(before.len())
        .filter(|&k| k <= whole.len())
        .filter(starts)
        .or_else(|| whole.len().checked_sub(after.len()).filter(ends));
    let Some(k) = found else {
        // A rule wrote words of both sides as one, so there is no such place.
        let text = split.after.trim();
        let marks: String = text
            .chars()
            .take_while(|&c| is_mark(c) && !is_symbol(c) && !opens(&c.to_string(), true))
            .collect();
        let rest = text[marks.len()..].trim_start().to_string();
        return NewSpeech {
            marks,
            gap: split.gap.clone(),
            tail: rest,
            ..NewSpeech::default()
        };
    };
    let marks = after_words(&split.whole[..at(k)]);
    // "5 plus" is "5 +" now: the symbol is not new, and the edit has a word there.
    let list = cut_words(&split.base);
    let now = split.whole.split_at(at(k));
    if names(&list).any(|n| names_symbol(&split.base, &list, n, now)) {
        let new = cut_words(final_text);
        let start = start_at(&new, same_place(&whole, k, &new), final_text);
        let punctuation = &marks[marks.trim_end_matches(is_guessed).len()..];
        return NewSpeech {
            marks: if k < whole.len() {
                punctuation.into()
            } else {
                String::new()
            },
            gap: " ".into(),
            tail: final_text[start..].trim().to_string(),
            ..NewSpeech::default()
        };
    }
    // A sign that is another one now ("\u{B0}C" for "\u{B0}"), or part of the word
    // ("20%OFF"), is not among the marks there were.
    let ended = split.seen.as_str();
    let seen = match ended.trim_start().strip_prefix(is_sign) {
        Some(rest) if !marks.starts_with(&ended[..ended.len() - rest.len()]) => rest,
        _ => ended,
    };
    let since = |seen: &str| marks.strip_prefix(seen).unwrap_or_default();
    if k == whole.len() {
        // With nothing said after it, only a mark that was, or a symbol that
        // stands for a word that was ("20%").
        let own = seen.trim_end_matches(is_guessed);
        let guess = &seen[own.len()..];
        let sign = marks.strip_prefix(own).unwrap_or_default();
        // Or in place of the full stop there: "20." became "20.5%.".
        if !guess.is_empty() && sign.trim_start().starts_with(is_sign) {
            return NewSpeech {
                marks: sign.to_string(),
                guess: guess.to_string(),
                ..NewSpeech::default()
            };
        }
        let said = since(after_words(&split.before));
        let marks = if said.is_empty() {
            since(seen).trim_end_matches(|c| !is_symbol(c))
        } else {
            said
        };
        return NewSpeech {
            marks: marks.to_string(),
            ..NewSpeech::default()
        };
    }
    let new = cut_words(final_text);
    let start = start_at(&new, same_place(&whole, k, &new), final_text);
    let gap = gap_after(&final_text[..start]);
    // What joins the two with no space, after an amount's sign, the marks that
    // close a pair, or neither.
    let bare = marks.trim_end_matches(joins_words);
    let joins = gap.is_empty()
        && !split.whole[..at(k)].ends_with(char::is_whitespace)
        && bare
            .strip_prefix(is_sign)
            .unwrap_or(bare)
            .chars()
            .all(closes);
    let joint = if joins { &marks[bare.len()..] } else { "" };
    let own = seen.trim_end_matches(is_guessed);
    let guessed = &seen[own.len()..];
    // A full stop or colon before a space is another guess, no symbol.
    let is_guess = |rest: &str| {
        let guesses = |c: char| matches!(c, '.' | ':' | '\u{2026}');
        joint.is_empty() && rest.trim_start().chars().all(guesses)
    };
    let mut said = since(seen);
    let mut guess = "";
    if !guessed.is_empty() && is_guess(said) {
        said = "";
    }
    if !guessed.is_empty() && !marks.starts_with(seen) {
        let rest = marks.strip_prefix(own).unwrap_or_default();
        let symbol = rest.trim_start();
        // Or the sign of the number there: "20." became "20%".
        let replaces = symbol.starts_with(is_sign) || symbol.chars().all(joins_words);
        if replaces && !is_guess(rest) {
            (said, guess) = (rest, guessed);
        } else if gap.is_empty() && joint.is_empty() && !marks.ends_with(ends_sentence) {
            // Or the word that goes on with no space.
            guess = guessed;
        }
    }
    // One that was there already, for an edit that ends without it.
    if said.is_empty() && joint.chars().count() == 1 {
        said = joint;
        if !marks.starts_with(seen) {
            guess = guessed;
        }
    }
    NewSpeech {
        marks: said.to_string(),
        gap,
        tail: final_text[start..].trim().to_string(),
        joint: joint.to_string(),
        guess: guess.to_string(),
    }
}

/// A mark after a word, as a script written without spaces has it too.
fn ends_sentence(c: char) -> bool {
    is_guessed(c)
        || matches!(
            c,
            '\u{3001}'
                | '\u{3002}'
                | '\u{FF01}'
                | '\u{FF0C}'
                | '\u{FF0E}'
                | '\u{FF1A}'
                | '\u{FF1B}'
                | '\u{FF1F}'
        )
}

/// A mark the preview can end in only because the speech stopped there.
fn is_guessed(c: char) -> bool {
    matches!(c, '.' | ',' | '!' | '?' | ';' | ':' | '\u{2026}')
}

/// See [`new_speech`].
#[derive(Default)]
struct NewSpeech {
    marks: String,
    gap: String,
    tail: String,
    /// The symbol that joins `tail` to the word before it: "function/API".
    joint: String,
    /// What the preview ended in where a symbol is now: "a function." is
    /// "a function/API", and "5." is "5 + 2".
    guess: String,
}

/// Whether `text` ends in `marks` already. The symbol of a longer run of it is
/// another one: "C++" does not end in the plus of "C++ + 5".
fn ends_in(text: &str, marks: &str) -> bool {
    text.strip_suffix(marks).is_some_and(|rest| {
        !marks.contains(is_symbol) || !marks.chars().next().is_some_and(|c| rest.ends_with(c))
    })
}

/// Those of `marks` that `head` lacks. One that closes a pair needs one that
/// `head` opened.
fn marks_for(head: &str, marks: &str) -> String {
    // The number the edit ends in may have brought its symbol: "20%", or "20%."
    // before a mark of the edit.
    let number = head.trim_end_matches(|c| is_mark(c) && !is_symbol(c));
    let brought = (1..=marks.len())
        .rev()
        .filter_map(|end| marks.get(..end))
        .filter(|start| start.contains(is_symbol))
        .find(|start| {
            let start = start.trim_start();
            ends_in(head, start) || ends_in(number, start)
        });
    let marks = &marks[brought.map_or(0, str::len)..];
    // An amount that has a sign takes no second one: "\u{20AC} 500" for
    // "500 \u{20AC}", and "21\u{20AC}" where "20%" was heard.
    let marks = match marks.trim_start().strip_prefix(is_sign) {
        Some(rest) if last_number(head).is_some_and(|n| n.contains(is_sign)) => rest,
        _ => marks,
    };
    if ends_in(head, marks) {
        return String::new();
    }
    marks
        .chars()
        .filter(|&mark| closes_pair(head, mark) != Some(false))
        .collect()
}

/// Whether this mark closes an open pair, or None for other marks.
fn closes_pair(head: &str, mark: char) -> Option<bool> {
    let count = |c: char| head.matches(c).count();
    match mark {
        '"' => Some(count('"') % 2 == 1),
        '\'' | '\u{2019}' => Some(has_open_single(head, mark)),
        _ => opener(mark).map(|open| count(open) > count(mark)),
    }
}

/// Whether `head` has a single quote that `mark` would close. One between two
/// letters is an apostrophe.
fn has_open_single(head: &str, mark: char) -> bool {
    let mut open = 0;
    let mut before = None;
    let mut chars = head.chars().peekable();
    while let Some(c) = chars.next() {
        let starts = before.is_none_or(|b: char| b.is_whitespace() || opens(&b.to_string(), true));
        let word_next = chars.peek().is_some_and(|n| n.is_alphanumeric());
        if c == '\u{2018}' && mark == '\u{2019}' || c == '\'' && mark == c && starts {
            open += 1;
        } else if c == mark && !word_next && open > 0 {
            open -= 1;
        }
        before = Some(c);
    }
    open > 0
}

/// The mark that opens the pair `mark` closes.
fn opener(mark: char) -> Option<char> {
    Some(match mark {
        ')' => '(',
        ']' => '[',
        '}' => '{',
        '\u{BB}' => '\u{AB}',
        '\u{201D}' => '\u{201C}',
        '\u{300B}' => '\u{300A}',
        '\u{300D}' => '\u{300C}',
        '\u{300F}' => '\u{300E}',
        '\u{3011}' => '\u{3010}',
        '\u{FF09}' => '\u{FF08}',
        _ => return None,
    })
}

/// Whether `a` and `b` are one letter, a capital or not.
fn is_same_letter(a: char, b: char) -> bool {
    a.len_utf8() == b.len_utf8() && a.to_lowercase().eq(b.to_lowercase())
}

/// What `text` has after `said`, where it begins with that, letter for letter but
/// for capitals; not in a word or a number.
fn rest_of<'a>(text: &'a str, said: &str) -> Option<&'a str> {
    let mut rest = text.trim_start().chars();
    let is_same = said
        .chars()
        .all(|c| rest.next().is_some_and(|now| is_same_letter(c, now)));
    let rest = rest.as_str();
    // A sign can finish the word ("50%"), but not start another part ("50+2").
    let next = DEGREES
        .iter()
        .find_map(|(sign, _)| rest.strip_prefix(sign))
        .unwrap_or(rest)
        .trim_start_matches(is_mark);
    (is_same && !said.is_empty() && (next.is_empty() || next.starts_with(char::is_whitespace)))
        .then_some(rest)
}

/// The same, whatever marks `begun` ends in.
fn rest_after<'a>(text: &'a str, begun: &str) -> Option<&'a str> {
    let begun = begun.trim();
    // A separate operator is part of the edit, even a dash used as minus.
    if stands_apart(begun) {
        return rest_of(text, begun);
    }
    let own = begun.trim_end_matches(|c: char| c.is_whitespace() || is_mark(c) && !is_symbol(c));
    rest_of(text, begun).or_else(|| rest_of(text, own))
}

/// `text` with its last word once: "go" for "go go".
fn said_once(text: &str) -> &str {
    let (mut text, last) = (text.trim_end(), text.split_whitespace().next_back());
    let last = last.unwrap_or_default().to_lowercase();
    while let Some((head, word)) = text.rsplit_once(char::is_whitespace) {
        let before = head.split_whitespace().next_back().unwrap_or_default();
        if word.to_lowercase() != last || before.to_lowercase() != last {
            break;
        }
        text = head.trim_end();
    }
    text
}

/// Match the words kept before a filler, even if "we are" is "we're" by
/// now. A word typed there can be an insertion or the next word itself.
fn before_filler<'a>(
    edited: &str,
    base: &'a str,
    was: &[Word],
    text: &'a str,
) -> Option<(&'a str, &'a str)> {
    let (filler, kept) = was.split_last()?;
    let before = base[..filler.start].trim_end();
    let prefix = if edited.starts_with(before) {
        before
    } else {
        before.trim_end_matches(is_guessed)
    };
    let gone = &base[prefix.len()..];
    let is_pause = if prefix.is_empty() {
        is_filler(&format!(" {gone}"))
    } else {
        is_filler(gone)
    };
    let added = edited.strip_prefix(prefix)?;
    if !is_pause
        || !prefix.is_empty() && !added.is_empty() && !added.starts_with(char::is_whitespace)
    {
        return None;
    }
    let typed = cut_words(added);
    if !added.is_empty() && typed.len() != 1 {
        return None;
    }
    // Match a literal prefix before splitting it into words. A currency before
    // a number can read differently once that number follows it.
    let direct = rest_of(text, prefix);
    let now = cut_words(&folded(direct.unwrap_or(text)));
    let mut words = now.iter();
    if direct.is_none() {
        let mut old = kept.iter();
        while let Some(one) = old.next() {
            let word = words.next()?;
            if word.key != one.key && !are_short_for(one, old.next()?, word) {
                return None;
            }
        }
    }
    if let Some(next) = words.next() {
        if next.key == filler.key {
            return None;
        }
        if let Some(own) = typed.first() {
            // Compare the longer word in full. A short word can be just its ending.
            let said = std::slice::from_ref(next);
            let alike = if own.key.chars().count() >= next.key.chars().count() {
                is_after_alike(&typed, said)
            } else {
                is_after_alike(said, &typed)
            };
            if alike || is_filler(&format!(" {}", next.key)) {
                return None;
            }
        }
    }
    Some((prefix, direct.unwrap_or("")))
}

fn is_filler(gone: &str) -> bool {
    static FILLER: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::new(
            r"(?ix)^[.,!?\u{2026}]*\s+(?:u+h*m+|u+h+|e+hm*|a+hm?|h+m+|m{3,}|\u{E4}+h+m*|euh+
            |\u{445}\u{43C}+|\u{43C}{3,})[.,\u{2026}]*\s*$",
        )
        .ok()
    });
    FILLER.as_ref().is_some_and(|filler| filler.is_match(gone))
}

/// What to go on from where the newest text begins with `edited`, and not with
/// `base`: "flower" corrected to "flour" is "flour" by now. So is a word added at
/// the end that was said then. A word deleted there stays out, but where the edit
/// only took away a filler, a word said twice, or the name of a mark that stands
/// there by now (mirrors `saidByNow` in overlayEdit.ts).
fn said_by_now<'a>(edited: &'a str, base: &'a str, text: &'a str) -> Option<(&'a str, &'a str)> {
    let (edited, base) = (edited.trim(), base.trim());
    if edited == base || !edited.starts_with(base) && rest_of(text, base).is_some() {
        return None;
    }
    let [was, mine] = [base, edited].map(|text| cut_words(&folded(text)));
    let more = &was[mine.len().min(was.len())..];
    let last = mine.last().map(|word| &word.key);
    let is_again = base.starts_with(edited)
        && !more.is_empty()
        && more.iter().all(|word| Some(&word.key) == last);
    let once = said_once(edited);
    let (begun, rest) = match rest_after(text, edited) {
        Some(rest) => (edited, rest),
        None if is_again => (once, rest_after(text, once)?),
        None => return before_filler(edited, base, &was, text),
    };
    let next = cut_words(&folded(rest));
    let next = next.first().map(|word| &word.key);
    let Some(gone) = base.strip_prefix(edited) else {
        let is_back = was.last().map(|word| &word.key) == next;
        return (!is_back || mine.len() >= was.len()).then_some((begun, rest));
    };
    if more.iter().any(|word| Some(&word.key) == next) {
        return None;
    }
    static MARKS: LazyLock<Vec<crate::audio_toolkit::BuiltinMark>> =
        LazyLock::new(crate::audio_toolkit::builtin_marks);
    // The same name can be one word or several, with spaces or hyphens.
    let is_mark = gone.starts_with(char::is_whitespace)
        && rest.starts_with(is_guessed)
        && MARKS.iter().any(|mark| {
            rest.starts_with(&mark.typed)
                && mark
                    .id
                    .chars()
                    .filter(|&c| c != ' ')
                    .eq(more.iter().flat_map(|word| word.key.chars()))
        });
    (is_again || is_mark || is_filler(gone)).then_some((begun, rest))
}

/// The user's edit of `base` with what was said after it: `heard` as the model
/// gave it and `finished` with the text rules and Proofreading. `split` cuts it
/// after a text and before the one that went on from there.
pub fn merge_session(
    edited: &str,
    base: &str,
    (heard, finished): (&str, &str),
    split: impl FnOnce(&str, &str) -> EditSplit,
) -> String {
    // "N B A" typed over the "NBA" that the heard text has is the person's own.
    let is_own = !edited.starts_with(base.trim()) && rest_of(heard, base.trim()).is_some();
    if let Some((begun, rest)) = said_by_now(edited, base, finished).filter(|_| !is_own) {
        // Use the matched text for marks and for a word put in before new
        // speech. Cutting again could split a sign from its number.
        let inserted = begun != edited.trim() && !base.trim().starts_with(edited.trim());
        if rest.starts_with(is_mark) || inserted && !rest.is_empty() {
            let rest = rest.trim_end();
            let (marks, after) =
                rest.split_at(rest.find(char::is_whitespace).unwrap_or(rest.len()));
            let tail = after.trim_start();
            let word =
                edited.trim_end_matches(|c: char| c.is_whitespace() || is_mark(c) && !is_symbol(c));
            let end = &edited.trim_end()[word.len()..];
            let sign = marks.trim_end_matches(|c| is_mark(c) && !is_symbol(c));
            let after = &marks[sign.len()..];
            // A sign taken off the replaced words stays off, even if it moved sides.
            let removed =
                !sign.is_empty() && base.matches(sign).count() > word.matches(sign).count();
            let added = if removed { "" } else { sign };
            // A closing quote alone leaves room for a comma after it.
            let keep_marks = end
                .chars()
                .next()
                .is_none_or(|mark| closes_pair(word, mark) == Some(true));
            let closing: String = if !tail.is_empty() && keep_marks {
                after.to_string()
            } else {
                after
                    .chars()
                    .filter(|&mark| closes_pair(edited, mark) == Some(true))
                    .collect()
            };
            // Include the words before the gap so a line break stays a line break.
            let text = finished.trim_end();
            let gap = gap_after(&text[..text.len() - tail.len()]);
            return format!("{word}{added}{end}{closing}{gap}{tail}");
        }
        return merge_edit(edited, &split(begun, ""), finished);
    }
    let (edited, base, rest) = up_to_edit(edited, base, heard);
    merge_edit(edited, &split(base, rest), finished)
}

/// The words an edit left at the end that are taken from the final text.
const TAKEN_AGAIN: usize = 3;

/// `edited` and the text it began from, `base`, up to the last words that the
/// edit left alone, and those words: what an edit of
/// another word has after it is what was said, however it is written by then in
/// `text` (mirrors `leftAlone` in overlayEdit.ts). Both are whole, with nothing
/// after them, when the edit is of the end itself.
fn up_to_edit<'a>(edited: &'a str, base: &'a str, text: &str) -> (&'a str, &'a str, &'a str) {
    let whole = (edited, base, "");
    let (mine, old) = (edited.trim_end(), base.trim_end());
    let mut begun: usize = (mine.chars().zip(old.chars()))
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum();
    // Whole words only: "twenty" doesn't begin like the "to" before it.
    let is_letter = |c: char| c.is_alphanumeric() || !(c.is_whitespace() || is_mark(c));
    let goes_on = |text: &str, at: usize| {
        text[..at].ends_with(is_letter) && text[at..].starts_with(is_letter)
    };
    while goes_on(mine, begun) || goes_on(old, begun) {
        begun -= old[..begun].chars().next_back().map_or(1, char::len_utf8);
    }
    // What was deleted can read like what stands before it: "and 5" of "5 and 5".
    let pairs = mine[begun..].chars().rev().zip(old[begun..].chars().rev());
    let mut same: usize = pairs
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum();
    // "Now we" for "We": only the capital went.
    let first = old.chars().next();
    if first.is_some_and(|c| same + c.len_utf8() == old.len()) && mine.len() > old.len() {
        let typed = mine[..mine.len() - same].chars().next_back();
        if first.zip(typed).is_some_and(|(a, b)| is_same_letter(a, b)) {
            same = old.len();
        }
    }
    if same == 0 {
        return whole;
    }
    // With only a sign added to the edit, let the usual end rule attach it.
    // Taking the last word again would also take a guessed full stop.
    let marks = after_words(text);
    if marks.contains(is_symbol)
        && text
            .trim_end()
            .strip_suffix(marks)
            .is_some_and(|head| head.to_lowercase() == mine.to_lowercase())
    {
        return whole;
    }
    let list = cut_words(&folded(old));
    let typed = cut_words(&folded(mine));
    let ends: Vec<usize> = typed.iter().map(|word| mine.len() - word.start).collect();
    let end = |word: &Word| old.len() - word.start;
    // After the same space, or one that is new where the text began: "part time"
    // that became "part-time" is one word.
    let is_left = |word: &Word| {
        let (end, last) = (end(word), |text: &str| text.chars().next_back());
        end <= same
            && ends.contains(&end)
            && (end == mine.len()
                || match last(&old[..old.len() - end]) {
                    None => mine[..mine.len() - end].ends_with(char::is_whitespace),
                    before => last(&mine[..mine.len() - end]) == before,
                })
    };
    let Some(first) = list.iter().position(is_left) else {
        return whole;
    };
    // Not in a number or right after one, in a row of a script written without
    // spaces, nor where one word can be written on to the other: what stands
    // before is looked for as it is.
    let within = in_numbers(&list);
    let said = cut_words(&folded(text));
    let can_start = |&at: &usize| {
        let Some(before) = at.checked_sub(1) else {
            return true;
        };
        let key = list[at].key.as_str();
        let as_one = [&list[before].key, key].concat();
        list[at].run <= 1
            && within[at] <= 1
            && within[before] == 0
            && (!SHORT.iter().any(|(word, _)| *word == key) || can_be_short(key, &said))
            && power_of(key).is_none()
            && !said.iter().any(|word| word.key == as_one)
    };
    let last = list.len().saturating_sub(TAKEN_AGAIN);
    // The "and" an edit put between two numbers parts them.
    let is_parted = first > 0 && is_link(&list[first - 1].key);
    let last = last.min(list.len().saturating_sub(1));
    let near = (first..=last).rev();
    let far = first.max(last + 1)..list.len();
    let starts = near.chain(far).filter(can_start);
    let mut other = None;
    for from in starts.chain(is_parted.then_some(first)) {
        let end = end(&list[from]);
        let (head, rest) = mine.split_at(mine.len() - end);
        let begun = &old[..old.len() - end];
        // What was typed on to the number is the edit's: "\u{20AC} 500" or
        // "1 500" for "500".
        let before = typed.iter().rfind(|word| word.start < head.len());
        let is_typed_on =
            is_of_number(&list[from].key) && before.is_some_and(|word| is_of_number(&word.key));
        if is_typed_on || head.trim_end().ends_with(is_currency) {
            continue;
        }
        let at = cut(begun, text, rest, str::to_string, str::to_string);
        let (now, begins) = (text.split_at(at), cut_words(&folded(begun)));
        let is_named = names(&begins).any(|count| names_symbol(begun, &begins, count, now));
        if !is_named && !end_alike(begun, now.0, rest) {
            continue;
        }
        // With as many numbers before it, a cut is not inside one of them.
        match goes_on_alike((begun, rest), now) {
            Some(true) => return (head, begun, rest),
            Some(false) => _ = other.get_or_insert((head, begun, rest)),
            None => {}
        }
    }
    other.unwrap_or(whole)
}

/// Whether `a` and `b` end between the same two words. A symbol there can be a
/// word of the other text ("@" for "at"), or make one word of two ("T-shirt").
fn end_alike(a: &str, b: &str, rest: &str) -> bool {
    let (one, other) = (folded(a), folded(b));
    let last = cut_words(&one).pop();
    let next = cut_words(&folded(rest)).into_iter().next();
    if (last.iter().chain(&next)).any(|word| is_symbol_of(&word.key, after_words(&other))) {
        return true;
    }
    let marks = |text: &str| {
        let marks = after_words(text).trim_start();
        let marks = marks.strip_prefix(is_sign).unwrap_or(marks);
        let is_other = |c: &char| !c.is_whitespace() && !ends_sentence(*c);
        marks.chars().filter(is_other).collect::<String>()
    };
    let is_apart = |text: &str| text.is_empty() || text.ends_with(char::is_whitespace);
    marks(&one) == marks(&other) && is_apart(a) == is_apart(b)
}

/// How many numbers `list` has. The "am" of "I am" is none.
fn numbers_in(list: &[Word]) -> usize {
    let within = in_numbers(list);
    let is_end = |i: usize| within.get(i + 1).is_none_or(|&next| next <= within[i]);
    (0..list.len())
        .filter(|&i| {
            within[i] > 0 && is_end(i) && !digits_of(&list[i + 1 - within[i]..=i]).is_empty()
        })
        .count()
}

/// Whether both end in the same word or nearly ("raisd" for "raised"), or
/// both in a number.
fn is_after_alike(begun: &[Word], said: &[Word]) -> bool {
    match (begun.last(), said.last()) {
        (Some(was), Some(is)) => {
            was.key == is.key
                || is_of_number(&was.key) && is_of_number(&is.key)
                || likeness(begun, said, 1).is_some()
        }
        (was, is) => was.is_none() && is.is_none(),
    }
}

/// Whether what stands after a cut of the newest text is what stood after the
/// one of the text before the edit: after the same words, or begun with the same
/// word or both with a number. `Some(false)` where the words, the marks or the
/// numbers before it are others.
fn goes_on_alike(old: (&str, &str), new: (&str, &str)) -> Option<bool> {
    let [begun, rest, said, tail] = [old.0, old.1, new.0, new.1].map(|t| cut_words(&folded(t)));
    let (one, other) = (rest.first()?, tail.first()?);
    let is_same = begun.len() == said.len() && begun.iter().zip(&said).all(|(a, b)| a.key == b.key);
    let is_alike = one.key == other.key
        || can_be_short(&one.key, &tail[..1])
        || is_unit_short(&one.key, &other.key)
        || is_of_number(&one.key) && is_of_number(&other.key) && power_of(&other.key).is_none();
    let is_sure = || {
        is_after_alike(&begun, &said)
            && opened(old.1) == opened(new.1)
            && numbers_in(&begun) == numbers_in(&said)
    };
    (is_same || is_alike).then(|| is_same || is_sure())
}

/// The marks `text` begins with, but quotes and the sign of a number.
fn opened(text: &str) -> String {
    let is_quote = |c: char| matches!(c, '"' | '\'' | '\u{2018}'..='\u{201F}');
    text.chars()
        .take_while(|&c| c.is_whitespace() || is_mark(c))
        .filter(|&c| !c.is_whitespace() && !is_sign(c) && !is_quote(c))
        .collect()
}

/// The user's edited text followed by what `final_text` has for the speech after
/// the part it covered. `final_text` is `split.whole`, which Proofreading may
/// have rewritten. See the module docs.
fn merge_edit(edited: &str, split: &EditSplit, final_text: &str) -> String {
    let both = |number: &Option<(String, String)>| {
        let number = number.as_ref();
        number.map(|(then, now)| (folded(then), folded(now)))
    };
    let split = EditSplit {
        base: folded(&split.base),
        whole: folded(&split.whole),
        before: folded(&split.before),
        seen: folded(&split.seen),
        number: both(&split.number),
        with_unit: both(&split.with_unit),
        after: folded(&split.after),
        gap: split.gap.clone(),
        rest: folded(&split.rest),
    };
    unfolded(&merged(&folded(edited), &split, &folded(final_text)))
}

/// The word for how much of a number there is that `text` ends in, where it is
/// written with a point.
fn short_scale(text: &str) -> Option<String> {
    const SHORT_SCALES: [&str; 9] = [
        "mio",
        "mrd",
        "mln",
        "mld",
        "bn",
        "mn",
        "tn",
        "\u{43C}\u{43B}\u{43D}",
        "\u{43C}\u{43B}\u{440}\u{434}",
    ];
    let text = text.trim_end().strip_suffix('.')?.to_lowercase();
    let scale = SHORT_SCALES.iter().find(|scale| {
        let number = text.strip_suffix(**scale);
        let number = number.and_then(|text| text.strip_suffix([HELD, ' ']));
        number.is_some_and(|number| number.ends_with(char::is_numeric))
    })?;
    Some(scale.to_string())
}

/// Whether `then` is several numbers with something between them, and `now` one:
/// "5+4" is not the "four" that the text has there since, nor "2-for-1" the "one".
fn loses_a_part(then: &str, now: &str) -> bool {
    static PARTS: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r"\p{N}\s*(?:[+*/=\x{D7}\x{F7}]|-\p{L}+-)\s*\p{N}").ok());
    let has_parts = |text: &str| PARTS.as_ref().is_some_and(|parts| parts.is_match(text));
    has_parts(then) && !has_parts(now)
}

fn merged(edited: &str, split: &EditSplit, final_text: &str) -> String {
    let mut edited = edited.trim_end();
    let NewSpeech {
        marks,
        gap,
        tail,
        joint,
        guess,
    } = new_speech(split, final_text);
    // A mark the person typed or took away before words left alone is theirs.
    let is_own =
        !split.rest.is_empty() && after_words(edited).trim() != after_words(&split.base).trim();
    let marks = match marks.chars().all(|c| c == ' ' || is_guessed(c)) && is_own {
        true => String::new(),
        false => marks,
    };
    edited = edited
        .strip_suffix(guess.as_str())
        .unwrap_or(edited)
        .trim_end();
    // The symbol after a number that is joined to what follows isn't its own.
    let (number, with_unit) = [&split.number, &split.with_unit]
        .map(|number| {
            let (then, now) = number.as_ref()?;
            // Nor is a mark that closes a pair before it.
            let now = now
                .strip_suffix(joint.as_str())
                .map_or(now.as_str(), |now| now.trim_end_matches(closes));
            (then != now && !loses_a_part(then, now)).then_some((then.as_str(), now))
        })
        .into();
    let before = split.before.trim_end();
    let before = before.strip_suffix(joint.as_str()).unwrap_or(before);
    let (head, marks) = settle_number(edited, &split.base, before, number, with_unit, &marks);
    if head.is_empty() {
        return tail;
    }
    // The point of "3 Mio." goes with it where the edit has another word.
    let is_gone = short_scale(before).is_some_and(|scale| !head.to_lowercase().ends_with(&scale));
    let marks = match marks.strip_prefix('.') {
        Some(rest) if is_gone => rest.to_string(),
        _ => marks,
    };
    // The first word has the capital the edit gave it, or none; one that is the
    // same word is written as in the edit ("ok" for "OK").
    let [typed, now] = [split.rest.as_str(), &tail].map(|text| {
        let word = text.split_whitespace().next().unwrap_or_default();
        word.trim_end_matches(is_mark)
    });
    let is_same_word = !typed.is_empty()
        && tail.starts_with(now)
        && typed.chars().count() == now.chars().count()
        && typed
            .chars()
            .zip(now.chars())
            .all(|(a, b)| is_same_letter(a, b));
    let tail = match (split.rest.chars().next(), tail.chars().next()) {
        _ if split.base.is_empty() && is_same_word => typed.to_string() + &tail[now.len()..],
        (Some(typed), Some(first)) if split.base.is_empty() && is_same_letter(typed, first) => {
            typed.to_string() + &tail[first.len_utf8()..]
        }
        _ => tail,
    };
    let marks = marks_for(&head, &marks);
    let gap = if tail.is_empty() { "" } else { &gap };
    format!("{head}{marks}{gap}{tail}")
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

/// The most cells a word comparison may take; a larger edit is not learned from.
const MAX_COMPARE_CELLS: usize = 4_000_000;

fn too_large(n: usize, m: usize) -> bool {
    n.saturating_mul(m) > MAX_COMPARE_CELLS
}

/// How many words are equal at the start, and at the end of what is left.
fn equal_ends(n: usize, m: usize, same: impl Fn(usize, usize) -> bool) -> (usize, usize) {
    let shorter = n.min(m);
    let start = (0..shorter).take_while(|&i| same(i, i)).count();
    let end = (0..shorter - start)
        .take_while(|&k| same(n - 1 - k, m - 1 - k))
        .count();
    (start, end)
}

/// `table[i][j]`: common words of `old[i..]` and `new[j..]`.
fn lcs_table(old: &[String], new: &[String]) -> Vec<Vec<usize>> {
    let (n, m) = (old.len(), new.len());
    let mut lcs = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if old[i] == new[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    lcs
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

    // The equal start and end stay as they are; only the middle is aligned.
    let (start, end) = equal_ends(n, m, |i, j| {
        crate::unsure::strip_edge_punctuation(old[i])
            == crate::unsure::strip_edge_punctuation(new[j])
    });
    let (mid_n, mid_m) = (n - start - end, m - start - end);
    if too_large(mid_n, mid_m) {
        return Vec::new();
    }
    let lcs = lcs_table(
        &old_keys[start..start + mid_n],
        &new_keys[start..start + mid_m],
    );
    // Words kept as they were: matched and also written the same way.
    let mut kept: Vec<(usize, usize)> = (0..start).map(|i| (i, i)).collect();
    let (mut i, mut j) = (0, 0);
    while i < mid_n && j < mid_m {
        let (a, b) = (start + i, start + j);
        if old_keys[a] == new_keys[b] {
            if crate::unsure::strip_edge_punctuation(old[a])
                == crate::unsure::strip_edge_punctuation(new[b])
            {
                kept.push((a, b));
            }
            i += 1;
            j += 1;
        } else if lcs[i + 1][j] >= lcs[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    kept.extend((0..end).rev().map(|k| (n - 1 - k, m - 1 - k)));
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
    // The equal start and end pair up by position; only the middle is aligned.
    let (start, end) = equal_ends(n, m, |i, j| {
        old[i].key == new[j].key && old[i].lead == new[j].lead && old[i].trail == new[j].trail
    });
    let (mid_n, mid_m) = (n - start - end, m - start - end);
    if too_large(mid_n, mid_m) {
        return Vec::new();
    }
    let keys = |tokens: &[QuoteToken]| tokens.iter().map(|t| t.key.clone()).collect::<Vec<_>>();
    let lcs = lcs_table(
        &keys(&old[start..start + mid_n]),
        &keys(&new[start..start + mid_m]),
    );
    // For each word of `to`, the word of `from` it lines up with.
    let mut partner: Vec<Option<usize>> = vec![None; m];
    for (j, slot) in partner.iter_mut().enumerate().take(start) {
        *slot = Some(j);
    }
    for k in 0..end {
        partner[m - 1 - k] = Some(n - 1 - k);
    }
    let (mut i, mut j) = (0, 0);
    while i < mid_n && j < mid_m {
        if old[start + i].key == new[start + j].key {
            partner[start + j] = Some(start + i);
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

    fn merge_edit(base: &str, edited: &str, final_text: &str) -> String {
        let final_text = &with_sums(final_text, base);
        merge_session(edited, base, (final_text, final_text), |base, rest| {
            EditSplit::plain(base, final_text, rest)
        })
    }

    fn swap(heard: &str, meant: &str, first: usize, end: usize) -> WordSwap {
        WordSwap {
            heard: heard.into(),
            meant: meant.into(),
            first_word: first,
            end_word: end,
        }
    }

    #[test]
    fn a_long_transcript_is_compared_only_where_it_changed() {
        // 20,000 words a side would be a 400 million cell table.
        let base = "so it goes on ".repeat(5000);
        let edited = format!("{base}teh end");
        let base = format!("{base}the end");
        assert_eq!(
            word_swaps(&base, &edited),
            vec![swap("the", "teh", 20_000, 20_001)]
        );
        let quoted = base.replace("the end", "the \"end\"");
        assert_eq!(added_quotes(&base, &quoted).len(), 1);
        // Changed throughout: too large to compare, so nothing is learned.
        let other = "a b c d e ".repeat(4000);
        assert!(word_swaps(&base, &other).is_empty());
        assert!(added_quotes(&base, &other).is_empty());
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
        // Written without spaces, each character is compared by itself.
        for (base, edited, spoken, merged) in [
            ("今天", "明天", "今天天气很好", "明天天气很好"),
            ("今天天气", "明天天气", "今天天气很好。", "明天天气很好。"),
            (
                "我用 Kestrel",
                "我用 Merlin",
                "我用 Kestrel 写字",
                "我用 Merlin 写字",
            ),
            ("今天", "明天", "今天", "明天"),
            ("draft", "final", "draft (日本語)", "final (日本語)"),
            (
                "draft",
                "final",
                "draft「\u{201C}日本」",
                "final「\u{201C}日本」",
            ),
            ("draft", "final", "draft \"日本\" now", "final \"日本\" now"),
            ("今天", "明天", "\"今天\"天气", "明天天气"),
            ("draft", "final", "draft(日本語)", "final(日本語)"),
            (
                "draft",
                "final",
                "draft\u{201C}日本\u{201D}",
                "final\u{201C}日本\u{201D}",
            ),
        ] {
            assert_eq!(merge_edit(base, edited, spoken), merged);
        }
        // Digits stand for the words the number was said in, no more.
        assert_eq!(
            merge_edit("we need one two", "we want one two", "We need 12 apples"),
            "we want 12 apples"
        );
    }

    #[test]
    fn a_word_now_written_as_one_takes_no_new_speech_with_it() {
        for (base, edited, spoken, merged) in [
            (
                "visit our web site",
                "see our web site",
                "visit our website opens",
                "see our website opens",
            ),
            (
                "visit our website",
                "see our website",
                "visit our web site opens",
                "see our web site opens",
            ),
            (
                "visit our web sight",
                "see our web sight",
                "visit our website opens",
                "see our website opens",
            ),
            // The mark after it doesn't hide the place.
            (
                "visit our web sight",
                "see our web sight",
                "visit our website. Opens at nine",
                "see our website. Opens at nine",
            ),
            // Nothing alike: the word was revised.
            ("the red", "the bed", "the automobile", "the bed"),
        ] {
            assert_eq!(merge_edit(base, edited, spoken), merged, "{spoken}");
        }
    }

    #[test]
    fn a_number_that_went_on_after_the_edit_is_whole() {
        for (base, edited, spoken, merged) in [
            (
                "we paid 20",
                "they paid 20",
                "we paid $20 today",
                "they paid $20 today",
            ),
            (
                "we paid 20",
                "they paid (20)",
                "we paid \u{20AC}20.50 today",
                "they paid (\u{20AC}20.50) today",
            ),
            (
                "it is 20",
                "that is 20",
                "it is 20% today",
                "that is 20% today",
            ),
            ("it is 20", "that is 20", "it is 20%", "that is 20%"),
            ("it is 20", "that is 20", "it is 20 %", "that is 20 %"),
            ("it is 20.", "that is 20.", "it is 20%.", "that is 20%."),
            ("it is 20", "that is 30", "it is 20%.", "that is 30%"),
            ("rate 20.", "rate 21.", "rate 20.5%.", "rate 21.5%."),
            ("rate 20.", "the rate 20.", "rate 20%.", "the rate 20%."),
            ("rate 20.", "rate 21.", "rate 20.", "rate 21."),
            ("rate 20.", "rate 21.", "rate 20!", "rate 21."),
            (
                "use \u{2018}red",
                "try \u{2018}blue",
                "use \u{2018}red\u{2019}/\u{2018}green\u{2019}",
                "try \u{2018}blue\u{2019}/\u{2018}green\u{2019}",
            ),
            (
                "use 'red",
                "try 'blue",
                "use 'red' or not",
                "try 'blue' or not",
            ),
            (
                "use 'red",
                "try blue, it's",
                "use 'red' or not",
                "try blue, it's or not",
            ),
            ("it is 20", "that is 20.", "it is 20%", "that is 20%."),
            ("it is 20", "that is (20)", "it is 20%.", "that is (20%)"),
            (
                "call at 3",
                "ring at 3",
                "call at 3:30 PM",
                "ring at 3:30 PM",
            ),
            (
                "it is 20",
                "that is 20",
                "it is 20%, she said",
                "that is 20%, she said",
            ),
            ("it is 20%", "that is 20", "it is 20%", "that is 20"),
            ("it is done", "that is done", "it is done.", "that is done."),
            ("we need 20", "they need 20", "we need 25", "they need 25"),
            ("on the 20", "by the 20", "on the 21st", "by the 21st"),
            (
                "we need 20",
                "they need 20",
                "we need 25, she said",
                "they need 25, she said",
            ),
            ("call at 3", "ring at 3", "call at 3pm", "ring at 3pm"),
            (
                "call at 3",
                "ring at 3",
                "call at 3:30 today",
                "ring at 3:30 today",
            ),
            (
                "we paid 500",
                "they paid 500",
                "we paid \u{20AC} 500 today",
                "they paid \u{20AC} 500 today",
            ),
            (
                "we paid 500",
                "they paid 500",
                "we paid 500 \u{20AC} today",
                "they paid 500 \u{20AC} today",
            ),
            // A currency the edit gave it stays, and stays the only one.
            (
                "we paid 500",
                "they paid \u{20AC} 500",
                "we paid 500 \u{20AC} today",
                "they paid \u{20AC} 500 today",
            ),
            (
                "we paid 5",
                "they paid \u{20AC}5",
                "we paid 5.50 \u{20AC}, she said",
                "they paid \u{20AC}5.50, she said",
            ),
            (
                "we paid 5",
                "they paid 5 \u{20AC}",
                "we paid -\u{20AC}5.50 today",
                "they paid -5.50 \u{20AC} today",
            ),
            ("it is 20", "that is 20%", "it is 20 %.", "that is 20%"),
            // The edit moved the sign, or wrote more after the amount.
            (
                "we paid \u{20AC} 5",
                "we paid \u{20AC}5",
                "we paid \u{20AC} 5.50 today",
                "we paid \u{20AC}5.50 today",
            ),
            (
                "we paid 500",
                "we paid \u{20AC}500 each",
                "we paid 500 \u{20AC} today",
                "we paid \u{20AC}500 each today",
            ),
            (
                "we paid 500",
                "we paid 500, each",
                "we paid 500 \u{20AC} today",
                "we paid 500 \u{20AC}, each today",
            ),
            (
                "it is 20",
                "it is 20 or so",
                "it is 20% today",
                "it is 20% or so today",
            ),
            (
                "we paid 20",
                "we paid 20 each",
                "we paid $20 today",
                "we paid $20 each today",
            ),
            (
                "we paid 5",
                "we paid \u{20AC}5 each",
                "we paid 5.50 \u{20AC} today",
                "we paid \u{20AC}5.50 each today",
            ),
            // The same amount twice: the one the edit changed stays changed,
            // and the earlier one is not the one that went on.
            (
                "we paid 5 for tea and paid 5",
                "we paid 5 for tea and paid 9",
                "we paid 5 for tea and paid 5.50 \u{20AC} today",
                "we paid 5 for tea and paid 9.50 \u{20AC} today",
            ),
            (
                "we paid 5 for tea and paid 5",
                "we paid 6 for tea and paid 5",
                "we paid 5 for tea and paid 5.50 \u{20AC} today",
                "we paid 6 for tea and paid 5.50 \u{20AC} today",
            ),
            (
                "we paid 5 for tea and paid 5",
                "we paid 5",
                "we paid 5 for tea and paid 5.50 \u{20AC} today",
                "we paid 5 today",
            ),
            (
                "we paid 500",
                "we paid 500 for 2",
                "we paid 500 \u{20AC} today",
                "we paid 500 \u{20AC} for 2 today",
            ),
            (
                "we paid 2",
                "we paid 2 for 2",
                "we paid 2 \u{20AC} today",
                "we paid 2 \u{20AC} for 2 today",
            ),
            (
                "buy 5 at 5",
                "buy 5 at 5 each",
                "buy 5 at 5.50 today",
                "buy 5 at 5.50 each today",
            ),
            (
                "it is 20",
                "it is 20% or so",
                "it is 20.5% today",
                "it is 20.5% or so today",
            ),
            // The edit took the sign away.
            (
                "we paid \u{20AC}5",
                "we paid 5",
                "we paid 5.50 \u{20AC} today",
                "we paid 5.50 today",
            ),
            (
                "it was 500 \u{20AC} 20",
                "that was 500 \u{20AC} 20",
                "it was 500 \u{20AC} 25 times",
                "that was 500 \u{20AC} 25 times",
            ),
            // Changed by the edit, it stays.
            (
                "we paid 20",
                "we paid 30",
                "we paid $20 today",
                "we paid $30 today",
            ),
            (
                "we paid 500",
                "we paid 600 for 2",
                "we paid 500 \u{20AC} today",
                "we paid 600 for 2 today",
            ),
            (
                "we paid 500",
                "we paid 600",
                "we paid 500 \u{20AC} today",
                "we paid 600 \u{20AC} today",
            ),
            (
                "we paid 500",
                "we paid him",
                "we paid 500 \u{20AC} today",
                "we paid him today",
            ),
            (
                "buy 5 at 5",
                "buy 5 each",
                "buy 5 at 5.50 today",
                "buy 5 each today",
            ),
            (
                "we paid 500",
                "we paid 500 000 then",
                "we paid $500 today",
                "we paid 500 000 then today",
            ),
            (
                "call at 3",
                "call at 3 PM sharp",
                "call at 3:30 today",
                "call at 3 PM sharp today",
            ),
            (
                "we need one hundred and twenty five",
                "they need one hundred and twenty five",
                "we need 125 boxes today",
                "they need 125 boxes today",
            ),
        ] {
            assert_eq!(merge_edit(base, edited, spoken), merged, "{spoken}");
        }
    }

    #[test]
    fn a_mark_that_came_after_the_edit_is_kept() {
        for (base, edited, spoken, merged) in [
            ("yes", "sure", "yes, and then", "sure, and then"),
            ("yes,", "sure", "yes, and then", "sure and then"),
            ("yes", "sure,", "yes, and then", "sure, and then"),
            ("yes.", "sure.", "yes, and then", "sure. and then"),
            ("wait", "hold", "wait - what", "hold - what"),
            (
                "say \"red",
                "say \"blue",
                "say \"red\" now",
                "say \"blue\" now",
            ),
            ("say red", "say blue", "say \"red\", now", "say blue, now"),
            // A vowel sign is part of the word.
            ("ที่", "นี่", "ที่ บ้าน", "นี่ บ้าน"),
        ] {
            assert_eq!(merge_edit(base, edited, spoken), merged, "{base}");
        }
    }

    #[test]
    fn a_word_revised_into_another_script_takes_no_new_speech_with_it() {
        for (base, spoken, merged) in [
            ("check 文件", "check file size", "check 文件 size"),
            (
                "check 文件大小",
                "check file size now",
                "check 文件大小 now",
            ),
            ("check file", "check 文件大小", "check file大小"),
            (
                "check インターフェース",
                "check interface design now please",
                "check インターフェース design now please",
            ),
            ("check 文件", "check 文件 size", "check 文件 size"),
            ("one 二 three", "one two three four", "one 二 three four"),
        ] {
            assert_eq!(merge_edit(base, base, spoken), merged, "{base}");
        }
    }

    #[test]
    fn a_joining_symbol_takes_the_place_of_a_guessed_full_stop() {
        for (base, edited, text, merged) in [
            (
                "This is a function.",
                "That is a function",
                "This is a function/API call.",
                "That is a function/API call.",
            ),
            (
                "This is a function.",
                "That is a function.",
                "This is a function/API call.",
                "That is a function/API call.",
            ),
            (
                "see example.",
                "see sample",
                "see example.com now",
                "see sample.com now",
            ),
            (
                "see example.",
                "see sample.",
                "see example.com now",
                "see sample.com now",
            ),
            (
                "see a well-",
                "see one good-",
                "see a well-known",
                "see one good-known",
            ),
            // Two numbers of a sum, and one number.
            (
                "the answer is 5",
                "the answer is 6",
                "the answer is 5+2",
                "the answer is 6+2",
            ),
            (
                "we need 5",
                "we need 5 today",
                "we need 5+2",
                "we need 5 today+2",
            ),
            ("it is 2", "it was 2", "it is 2.5 now", "it was 2.5 now"),
            ("it is 5", "it is 6", "it is 5\u{D7}2", "it is 6\u{D7}2"),
            ("it is 5", "it is 6", "it is 5\u{F7}2", "it is 6\u{F7}2"),
            ("it is 5", "it is 6", "it is 5\u{2212}2", "it is 6\u{2212}2"),
        ] {
            assert_eq!(merge_edit(base, edited, text), merged, "{text}");
        }
    }

    /// Every sign an edited number can have with every one that can be said, read
    /// by overlayEdit.test.ts too: the bar shows what is pasted.
    #[test]
    fn an_edited_number_keeps_one_sign_and_what_was_said_on_to_it() {
        let rows = include_str!("../fixtures/edited_numbers.json");
        let rows: Vec<[String; 4]> = serde_json::from_str(rows).unwrap();
        let wrong: Vec<_> = rows
            .iter()
            .filter_map(|[base, edited, text, merged]| {
                let got = merge_edit(base, edited, text);
                (got != *merged).then(|| format!("{base} | {edited} | {text} | {merged} | {got}"))
            })
            .collect();
        assert!(
            wrong.is_empty(),
            "{} wrong:\n{}",
            wrong.len(),
            wrong.join("\n")
        );
    }

    /// "Two, twenty" is no number that "20,000,000" goes on from.
    #[test]
    fn a_number_in_words_after_another_one_keeps_both() {
        let (base, text) = ("For team 2, twenty", "For team 2, 20,000,000 points.");
        let counted = |text: &str| text.replace("twenty", "20");
        let at = cut(base, text, "", str::to_string, counted);
        let split = EditSplit {
            number: number_went_on(base, &text[..at], &text[..at], counted),
            before: text[..at].to_string(),
            after: text[at..].to_string(),
            gap: gap_after(&text[..at]),
            ..EditSplit::plain(base, text, "")
        };
        assert_eq!(
            super::merge_edit("For group 2, twenty", &split, text),
            "For group 2, 20,000,000 points."
        );
    }

    /// The same edits as in overlayEdit.test.ts.
    #[test]
    fn a_mark_of_the_edit_and_the_rest_of_a_number_are_kept() {
        for (base, edited, text, merged) in [
            // Another guess at the end of a sentence is no symbol.
            ("Ready?", "Go!", "Ready. Next step.", "Go! Next step."),
            ("Ready?", "Go", "Ready. Next step.", "Go Next step."),
            ("Ready.", "Go!", "Ready: next step.", "Go! next step."),
            // What was said on to a number the edit changed.
            ("Pay 5", "Pay 6", "Pay 5/2 today", "Pay 6/2 today"),
            ("Pay 5", "Pay 6", "Pay 5/2", "Pay 6/2"),
            ("Pay 5", "Pay 6", "Pay $5.50 today", "Pay $6.50 today"),
            ("Pay 5", "Pay $6", "Pay 5.50 today", "Pay $6.50 today"),
            ("Pay 5.", "Pay 6!", "Pay 5.50 today", "Pay 6.50! today"),
            ("it is 20", "it is 21", "it is 20.5% now", "it is 21.5% now"),
            (
                "call at 4",
                "call at 5",
                "call at 4:30 PM",
                "call at 5:30 PM",
            ),
            // One the edit wrote out, took away or put another word after.
            ("Pay 5", "Pay 6.5", "Pay 5/2 today", "Pay 6.5 today"),
            ("Pay 5", "Pay them", "Pay 5/2 today", "Pay them today"),
            (
                "Pay 5",
                "Pay 6 people",
                "Pay 5/2 today",
                "Pay 6 people today",
            ),
            ("Pay 5", "Pay 6", "Pay 55 today", "Pay 6 today"),
            // A symbol after a mark that closes a pair, or before one that
            // opens it.
            (
                "Use (red)",
                "Try (blue)",
                "Use (red)/green",
                "Try (blue)/green",
            ),
            (
                "Use (red).",
                "Try blue",
                "Use (red)/(green) now",
                "Try blue/(green) now",
            ),
            (
                "Use \"red\"",
                "Try \"blue\"",
                "Use \"red\"/\"green\"",
                "Try \"blue\"/\"green\"",
            ),
            ("Use (5)", "Try (6)", "Use (5)/2 now", "Try (6)/2 now"),
            (
                "it is 20",
                "it is 21%",
                "it is 20.5% now",
                "it is 21.5% now",
            ),
            // The sign the edit wrote is the only one.
            (
                "In 2024, 24",
                "In 2024, 25%",
                "In 2024, 24.5% voted",
                "In 2024, 25.5% voted",
            ),
            (
                "it is 20",
                "it is 21\u{B0}",
                "it is 20.5\u{B0}C now",
                "it is 21.5\u{B0}C now",
            ),
            (
                "it is 20\u{B0}",
                "it is 21\u{B0}",
                "it is 20.5\u{B0}C now",
                "it is 21.5\u{B0}C now",
            ),
            (
                "it is 20",
                "it is 21\u{20AC}",
                "it is 20.5\u{66A} now",
                "it is 21.5\u{20AC} now",
            ),
            (
                "it is 20",
                "it is 21\u{20AC}",
                "it is 20.5\u{FF05} now",
                "it is 21.5\u{20AC} now",
            ),
            (
                "it is 20",
                "it is 21\u{66A}",
                "it is 20.5\u{66A} now",
                "it is 21.5\u{66A} now",
            ),
            (
                "it is 20",
                "it is 21\u{20AC}",
                "it is 20.5%",
                "it is 21.5\u{20AC}",
            ),
            (
                "it is 20",
                "it is 21€",
                "it is 20.5% now",
                "it is 21.5€ now",
            ),
            ("it is 20", "it is 21€", "it is 20% now", "it is 21€ now"),
            ("it is 20", "it is $21", "it is 20% now", "it is $21 now"),
            (
                "it is 20",
                "it is 21%",
                "it is 20.50 € now",
                "it is 21.50% now",
            ),
            (
                "it is 20.",
                "it is 21",
                "it is 20.5% now",
                "it is 21.5% now",
            ),
            (
                "it is 20.",
                "it is 21.",
                "it is 20.5% now",
                "it is 21.5% now",
            ),
            (
                "it is 20",
                "it is 21 €",
                "it is 20.50 € now",
                "it is 21.50 € now",
            ),
            (
                "Use red",
                "Try blue",
                "Use red/‘green’ now",
                "Try blue/‘green’ now",
            ),
            (
                "Use red",
                "Try blue",
                "Use red/'green' now",
                "Try blue/'green' now",
            ),
            (
                "Use 'red'",
                "Try 'blue'",
                "Use 'red'/'green'",
                "Try 'blue'/'green'",
            ),
            (
                "Use (red)",
                "Try (blue)",
                "Use red/(green)",
                "Try (blue)/(green)",
            ),
            ("Use (5)", "Try (5)", "Use (5)/2", "Try (5)/2"),
            ("Ready.", "Go!", "Ready... Next step.", "Go! Next step."),
            ("Ready.", "Go!", "Ready… Next step.", "Go! Next step."),
        ] {
            assert_eq!(merge_edit(base, edited, text), merged, "{text}");
        }
    }

    /// The same words as in overlayEdit.test.ts.
    #[test]
    fn a_symbol_said_after_any_word_joins_it() {
        for word in [
            "function", "C++", "5", "$5", "20%", "it's", "(this)", "'this'",
        ] {
            for joint in ["/", "+", "_", "@", " + ", " = ", " - ", "\u{D7}"] {
                for tail in ["API", "2", "$2", "20%"] {
                    // "5/20" is one number, and keeps the full stop of the edit.
                    let digits =
                        word.ends_with(char::is_numeric) && tail.starts_with(char::is_numeric);
                    if digits && joint == "/" {
                        continue;
                    }
                    for guess in ["", ".", "?", ",", "..."] {
                        let base = format!("This is a {word}{guess}");
                        let text = format!("This is a {word}{joint}{tail} today");
                        let merged = format!("That is a {word}{joint}{tail} today");
                        for end in ["", guess] {
                            let edited = format!("That is a {word}{end}");
                            let got = merge_edit(&base, &edited, &text);
                            assert_eq!(got, merged, "{base} | {edited}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_rule_that_joins_both_sides_loses_neither() {
        let split = |whole: &str, before: &str, after: &str| EditSplit {
            base: String::new(),
            whole: whole.into(),
            before: before.into(),
            seen: marks_after(before),
            number: None,
            with_unit: None,
            after: after.into(),
            gap: " ".into(),
            rest: String::new(),
        };
        for (whole, before, after, merged) in [
            // "project status update" is written "report".
            (
                "review report tomorrow",
                "review project status",
                "update tomorrow",
                "X update tomorrow",
            ),
            ("25%", "20", "5%", "X 5%"),
            // The symbol was said after the edit.
            ("it costs $20", "it costs 20", "dollars", "X dollars"),
            ("20% more", "20", "percent more", "X percent more"),
            ("this & that", "this", "& that", "X & that"),
            // The rule was all on one side.
            ("review report now", "review report", "now", "X now"),
            ("20 % mehr", "20 %", "mehr", "X mehr"),
            ("yes, tomorrow", "yes,", "tomorrow", "X tomorrow"),
            // The mark was said after the edit.
            ("yes, tomorrow", "yes", ", tomorrow", "X, tomorrow"),
            ("yes.", "yes", "", "X."),
            ("we need milk", "we need", "we need milk", "X milk"),
            // A symbol was said between the two.
            (
                "a function/API call",
                "a function",
                "slash API call",
                "X/API call",
            ),
            (
                "run /compact now",
                "run",
                "slash compact now",
                "X /compact now",
            ),
        ] {
            let split = split(whole, before, after);
            assert_eq!(super::merge_edit("X", &split, whole), merged, "{whole}");
        }
    }

    #[test]
    fn proofread_text_is_cut_from_both_ends() {
        let split = EditSplit::plain("i think we", "i think we should go home", "");
        for (proofread, merged) in [
            ("I think we should go home.", "X should go home."),
            ("We should go home.", "X should go home."),
            (
                "I think we really should go home.",
                "X really should go home.",
            ),
            ("I think that we should go home.", "X should go home."),
            ("I think we should head home.", "X should head home."),
        ] {
            assert_eq!(super::merge_edit("X", &split, proofread), merged);
        }
        // Nothing was said after it, whatever Proofreading adds.
        let split = EditSplit::plain("send it", "send it", "");
        assert_eq!(super::merge_edit("X", &split, "Send it over."), "X");
    }

    #[test]
    fn the_cut_is_found_in_the_words_as_heard() {
        let shown = |text: &str| {
            text.replace("project status update", "report")
                .replace(" comma", ",")
                .replace("um ", "")
        };
        for (base, heard, after) in [
            // The words themselves, from a model that streams.
            (
                "review project status",
                "review project status update now",
                "update now",
            ),
            ("yes comma", "yes comma tomorrow", "tomorrow"),
            ("yes", "yes comma tomorrow", "comma tomorrow"),
            // What the rules make of them, from one that doesn't.
            ("review report", "review project status update now", "now"),
            ("yes,", "yes comma tomorrow", "tomorrow"),
            ("the quick", "um the quick fox", "fox"),
            // One word heard differently since.
            ("review reports", "review report now", "now"),
        ] {
            let at = cut(base, heard, "", shown, shown);
            assert_eq!(&heard[at..], after, "{base}");
        }
    }

    #[test]
    fn a_new_paragraph_after_the_edit_stays_one() {
        for (spoken, merged) in [
            ("one two\n\nthree four", "one 2\n\nthree four"),
            ("one two.\nthree", "one 2.\nthree"),
            ("one two three\n\nfour", "one 2 three\n\nfour"),
        ] {
            assert_eq!(merge_edit("one two", "one 2", spoken), merged);
        }
        assert_eq!(merge_edit("", "one", "\n\ntwo"), "one two");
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
            "alpha beta. Gamma, Delta!"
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
