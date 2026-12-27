//! The person's spoken patterns: rules that rewrite a spoken shape such as
//! "{name} at {site}" into typed text such as "{name}@{site}".
//!
//! Simple patterns match whole whitespace tokens. Each token keeps its
//! leading and trailing punctuation outside the match, so "(fern at inkwell.io)."
//! becomes "(fern@inkwell.io)." and a comma or period in the middle of a shape ends
//! it. Regex patterns run over the raw text.

use regex::{Regex, RegexBuilder};

use super::text::is_listed_english_word;
use crate::settings::{PartKind, PatternPiece, PatternProblem, PatternTest, SpokenPattern};

/// Endings a spoken domain may have. Any two-letter alphabetic ending also
/// counts, as a country code.
const TLDS: &[&str] = &[
    "com", "org", "net", "edu", "gov", "mil", "info", "biz", "app", "dev", "xyz", "tech", "email",
    "mail", "online", "site", "life", "live", "pro", "io", "ai", "co", "me", "us",
];

/// Spoken symbols that join two words.
const JOINERS: &[(&str, &str)] = &[
    ("dot", "."),
    ("underscore", "_"),
    ("dash", "-"),
    ("hyphen", "-"),
];

/// Small words that never start a domain said aloud, so "good at dot com"
/// is not read as "at.com".
const NOT_A_DOMAIN_START: &[&str] = &[
    "a", "an", "the", "at", "to", "of", "in", "on", "is", "it", "and", "or", "but", "for", "by",
    "as", "my", "i", "we", "you", "he", "she", "so", "if",
];

/// The most words a "few words" part takes.
const FEW_WORDS_MAX: usize = 4;

/// Steps one match attempt may take before it gives up.
const STEP_BUDGET: usize = 20_000;

/// Compiled size cap for a person's regular expression.
const REGEX_SIZE_LIMIT: usize = 1 << 20;

/// One whitespace-separated token, split from the punctuation around it.
struct Tok<'a> {
    start: usize,
    end: usize,
    lead: &'a str,
    core: &'a str,
    trail: &'a str,
}

fn is_lead(c: char) -> bool {
    matches!(c, '(' | '[' | '"' | '\'' | '\u{201C}' | '\u{2018}')
}

fn is_trail(c: char) -> bool {
    matches!(
        c,
        '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '"' | '\'' | '\u{201D}' | '\u{2019}'
    )
}

fn split_token(token: &str) -> (&str, &str, &str) {
    let rest = token.trim_start_matches(is_lead);
    let lead = &token[..token.len() - rest.len()];
    let core = rest.trim_end_matches(is_trail);
    (lead, core, &rest[core.len()..])
}

fn tokenize(text: &str) -> Vec<Tok<'_>> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    let mut push = |s: usize, e: usize| {
        let (lead, core, trail) = split_token(&text[s..e]);
        out.push(Tok {
            start: s,
            end: e,
            lead,
            core,
            trail,
        });
    };
    for (i, c) in text.char_indices() {
        match (c.is_whitespace(), start) {
            (true, Some(s)) => {
                push(s, i);
                start = None;
            }
            (false, None) => start = Some(i),
            _ => {}
        }
    }
    if let Some(s) = start {
        push(s, text.len());
    }
    out
}

/// One word: letters, digits and . _ + - ', with at least one letter or digit.
fn is_word(core: &str) -> bool {
    core.chars().any(char::is_alphanumeric)
        && core
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '.' | '_' | '+' | '-' | '\''))
}

/// A word that is not an everyday English one. A dot, underscore, plus,
/// hyphen or digit always makes a name.
fn is_name(core: &str) -> bool {
    if core
        .chars()
        .any(|c| c.is_ascii_digit() || matches!(c, '.' | '_' | '+' | '-'))
    {
        return true;
    }
    let lower = core.to_lowercase();
    if is_listed_english_word(&lower) {
        return false;
    }
    match lower.split_once('\'') {
        Some((stem, _)) => !is_listed_english_word(stem),
        None => true,
    }
}

