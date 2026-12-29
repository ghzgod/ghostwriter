//! Writes spoken numbers as digits (inverse text normalization).
//!
//! The number words themselves are found by `text2num`, which supports en, da,
//! de, es, fr, it, nl and pt. English gets the full set of rules on top (money,
//! percent, times, years, phone numbers, "2 million"). The other languages get
//! cardinals, decimals, ordinals, money (euro, dollar, pound) and percent;
//! times, years and phone numbers stay English-only. Every language follows the
//! chosen grouping and decimal style, the spell-out limit, the person's own
//! phrases and their said-to-typed rules.

use std::borrow::Cow;
use std::cmp::Reverse;

use once_cell::sync::Lazy;
use regex::Regex;
use text2num::{find_numbers, get_interpreter_for, BasicAnnotate, LangInterpreter, Token};

use super::text::{build_match_key, lower_word, word_spans};
use crate::settings::{ClockStyle, NumberFormat, NumberRule, NumberStyle, PhoneStyle};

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
/// code ("en", "de", ...); unsupported languages come back unchanged, apart
/// from the person's said-to-typed rules.
pub fn format_numbers(text: &str, language: &str, format: &NumberFormat) -> String {
    if !format.enabled || text.is_empty() {
        return text.to_string();
    }
    let (shielded, held) = shield_rules(text, &format.rules);
    let out = convert(&shielded, language, format);
    unshield(out, &held)
}

fn convert(text: &str, language: &str, format: &NumberFormat) -> String {
    let code = crate::languages::primary_subtag(language).to_ascii_lowercase();
    let Some(lang) = get_interpreter_for(&code) else {
        return text.to_string();
    };
    let marks = Marks::new(format.style, &code);
    let mut tokens = tokenize(text);
    // "oh" reads as zero ("three oh five"); the library decides, from the
    // neighbors, whether a given "o" is really a digit.
    if code == "en" {
        for t in tokens.iter_mut().filter(|t| t.lower == "oh") {
            t.lower = "o".to_string();
        }
    }
    lang.basic_annotate(&mut tokens);
    if code == "en" {
        english(text, &tokens, &lang, format, &marks)
    } else {
        other(text, &tokens, &lang, &code, format, &marks)
    }
}

// ------------------------------------------------------------- Said rules

/// The word that stands in for a rule's typed text while numbers convert. It
/// is letters only, so the library sees an ordinary word that breaks a run of
/// numbers, and the digits inside the typed text are never touched.
fn placeholder(index: usize) -> String {
    let code: String = index
        .to_string()
        .bytes()
        .map(|b| char::from(b - b'0' + b'a'))
        .collect();
    format!("gwrule{code}z")
}

/// Swaps each rule's phrase for a placeholder. Phrases match as whole words
/// without regard to case or the punctuation the model put on them, and the
/// longest phrase wins. Punctuation around the match is kept. Returns the new
/// text and each placeholder with the text to put back.
fn shield_rules(text: &str, rules: &[NumberRule]) -> (String, Vec<(String, String)>) {
    let mut table: Vec<(Vec<String>, &str)> = rules
        .iter()
        .filter_map(|r| {
            let said: Vec<String> = r.said.split_whitespace().map(lower_word).collect();
            let usable = !said.is_empty() && said.iter().all(|w| !w.is_empty());
            (usable && !r.typed.is_empty()).then_some((said, r.typed.as_str()))
        })
        .collect();
    if table.is_empty() {
        return (text.to_string(), Vec::new());
    }
    table.sort_by_key(|(said, _)| Reverse(said.len()));
    let spans = word_spans(text);
    let cores: Vec<String> = spans
        .iter()
        .map(|&(s, e)| lower_word(&text[s..e]))
        .collect();
    let mut out = String::with_capacity(text.len());
    let mut held: Vec<(String, String)> = Vec::new();
    let mut cursor = 0;
    let mut i = 0;
    while i < spans.len() {
        let hit = table
            .iter()
            .find(|(said, _)| cores[i..].starts_with(said.as_slice()));
        let Some((said, typed)) = hit else {
            i += 1;
            continue;
        };
        let last = i + said.len() - 1;
        let first_word = &text[spans[i].0..spans[i].1];
        let last_word = &text[spans[last].0..spans[last].1];
        let lead = &first_word[..first_word.len()
            - first_word
                .trim_start_matches(|c: char| !c.is_alphanumeric())
                .len()];
        let trail = &last_word[last_word
            .trim_end_matches(|c: char| !c.is_alphanumeric())
            .len()..];
        let ph = placeholder(held.len());
        out.push_str(&text[cursor..spans[i].0]);
        out.push_str(lead);
        out.push_str(&ph);
        out.push_str(trail);
        held.push((ph, (*typed).to_string()));
        cursor = spans[last].1;
        i = last + 1;
    }
    out.push_str(&text[cursor..]);
    (out, held)
}

fn unshield(text: String, held: &[(String, String)]) -> String {
    held.iter()
        .fold(text, |acc, (ph, typed)| acc.replace(ph.as_str(), typed))
}

// ------------------------------------------------------------ Number style

/// Grouping and decimal mark for one language and style.
struct Marks {
    group: Option<&'static str>,
    decimal: char,
}

