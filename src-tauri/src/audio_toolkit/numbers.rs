//! Writes spoken numbers as digits (inverse text normalization).
//!
//! The number words themselves are found by `text2num`, which supports en, da,
//! de, es, fr, it, nl and pt. English gets extra rules on top (money, percent,
//! times, years, phone numbers, thousands separators, "2 million"); every other
//! supported language gets cardinals, decimals and ordinals only.

use std::borrow::Cow;

use once_cell::sync::Lazy;
use regex::Regex;
use text2num::{find_numbers, get_interpreter_for, BasicAnnotate, LangInterpreter, Token};

use super::text::{build_match_key, lower_word};
use crate::settings::NumberFormat;

/// One word or separator of the input, with its byte range.
struct Tok {
    text: String,
    lower: String,
    nan: bool,
    start: usize,
    end: usize,
}

impl BasicAnnotate for Tok {
    fn text_lowercase(&self) -> &str {
        &self.lower
    }

    fn set_nan(&mut self, val: bool) {
        self.nan = val;
    }
}

impl Token for &Tok {
    fn text(&self) -> Cow<'_, str> {
        Cow::Borrowed(&self.text)
    }

    fn text_lowercase(&self) -> Cow<'_, str> {
        Cow::Borrowed(&self.lower)
    }

    fn nt_separated(&self, _previous: &Self) -> bool {
        false
    }

    fn not_a_number_part(&self) -> bool {
        self.nan
    }
}

/// Splits on word boundaries the way `text2num` does: words are alphanumeric
/// runs that may contain `-` and `'`, everything else is a separator.
fn tokenize(text: &str) -> Vec<Tok> {
    let mut tokens = Vec::new();
    let mut chars = text.char_indices().peekable();
    while let Some((start, c)) = chars.next() {
        let is_word = c.is_alphanumeric();
        let mut end = start + c.len_utf8();
        while let Some(&(pos, next)) = chars.peek() {
            let continues = if is_word {
                next.is_alphanumeric() || next == '-' || next == '\'' || next == '\u{2019}'
            } else {
                !next.is_alphanumeric()
            };
            if !continues {
                break;
            }
            end = pos + next.len_utf8();
            chars.next();
        }
        let slice = &text[start..end];
        // Typographic apostrophes read as plain ones for number words.
        let lower = slice.to_lowercase().replace('\u{2019}', "'");
        tokens.push(Tok {
            text: slice.to_string(),
            lower,
            nan: false,
            start,
            end,
        });
    }
    tokens
}

/// A number the library found: a token range plus its digits.
struct Occ {
    s: usize,
    e: usize,
    text: String,
    value: f64,
    ordinal: bool,
}

fn find<L: LangInterpreter>(tokens: &[Tok], lang: &L, threshold: f64) -> Vec<Occ> {
    find_numbers(tokens.iter(), lang, threshold)
        .into_iter()
        .map(|o| Occ {
            s: o.start,
            e: o.end,
            text: o.text,
            value: o.value,
            ordinal: o.is_ordinal,
        })
        .collect()
}

/// Rewrites spoken numbers in `text` as digits. `language` is an ISO 639-1
/// code ("en", "de", ...); unsupported languages come back unchanged.
pub fn format_numbers(text: &str, language: &str, format: &NumberFormat) -> String {
    if !format.enabled || text.is_empty() {
        return text.to_string();
    }
    let code = crate::languages::primary_subtag(language).to_ascii_lowercase();
    let Some(lang) = get_interpreter_for(&code) else {
        return text.to_string();
    };
    let mut tokens = tokenize(text);
    // "oh" reads as zero ("three oh five"); the library decides, from the
    // neighbours, whether a given "o" is really a digit.
    if code == "en" {
        for t in tokens.iter_mut().filter(|t| t.lower == "oh") {
            t.lower = "o".to_string();
        }
    }
    lang.basic_annotate(&mut tokens);
    if code == "en" {
        english(text, &tokens, &lang, format)
    } else {
        let threshold = if format.small_as_words { 10.0 } else { 0.0 };
        let reps: Vec<Rep> = find(&tokens, &lang, threshold)
            .into_iter()
            .filter(|o| format.ordinals || !o.ordinal)
            .map(|o| Rep {
                start: tokens[o.s].start,
                end: tokens[o.e - 1].end,
                text: o.text,
            })
            .collect();
        apply(text, reps)
    }
}

/// Replace `text[start..end]` with `text`.
struct Rep {
    start: usize,
    end: usize,
    text: String,
}

fn apply(text: &str, mut reps: Vec<Rep>) -> String {
    reps.sort_by_key(|r| r.start);
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for r in reps {
        if r.start < cursor {
            continue;
        }
        out.push_str(&text[cursor..r.start]);
        out.push_str(&r.text);
        cursor = r.end;
    }
    out.push_str(&text[cursor..]);
    out
}

// ---------------------------------------------------------------- English

struct En<'a> {
    text: &'a str,
    toks: &'a [Tok],
    f: &'a NumberFormat,
}

fn is_blank(t: &Tok) -> bool {
    t.text.chars().all(char::is_whitespace)
}

fn is_word(t: &Tok) -> bool {
    t.text.chars().next().is_some_and(char::is_alphanumeric)
}

/// One spoken digit, or "oh five" / "zero five" (which the library writes "05").
fn is_digit_run(o: &Occ) -> bool {
    !o.ordinal
        && o.text.bytes().all(|b| b.is_ascii_digit())
        && (o.text.len() == 1 || (o.text.len() == 2 && o.text.starts_with('0')))
}

fn is_single_digit(o: &Occ) -> bool {
    !o.ordinal && o.text.len() == 1 && o.text.bytes().all(|b| b.is_ascii_digit())
}

/// The second half of a spoken pair: "thirty" or "oh five", as two digits.
fn pair_tail(o: &Occ) -> Option<&str> {
    let ok = is_integer(o)
        && o.text.len() == 2
        && o.text.bytes().all(|b| b.is_ascii_digit())
        && (o.value >= 10.0 || (o.text.starts_with('0') && o.value >= 1.0));
    ok.then_some(o.text.as_str())
}

fn is_integer(o: &Occ) -> bool {
    !o.ordinal && !o.text.contains('.')
}

fn group_thousands(digits: &str) -> String {
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// "12500" -> "12,500", "1234.5678" -> "1,234.5678".
fn with_separator(text: &str) -> String {
    let (int, frac) = match text.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (text, None),
    };
    let int = if int.len() >= 4 && !int.starts_with('0') {
        group_thousands(int)
    } else {
        int.to_string()
    };
    match frac {
        Some(f) => format!("{int}.{f}"),
        None => int,
    }
}