fn is_number(core: &str) -> bool {
    let bytes = core.as_bytes();
    !bytes.is_empty()
        && bytes[0].is_ascii_digit()
        && bytes[bytes.len() - 1].is_ascii_digit()
        && bytes
            .iter()
            .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b','))
}

/// A domain label or dotted run of labels: "inkwell", "inkwell.io", "mail.co.uk".
fn is_domain_part(s: &str) -> bool {
    !s.is_empty()
        && s.split('.').all(|label| {
            !label.is_empty() && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
}

/// A dotted domain with a known ending.
fn is_domain(s: &str) -> bool {
    if !is_domain_part(s) || !s.contains('.') {
        return false;
    }
    let tld = s.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    TLDS.contains(&tld.as_str()) || (tld.len() == 2 && tld.chars().all(|c| c.is_ascii_alphabetic()))
}

fn joiner_symbol(core: &str) -> Option<&'static str> {
    let lower = core.to_lowercase();
    JOINERS
        .iter()
        .find(|(word, _)| *word == lower)
        .map(|(_, symbol)| *symbol)
}

/// Words with each spoken symbol between two words joined to them.
fn collapse_symbols(words: &[&str]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < words.len() {
        if let Some(symbol) = joiner_symbol(words[i]) {
            if !out.is_empty() && i + 1 < words.len() {
                let last = out.last_mut().expect("checked non-empty");
                last.push_str(symbol);
                last.push_str(words[i + 1]);
                i += 2;
                continue;
            }
        }
        out.push(words[i].to_string());
        i += 1;
    }
    out.join(" ")
}

/// Pieces of a `typed` template.
#[derive(Clone, Debug)]
enum Seg {
    Text(String),
    Slot(String),
}

fn parse_typed(typed: &str) -> Vec<Seg> {
    let mut out = Vec::new();
    let mut text = String::new();
    let mut rest = typed;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        let slot = after.find('}').map(|close| &after[..close]).filter(|name| {
            !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_')
        });
        match slot {
            Some(name) => {
                text.push_str(&rest[..open]);
                if !text.is_empty() {
                    out.push(Seg::Text(std::mem::take(&mut text)));
                }
                out.push(Seg::Slot(name.to_string()));
                rest = &after[name.len() + 1..];
            }
            None => {
                text.push_str(&rest[..=open]);
                rest = after;
            }
        }
    }
    text.push_str(rest);
    if !text.is_empty() {
        out.push(Seg::Text(text));
    }
    out
}

enum Elem {
    Lit(String),
    Slot {
        name: String,
        kind: PartKind,
        words: Vec<String>,
    },
}

enum Kind {
    Simple { elems: Vec<Elem>, spoken: bool },
    Regex(Regex),
}

struct Compiled {
    kind: Kind,
    typed: Vec<Seg>,
    lowercase: bool,
    only_when: Vec<String>,
}

/// A span of the text a match replaces, and what replaces it.
struct Span {
    start: usize,
    end: usize,
    text: String,
}