impl Marks {
    fn new(style: NumberStyle, code: &str) -> Self {
        let style = if style == NumberStyle::Language {
            match code {
                "fr" => NumberStyle::SpaceComma,
                "de" | "da" | "nl" | "es" | "it" | "pt" => NumberStyle::DotComma,
                _ => NumberStyle::CommaDot,
            }
        } else {
            style
        };
        match style {
            NumberStyle::DotComma => Marks {
                group: Some("."),
                decimal: ',',
            },
            // A narrow no-break space, so a figure never splits across lines.
            NumberStyle::SpaceComma => Marks {
                group: Some("\u{202F}"),
                decimal: ',',
            },
            // No grouping; the decimal mark is still the language's own.
            NumberStyle::Plain => Marks {
                group: None,
                decimal: if code == "en" { '.' } else { ',' },
            },
            NumberStyle::CommaDot | NumberStyle::Language => Marks {
                group: Some(","),
                decimal: '.',
            },
        }
    }
}

fn group_digits(digits: &str, sep: &str) -> String {
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 * sep.len());
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push_str(sep);
        }
        out.push(c);
    }
    out
}

/// "12500" -> "12,500", "1234.5678" -> "1,234.5678" (or the other styles).
/// The input is digits with at most one "." or ",". Only an integer part of
/// `group_from` digits or more is grouped, and not one that starts with 0.
/// Anything that is not plain digits passes through.
fn localize(text: &str, marks: &Marks, group_from: usize) -> String {
    let (int, frac) = match text.split_once(['.', ',']) {
        Some((i, f)) => (i, Some(f)),
        None => (text, None),
    };
    let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    if !digits(int) || frac.is_some_and(|f| !digits(f)) {
        return text.to_string();
    }
    let int = match marks.group {
        Some(sep) if int.len() >= group_from && !int.starts_with('0') => group_digits(int, sep),
        _ => int.to_string(),
    };
    match frac {
        Some(f) => format!("{int}{}{f}", marks.decimal),
        None => int,
    }
}

/// Does a number this small stand as a word when it is alone? Whole numbers
/// and ordinals up to the limit do; "05" and "3.5" are figures.
fn stays_word(limit: u32, o: &Occ) -> bool {
    if limit == 0 || o.value > f64::from(limit) {
        return false;
    }
    o.ordinal
        || (!o.text.is_empty()
            && o.text.bytes().all(|b| b.is_ascii_digit())
            && (o.text == "0" || !o.text.starts_with('0')))
}

/// 12 or 24 hour text for a time. `hour` is the digits as spoken.
fn clock_text(style: ClockStyle, hour: &str, minutes: Option<&str>, pm: bool) -> String {
    match style {
        ClockStyle::Twelve => {
            let t = match minutes {
                Some(m) => format!("{hour}:{m}"),
                None => hour.to_string(),
            };
            format!("{t} {}", if pm { "PM" } else { "AM" })
        }
        ClockStyle::TwentyFour => {
            let h: u32 = hour.parse().unwrap_or(0);
            let h = match (pm, h) {
                (true, 1..=11) => h + 12,
                (false, 12) => 0,
                _ => h,
            };
            format!("{h:02}:{}", minutes.unwrap_or("00"))
        }
    }
}

fn phone_sep(style: PhoneStyle) -> &'static str {
    match style {
        PhoneStyle::Dash => "-",
        PhoneStyle::Space => " ",
        PhoneStyle::Dot => ".",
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
    marks: &'a Marks,
}

fn is_blank(t: &Tok) -> bool {
    t.text.chars().all(char::is_whitespace)
}