/// Shifts the decimal point right: ("3.5", 9) -> "3500000000".
fn shift_decimal(text: &str, zeros: usize) -> String {
    let (int, frac) = text.split_once('.').unwrap_or((text, ""));
    let take = zeros.min(frac.len());
    let mut digits = format!("{int}{}", &frac[..take]);
    digits.push_str(&"0".repeat(zeros - take));
    let rest = &frac[take..];
    if rest.is_empty() {
        digits
    } else {
        format!("{digits}.{rest}")
    }
}

fn scale_zeros(word: &str) -> Option<usize> {
    match word {
        "million" => Some(6),
        "billion" => Some(9),
        "trillion" => Some(12),
        _ => None,
    }
}

impl En<'_> {
    fn lower(&self, i: usize) -> &str {
        &self.toks[i].lower
    }

    fn plain(&self, text: &str) -> String {
        if self.f.thousands_separator {
            with_separator(text)
        } else {
            text.to_string()
        }
    }

    /// The word directly after token `i` (whitespace between only).
    fn next_word(&self, i: usize) -> Option<usize> {
        let mut j = i + 1;
        while j < self.toks.len() && is_blank(&self.toks[j]) {
            j += 1;
        }
        (j < self.toks.len() && is_word(&self.toks[j])).then_some(j)
    }

    /// The word directly before token `i` (whitespace between only).
    fn prev_word(&self, i: usize) -> Option<usize> {
        let mut j = i;
        while j > 0 {
            j -= 1;
            if is_blank(&self.toks[j]) {
                continue;
            }
            return is_word(&self.toks[j]).then_some(j);
        }
        None
    }

    fn occ_words(&self, o: &Occ) -> usize {
        self.toks[o.s..o.e].iter().filter(|t| is_word(t)).count()
    }

    fn first_lower(&self, o: &Occ) -> &str {
        self.lower(o.s)
    }

    fn last_lower(&self, o: &Occ) -> &str {
        self.lower(o.e - 1)
    }

    /// Whether `a` and `b` sit side by side, separated by whitespace only.
    fn adjacent(&self, a: &Occ, b: &Occ) -> bool {
        a.e <= b.s && self.toks[a.e..b.s].iter().all(is_blank)
    }

    /// An am/pm marker after byte `from`: (is_pm, end byte).
    fn meridiem_after(&self, from: usize) -> Option<(bool, usize)> {
        let rest = &self.text[from..];
        let trimmed = rest.trim_start_matches([' ', '\t']);
        let skipped = rest.len() - trimmed.len();
        let lower: String = trimmed.chars().take(5).collect::<String>().to_lowercase();
        for (pat, pm) in [
            ("a.m.", false),
            ("p.m.", true),
            ("a.m", false),
            ("p.m", true),
            ("am", false),
            ("pm", true),
        ] {
            if lower.starts_with(pat) {
                let after = trimmed[pat.len()..].chars().next();
                if after.is_some_and(char::is_alphanumeric) {
                    continue;
                }
                let mut end = from + skipped + pat.len();
                // A trailing dot of "p.m." only goes when the sentence goes on.
                if pat.ends_with('.') {
                    let tail = &self.text[end..];
                    if tail.trim().is_empty() {
                        end -= 1;
                    }
                }
                return Some((pm, end));
            }
        }
        None
    }

    /// Is the nearest non-blank token before `i` a run of ASCII digits?
    fn digits_before(&self, i: usize) -> bool {
        let mut j = i;
        while j > 0 {
            j -= 1;
            if is_blank(&self.toks[j]) {
                continue;
            }
            let t = &self.toks[j].text;
            return !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
        }
        false
    }

    /// Formats one standalone number, scale words and "a" aside.
    fn cardinal_text(&self, o: &Occ) -> String {
        if o.ordinal {
            return o.text.clone();
        }
        if self.f.round_large && is_integer(o) {
            if let Some(z) = scale_zeros(self.last_lower(o)) {
                if o.text.len() > z && o.text.ends_with(&"0".repeat(z)) {
                    let mantissa = &o.text[..o.text.len() - z];
                    if mantissa.len() <= 3 {
                        return format!("{mantissa} {}", self.toks[o.e - 1].text);
                    }
                }
            }
        }
        self.plain(&o.text)
    }

    /// A following "million"/"billion"/"trillion" word on a number.
    fn scale_after(&self, o: &Occ) -> Option<(usize, usize)> {
        let w = self.next_word(o.e - 1)?;
        // The library knows up to "billion"; "trillion" is handled here.
        (!o.ordinal && self.lower(w) == "trillion").then_some((w, 12))
    }

    /// Is a lone "one" part of an idiom, where digits would read wrong.
    fn one_is_idiom(&self, o: &Occ) -> bool {
        if o.value != 1.0 || self.occ_words(o) != 1 || o.ordinal {
            return false;
        }
        let next = self.next_word(o.e - 1).map(|i| self.lower(i));
        let prev = self.prev_word(o.s).map(|i| self.lower(i));
        matches!(
            next,
            Some(
                "of" | "another"
                    | "more"
                    | "second"
                    | "seconds"
                    | "minute"
                    | "minutes"
                    | "moment"
                    | "day"
            )
        ) || matches!(prev, Some("no" | "the"))
    }

    fn year_from_pair(a: &Occ, b: &Occ) -> Option<String> {
        let tail = pair_tail(b)?;
        (is_integer(a) && (10.0..=20.0).contains(&a.value)).then(|| format!("{}{tail}", a.text))
    }

    fn time_from_pair(a: &Occ, b: &Occ) -> Option<String> {
        let tail = pair_tail(b)?;
        let ok = is_integer(a) && (1.0..=12.0).contains(&a.value) && b.value < 60.0;
        ok.then(|| format!("{}:{tail}", a.text))
    }

    fn run(&self, occs: &[Occ]) -> String {
        let f = self.f;
        let forced = self.forced_digits(occs);
        let mut reps: Vec<Rep> = Vec::new();
        let mut consumed_to = 0usize; // byte offset
        let mut i = 0;
        while i < occs.len() {
            // "three point five billion": the library returns the decimal and
            // the bare scale word as two numbers.
            if let Some(next) = occs.get(i + 1) {
                let scale = (!occs[i].ordinal && occs[i].text.contains('.'))
                    .then(|| scale_zeros(self.last_lower(next)))
                    .flatten();
                if let (Some(z), true) = (scale, self.adjacent(&occs[i], next)) {
                    if self.occ_words(next) == 1 && !next.ordinal {
                        let o = &occs[i];
                        let start = self.toks[o.s].start;
                        let end = self.toks[next.e - 1].end;
                        let text = if f.round_large {
                            format!("{} {}", self.plain(&o.text), self.toks[next.e - 1].text)
                        } else {
                            self.plain(&shift_decimal(&o.text, z))
                        };
                        if start >= consumed_to {
                            consumed_to = end;
                            reps.push(Rep { start, end, text });
                        }
                        i += 2;
                        continue;
                    }
                }
            }
            // Collect the group of adjacent cardinals starting here.
            let mut j = i + 1;
            if !occs[i].ordinal {
                while j < occs.len() && !occs[j].ordinal && self.adjacent(&occs[j - 1], &occs[j]) {
                    j += 1;
                }
            }
            let gstart = i;
            let group = &occs[i..j];
            let start_b = self.toks[group[0].s].start;
            let end_b = self.toks[group[group.len() - 1].e - 1].end;
            i = j;
            if start_b < consumed_to {
                continue;
            }
            // A plural scale word ("hundreds of") is a quantity, not a number.
            if group.iter().any(|o| {
                let l = self.last_lower(o);
                l.ends_with('s') && l != "seconds" && !o.ordinal
            }) {
                continue;
            }
            if group.len() == 1 {
                // "2 million", "$3.5 billion": the scale word belongs to the
                // digits before it, not a number of its own.
                if !group[0].ordinal
                    && self.occ_words(&group[0]) == 1
                    && scale_zeros(self.first_lower(&group[0])).is_some()
                    && self.digits_before(group[0].s)
                {
                    continue;
                }
                if let Some(rep) = self.single(&group[0], occs, forced[gstart], &mut consumed_to) {
                    reps.push(rep);
                }
                continue;
            }
            // Groups of several numbers: only recognised shapes convert.
            let meridiem = self.meridiem_after(end_b);
            let at = self
                .prev_word(group[0].s)
                .is_some_and(|p| self.lower(p) == "at");
            let digit_run = group.iter().all(is_digit_run);
            let mut out: Option<(String, usize)> = None;
            // "twenty four seven" is a fixed format.
            if group.len() == 2 && group[0].text == "24" && group[1].text == "7" {
                out = Some(("24/7".to_string(), end_b));
            }
            if out.is_none() && f.times && (meridiem.is_some() || at) && group.len() == 2 {
                if let Some(t) = Self::time_from_pair(&group[0], &group[1]) {
                    out = Some(match meridiem {
                        Some((pm, end)) => (format!("{t} {}", if pm { "PM" } else { "AM" }), end),
                        None => (t, end_b),
                    });
                }
            }
            if out.is_none() && f.years && group.len() == 2 {
                if let Some(y) = Self::year_from_pair(&group[0], &group[1]) {
                    out = Some((y, end_b));
                }
            }
            if out.is_none() && f.phone_numbers && digit_run {
                let digits: String = group.iter().map(|o| o.text.as_str()).collect();
                if digits.len() < 3 {
                    continue;
                }
                let s = match digits.len() {
                    7 => format!("{}-{}", &digits[..3], &digits[3..]),
                    10 => format!("{}-{}-{}", &digits[..3], &digits[3..6], &digits[6..]),
                    _ => digits,
                };
                out = Some((s, end_b));
            }
            if let Some((text, end)) = out {
                consumed_to = end;
                reps.push(Rep {
                    start: start_b,
                    end,
                    text,
                });
            }
            // Anything else stays as spoken: "3 30" or "5 5 5" would be wrong.
        }
        apply(self.text, reps)
    }

    /// Handles one standalone number. `consumed_to` is moved past any words the
    /// rule swallowed (a currency, "percent", "pm").
    fn single(&self, o: &Occ, occs: &[Occ], forced: bool, consumed_to: &mut usize) -> Option<Rep> {
        let f = self.f;
        let start_b = self.toks[o.s].start;
        let end_b = self.toks[o.e - 1].end;
        let mk = |start: usize, end: usize, text: String| Rep { start, end, text };
        // A sentence never opens with a digit when small numbers are words, and
        // never when the number is below 100.
        let initial_words = self.is_initial(o.s) && (o.value < 100.0 || f.small_as_words);

        if o.ordinal {
            if !f.ordinals {
                return None;
            }
            // "second" alone is the unit of time unless it follows "the".
            if self.occ_words(o) == 1 && self.first_lower(o) == "second" {
                let after_the = self.prev_word(o.s).is_some_and(|p| self.lower(p) == "the");
                if !after_the {
                    return None;
                }
            }
            if (f.small_as_words && o.value < 10.0) || initial_words {
                return None;
            }
            return Some(mk(start_b, end_b, o.text.clone()));
        }

        // "a hundred times" is figurative and stays words; "a hundred and
        // twenty" is a figure, and the article goes.
        let mut start = start_b;
        if matches!(
            self.first_lower(o),
            "hundred" | "thousand" | "million" | "billion"
        ) {
            if let Some(p) = self.prev_word(o.s) {
                if matches!(self.lower(p), "a" | "an") {
                    if self.occ_words(o) == 1 {
                        return None;
                    }
                    start = self.toks[p].start;
                }
            }
        }

        // Percent.
        if f.percent && !initial_words {
            if let Some(w) = self.next_word(o.e - 1) {
                let pct_end = match self.lower(w) {
                    "percent" => Some(self.toks[w].end),
                    "per" => self
                        .next_word(w)
                        .filter(|&c| self.lower(c) == "cent")
                        .map(|c| self.toks[c].end),
                    _ => None,
                };
                if let Some(end) = pct_end {
                    *consumed_to = end;
                    return Some(mk(start, end, format!("{}%", self.plain(&o.text))));
                }
            }
        }

        // Money.
        if f.money {
            if let Some(w) = self.next_word(o.e - 1) {
                let symbol = match self.lower(w) {
                    "dollar" | "dollars" | "buck" | "bucks" => Some('$'),
                    "euro" | "euros" => Some('€'),
                    _ => None,
                };
                if let Some(sym) = symbol {
                    let mut end = self.toks[w].end;
                    let mut amount = self.cardinal_text(o);
                    if let Some((cents, cend)) = self.cents_after(w, occs) {
                        amount = format!("{}.{cents:02}", self.plain(&o.text));
                        end = cend;
                    }
                    *consumed_to = end;
                    return Some(mk(start, end, format!("{sym}{amount}")));
                }
            }
        }

        // Times: "five pm", "three o'clock".
        if f.times && is_integer(o) && (1.0..=12.0).contains(&o.value) {
            if let Some((pm, end)) = self.meridiem_after(end_b) {
                *consumed_to = end;
                return Some(mk(
                    start,
                    end,
                    format!("{} {}", o.text, if pm { "PM" } else { "AM" }),
                ));
            }
            if let Some(w) = self.next_word(o.e - 1) {
                if self.lower(w) == "o'clock" {
                    return Some(mk(start, end_b, o.text.clone()));
                }
            }
        }

        // Years: "nineteen hundred", "two thousand and five".
        if f.years && is_integer(o) && self.occ_words(o) >= 2 {
            let year = (self.last_lower(o) == "hundred"
                && self.occ_words(o) == 2
                && (1000.0..=2000.0).contains(&o.value)
                && o.value % 100.0 == 0.0
                && (10.0..=20.0).contains(&(o.value / 100.0)))
                || (self.first_lower(o) == "two"
                    && self.toks[o.s..o.e].iter().any(|t| t.lower == "thousand")
                    && (2001.0..=2099.0).contains(&o.value));
            if year {
                return Some(mk(start, end_b, o.text.clone()));
            }
        }

        // "two trillion".
        if let (Some((w, z)), false) = (self.scale_after(o), initial_words) {
            let end = self.toks[w].end;
            *consumed_to = end;
            let text = if f.round_large {
                format!("{} {}", self.plain(&o.text), self.toks[w].text)
            } else {
                self.plain(&shift_decimal(&o.text, z))
            };
            return Some(mk(start, end, text));
        }

        // Plain numbers.
        if self.one_is_idiom(o) {
            return None;
        }
        let digits_anyway =
            forced || self.unit_after(o) || self.age_after(o) || self.label_before(o);
        if is_single_digit(o) && f.small_as_words && !digits_anyway {
            return None;
        }
        if initial_words && !forced {
            return None;
        }
        Some(mk(start, end_b, self.cardinal_text(o)))
    }

    /// Does a capitalised number open a sentence?
    fn is_initial(&self, i: usize) -> bool {
        if !self.toks[i]
            .text
            .chars()
            .next()
            .is_some_and(char::is_uppercase)
        {
            return false;
        }
        self.starts_sentence(i)
    }

    /// Is token `i` the first word of the text or of a sentence?
    fn starts_sentence(&self, i: usize) -> bool {
        let mut j = i;
        while j > 0 {
            j -= 1;
            if is_blank(&self.toks[j]) {
                if self.toks[j].text.contains('\n') {
                    return true;
                }
                continue;
            }
            return !is_word(&self.toks[j]) && self.toks[j].text.contains(['.', '!', '?', '\n']);
        }
        true
    }

    /// A unit that always takes digits: "5 kilograms".
    fn unit_after(&self, o: &Occ) -> bool {
        self.next_word(o.e - 1).is_some_and(|w| {
            matches!(
                self.lower(w),
                "degree"
                    | "degrees"
                    | "kilogram"
                    | "kilograms"
                    | "kg"
                    | "gram"
                    | "grams"
                    | "pound"
                    | "pounds"
                    | "lb"
                    | "lbs"
                    | "ounce"
                    | "ounces"
                    | "mile"
                    | "miles"
                    | "kilometer"
                    | "kilometers"
                    | "kilometre"
                    | "kilometres"
                    | "km"
                    | "meter"
                    | "meters"
                    | "metre"
                    | "metres"
                    | "foot"
                    | "feet"
                    | "inch"
                    | "inches"
                    | "liter"
                    | "liters"
                    | "litre"
                    | "litres"
                    | "gallon"
                    | "gallons"
                    | "mph"
            )
        })
    }

    /// "five years old", "a five year-old".
    fn age_after(&self, o: &Occ) -> bool {
        let Some(w) = self.next_word(o.e - 1) else {
            return false;
        };
        match self.lower(w) {
            "year-old" | "years-old" => true,
            "year" | "years" => self.next_word(w).is_some_and(|n| self.lower(n) == "old"),
            _ => false,
        }
    }

    /// "Chapter seven", "step two", "iPhone fifteen": a label before the number.
    fn label_before(&self, o: &Occ) -> bool {
        let Some(p) = self.prev_word(o.s) else {
            return false;
        };
        let lower = self.lower(p);
        if matches!(
            lower,
            "page"
                | "chapter"
                | "step"
                | "version"
                | "room"
                | "gate"
                | "level"
                | "season"
                | "episode"
                | "verse"
                | "line"
                | "item"
                | "number"
                | "figure"
                | "table"
                | "section"
                | "option"
        ) {
            return true;
        }
        let capitalised = self.toks[p]
            .text
            .chars()
            .next()
            .is_some_and(char::is_uppercase);
        if !capitalised || lower == "i" {
            return false;
        }
        if !self.starts_sentence(p) {
            return true;
        }
        // A capitalised first word is a label only when it names a thing.
        matches!(
            lower,
            "model"
                | "track"
                | "game"
                | "phase"
                | "stage"
                | "unit"
                | "class"
                | "grade"
                | "flight"
                | "route"
                | "act"
                | "scene"
                | "apollo"
                | "windows"
        )
    }

    /// Numbers that must be digits because a neighbour is: ranges and lists
    /// ("between five and fifteen") and scores ("won three to two").
    fn forced_digits(&self, occs: &[Occ]) -> Vec<bool> {
        let mut forced = vec![false; occs.len()];
        for i in 1..occs.len() {
            let (a, b) = (&occs[i - 1], &occs[i]);
            if a.ordinal || b.ordinal || !is_integer(a) || !is_integer(b) || a.e > b.s {
                continue;
            }
            let gap: Vec<&Tok> = self.toks[a.e..b.s]
                .iter()
                .filter(|t| !is_blank(t))
                .collect();
            let [link] = gap.as_slice() else {
                continue;
            };
            let word = link.lower.as_str();
            let dash = matches!(word.trim(), "-" | "\u{2013}");
            let is_link = matches!(word, "to" | "and" | "or" | "through") || dash;
            if !is_link {
                continue;
            }
            let range = a.value >= 10.0 || b.value >= 10.0;
            let score = word == "to" && {
                let p1 = self.prev_word(a.s);
                let p2 = p1.and_then(|p| self.prev_word(p));
                [p1, p2].into_iter().flatten().any(|p| {
                    matches!(
                        self.lower(p),
                        "won" | "lost" | "beat" | "score" | "scored" | "tied"
                    )
                })
            };
            if range || score {
                forced[i - 1] = true;
                forced[i] = true;
            }
        }
        forced
    }

    /// Cents after "<n> dollars": ("and" fifty "cents") or bare "fifty".
    /// Returns the value and the end byte.
    fn cents_after(&self, dollar_tok: usize, occs: &[Occ]) -> Option<(u32, usize)> {
        let mut j = dollar_tok + 1;
        while j < self.toks.len() && is_blank(&self.toks[j]) {
            j += 1;
        }
        let mut and = false;
        if j < self.toks.len() && self.toks[j].lower == "and" {
            and = true;
            j += 1;
            while j < self.toks.len() && is_blank(&self.toks[j]) {
                j += 1;
            }
        }
        let o = occs.iter().find(|o| o.s == j)?;
        if !is_integer(o) || o.value >= 100.0 || o.text.contains('.') {
            return None;
        }
        let end_tok = o.e - 1;
        let cents_word = self
            .next_word(end_tok)
            .filter(|&w| matches!(self.lower(w), "cents" | "cent"));
        if cents_word.is_none() && (and || o.value < 10.0) {
            return None;
        }
        // A following number would make this a different, longer figure.
        let end = cents_word.map_or(self.toks[end_tok].end, |w| self.toks[w].end);
        Some((o.value as u32, end))
    }
}