fn compile(pattern: &SpokenPattern) -> Result<Compiled, PatternProblem> {
    if pattern.said.trim().is_empty() {
        return Err(PatternProblem::EmptySaid);
    }
    if pattern.typed.trim().is_empty() {
        return Err(PatternProblem::EmptyTyped);
    }
    let typed = parse_typed(&pattern.typed);
    let only_when = pattern
        .only_when
        .iter()
        .map(|w| w.trim().to_lowercase())
        .filter(|w| !w.is_empty())
        .collect();
    let kind = if pattern.is_regex {
        let re = RegexBuilder::new(&pattern.said)
            .case_insensitive(true)
            .size_limit(REGEX_SIZE_LIMIT)
            .dfa_size_limit(REGEX_SIZE_LIMIT)
            .build()
            .map_err(|e| PatternProblem::BadRegex {
                detail: e.to_string(),
            })?;
        let names: Vec<&str> = re.capture_names().flatten().collect();
        for seg in &typed {
            if let Seg::Slot(slot) = seg {
                let known = match slot.parse::<usize>() {
                    Ok(n) => n < re.captures_len(),
                    Err(_) => names.contains(&slot.as_str()),
                };
                if !known {
                    return Err(PatternProblem::UnknownSlot { slot: slot.clone() });
                }
            }
        }
        Kind::Regex(re)
    } else {
        let mut elems = Vec::new();
        for word in pattern.said.split_whitespace() {
            let slot = word
                .strip_prefix('{')
                .and_then(|w| w.strip_suffix('}'))
                .filter(|n| !n.is_empty() && n.chars().all(|c| c.is_alphanumeric() || c == '_'));
            match slot {
                Some(name) => {
                    let part = pattern.parts.iter().find(|p| p.slot == name);
                    elems.push(Elem::Slot {
                        name: name.to_string(),
                        kind: part.map(|p| p.kind).unwrap_or_default(),
                        words: part
                            .map(|p| p.words.iter().map(|w| w.trim().to_lowercase()).collect())
                            .unwrap_or_default(),
                    });
                }
                None => elems.push(Elem::Lit(word.to_lowercase())),
            }
        }
        for seg in &typed {
            if let Seg::Slot(slot) = seg {
                let known = elems
                    .iter()
                    .any(|e| matches!(e, Elem::Slot { name, .. } if name == slot));
                if !known {
                    return Err(PatternProblem::UnknownSlot { slot: slot.clone() });
                }
            }
        }
        Kind::Simple {
            elems,
            spoken: pattern.spoken_symbols,
        }
    };
    Ok(Compiled {
        kind,
        typed,
        lowercase: pattern.lowercase,
        only_when,
    })
}

/// Why a pattern can't run, if it can't.
pub fn pattern_problem(pattern: &SpokenPattern) -> Option<PatternProblem> {
    compile(pattern).err()
}

/// The backtracking matcher for one start token.
struct Matcher<'a, 'p> {
    toks: &'a [Tok<'a>],
    start: usize,
    elems: &'p [Elem],
    spoken: bool,
    budget: usize,
}

impl Matcher<'_, '_> {
    /// Whether token `ti` can be part of the match: it exists and no
    /// punctuation sits between it and the token before it.
    fn ok(&self, ti: usize) -> bool {
        match self.toks.get(ti) {
            None => false,
            Some(t) => {
                ti == self.start || (self.toks[ti - 1].trail.is_empty() && t.lead.is_empty())
            }
        }
    }

    fn word_at(&self, ti: usize) -> Option<&str> {
        self.ok(ti)
            .then(|| self.toks[ti].core)
            .filter(|c| is_word(c))
    }

    /// One word, with spoken symbols joined to it when on: (tokens used,
    /// text), the most joined first.
    fn word_runs(&self, ti: usize) -> Vec<(usize, String)> {
        let Some(first) = self.word_at(ti) else {
            return Vec::new();
        };
        let mut out = vec![(1, first.to_string())];
        if self.spoken {
            let mut text = first.to_string();
            let mut used = 1;
            while let Some(symbol) = self
                .ok(ti + used)
                .then(|| joiner_symbol(self.toks[ti + used].core))
                .flatten()
            {
                let Some(next) = self.word_at(ti + used + 1) else {
                    break;
                };
                text.push_str(symbol);
                text.push_str(next);
                used += 2;
                out.push((used, text.clone()));
            }
        }
        out.reverse();
        out
    }

    fn domain_runs(&self, ti: usize) -> Vec<(usize, String)> {
        let label = |i: usize| {
            self.ok(i)
                .then(|| self.toks[i].core)
                .filter(|c| is_domain_part(c))
        };
        let Some(first) = label(ti) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if is_domain(first) {
            out.push((1, first.to_string()));
        }
        if self.spoken && !NOT_A_DOMAIN_START.contains(&first.to_lowercase().as_str()) {
            let mut text = first.to_string();
            let mut used = 1;
            while self
                .ok(ti + used)
                .then(|| self.toks[ti + used].core.eq_ignore_ascii_case("dot"))
                == Some(true)
            {
                let Some(next) = label(ti + used + 1) else {
                    break;
                };
                text.push('.');
                text.push_str(next);
                used += 2;
                if is_domain(&text) {
                    out.push((used, text.clone()));
                }
            }
        }
        out.reverse();
        out
    }