/// Whether the word directly before token `i` is written in digits.
fn follows_digits(toks: &[Tok], i: usize) -> bool {
    let before = toks[..i].iter().rev().find(|t| !is_blank(t));
    before.is_some_and(|t| t.text.starts_with(char::is_numeric))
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

/// The words that multiply the amount before them.
const SCALES: [&str; 5] = ["hundred", "thousand", "million", "billion", "trillion"];
/// Amounts that take one of them and aren't a figure.
const LOOSE_AMOUNTS: [&str; 7] = [
    "half", "quarter", "quarters", "few", "several", "couple", "many",
];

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
        localize(text, self.marks, 4)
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

    /// Whether `o` only says how much of the amount before it there is: the
    /// "thousand" of "20 thousand", "two and a half thousand" or "a few thousand".
    fn is_scale_of_amount(&self, o: &Occ) -> bool {
        let first = self.first_lower(o);
        let first = first.strip_suffix("th").unwrap_or(first);
        SCALES.contains(&first)
            && (follows_digits(self.toks, o.s)
                || self
                    .prev_word(o.s)
                    .is_some_and(|p| LOOSE_AMOUNTS.contains(&self.lower(p))))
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

    /// The hour and minutes of a spoken pair, as digits.
    fn time_from_pair(a: &Occ, b: &Occ) -> Option<(String, String)> {
        let tail = pair_tail(b)?;
        let ok = is_integer(a) && (1.0..=12.0).contains(&a.value) && b.value < 60.0;
        ok.then(|| (a.text.clone(), tail.to_string()))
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
                if let Some(rep) = self.single(&group[0], occs, forced[gstart], &mut consumed_to) {
                    reps.push(rep);
                }
                continue;
            }
            // Groups of several numbers: only recognized shapes convert.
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
                if let Some((hour, mins)) = Self::time_from_pair(&group[0], &group[1]) {
                    out = Some(match meridiem {
                        Some((pm, end)) => (clock_text(f.clock, &hour, Some(&mins), pm), end),
                        None => (format!("{hour}:{mins}"), end_b),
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
                let sep = phone_sep(f.phone_style);
                let s = match digits.len() {
                    7 => format!("{}{sep}{}", &digits[..3], &digits[3..]),
                    10 => format!(
                        "{}{sep}{}{sep}{}",
                        &digits[..3],
                        &digits[3..6],
                        &digits[6..]
                    ),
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
        let initial_words = self.is_initial(o.s) && (o.value < 100.0 || f.spell_out_up_to > 0);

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
            if stays_word(f.spell_out_up_to, o) || initial_words {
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
                        amount = format!("{}{}{cents:02}", self.plain(&o.text), self.marks.decimal);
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
                return Some(mk(start, end, clock_text(f.clock, &o.text, None, pm)));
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
        if stays_word(f.spell_out_up_to, o) && !digits_anyway {
            return None;
        }
        if initial_words && !forced {
            return None;
        }
        Some(mk(start, end_b, self.cardinal_text(o)))
    }

    /// Does a capitalized number open a sentence?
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
        let capitalized = self.toks[p]
            .text
            .chars()
            .next()
            .is_some_and(char::is_uppercase);
        if !capitalized || lower == "i" {
            return false;
        }
        if !self.starts_sentence(p) {
            return true;
        }
        // A capitalized first word is a label only when it names a thing.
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

    /// Numbers that must be digits because a neighbor is: ranges and lists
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

/// The built-in phrases whose numbers stay words, for the list where the
/// person can turn each one off.
pub fn builtin_number_phrases() -> Vec<String> {
    FIXED_PHRASES.iter().map(|p| (*p).to_string()).collect()
}

/// A phrase as compared: the match key of each word, so case and punctuation
/// do not matter.
fn phrase_key(phrase: &str) -> String {
    let keys: Vec<String> = phrase
        .split_whitespace()
        .map(build_match_key)
        .filter(|k| !k.is_empty())
        .collect();
    keys.join(" ")
}

/// The phrases whose numbers stay words: the built-ins the person has not
/// turned off (English only), then their own.
fn protected_phrases(f: &NumberFormat, builtin: bool) -> Vec<Vec<String>> {
    let words = |p: &str| -> Vec<String> {
        p.split_whitespace()
            .map(lower_word)
            .filter(|w| !w.is_empty())
            .collect()
    };
    let removed: Vec<String> = f.removed_phrases.iter().map(|p| phrase_key(p)).collect();
    let mut out: Vec<Vec<String>> = Vec::new();
    if builtin {
        for p in FIXED_PHRASES {
            if !removed.contains(&phrase_key(p)) {
                out.push(words(p));
            }
        }
    }
    for p in &f.keep_as_words {
        let w = words(p);
        if !w.is_empty() {
            out.push(w);
        }
    }
    out
}

/// Marks every token that sits inside one of the `phrases`.
fn protected_tokens(toks: &[Tok], phrases: &[Vec<String>]) -> Vec<bool> {
    let mut prot = vec![false; toks.len()];
    for words in phrases {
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
static RE_SCALE_END: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\b(hundred|thousand|million|billion|trillion)\s+$").unwrap());
static RE_GOES_ON: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)^\s+(\d|(one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve|(thir|four|fif|six|seven|eigh|nine)teen|(twen|thir|for|fif|six|seven|eigh|nine)ty)\b)",
    )
    .unwrap()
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
fn digit_rules(text: String, f: &NumberFormat, marks: &Marks) -> String {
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
                let time = clock_text(f.clock, &hour.to_string(), c.get(3).map(|m| m.as_str()), pm);
                let dotted = meridiem.ends_with('.');
                let keep_dot = dotted && src[whole.end()..].trim().is_empty();
                format!("{}{time}{}", &c[1], if keep_dot { "." } else { "" })
            })
            .into_owned();
    }

    if f.money {
        let src = out.clone();
        out = RE_MONEY
            .replace_all(&src, |c: &regex::Captures| {
                // The "500" of "2 thousand 500 dollars" is only its end.
                if RE_SCALE_END.is_match(&src[..c.get(2).unwrap().start()]) {
                    return c[0].to_string();
                }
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
        out = format_phone_runs(&out, phone_sep(f.phone_style));
    }

    if !f.round_large {
        let src = out.clone();
        out = RE_SCALE
            .replace_all(&src, |c: &regex::Captures| {
                // More of the number follows: "2 million 300 thousand".
                if RE_GOES_ON.is_match(&src[c.get(0).unwrap().end()..]) {
                    return c[0].to_string();
                }
                let zeros = scale_zeros(&c[4].to_lowercase()).unwrap_or(0);
                let n = shift_decimal(&c[3], zeros);
                let n = localize(&n, marks, 4);
                format!("{}{}{n}", &c[1], &c[2])
            })
            .into_owned();
    }
    out
}

/// One-run phone numbers: "4155551234" -> "415-555-1234".
fn format_phone_runs(text: &str, sep: &str) -> String {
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
            10 => format!("{}{sep}{}{sep}{}", &run[..3], &run[3..6], &run[6..]),
            11 if run.starts_with('1') => {
                format!("1{sep}{}{sep}{}{sep}{}", &run[1..4], &run[4..7], &run[7..])
            }
            7 => {
                let context = text[..m.start()].split_whitespace().rev().take(4).any(|w| {
                    let w = build_match_key(w);
                    PHONE_CONTEXT.iter().any(|k| w.starts_with(k))
                });
                if !context {
                    continue;
                }
                format!("{}{sep}{}", &run[..3], &run[3..])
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

fn english(
    text: &str,
    tokens: &[Tok],
    lang: &impl LangInterpreter,
    f: &NumberFormat,
    marks: &Marks,
) -> String {
    let mut occs = find(tokens, lang, 0.0);
    let en = En {
        text,
        toks: tokens,
        f,
        marks,
    };
    let prot = protected_tokens(tokens, &protected_phrases(f, true));
    occs.retain(|o| {
        // "second" outside "the second" is a unit of time, never "2nd".
        let unit_second = o.ordinal
            && en.occ_words(o) == 1
            && en.first_lower(o) == "second"
            && !en.prev_word(o.s).is_some_and(|p| en.lower(p) == "the");
        !unit_second && !en.is_scale_of_amount(o) && !prot[o.s..o.e].iter().any(|&p| p)
    });
    digit_rules(en.run(&occs), f, marks)
}

// ------------------------------------------------------- Other languages

/// The words of one language that turn a number into money or a percentage.
struct Words {
    /// "percent", "por ciento".
    percent: &'static [&'static str],
    /// Put a no-break space between the figure and "%". German, French,
    /// Spanish and Danish write "50 %"; Italian, Portuguese and Dutch write
    /// "50%".
    percent_space: bool,
    /// Currency words, longest first, and the symbol each one writes.
    currencies: &'static [(&'static str, char)],
    /// The small unit spoken after the main one ("fifty cent").
    cents: &'static [&'static str],
    /// What joins the two ("twenty euros and fifty cents").
    and: &'static [&'static str],
}

static DE: Words = Words {
    percent: &["prozent"],
    percent_space: true,
    currencies: &[("pfund sterling", '£'), ("euro", '€'), ("dollar", '$')],
    cents: &["cent"],
    and: &["und"],
};
static DA: Words = Words {
    percent: &["procent"],
    percent_space: true,
    currencies: &[
        ("pund sterling", '£'),
        ("euro", '€'),
        ("dollar", '$'),
        ("dollars", '$'),
    ],
    cents: &["cent", "øre"],
    and: &["og"],
};
static NL: Words = Words {
    percent: &["procent"],
    percent_space: false,
    currencies: &[
        ("pond sterling", '£'),
        ("euro", '€'),
        ("euro's", '€'),
        ("dollar", '$'),
        ("dollars", '$'),
    ],
    cents: &["cent", "cents"],
    and: &["en"],
};
static ES: Words = Words {
    percent: &["por ciento", "por cien", "porciento"],
    percent_space: true,
    currencies: &[
        ("libras esterlinas", '£'),
        ("libra esterlina", '£'),
        ("euros", '€'),
        ("euro", '€'),
        ("dólares", '$'),
        ("dólar", '$'),
        ("dolares", '$'),
        ("dolar", '$'),
    ],
    cents: &["céntimos", "céntimo", "centavos", "centavo"],
    and: &["con", "y"],
};
static IT: Words = Words {
    percent: &["per cento", "percento"],
    percent_space: false,
    currencies: &[
        ("sterline", '£'),
        ("sterlina", '£'),
        ("euro", '€'),
        ("dollari", '$'),
        ("dollaro", '$'),
    ],
    cents: &["centesimi", "centesimo", "cent"],
    and: &["e"],
};
static PT: Words = Words {
    percent: &["por cento", "porcento"],
    percent_space: false,
    currencies: &[
        ("libras esterlinas", '£'),
        ("libra esterlina", '£'),
        ("euros", '€'),
        ("euro", '€'),
        ("dólares", '$'),
        ("dólar", '$'),
        ("dolares", '$'),
        ("dolar", '$'),
    ],
    cents: &["cêntimos", "cêntimo", "centavos", "centavo"],
    and: &["e"],
};
static FR: Words = Words {
    percent: &["pour cent", "pourcent"],
    percent_space: true,
    currencies: &[
        ("livres sterling", '£'),
        ("livre sterling", '£'),
        ("euros", '€'),
        ("euro", '€'),
        ("dollars", '$'),
        ("dollar", '$'),
    ],
    cents: &["centimes", "centime", "cents", "cent"],
    and: &["et"],
};

fn words_for(code: &str) -> Option<&'static Words> {
    match code {
        "de" => Some(&DE),
        "da" => Some(&DA),
        "nl" => Some(&NL),
        "es" => Some(&ES),
        "it" => Some(&IT),
        "pt" => Some(&PT),
        "fr" => Some(&FR),
        _ => None,
    }
}

/// The last token of `phrase` ("por ciento") when it stands right after token
/// `after`, with only blanks between its words.
fn phrase_after(toks: &[Tok], after: usize, phrase: &str) -> Option<usize> {
    let mut idx = after;
    for w in phrase.split(' ') {
        idx += 1;
        while idx < toks.len() && is_blank(&toks[idx]) {
            idx += 1;
        }
        if !(idx < toks.len() && is_word(&toks[idx]) && toks[idx].lower == w) {
            return None;
        }
    }
    Some(idx)
}

/// Whether the library would have kept numbers `a` and `b` in one run: only
/// linking words, or no words at all, between them.
fn joined(toks: &[Tok], a: &Occ, b: &Occ, lang: &impl LangInterpreter) -> bool {
    let breaks = |t: &Tok| {
        let plain = t.text.chars().all(|c| !c.is_alphabetic()) && t.text.trim() != ".";
        !(plain || lang.is_linking(&t.text))
    };
    a.ordinal == b.ordinal && a.e <= b.s && !toks[a.e..b.s].iter().any(breaks)
}

/// Cents spoken after a currency word that ends at token `from`: ("and")
/// fifty "cents". Returns the value and the last token.
fn cents_after(toks: &[Tok], occs: &[Occ], from: usize, w: &Words) -> Option<(u32, usize)> {
    let mut j = from + 1;
    while j < toks.len() && is_blank(&toks[j]) {
        j += 1;
    }
    if j < toks.len() && w.and.contains(&toks[j].lower.as_str()) {
        j += 1;
        while j < toks.len() && is_blank(&toks[j]) {
            j += 1;
        }
    }
    let c = occs.iter().find(|o| o.s == j)?;
    if c.ordinal || c.value >= 100.0 || c.text.contains(['.', ',']) {
        return None;
    }
    let end = w
        .cents
        .iter()
        .find_map(|p| phrase_after(toks, c.e - 1, p))?;
    Some((c.value as u32, end))
}

/// The text and last token of a percentage or an amount of money that the
/// number `o` begins, in the language's usual typography: the figure, a
/// no-break space, then the symbol, with the language's decimal mark.
fn unit_after(
    toks: &[Tok],
    occs: &[Occ],
    o: &Occ,
    w: &Words,
    f: &NumberFormat,
    marks: &Marks,
) -> Option<(String, usize)> {
    if f.percent {
        if let Some(end) = w
            .percent
            .iter()
            .find_map(|p| phrase_after(toks, o.e - 1, p))
        {
            let gap = if w.percent_space { "\u{A0}" } else { "" };
            return Some((format!("{}{gap}%", localize(&o.text, marks, 4)), end));
        }
    }
    if f.money {
        let (symbol, end) = w
            .currencies
            .iter()
            .find_map(|&(p, sym)| phrase_after(toks, o.e - 1, p).map(|e| (sym, e)))?;
        let whole = !o.text.contains(['.', ',']);
        if let (true, Some((cents, cend))) = (whole, cents_after(toks, occs, end, w)) {
            let amount = format!("{}{}{cents:02}", localize(&o.text, marks, 4), marks.decimal);
            return Some((format!("{amount}\u{A0}{symbol}"), cend));
        }
        return Some((
            format!("{}\u{A0}{symbol}", localize(&o.text, marks, 4)),
            end,
        ));
    }
    None
}

/// Every supported language but English: cardinals, decimals, ordinals, and
/// money and percent where the language has the words for them.
/// A scale noun on its own: "Million", "Millionen", "milliard", "billion".
/// These languages put a number in front of one ("zwei Millionen", "un
/// million"); with only an article ("eine Million") or English around it
/// ("one million" under German) it stays a word, as "a million" does in English.
fn lone_scale(tokens: &[Tok], o: &Occ) -> bool {
    !o.ordinal
        && o.text.len() > 6
        && o.text.starts_with('1')
        && o.text[1..].bytes().all(|b| b == b'0')
        && tokens[o.s..o.e].iter().filter(|t| is_word(t)).count() == 1
}

/// Whether `o` says more of a number in digits: the "tausend" of "20 tausend".
fn goes_on_from_digits(tokens: &[Tok], o: &Occ, lang: &impl LangInterpreter) -> bool {
    let is_large = || {
        let first = find(&tokens[o.s..=o.s], lang, 0.0);
        first.first().is_some_and(|word| word.value >= 100.0)
    };
    follows_digits(tokens, o.s) && is_large()
}

fn other(
    text: &str,
    tokens: &[Tok],
    lang: &impl LangInterpreter,
    code: &str,
    f: &NumberFormat,
    marks: &Marks,
) -> String {
    // Everything is found; small isolated numbers are dropped here so that
    // "five percent" can still become 5 %.
    let occs = find(tokens, lang, 0.0);
    let prot = protected_tokens(tokens, &protected_phrases(f, false));
    let words = words_for(code);
    let mut reps: Vec<Rep> = Vec::new();
    for (i, o) in occs.iter().enumerate() {
        if prot[o.s..o.e].iter().any(|&p| p)
            || (o.ordinal && !f.ordinals)
            || lone_scale(tokens, o)
            || goes_on_from_digits(tokens, o, lang)
        {
            continue;
        }
        let start = tokens[o.s].start;
        let end = tokens[o.e - 1].end;
        if !o.ordinal {
            if let Some((text, last)) =
                words.and_then(|w| unit_after(tokens, &occs, o, w, f, marks))
            {
                reps.push(Rep {
                    start,
                    end: tokens[last].end,
                    text,
                });
                continue;
            }
        }
        let with_prev = i > 0 && joined(tokens, &occs[i - 1], o, lang);
        let with_next = occs.get(i + 1).is_some_and(|n| joined(tokens, o, n, lang));
        if stays_word(f.spell_out_up_to, o) && !with_prev && !with_next {
            continue;
        }
        // Ordinals keep the library's own text ("21.", "1er"). Without a
        // way to tell a year from a quantity, 4-digit figures stay bare.
        let text = if o.ordinal {
            o.text.clone()
        } else {
            localize(&o.text, marks, 5)
        };
        reps.push(Rep { start, end, text });
    }
    apply(text, reps)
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
    fn spell_out_limit_toggle() {
        assert_eq!(
            en("two things, but twenty five people"),
            "two things, but 25 people"
        );
        assert_eq!(en_with("two things", |f| f.spell_out_up_to = 0), "2 things");
        assert_eq!(
            en_with("the first time", |f| f.spell_out_up_to = 0),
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
            en_with("the second option", |f| f.spell_out_up_to = 0),
            "the 2nd option"
        );
    }

    #[test]
    fn second_guards() {
        assert_eq!(en("wait a second please"), "wait a second please");
        assert_eq!(
            en_with("give me one second", |f| f.spell_out_up_to = 0),
            "give me one second"
        );
        assert_eq!(
            en_with("give me two seconds", |f| f.spell_out_up_to = 0),
            "give me 2 seconds"
        );
        assert_eq!(en("it took thirty seconds"), "it took 30 seconds");
    }

    #[test]
    fn one_idioms_with_small_off() {
        let off = |s: &str| en_with(s, |f| f.spell_out_up_to = 0);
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
            en_with("five five five one two three four", |f| f.spell_out_up_to =
                9),
            "555-1234"
        );
    }

    #[test]
    fn thousands_and_large() {
        assert_eq!(
            en_with("twelve thousand five hundred", |f| f.style =
                NumberStyle::Plain),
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
            "ich habe 25\u{A0}€"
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
    fn lone_scale_nouns_stay_words() {
        let f = d();
        for (text, code) in [
            ("one million two hundred thousand requests per day", "de"),
            ("one million two hundred thousand requests per day", "fr"),
            ("eine Million Menschen", "de"),
            ("Millionen Menschen", "de"),
            ("le million", "fr"),
        ] {
            assert_eq!(format_numbers(text, code, &f), text, "{code}: {text}");
        }
        // A number in front still makes it a figure.
        assert!(format_numbers("zwei Millionen Menschen", "de", &f).starts_with('2'));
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
        all.spell_out_up_to = 0;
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
        let off = |s: &str| en_with(s, |f| f.spell_out_up_to = 0);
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
            en_with("Two hundred people came.", |f| f.spell_out_up_to = 0),
            "200 people came."
        );
        assert_eq!(
            en_with("Twenty people came.", |f| f.spell_out_up_to = 0),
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
    fn a_scale_word_belongs_to_the_amount_before_it() {
        for text in [
            "20 thousand people",
            "5 hundred",
            "2.5 thousand",
            "$20 thousand",
            "2 hundred thousand",
            "3 million two hundred",
            "2 million 300 thousand",
            "2 thousand 500 dollars",
            "20 thousand dollars",
            "20 to 30 thousand",
            "the 5 thousandth",
            "two and a half million",
            "two and a half thousand dollars",
            "a quarter million",
            "a few thousand requests",
            "several hundred people",
            "a couple thousand dollars",
        ] {
            assert_eq!(en(text), text);
            assert_eq!(en_with(text, |f| f.round_large = false), text);
        }
        assert_eq!(en("hundred dollars"), "$100");
        assert_eq!(
            en("In 2019 two hundred people came"),
            "In 2019 200 people came"
        );
        for (code, text) in [
            ("de", "20 tausend Leute"),
            ("de", "2 Millionen 300 tausend"),
            ("de", "5 hundert Euro"),
            ("fr", "20 mille euros"),
            ("fr", "5 cent personnes"),
            ("es", "20 mil personas"),
            ("it", "20 mila persone"),
            ("pt", "2 milhões 300 mil reais"),
            ("nl", "20 duizend mensen"),
            ("da", "20 tusind mennesker"),
        ] {
            assert_eq!(format_numbers(text, code, &d()), text, "{code}");
        }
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

    fn lang_with(s: &str, code: &str, change: impl FnOnce(&mut NumberFormat)) -> String {
        let mut f = d();
        change(&mut f);
        format_numbers(s, code, &f)
    }

    fn rule(said: &str, typed: &str) -> NumberRule {
        NumberRule {
            said: said.to_string(),
            typed: typed.to_string(),
        }
    }

    #[test]
    fn spell_out_limit_values() {
        let at = |limit: u32, s: &str| en_with(s, |f| f.spell_out_up_to = limit);
        // 0: never spelled out.
        assert_eq!(at(0, "two things"), "2 things");
        assert_eq!(at(0, "the first time"), "the 1st time");
        // 9: the default.
        assert_eq!(at(9, "two things"), "two things");
        assert_eq!(at(9, "ten things"), "10 things");
        assert_eq!(at(9, "the ninth time"), "the ninth time");
        assert_eq!(at(9, "the tenth time"), "the 10th time");
        // 10: ten and tenth join the words.
        assert_eq!(at(10, "ten things"), "ten things");
        assert_eq!(at(10, "eleven things"), "11 things");
        assert_eq!(at(10, "the tenth time"), "the tenth time");
        assert_eq!(at(10, "the eleventh hour"), "the 11th hour");
        // 100: everything up to one hundred.
        assert_eq!(at(100, "twenty five people"), "twenty five people");
        assert_eq!(at(100, "one hundred people"), "one hundred people");
        assert_eq!(at(100, "one hundred and one people"), "101 people");
        assert_eq!(at(100, "two hundred people"), "200 people");
        // Money and percent are figures whatever the limit.
        assert_eq!(at(100, "fifty percent"), "50%");
        assert_eq!(at(100, "twenty dollars"), "$20");
        // Another language follows the same limit.
        let de = |limit: u32, s: &str| lang_with(s, "de", |f| f.spell_out_up_to = limit);
        assert_eq!(de(9, "ich habe fünf Katzen"), "ich habe fünf Katzen");
        assert_eq!(de(0, "ich habe fünf Katzen"), "ich habe 5 Katzen");
        assert_eq!(
            de(100, "ich habe zwanzig Katzen"),
            "ich habe zwanzig Katzen"
        );
        assert_eq!(de(9, "ich habe zwanzig Katzen"), "ich habe 20 Katzen");
    }

    #[test]
    fn styles_in_english() {
        let say = "twelve thousand five hundred";
        let with = |style: NumberStyle, s: &str| en_with(s, |f| f.style = style);
        assert_eq!(with(NumberStyle::Language, say), "12,500");
        assert_eq!(with(NumberStyle::CommaDot, say), "12,500");
        assert_eq!(with(NumberStyle::DotComma, say), "12.500");
        assert_eq!(with(NumberStyle::SpaceComma, say), "12\u{202F}500");
        assert_eq!(with(NumberStyle::Plain, say), "12500");
        assert_eq!(with(NumberStyle::CommaDot, "three point five"), "3.5");
        assert_eq!(with(NumberStyle::DotComma, "three point five"), "3,5");
        assert_eq!(with(NumberStyle::Plain, "three point five"), "3.5");
        assert_eq!(
            with(NumberStyle::DotComma, "three point five percent"),
            "3,5%"
        );
        assert_eq!(
            with(NumberStyle::DotComma, "twenty dollars fifty"),
            "$20,50"
        );
        assert_eq!(
            with(NumberStyle::DotComma, "two million three hundred thousand"),
            "2.300.000"
        );
        // Years are never grouped.
        assert_eq!(with(NumberStyle::DotComma, "nineteen eighty four"), "1984");
    }

    #[test]
    fn styles_in_german_and_french() {
        let de = |style: NumberStyle, s: &str| lang_with(s, "de", |f| f.style = style);
        let say = "vierzehntausend";
        assert_eq!(de(NumberStyle::Language, say), "14.000");
        assert_eq!(de(NumberStyle::CommaDot, say), "14,000");
        assert_eq!(de(NumberStyle::SpaceComma, say), "14\u{202F}000");
        assert_eq!(de(NumberStyle::Plain, say), "14000");
        assert_eq!(de(NumberStyle::Language, "drei Komma fünf"), "3,5");
        assert_eq!(de(NumberStyle::CommaDot, "drei Komma fünf"), "3.5");
        let fr = |style: NumberStyle, s: &str| lang_with(s, "fr", |f| f.style = style);
        let say = "soixante quinze mille";
        assert_eq!(fr(NumberStyle::Language, say), "75\u{202F}000");
        assert_eq!(fr(NumberStyle::DotComma, say), "75.000");
        assert_eq!(fr(NumberStyle::CommaDot, say), "75,000");
        assert_eq!(fr(NumberStyle::Plain, say), "75000");
        // Four digits stay bare outside English.
        assert_eq!(lang_with("eintausendzweihundert", "de", |_| {}), "1200");
    }

    #[test]
    fn clock_styles() {
        let h24 = |s: &str| en_with(s, |f| f.clock = ClockStyle::TwentyFour);
        assert_eq!(h24("meet at three thirty pm"), "meet at 15:30");
        assert_eq!(h24("at five pm"), "at 17:00");
        assert_eq!(h24("at five am"), "at 05:00");
        assert_eq!(h24("at eleven a.m."), "at 11:00.");
        assert_eq!(h24("3.30pm"), "15:30");
        assert_eq!(h24("7:05am"), "07:05");
        // No am/pm: the figure is the same either way.
        assert_eq!(h24("be there at five thirty"), "be there at 5:30");
        assert_eq!(en("meet at three thirty pm"), "meet at 3:30 PM");
        assert_eq!(en("3.30pm"), "3:30 PM");
    }

    #[test]
    fn phone_styles() {
        let say = "five five five one two three four five six seven";
        let with = |style: PhoneStyle, s: &str| en_with(s, |f| f.phone_style = style);
        assert_eq!(with(PhoneStyle::Dash, say), "555-123-4567");
        assert_eq!(with(PhoneStyle::Space, say), "555 123 4567");
        assert_eq!(with(PhoneStyle::Dot, say), "555.123.4567");
        let seven = "five five five one two three four";
        assert_eq!(with(PhoneStyle::Space, seven), "555 1234");
        assert_eq!(with(PhoneStyle::Dot, seven), "555.1234");
        assert_eq!(
            with(PhoneStyle::Space, "Call 4155551234."),
            "Call 415 555 1234."
        );
        assert_eq!(
            with(PhoneStyle::Dot, "Call 4155551234."),
            "Call 415.555.1234."
        );
    }

    #[test]
    fn a_removed_built_in_phrase_is_converted() {
        let s = "I work a nine to five job";
        assert_eq!(en_with(s, |f| f.spell_out_up_to = 0), s);
        assert_eq!(
            en_with(s, |f| {
                f.spell_out_up_to = 0;
                f.removed_phrases = vec!["Nine To Five".to_string()];
            }),
            "I work a 9 to 5 job"
        );
        // Other built-ins stay.
        assert_eq!(
            en_with("on cloud nine", |f| {
                f.spell_out_up_to = 0;
                f.removed_phrases = vec!["nine to five".to_string()];
            }),
            "on cloud nine"
        );
        assert!(builtin_number_phrases().contains(&"nine to five".to_string()));
    }

    #[test]
    fn a_kept_phrase_stays_words() {
        let s = "let us play twenty questions";
        assert_eq!(en(s), "let us play 20 questions");
        assert_eq!(
            en_with(s, |f| f.keep_as_words =
                vec!["Twenty Questions".to_string()]),
            s
        );
        let de = "die drei Musketiere";
        assert_eq!(
            lang_with(de, "de", |f| f.spell_out_up_to = 0),
            "die 3 Musketiere"
        );
        assert_eq!(
            lang_with(de, "de", |f| {
                f.spell_out_up_to = 0;
                f.keep_as_words = vec!["drei musketiere".to_string()];
            }),
            de
        );
    }

    #[test]
    fn rules_type_the_text_as_given() {
        let nine = |s: &str| en_with(s, |f| f.rules = vec![rule("nine one one", "911")]);
        assert_eq!(nine("call nine one one now"), "call 911 now");
        assert_eq!(nine("Call Nine One One."), "Call 911.");
        assert_eq!(nine("call nine, one, one."), "call 911.");
        // A rule beats the year reading of "twenty twenty".
        assert_eq!(en("I have twenty twenty vision"), "I have 2020 vision");
        assert_eq!(
            en_with("I have twenty twenty vision", |f| {
                f.rules = vec![rule("twenty twenty", "20/20")]
            }),
            "I have 20/20 vision"
        );
        // The typed text is not converted again.
        assert_eq!(
            en_with("the answer to everything is it", |f| {
                f.rules = vec![rule("answer to everything", "forty two")]
            }),
            "the forty two is it"
        );
        // The longest phrase wins.
        assert_eq!(
            en_with("call nine one one", |f| {
                f.rules = vec![rule("one one", "11"), rule("nine one one", "911")]
            }),
            "call 911"
        );
        // Rules wait for the master switch.
        assert_eq!(
            en_with("call nine one one", |f| {
                f.enabled = false;
                f.rules = vec![rule("nine one one", "911")]
            }),
            "call nine one one"
        );
        // Any language, and one that has no number words at all.
        let de = lang_with("ruf eins eins zwei an", "de", |f| {
            f.rules = vec![rule("eins eins zwei", "112")]
        });
        assert_eq!(de, "ruf 112 an");
        let xx = lang_with("ring nine one one", "xx", |f| {
            f.rules = vec![rule("nine one one", "911")]
        });
        assert_eq!(xx, "ring 911");
    }

    #[test]
    fn old_keys_migrate_without_being_written_back() {
        let load = |v: serde_json::Value| serde_json::from_value::<NumberFormat>(v).unwrap();
        let old = load(serde_json::json!({
            "small_as_words": false,
            "thousands_separator": false
        }));
        assert_eq!(old.spell_out_up_to, 0);
        assert_eq!(old.style, NumberStyle::Plain);
        let kept = load(serde_json::json!({
            "small_as_words": true,
            "thousands_separator": true
        }));
        assert_eq!(kept, d());
        // A new key beats the old one.
        let both = load(serde_json::json!({
            "small_as_words": false,
            "spell_out_up_to": 10,
            "thousands_separator": false,
            "style": "dot_comma"
        }));
        assert_eq!(both.spell_out_up_to, 10);
        assert_eq!(both.style, NumberStyle::DotComma);
        let written = serde_json::to_value(&old).unwrap();
        assert!(written.get("small_as_words").is_none());
        assert!(written.get("thousands_separator").is_none());
        assert_eq!(written["style"], "plain");
        assert_eq!(written["spell_out_up_to"], 0);
        assert_eq!(load(written), old);
        assert_eq!(load(serde_json::json!({})), d());
    }

    #[test]
    fn percent_and_money_in_german() {
        let de = |s: &str| format_numbers(s, "de", &d());
        assert_eq!(de("zwanzig Prozent mehr"), "20\u{A0}% mehr");
        assert_eq!(de("nur fünf Prozent"), "nur 5\u{A0}%");
        assert_eq!(de("drei Komma fünf Prozent"), "3,5\u{A0}%");
        assert_eq!(de("ich habe zwanzig Euro"), "ich habe 20\u{A0}€");
        assert_eq!(de("das kostet drei Dollar"), "das kostet 3\u{A0}$");
        assert_eq!(
            de("das kostet zwanzig Euro und fünfzig Cent"),
            "das kostet 20,50\u{A0}€"
        );
        assert_eq!(de("vierzehntausend Euro"), "14.000\u{A0}€");
        let off = |s: &str, change: fn(&mut NumberFormat)| lang_with(s, "de", change);
        assert_eq!(off("zwanzig Prozent", |f| f.percent = false), "20 Prozent");
        assert_eq!(
            off("ich habe zwanzig Euro", |f| f.money = false),
            "ich habe 20 Euro"
        );
    }

    #[test]
    fn percent_and_money_in_french_and_spanish() {
        let fr = |s: &str| format_numbers(s, "fr", &d());
        assert_eq!(fr("vingt euros"), "20\u{A0}€");
        assert_eq!(fr("trente pour cent"), "30\u{A0}%");
        let es = |s: &str| format_numbers(s, "es", &d());
        assert_eq!(es("cincuenta por ciento"), "50\u{A0}%");
        assert_eq!(es("veinte euros"), "20\u{A0}€");
        assert_eq!(es("veinte dólares"), "20\u{A0}$");
        assert_eq!(es("tengo cinco euros"), "tengo 5\u{A0}€");
        assert_eq!(es("tengo dos gatos"), "tengo dos gatos");
        assert_eq!(
            lang_with("vingt euros", "fr", |f| f.money = false),
            "20 euros"
        );
    }

    #[test]
    fn percent_without_a_space_where_the_language_has_none() {
        assert_eq!(format_numbers("vinte por cento", "pt", &d()), "20%");
        assert_eq!(format_numbers("venti per cento", "it", &d()), "20%");
        assert_eq!(format_numbers("twintig procent", "nl", &d()), "20%");
    }
}