/// Phrases whose numbers are part of an idiom or a name, never figures.
const FIXED_PHRASES: &[&str] = &[
    "nine to five",
    "catch twenty two",
    "one on one",
    "one by one",
    "one or two",
    "one or the other",
    "first come first served",
    "at first",
    "first of all",
    "second guess",
    "second hand",
    "second nature",
    "third party",
    "on second thought",
    "a couple",
    "ten to one",
    "six of one",
    "high five",
    "take five",
    "cloud nine",
    "forty winks",
    "one and only",
    "number one",
    "the one",
    "no one",
    "someone",
    "anyone",
    "everyone",
];

/// Marks every token that sits inside one of the [`FIXED_PHRASES`].
fn protected_tokens(toks: &[Tok]) -> Vec<bool> {
    let mut prot = vec![false; toks.len()];
    for phrase in FIXED_PHRASES {
        let words: Vec<&str> = phrase.split(' ').collect();
        for start in 0..toks.len() {
            let mut idx = start;
            let mut covered = Vec::new();
            let mut ok = true;
            for (n, w) in words.iter().enumerate() {
                if n > 0 {
                    // Only blanks between the words of a phrase.
                    while idx < toks.len() && is_blank(&toks[idx]) {
                        idx += 1;
                    }
                }
                if idx < toks.len() && is_word(&toks[idx]) && toks[idx].lower == *w {
                    covered.push(idx);
                    idx += 1;
                } else {
                    ok = false;
                    break;
                }
            }
            if ok {
                for t in covered {
                    prot[t] = true;
                }
            }
        }
    }
    prot
}