    /// What a slot can take at token `ti`, in the order to try.
    fn candidates(&self, kind: PartKind, words: &[String], ti: usize) -> Vec<(usize, String)> {
        match kind {
            PartKind::OneWord => self.word_runs(ti),
            PartKind::Name => self
                .word_runs(ti)
                .into_iter()
                .filter(|(_, text)| is_name(text))
                .collect(),
            PartKind::FewWords => {
                let mut out = Vec::new();
                let mut run: Vec<&str> = Vec::new();
                for k in 0..FEW_WORDS_MAX {
                    let Some(word) = self.word_at(ti + k) else {
                        break;
                    };
                    run.push(word);
                    let text = if self.spoken {
                        collapse_symbols(&run)
                    } else {
                        run.join(" ")
                    };
                    out.push((k + 1, text));
                }
                out
            }
            PartKind::Number => self
                .ok(ti)
                .then(|| self.toks[ti].core)
                .filter(|c| is_number(c))
                .map(|c| vec![(1, c.to_string())])
                .unwrap_or_default(),
            PartKind::WebAddress => self.domain_runs(ti),
            PartKind::OneOf => self
                .ok(ti)
                .then(|| self.toks[ti].core)
                .filter(|c| words.contains(&c.to_lowercase()))
                .map(|c| vec![(1, c.to_string())])
                .unwrap_or_default(),
        }
    }

    /// Matches elements from `ei` at token `ti`; returns the end token
    /// (exclusive).
    fn run(&mut self, ei: usize, ti: usize, caps: &mut Vec<(String, String)>) -> Option<usize> {
        if self.budget == 0 {
            return None;
        }
        self.budget -= 1;
        let elems = self.elems;
        let Some(elem) = elems.get(ei) else {
            return Some(ti);
        };
        match elem {
            Elem::Lit(word) => {
                if self.ok(ti) && self.toks[ti].core.to_lowercase() == *word {
                    self.run(ei + 1, ti + 1, caps)
                } else {
                    None
                }
            }
            Elem::Slot { name, kind, words } => {
                for (used, text) in self.candidates(*kind, words, ti) {
                    caps.push((name.clone(), text));
                    if let Some(end) = self.run(ei + 1, ti + used, caps) {
                        return Some(end);
                    }
                    caps.pop();
                }
                None
            }
        }
    }
}

fn build_simple(typed: &[Seg], caps: &[(String, String)]) -> String {
    let mut out = String::new();
    for seg in typed {
        match seg {
            Seg::Text(t) => out.push_str(t),
            Seg::Slot(slot) => {
                if let Some((_, value)) = caps.iter().rev().find(|(n, _)| n == slot) {
                    out.push_str(value);
                }
            }
        }
    }
    out
}

impl Compiled {
    /// Whether the text says one of the `only_when` words, or there are none.
    fn gate(&self, text: &str) -> bool {
        self.only_when.is_empty()
            || tokenize(text)
                .iter()
                .any(|t| self.only_when.contains(&t.core.to_lowercase()))
    }