static RE_24_7: Lazy<Regex> = Lazy::new(|| Regex::new(r"(^|[^\d\-])24-7($|[^\d\-])").unwrap());
static RE_TIME: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)(^|[^\d.:,$])(1[0-2]|0?[1-9])(?:[.:]([0-5][0-9]))?[ \t]?(a\.m\.?|p\.m\.?|am|pm)",
    )
    .unwrap()
});
static RE_MONEY: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)(^|[^\w$€£.,\-/:])(\d+(?:,\d{3})*(?:\.\d+)?) (dollars?|euros?)\b").unwrap()
});
static RE_RUN: Lazy<Regex> = Lazy::new(|| Regex::new(r"[0-9][0-9.,:/\-]*[0-9]").unwrap());
static RE_SCALE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)(^|[^\d.,])(\$?)(\d+(?:\.\d+)?) (million|billion|trillion)\b").unwrap()
});

const PHONE_CONTEXT: &[&str] = &[
    "number",
    "call",
    "text",
    "phone",
    "cell",
    "reach",
    "dial",
    "fax",
    "extension",
];

/// Words after a digit run that make it a quantity, never a phone number.
const QUANTITY_WORDS: &[&str] = &[
    "dollar",
    "dollars",
    "euro",
    "euros",
    "buck",
    "bucks",
    "cent",
    "cents",
    "pound",
    "pounds",
    "percent",
    "kg",
    "kilogram",
    "kilograms",
    "gram",
    "grams",
    "mile",
    "miles",
    "km",
    "kilometer",
    "kilometers",
    "meter",
    "meters",
    "feet",
    "foot",
    "inch",
    "inches",
    "liter",
    "liters",
    "gallon",
    "gallons",
    "mph",
    "bytes",
    "users",
    "people",
    "units",
    "items",
    "views",
    "downloads",
    "subscribers",
    "followers",
    "customers",
    "visitors",
    "shares",
    "likes",
    "seconds",
    "minutes",
    "hours",
    "days",
    "years",
];