    fn find(&self, text: &str) -> Vec<Span> {
        if !self.gate(text) {
            return Vec::new();
        }
        let mut spans = Vec::new();
        match &self.kind {
            Kind::Simple { elems, spoken } => {
                let toks = tokenize(text);
                let mut i = 0;
                while i < toks.len() {
                    let mut matcher = Matcher {
                        toks: &toks,
                        start: i,
                        elems,
                        spoken: *spoken,
                        budget: STEP_BUDGET,
                    };
                    let mut caps = Vec::new();
                    let Some(end) = matcher.run(0, i, &mut caps) else {
                        i += 1;
                        continue;
                    };
                    let end = end.max(i + 1);
                    let start = toks[i].start + toks[i].lead.len();
                    let stop = toks[end - 1].end - toks[end - 1].trail.len();
                    let mut body = build_simple(&self.typed, &caps);
                    if self.lowercase {
                        body = body.to_lowercase();
                    }
                    let source = &text[start..stop];
                    // A lone token already written as wanted (a domain typed
                    // with capitals) is left alone.
                    let same = body == source
                        || (end - i == 1 && body.to_lowercase() == source.to_lowercase());
                    if !same {
                        spans.push(Span {
                            start,
                            end: stop,
                            text: body,
                        });
                    }
                    i = end;
                }
            }
            Kind::Regex(re) => {
                for caps in re.captures_iter(text) {
                    let Some(whole) = caps.get(0).filter(|m| !m.as_str().is_empty()) else {
                        continue;
                    };
                    let mut body = String::new();
                    for seg in &self.typed {
                        match seg {
                            Seg::Text(t) => body.push_str(t),
                            Seg::Slot(slot) => {
                                let group = match slot.parse::<usize>() {
                                    Ok(n) => caps.get(n),
                                    Err(_) => caps.name(slot),
                                };
                                body.push_str(group.map_or("", |g| g.as_str()));
                            }
                        }
                    }
                    if self.lowercase {
                        body = body.to_lowercase();
                    }
                    if body != whole.as_str() {
                        spans.push(Span {
                            start: whole.start(),
                            end: whole.end(),
                            text: body,
                        });
                    }
                }
            }
        }
        spans
    }
}

fn replace_spans(text: &str, spans: &[Span]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for span in spans {
        out.push_str(&text[cursor..span.start]);
        out.push_str(&span.text);
        cursor = span.end;
    }
    out.push_str(&text[cursor..]);
    out
}

/// Runs the enabled patterns in order, each over the last one's output.
/// Patterns with a problem are skipped. `text` comes back unchanged when
/// nothing matched.
pub fn apply_spoken_patterns(text: &str, patterns: &[SpokenPattern]) -> String {
    let mut current = text.to_string();
    for pattern in patterns.iter().filter(|p| p.enabled) {
        let Ok(compiled) = compile(pattern) else {
            continue;
        };
        let spans = compiled.find(&current);
        if !spans.is_empty() {
            current = replace_spans(&current, &spans);
        }
    }
    current
}

/// Tries one pattern on a sample, whether or not it is enabled.
pub fn test_spoken_pattern(pattern: &SpokenPattern, sample: &str) -> PatternTest {
    let piece = |text: &str, changed: bool| PatternPiece {
        text: text.to_string(),
        changed,
    };
    let whole = || {
        if sample.is_empty() {
            Vec::new()
        } else {
            vec![piece(sample, false)]
        }
    };
    let compiled = match compile(pattern) {
        Ok(c) => c,
        Err(problem) => {
            return PatternTest {
                pieces: whole(),
                matched: false,
                problem: Some(problem),
            }
        }
    };
    let spans = compiled.find(sample);
    if spans.is_empty() {
        return PatternTest {
            pieces: whole(),
            matched: false,
            problem: None,
        };
    }
    let mut pieces = Vec::new();
    let mut cursor = 0;
    for span in &spans {
        if span.start > cursor {
            pieces.push(piece(&sample[cursor..span.start], false));
        }
        pieces.push(piece(&span.text, true));
        cursor = span.end;
    }
    if cursor < sample.len() {
        pieces.push(piece(&sample[cursor..], false));
    }
    PatternTest {
        pieces,
        matched: true,
        problem: None,
    }
}