/// Rules for figures the model already wrote as digits (English only).
fn digit_rules(text: String, f: &NumberFormat) -> String {
    let mut out = text;
    out = RE_24_7
        .replace_all(&out, |c: &regex::Captures| {
            format!("{}24/7{}", &c[1], &c[2])
        })
        .into_owned();

    if f.times {
        let src = out.clone();
        out = RE_TIME
            .replace_all(&src, |c: &regex::Captures| {
                let whole = c.get(0).unwrap();
                let m4 = c.get(4).unwrap();
                // "3 amazing" is not a time.
                let after = src[whole.end()..].chars().next();
                if after.is_some_and(char::is_alphanumeric) {
                    return whole.as_str().to_string();
                }
                let meridiem = m4.as_str().to_lowercase();
                let pm = meridiem.starts_with('p');
                let hour: u32 = c[2].parse().unwrap_or(0);
                let time = match c.get(3) {
                    Some(m) => format!("{hour}:{}", m.as_str()),
                    None => hour.to_string(),
                };
                let dotted = meridiem.ends_with('.');
                let keep_dot = dotted && src[whole.end()..].trim().is_empty();
                format!(
                    "{}{time} {}{}",
                    &c[1],
                    if pm { "PM" } else { "AM" },
                    if keep_dot { "." } else { "" }
                )
            })
            .into_owned();
    }

    if f.money {
        out = RE_MONEY
            .replace_all(&out, |c: &regex::Captures| {
                let sym = if c[3].to_lowercase().starts_with('d') {
                    '$'
                } else {
                    '€'
                };
                format!("{}{sym}{}", &c[1], &c[2])
            })
            .into_owned();
    }

    if f.phone_numbers {
        out = format_phone_runs(&out);
    }

    if !f.round_large {
        out = RE_SCALE
            .replace_all(&out, |c: &regex::Captures| {
                let zeros = scale_zeros(&c[4].to_lowercase()).unwrap_or(0);
                let n = shift_decimal(&c[3], zeros);
                let n = if f.thousands_separator {
                    with_separator(&n)
                } else {
                    n
                };
                format!("{}{}{n}", &c[1], &c[2])
            })
            .into_owned();
    }
    out
}

/// One-run phone numbers: "4155551234" -> "415-555-1234".
fn format_phone_runs(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 4);
    let mut cursor = 0;
    for m in RE_RUN.find_iter(text) {
        let run = m.as_str();
        if !run.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let before = text[..m.start()].chars().next_back();
        let after = text[m.end()..].chars().next();
        if before.is_some_and(|c| c.is_alphanumeric() || matches!(c, '$' | '€' | '£' | '#' | '_'))
            || after.is_some_and(|c| c.is_alphanumeric() || c == '%' || c == '_')
        {
            continue;
        }
        let formatted = match run.len() {
            10 => format!("{}-{}-{}", &run[..3], &run[3..6], &run[6..]),
            11 if run.starts_with('1') => {
                format!("1-{}-{}-{}", &run[1..4], &run[4..7], &run[7..])
            }
            7 => {
                let context = text[..m.start()].split_whitespace().rev().take(4).any(|w| {
                    let w = build_match_key(w);
                    PHONE_CONTEXT.iter().any(|k| w.starts_with(k))
                });
                if !context {
                    continue;
                }
                format!("{}-{}", &run[..3], &run[3..])
            }
            _ => continue,
        };
        if run.len() != 7 {
            let unit = text[m.end()..]
                .split_whitespace()
                .next()
                .map(lower_word)
                .is_some_and(|w| QUANTITY_WORDS.contains(&w.as_str()));
            if unit {
                continue;
            }
        }
        out.push_str(&text[cursor..m.start()]);
        out.push_str(&formatted);
        cursor = m.end();
    }
    out.push_str(&text[cursor..]);
    out
}