/// Tidies patterns the person saved: trims the text, drops empty words and
/// drops patterns with no name. Patterns with a problem are kept for the
/// settings page to show.
pub fn clean_spoken_patterns(patterns: Vec<SpokenPattern>) -> Vec<SpokenPattern> {
    let words = |list: Vec<String>| -> Vec<String> {
        list.into_iter()
            .map(|w| w.trim().to_string())
            .filter(|w| !w.is_empty())
            .collect()
    };
    patterns
        .into_iter()
        .filter_map(|mut p| {
            p.name = p.name.trim().to_string();
            if p.name.is_empty() {
                return None;
            }
            p.said = p.said.trim().to_string();
            p.typed = p.typed.trim().to_string();
            p.only_when = words(p.only_when);
            for part in &mut p.parts {
                part.slot = part.slot.trim().to_string();
                part.words = words(std::mem::take(&mut part.words));
            }
            Some(p)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{default_spoken_patterns, PatternPart};

    fn all() -> Vec<SpokenPattern> {
        default_spoken_patterns()
    }

    /// The defaults with every example turned on.
    fn all_on() -> Vec<SpokenPattern> {
        all()
            .into_iter()
            .map(|p| SpokenPattern { enabled: true, ..p })
            .collect()
    }

    fn j(text: &str) -> String {
        apply_spoken_patterns(text, &all())
    }

    fn simple(said: &str, typed: &str, parts: Vec<PatternPart>) -> SpokenPattern {
        SpokenPattern {
            name: "Test".into(),
            enabled: true,
            said: said.into(),
            typed: typed.into(),
            parts,
            spoken_symbols: false,
            lowercase: false,
            only_when: Vec::new(),
            is_regex: false,
        }
    }

    fn regex(said: &str, typed: &str) -> SpokenPattern {
        SpokenPattern {
            is_regex: true,
            ..simple(said, typed, Vec::new())
        }
    }

    #[test]
    fn a_dotted_name_at_a_dotted_domain_joins() {
        assert_eq!(
            j("Send it to fern.quill at inkwell.io please."),
            "Send it to fern.quill@inkwell.io please."
        );
        assert_eq!(
            j("It's wren.alder at gmail.com."),
            "It's wren.alder@gmail.com."
        );
        assert_eq!(j("zarnik at gmail.com"), "zarnik@gmail.com");
    }

    #[test]
    fn spoken_dots_join_on_both_sides() {
        assert_eq!(
            j("write to fern dot quill at inkwell dot io"),
            "write to fern.quill@inkwell.io"
        );
        assert_eq!(j("kit underscore 3 at gmail dot com"), "kit_3@gmail.com");
        assert_eq!(
            j("it's kit dash oak at mail dot co dot uk."),
            "it's kit-oak@mail.co.uk."
        );
    }

    #[test]
    fn capitals_from_the_model_are_dropped() {
        assert_eq!(j("Fern.Quill at Gmail.com"), "fern.quill@gmail.com");
    }

    #[test]
    fn a_plain_everyday_name_is_not_an_address() {
        assert_eq!(
            j("my email is fern at inkwell.io"),
            "my email is fern at inkwell.io"
        );
        assert_eq!(j("look at example.com"), "look at example.com");
        assert_eq!(j("I work at gmail.com"), "I work at gmail.com");
        assert_eq!(j("I'm at gmail.com"), "I'm at gmail.com");
    }

    #[test]
    fn ordinary_at_stays() {
        let text = "Meet me at noon. We'll be at the office at 3.";
        assert_eq!(j(text), text);
        assert_eq!(j("good at dot com stuff"), "good at dot com stuff");
    }

    #[test]
    fn two_addresses_and_wrapping_punctuation() {
        assert_eq!(
            j("(a.b at x.io) and c.d at y dot co dot uk, thanks"),
            "(a.b@x.io) and c.d@y.co.uk, thanks"
        );
        assert_eq!(
            j("mail fern.quill at inkwell.io or kit_3 at gmail.com now"),
            "mail fern.quill@inkwell.io or kit_3@gmail.com now"
        );
    }

    #[test]
    fn a_trailing_period_stays_after_the_address() {
        assert_eq!(
            j("Write to zarnik at gmail.com."),
            "Write to zarnik@gmail.com."
        );
    }

    #[test]
    fn a_spoken_domain_is_written_dotted() {
        assert_eq!(j("go to github dot com now"), "go to github.com now");
        assert_eq!(j("see github dot com."), "see github.com.");
        // Already a domain: left as it is, capitals and all.
        assert_eq!(j("see Example.com now"), "see Example.com now");
        assert_eq!(j("see example dot zzzz"), "see example dot zzzz");
    }

    #[test]
    fn a_mention_gets_its_at_sign() {
        assert_eq!(j("ping at sign zarnik now"), "ping @zarnik now");
        assert_eq!(j("at sign look"), "at sign look");
    }

    #[test]
    fn a_punctuated_middle_token_ends_the_match() {
        assert_eq!(j("zarnik, at gmail.com"), "zarnik, at gmail.com");
        assert_eq!(j("zarnik at, gmail.com"), "zarnik at, gmail.com");
    }

    #[test]
    fn file_names_use_the_listed_endings() {
        let patterns = all_on();
        assert_eq!(
            apply_spoken_patterns("open notes dot txt please", &patterns),
            "open notes.txt please"
        );
        assert_eq!(
            apply_spoken_patterns("open notes dot xyzzy please", &patterns),
            "open notes dot xyzzy please"
        );
        // File names are off in the examples until the person turns them on.
        assert_eq!(j("open notes dot csv please"), "open notes dot csv please");
    }

    #[test]
    fn a_version_number_joins_digits() {
        let patterns = all_on();
        assert_eq!(
            apply_spoken_patterns("update to version 2 point 0 today", &patterns),
            "update to v2.0 today"
        );
        assert_eq!(
            apply_spoken_patterns("version two point 0", &patterns),
            "version two point 0"
        );
    }

    #[test]
    fn a_pattern_can_wait_for_a_cue_word() {
        let mut p = simple(
            "ticket {n}",
            "TICKET-{n}",
            vec![PatternPart {
                slot: "n".into(),
                kind: PartKind::Number,
                words: Vec::new(),
            }],
        );
        p.only_when = vec!["Jira".into()];
        assert_eq!(
            apply_spoken_patterns("ticket 42", &[p.clone()]),
            "ticket 42"
        );
        assert_eq!(
            apply_spoken_patterns("jira: ticket 42", &[p]),
            "jira: TICKET-42"
        );
    }

    #[test]
    fn few_words_take_the_shortest_run_that_fits() {
        let p = simple(
            "call {who} back",
            "Call: {who}",
            vec![PatternPart {
                slot: "who".into(),
                kind: PartKind::FewWords,
                words: Vec::new(),
            }],
        );
        assert_eq!(
            apply_spoken_patterns(
                "please call my old friend back soon",
                std::slice::from_ref(&p)
            ),
            "please Call: my old friend soon"
        );
        assert_eq!(
            apply_spoken_patterns("call a b c d e back", &[p]),
            "call a b c d e back"
        );
    }

    #[test]
    fn regex_mode_uses_named_and_numbered_groups() {
        let named = regex(r"(?P<user>\w+) hashtag (\d+)", "{user}#{2}");
        assert_eq!(
            apply_spoken_patterns("tell Tolvik Hashtag 42 now", &[named]),
            "tell Tolvik#42 now"
        );
        let mut lower = regex(r"\bSHOUT\b", "{0}!");
        lower.lowercase = true;
        assert_eq!(apply_spoken_patterns("a shout b", &[lower]), "a shout! b");
    }

    #[test]
    fn each_problem_is_named() {
        let said = simple("  ", "x", Vec::new());
        assert_eq!(pattern_problem(&said), Some(PatternProblem::EmptySaid));
        let typed = simple("x", " ", Vec::new());
        assert_eq!(pattern_problem(&typed), Some(PatternProblem::EmptyTyped));
        let slot = simple("{a} at {b}", "{a}.{ext}", Vec::new());
        assert_eq!(
            pattern_problem(&slot),
            Some(PatternProblem::UnknownSlot { slot: "ext".into() })
        );
        let group = regex(r"(a)", "{2}");
        assert_eq!(
            pattern_problem(&group),
            Some(PatternProblem::UnknownSlot { slot: "2".into() })
        );
        let bad = regex(r"(unclosed", "x");
        assert!(matches!(
            pattern_problem(&bad),
            Some(PatternProblem::BadRegex { .. })
        ));
        assert_eq!(pattern_problem(&simple("a {b}", "{b}", Vec::new())), None);
        // A pattern with a problem is skipped, not applied.
        assert_eq!(apply_spoken_patterns("a b", &[slot]), "a b");
    }

    #[test]
    fn the_problem_serializes_with_a_code() {
        let json = serde_json::to_value(PatternProblem::UnknownSlot { slot: "ext".into() })
            .expect("serializes");
        assert_eq!(json["code"], "unknown_slot");
        assert_eq!(json["slot"], "ext");
        let json = serde_json::to_value(PatternProblem::EmptySaid).expect("serializes");
        assert_eq!(json["code"], "empty_said");
    }

    #[test]
    fn the_test_splits_the_sample_into_pieces() {
        let email = &all()[0];
        let result = test_spoken_pattern(email, "write to zarnik at gmail dot com, ok");
        assert!(result.matched);
        assert_eq!(result.problem, None);
        let shape: Vec<(&str, bool)> = result
            .pieces
            .iter()
            .map(|p| (p.text.as_str(), p.changed))
            .collect();
        assert_eq!(
            shape,
            vec![
                ("write to ", false),
                ("zarnik@gmail.com", true),
                (", ok", false)
            ]
        );
        let miss = test_spoken_pattern(email, "nothing here");
        assert!(!miss.matched);
        assert_eq!(miss.pieces.len(), 1);
        assert!(!miss.pieces[0].changed);
        // A disabled pattern is still tried.
        let version = &all()[4];
        assert!(!version.enabled);
        assert!(test_spoken_pattern(version, "version 3 point 1").matched);
    }

    #[test]
    fn the_test_reports_a_problem_and_leaves_the_sample() {
        let bad = simple("{a}", "{b}", Vec::new());
        let result = test_spoken_pattern(&bad, "hello there");
        assert!(!result.matched);
        assert_eq!(
            result.problem,
            Some(PatternProblem::UnknownSlot { slot: "b".into() })
        );
        assert_eq!(
            result.pieces,
            vec![PatternPiece {
                text: "hello there".into(),
                changed: false
            }]
        );
    }

    #[test]
    fn text_with_no_match_comes_back_byte_identical() {
        for text in [
            "",
            "   ",
            "  spaced \t out\n\nlines  ",
            "Plain words only, nothing to do.",
            "ünïcode wörds at nöon",
            "\"quoted\" (and bracketed) [text]!",
        ] {
            assert_eq!(apply_spoken_patterns(text, &all_on()), text);
        }
    }

    #[test]
    fn odd_input_never_panics() {
        for text in [
            "@",
            "at",
            "dot",
            "{",
            "}{",
            "a dot",
            "dot dot dot",
            "\u{201C}",
            "...",
            "x at",
        ] {
            let _ = apply_spoken_patterns(text, &all_on());
            let _ = test_spoken_pattern(&all()[0], text);
        }
    }

    #[test]
    fn saved_patterns_are_tidied() {
        let mut keep = simple(" a {b} ", " {b} ", Vec::new());
        keep.name = " Mine ".into();
        keep.only_when = vec![" x ".into(), "  ".into()];
        keep.parts = vec![PatternPart {
            slot: "b".into(),
            kind: PartKind::OneOf,
            words: vec![" md ".into(), "".into()],
        }];
        let mut nameless = simple("a", "b", Vec::new());
        nameless.name = "  ".into();
        let broken = SpokenPattern {
            name: "Broken".into(),
            ..simple("", "", Vec::new())
        };
        let cleaned = clean_spoken_patterns(vec![keep, nameless, broken]);
        assert_eq!(cleaned.len(), 2);
        assert_eq!(cleaned[0].name, "Mine");
        assert_eq!(cleaned[0].said, "a {b}");
        assert_eq!(cleaned[0].typed, "{b}");
        assert_eq!(cleaned[0].only_when, vec!["x".to_string()]);
        assert_eq!(cleaned[0].parts[0].words, vec!["md".to_string()]);
        assert_eq!(cleaned[1].name, "Broken");
    }
}