fn english(text: &str, tokens: &[Tok], lang: &impl LangInterpreter, f: &NumberFormat) -> String {
    let mut occs = find(tokens, lang, 0.0);
    let en = En {
        text,
        toks: tokens,
        f,
    };
    let prot = protected_tokens(tokens);
    occs.retain(|o| {
        // "second" outside "the second" is a unit of time, never "2nd".
        let unit_second = o.ordinal
            && en.occ_words(o) == 1
            && en.first_lower(o) == "second"
            && !en.prev_word(o.s).is_some_and(|p| en.lower(p) == "the");
        !unit_second && !prot[o.s..o.e].iter().any(|&p| p)
    });
    digit_rules(en.run(&occs), f)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d() -> NumberFormat {
        NumberFormat::default()
    }

    fn en(s: &str) -> String {
        format_numbers(s, "en", &d())
    }

    fn en_with(s: &str, change: impl FnOnce(&mut NumberFormat)) -> String {
        let mut f = d();
        change(&mut f);
        format_numbers(s, "en", &f)
    }

    #[test]
    fn spec_sentences() {
        let cases = [
            (
                "We have twenty five people coming at three thirty pm.",
                "We have 25 people coming at 3:30 PM.",
            ),
            (
                "It costs twenty dollars and fifty cents.",
                "It costs $20.50.",
            ),
            ("About fifty percent of the time.", "About 50% of the time."),
            (
                "She was born in nineteen eighty four and it's twenty twenty six now.",
                "She was born in 1984 and it's 2026 now.",
            ),
            (
                "Call me at five five five one two three four.",
                "Call me at 555-1234.",
            ),
            (
                "That's the first time and the twenty first century.",
                "That's the first time and the 21st century.",
            ),
            (
                "Version three point one four is out.",
                "Version 3.14 is out.",
            ),
            (
                "We sold twelve thousand five hundred units.",
                "We sold 12,500 units.",
            ),
            ("a hundred and twenty people", "120 people"),
            ("two million users", "2 million users"),
        ];
        for (input, want) in cases {
            assert_eq!(en(input), want, "input: {input}");
        }
    }

    #[test]
    fn spec_unchanged() {
        for s in [
            "One of them said one more thing.",
            "Give me one second.",
            "I want one or two of those",
            "the nine to five job",
            "I need two things",
            "Oh, that is nice.",
        ] {
            assert_eq!(en(s), s);
        }
    }

    #[test]
    fn disabled_returns_text() {
        let s = "twenty five people";
        assert_eq!(en_with(s, |f| f.enabled = false), s);
    }

    #[test]
    fn small_as_words_toggle() {
        assert_eq!(
            en("two things, but twenty five people"),
            "two things, but 25 people"
        );
        assert_eq!(
            en_with("two things", |f| f.small_as_words = false),
            "2 things"
        );
        assert_eq!(
            en_with("the first time", |f| f.small_as_words = false),
            "the 1st time"
        );
        assert_eq!(en("Five people came."), "Five people came.");
        assert_eq!(en("Twelve people came."), "Twelve people came.");
    }

    #[test]
    fn small_ordinals_stay_words() {
        // Style-guide rule: first through ninth are words, 10th and up digits.
        assert_eq!(
            en("First, open the app. Second, click save. Third, close it."),
            "First, open the app. Second, click save. Third, close it."
        );
        assert_eq!(
            en("Wait a second, I'll be there."),
            "Wait a second, I'll be there."
        );
        assert_eq!(
            en("This is the third time I've asked."),
            "This is the third time I've asked."
        );
        assert_eq!(
            en("She came in first and I came in twenty first."),
            "She came in first and I came in 21st."
        );
        assert_eq!(en("the eleventh hour"), "the 11th hour");
    }

    #[test]
    fn ordinals() {
        assert_eq!(en("the twenty first century"), "the 21st century");
        assert_eq!(en("the twenty second floor"), "the 22nd floor");
        assert_eq!(en("the thirty third day"), "the 33rd day");
        assert_eq!(
            en_with("the twenty first century", |f| f.ordinals = false),
            "the twenty first century"
        );
        assert_eq!(
            en_with("the second option", |f| f.small_as_words = false),
            "the 2nd option"
        );
    }

    #[test]
    fn second_guards() {
        assert_eq!(en("wait a second please"), "wait a second please");
        assert_eq!(
            en_with("give me one second", |f| f.small_as_words = false),
            "give me one second"
        );
        assert_eq!(
            en_with("give me two seconds", |f| f.small_as_words = false),
            "give me 2 seconds"
        );
        assert_eq!(en("it took thirty seconds"), "it took 30 seconds");
    }

    #[test]
    fn one_idioms_with_small_off() {
        let off = |s: &str| en_with(s, |f| f.small_as_words = false);
        for s in [
            "one of them",
            "no one came",
            "help one another",
            "the one that works",
            "one day we will go",
            "just one more",
            "give me one minute",
            "wait one moment",
        ] {
            assert_eq!(off(s), s, "{s}");
        }
        assert_eq!(off("I have one apple"), "I have 1 apple");
    }

    #[test]
    fn money() {
        assert_eq!(
            en("It costs twenty dollars and five cents."),
            "It costs $20.05."
        );
        assert_eq!(en("five bucks"), "$5");
        assert_eq!(en("one dollar"), "$1");
        assert_eq!(en("thirty euros"), "€30");
        assert_eq!(en("twenty dollars fifty"), "$20.50");
        assert_eq!(en("twelve thousand five hundred dollars"), "$12,500");
        assert_eq!(en("fifty cents"), "50 cents");
        assert_eq!(en("twenty pounds"), "20 pounds");
        assert_eq!(
            en_with("It costs twenty dollars and fifty cents.", |f| f.money =
                false),
            "It costs 20 dollars and 50 cents."
        );
    }

    #[test]
    fn percent() {
        assert_eq!(en("three point five percent"), "3.5%");
        assert_eq!(en("five percent"), "5%");
        assert_eq!(en("fifty per cent"), "50%");
        assert_eq!(
            en_with("fifty percent", |f| f.percent = false),
            "50 percent"
        );
    }

    #[test]
    fn times() {
        assert_eq!(en("meet at three thirty pm"), "meet at 3:30 PM");
        assert_eq!(
            en("meet at three thirty p.m. today"),
            "meet at 3:30 PM today"
        );
        assert_eq!(en("at five pm"), "at 5 PM");
        assert_eq!(en("at eleven a.m."), "at 11 AM.");
        assert_eq!(en("three oh five pm"), "3:05 PM");
        assert_eq!(en("be there at three o'clock"), "be there at 3 o'clock");
        assert_eq!(en("be there at five thirty"), "be there at 5:30");
        assert_eq!(
            en_with("three thirty pm", |f| f.times = false),
            "three thirty pm"
        );
    }

    #[test]
    fn years() {
        assert_eq!(en("in nineteen oh five"), "in 1905");
        assert_eq!(en("two thousand and five"), "2005");
        assert_eq!(en("nineteen hundred"), "1900");
        assert_eq!(
            en_with("nineteen eighty four", |f| f.years = false),
            "nineteen eighty four"
        );
    }

    #[test]
    fn phone_numbers() {
        assert_eq!(
            en("five five five one two three four five six seven"),
            "555-123-4567"
        );
        assert_eq!(en("one two three four"), "1234");
        assert_eq!(en("five five five oh one two three"), "555-0123");
        assert_eq!(
            en_with("call five five five one two three four", |f| {
                f.phone_numbers = false
            }),
            "call five five five one two three four"
        );
        assert_eq!(
            en_with("five five five one two three four", |f| f.small_as_words =
                true),
            "555-1234"
        );
    }

    #[test]
    fn thousands_and_large() {
        assert_eq!(
            en_with("twelve thousand five hundred", |f| f.thousands_separator =
                false),
            "12500"
        );
        assert_eq!(
            en_with("two million users", |f| f.round_large = false),
            "2,000,000 users"
        );
        assert_eq!(en("three point five billion"), "3.5 billion");
        assert_eq!(
            en_with("three point five billion", |f| f.round_large = false),
            "3,500,000,000"
        );
        assert_eq!(en("two hundred million"), "200 million");
        assert_eq!(en("two million three hundred thousand"), "2,300,000");
        assert_eq!(en("a thousand five hundred people"), "1,500 people");
        assert_eq!(en("page two hundred and twelve"), "page 212");
    }

    #[test]
    fn punctuation_and_case_kept() {
        assert_eq!(en("Twenty-five, maybe thirty!"), "Twenty-five, maybe 30!");
        assert_eq!(en("(twenty five)"), "(25)");
    }

    #[test]
    fn plural_scale_words_untouched() {
        assert_eq!(en("hundreds of people"), "hundreds of people");
    }

    #[test]
    fn other_languages() {
        let f = d();
        assert_eq!(
            format_numbers("ich habe fünfundzwanzig Euro", "de", &f),
            "ich habe 25 Euro"
        );
        assert_eq!(
            format_numbers("tengo veinticinco años", "es", &f),
            "tengo 25 años"
        );
        assert_eq!(format_numbers("tengo dos años", "es", &f), "tengo dos años");
        assert_eq!(
            format_numbers("hello twenty five", "xx", &f),
            "hello twenty five"
        );
        assert_eq!(
            format_numbers("vingt-cinq personnes", "fr", &f),
            "25 personnes"
        );
    }

    #[test]
    fn more_edges() {
        assert_eq!(en("One of them left."), "One of them left.");
        assert_eq!(en("Oh I see, oh well."), "Oh I see, oh well.");
        assert_eq!(en("two trillion"), "2 trillion");
        assert_eq!(
            en_with("two trillion", |f| f.round_large = false),
            "2,000,000,000,000"
        );
        assert_eq!(en("a million dollars"), "a million dollars");
        assert_eq!(en("zero"), "zero");
        assert_eq!(en("it is ninety nine"), "it is 99");
        assert_eq!(en("no numbers here"), "no numbers here");
        assert_eq!(en(""), "");
        assert_eq!(en("twenty, thirty"), "20, 30");
        assert_eq!(en("five thirty"), "five thirty");
        assert_eq!(en("page one hundred and one"), "page 101");
        assert_eq!(en("fifty one percent"), "51%");
    }

    #[test]
    fn german_and_spanish_options() {
        let f = d();
        assert_eq!(format_numbers("am zwanzigsten Mai", "de", &f), "am 20. Mai");
        let mut no_ord = d();
        no_ord.ordinals = false;
        assert_eq!(
            format_numbers("am zwanzigsten Mai", "de", &no_ord),
            "am zwanzigsten Mai"
        );
        let mut all = d();
        all.small_as_words = false;
        assert_eq!(format_numbers("tengo dos años", "es", &all), "tengo 2 años");
        assert_eq!(
            format_numbers("ich habe fünf Katzen", "de-DE", &all),
            "ich habe 5 Katzen"
        );
    }

    fn assert_same(inputs: &[&str]) {
        for s in inputs {
            assert_eq!(en(s), *s, "input: {s}");
        }
    }

    fn assert_cases(cases: &[(&str, &str)]) {
        for (input, want) in cases {
            assert_eq!(en(input), *want, "input: {input}");
        }
    }

    #[test]
    fn figurative_amounts_stay_words() {
        assert_same(&[
            "I've told you a hundred times.",
            "a million thanks",
            "a thousand reasons",
            "a hundred people",
            "a billion stars",
            "hundreds of people",
            "thousands of people",
            "millions of people",
            "dozens of people",
        ]);
        assert_eq!(en("a hundred and twenty people"), "120 people");
    }

    #[test]
    fn fixed_phrases_stay_words() {
        assert_same(&[
            "I work a nine to five job",
            "It was a catch twenty two.",
            "a one on one meeting",
            "one by one they left",
            "one or the other",
            "First come first served.",
            "At first it worked.",
            "first of all, hello",
            "do not second guess me",
            "a second hand car",
            "it is second nature",
            "a third party app",
            "on second thought, no",
            "a couple of days",
            "the odds are ten to one",
            "it is six of one",
            "give me a high five",
            "take five everyone",
            "I am on cloud nine",
            "a quick forty winks",
            "the one and only",
            "she is number one",
            "someone, anyone, everyone",
        ]);
        let off = |s: &str| en_with(s, |f| f.small_as_words = false);
        for s in [
            "I work a nine to five job",
            "at first it worked",
            "a third party app",
            "take five everyone",
            "first come first served",
        ] {
            assert_eq!(off(s), s, "{s}");
        }
        assert_same(&["CATCH TWENTY TWO"]);
    }

    #[test]
    fn twenty_four_seven() {
        assert_eq!(en("we are open twenty four seven"), "we are open 24/7");
    }

    #[test]
    fn label_nouns() {
        assert_cases(&[
            ("Chapter seven", "Chapter 7"),
            ("Room four", "Room 4"),
            ("Windows eleven", "Windows 11"),
            ("We run iPhone fifteen", "We run iPhone 15"),
            ("Model three", "Model 3"),
            ("Apollo eleven", "Apollo 11"),
            ("go to step two", "go to step 2"),
            ("use version three", "use version 3"),
            ("read page nine now", "read page 9 now"),
            ("at gate five", "at gate 5"),
            ("on level four", "on level 4"),
            ("season two episode six", "season 2 episode 6"),
            ("see figure three", "see figure 3"),
            ("pick option one", "pick option 1"),
        ]);
        // Not labels: "I", and an ordinary sentence opener.
        assert_same(&["Then I saw two cats", "Bring two umbrellas."]);
    }

    #[test]
    fn units_take_digits() {
        assert_cases(&[
            ("it weighs five pounds", "it weighs 5 pounds"),
            ("walk three miles", "walk 3 miles"),
            ("it is two degrees outside", "it is 2 degrees outside"),
            ("five kilograms of rice", "5 kilograms of rice"),
            ("run four kilometers", "run 4 kilometers"),
            ("it is six feet tall", "it is 6 feet tall"),
            ("add two liters", "add 2 liters"),
            ("at sixty mph", "at 60 mph"),
            ("add eight ounces", "add 8 ounces"),
        ]);
        assert_same(&["wait five minutes", "it takes two weeks", "for three hours"]);
        assert_cases(&[
            ("wait twelve minutes", "wait 12 minutes"),
            ("it takes twenty days", "it takes 20 days"),
        ]);
    }

    #[test]
    fn ranges_use_one_style() {
        assert_cases(&[
            ("between five and fifteen", "between 5 and 15"),
            ("five to twelve people", "5 to 12 people"),
            ("ten or three", "10 or 3"),
            ("from two through twenty", "from 2 through 20"),
        ]);
        assert_same(&["one or two things", "two to three things"]);
    }

    #[test]
    fn ages_and_scores() {
        assert_cases(&[
            ("she is five years old", "she is 5 years old"),
            ("a five year-old", "a 5 year-old"),
            ("we won three to two", "we won 3 to 2"),
            ("they lost four to one", "they lost 4 to 1"),
            ("the score was three to two", "the score was 3 to 2"),
        ]);
    }

    #[test]
    fn sentence_initial_numbers() {
        assert_same(&[
            "Twenty people came.",
            "Five people came.",
            "Two hundred people came.",
        ]);
        assert_eq!(
            en("We left. Twenty people came."),
            "We left. Twenty people came."
        );
        assert_eq!(
            en_with("Two hundred people came.", |f| f.small_as_words = false),
            "200 people came."
        );
        assert_eq!(
            en_with("Twenty people came.", |f| f.small_as_words = false),
            "Twenty people came."
        );
        assert_cases(&[
            ("Twenty twenty six was good", "2026 was good"),
            ("Five pm works", "5 PM works"),
            ("Twenty dollars is fine", "$20 is fine"),
            ("Nineteen eighty four was a year", "1984 was a year"),
        ]);
        assert_eq!(en("then twenty people came"), "then 20 people came");
    }

    #[test]
    fn digits_before_scale_word_left_alone() {
        assert_eq!(
            en("The app has 2 million users."),
            "The app has 2 million users."
        );
        assert_eq!(en("They raised $3.5 billion."), "They raised $3.5 billion.");
        let off = |s: &str| en_with(s, |f| f.round_large = false);
        assert_eq!(
            off("The app has 2 million users."),
            "The app has 2,000,000 users."
        );
        assert_eq!(
            off("They raised $3.5 billion."),
            "They raised $3,500,000,000."
        );
    }

    #[test]
    fn written_times() {
        for (i, w) in [
            ("3.30pm", "3:30 PM"),
            ("3.30 p.m. today", "3:30 PM today"),
            ("at 3.30 PM", "at 3:30 PM"),
            ("7.05 am", "7:05 AM"),
            ("7:05am", "7:05 AM"),
            ("3pm", "3 PM"),
            ("meet at 3 p.m.", "meet at 3 PM."),
            ("It starts at 3.30 p.m.", "It starts at 3:30 PM."),
            ("It is 3.30 today", "It is 3.30 today"),
            ("version 3.30", "version 3.30"),
            ("13.30pm", "13.30pm"),
        ] {
            assert_eq!(en(i), w, "input: {i}");
        }
        assert_eq!(en_with("3.30pm", |f| f.times = false), "3.30pm");
    }

    #[test]
    fn written_phone_runs() {
        assert_eq!(en("Call 4155551234."), "Call 415-555-1234.");
        assert_eq!(en("It is 14155551234 now"), "It is 1-415-555-1234 now");
        assert_eq!(en("Call me at 5551234"), "Call me at 555-1234");
        assert_eq!(
            en("I am calling the number 5551234 today"),
            "I am calling the number 555-1234 today"
        );
        assert_eq!(en("The code is 5551234"), "The code is 5551234");
        assert_eq!(en("It cost $4155551234"), "It cost $4155551234");
        assert_eq!(en("4155551234 dollars"), "$4155551234");
        assert_eq!(
            en("4,155,551,234 and 4155551234.5"),
            "4,155,551,234 and 4155551234.5"
        );
        assert_eq!(
            en_with("Call 4155551234", |f| f.phone_numbers = false),
            "Call 4155551234"
        );
    }

    #[test]
    fn written_24_7() {
        assert_eq!(en("open 24-7 daily"), "open 24/7 daily");
        assert_eq!(en("open 124-7"), "open 124-7");
    }

    #[test]
    fn written_money_words() {
        for (i, w) in [
            ("It costs 30 dollars.", "It costs $30."),
            ("about 30 Euros", "about €30"),
            ("about 30 euros", "about €30"),
            ("2.50 dollars", "$2.50"),
            ("1 dollar", "$1"),
            ("5 euro", "€5"),
            ("$30 dollars", "$30 dollars"),
            ("30 pounds", "30 pounds"),
        ] {
            assert_eq!(en(i), w, "input: {i}");
        }
        assert_eq!(en_with("30 dollars", |f| f.money = false), "30 dollars");
    }
}
