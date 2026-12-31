//! Deterministic guard for Ghost Edit: it may tidy words, but it may not
//! invent sentence boundaries or quotation marks the speaker never produced.

use crate::audio_toolkit::{build_match_key, word_spans};

const TERMINATORS: &[char] = &[
    '.', '?', '!', '\u{2026}', '\u{3002}', '\u{FF1F}', '\u{FF01}',
];
const DOUBLE_QUOTES: &[char] = &[
    '"', '\u{201C}', '\u{201D}', '\u{201E}', '\u{00AB}', '\u{00BB}',
];
const SINGLE_QUOTES: &[char] = &['\'', '\u{2018}', '\u{2019}'];

/// Longest word grid the aligner will fill; beyond it the text is left as is.
const MAX_GRID: usize = 4_000_000;

struct Token {
    start: usize,
    end: usize,
    lead: String,
    core: String,
    trail: String,
    norm: String,
}

fn tokenize(text: &str) -> Vec<Token> {
    word_spans(text)
        .into_iter()
        .map(|(start, end)| {
            let word = &text[start..end];
            let first = word.char_indices().find(|(_, c)| c.is_alphanumeric());
            let last = word.char_indices().rev().find(|(_, c)| c.is_alphanumeric());
            let (lead, core, trail) = match (first, last) {
                (Some((a, _)), Some((b, lc))) => {
                    let b_end = b + lc.len_utf8();
                    (&word[..a], &word[a..b_end], &word[b_end..])
                }
                _ => ("", word, ""),
            };
            let norm = build_match_key(core);
            Token {
                start,
                end,
                lead: lead.to_string(),
                core: core.to_string(),
                trail: trail.to_string(),
                norm,
            }
        })
        .collect()
}

/// Pairs (cleaned index, raw index) of equal normalized words, in order.
fn align(cleaned: &[Token], raw: &[Token]) -> Vec<(usize, usize)> {
    let (n, m) = (cleaned.len(), raw.len());
    let mut table = vec![0u32; (n + 1) * (m + 1)];
    let at = |i: usize, j: usize| i * (m + 1) + j;
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            table[at(i, j)] = if !cleaned[i].norm.is_empty() && cleaned[i].norm == raw[j].norm {
                table[at(i + 1, j + 1)] + 1
            } else {
                table[at(i + 1, j)].max(table[at(i, j + 1)])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut pairs = Vec::new();
    while i < n && j < m {
        if !cleaned[i].norm.is_empty()
            && cleaned[i].norm == raw[j].norm
            && table[at(i, j)] == table[at(i + 1, j + 1)] + 1
        {
            pairs.push((i, j));
            i += 1;
            j += 1;
        } else if table[at(i + 1, j)] >= table[at(i, j + 1)] {
            i += 1;
        } else {
            j += 1;
        }
    }
    pairs
}

fn has_terminator(s: &str) -> bool {
    s.chars().any(|c| TERMINATORS.contains(&c))
}

fn has_quote(s: &str, set: &[char]) -> bool {
    s.chars().any(|c| set.contains(&c))
}

fn strip_chars(s: &str, set: &[char]) -> String {
    s.chars().filter(|c| !set.contains(c)).collect()
}

/// Gives `target` the case of `source`'s first letter.
fn copy_first_case(target: &str, source: &str) -> String {
    let (Some(s), Some(t)) = (source.chars().next(), target.chars().next()) else {
        return target.to_string();
    };
    if !s.is_alphabetic() || !t.is_alphabetic() {
        return target.to_string();
    }
    let mut out: String = if s.is_uppercase() {
        t.to_uppercase().collect()
    } else {
        t.to_lowercase().collect()
    };
    out.push_str(&target[t.len_utf8()..]);
    out
}

/// The most words a quoted mention may span.
const MAX_MENTION_WORDS: usize = 3;

/// For each aligned pair, whether its opening (lead) and closing (trail) double
/// quote is part of a pair Ghost Edit added around 1 to 3 words the speaker
/// said, that is not a whole sentence. The words must be consecutive in both
/// texts, and neither word may have carried a quote in the speaker's text.
fn kept_quote_pairs(
    cleaned: &[Token],
    raw: &[Token],
    pairs: &[(usize, usize)],
) -> Vec<(bool, bool)> {
    let mut keep = vec![(false, false); pairs.len()];
    for a in 0..pairs.len() {
        if !has_quote(&cleaned[pairs[a].0].lead, DOUBLE_QUOTES) {
            continue;
        }
        let last = (a + MAX_MENTION_WORDS).min(pairs.len());
        for b in a..last {
            let (ca, ra) = pairs[a];
            let (cb, rb) = pairs[b];
            // Consecutive in both texts.
            if cb - ca != b - a || rb - ra != b - a {
                break;
            }
            // A closing quote before the end of the span means another pair.
            if (a..b).any(|k| has_quote(&cleaned[pairs[k].0].trail, DOUBLE_QUOTES)) {
                break;
            }
            if !has_quote(&cleaned[cb].trail, DOUBLE_QUOTES) {
                continue;
            }
            let said_quoted = (a..=b).any(|k| {
                let r = &raw[pairs[k].1];
                has_quote(&r.lead, DOUBLE_QUOTES) || has_quote(&r.trail, DOUBLE_QUOTES)
            });
            // Whole sentence: it starts one and ends one.
            let starts = ca == 0 || has_terminator(&cleaned[ca - 1].trail);
            let ends = cb + 1 == cleaned.len() || has_terminator(&cleaned[cb].trail);
            if !said_quoted && !(starts && ends) {
                keep[a].0 = true;
                keep[b].1 = true;
            }
            break;
        }
    }
    keep
}

/// English words that open a clause as its subject.
const SUBJECTS: &[&str] = &[
    "i", "i'm", "i've", "i'll", "i'd", "you", "you're", "you've", "you'll", "you'd", "he", "he's",
    "he'll", "he'd", "she", "she's", "she'll", "she'd", "it", "it's", "it'll", "we", "we're",
    "we've", "we'll", "we'd", "they", "they're", "they've", "they'll", "they'd", "there's",
    "that's",
];

/// Words that may come before a sentence's subject ("So I see it").
const LEAD_INS: &[&str] = &[
    "so", "and", "but", "yeah", "well", "okay", "ok", "honestly", "anyway", "also", "now",
];

/// Fewest words on each side of a run-on split Ghost Edit may keep.
const MIN_CLAUSE_WORDS: usize = 3;

fn word_is(t: &Token, set: &[&str]) -> bool {
    let w = t.core.to_lowercase().replace('\u{2019}', "'");
    set.contains(&w.as_str())
}

/// Whether a break Ghost Edit added after `ct[at]` splits a run-on into two
/// whole sentences: both sides open with a subject (the first side may have
/// one lead-in word before it) and run at least three words.
fn splits_two_sentences(ct: &[Token], at: usize) -> bool {
    let start = (0..at)
        .rev()
        .find(|&i| has_terminator(&ct[i].trail))
        .map_or(0, |i| i + 1);
    let end = (at + 1..ct.len())
        .find(|&i| has_terminator(&ct[i].trail))
        .map_or(ct.len(), |i| i + 1);
    let left = &ct[start..=at];
    let right = &ct[at + 1..end];
    if left.len() < MIN_CLAUSE_WORDS || right.len() < MIN_CLAUSE_WORDS {
        return false;
    }
    let left_opens =
        word_is(&left[0], SUBJECTS) || (word_is(&left[0], LEAD_INS) && word_is(&left[1], SUBJECTS));
    left_opens && word_is(&right[0], SUBJECTS)
}

/// Undoes what Ghost Edit added at sentence boundaries and in quotes, for
/// words it kept. Words it changed, removed or added are left alone, as are
/// merged sentences, added commas, and a period that splits a run-on into two
/// whole sentences.
pub fn keep_speaker_boundaries(raw: &str, cleaned: &str) -> String {
    if cleaned.trim().is_empty() || raw.trim().is_empty() {
        return cleaned.to_string();
    }
    let mut ct = tokenize(cleaned);
    let rt = tokenize(raw);
    if ct.len().saturating_mul(rt.len()) > MAX_GRID {
        return cleaned.to_string();
    }
    let pairs = align(&ct, &rt);

    // Quotes added around words the speaker said. A double-quote pair around
    // 1 to 3 unchanged words, not a whole sentence, is a word being talked
    // about and stays.
    let keep = kept_quote_pairs(&ct, &rt, &pairs);
    for (k, &(ci, ri)) in pairs.iter().enumerate() {
        let r_edges = format!("{}{}", rt[ri].lead, rt[ri].trail);
        let c = &mut ct[ci];
        if !has_quote(&r_edges, DOUBLE_QUOTES) {
            let (keep_open, keep_close) = keep[k];
            if !keep_open {
                c.lead = strip_chars(&c.lead, DOUBLE_QUOTES);
            }
            if !keep_close {
                c.trail = strip_chars(&c.trail, DOUBLE_QUOTES);
            }
        }
        if !has_quote(&r_edges, SINGLE_QUOTES) {
            c.lead = strip_chars(&c.lead, SINGLE_QUOTES);
            // A trailing ' after s is a possessive, not a closing quote.
            if !c.core.ends_with(['s', 'S']) {
                c.trail = strip_chars(&c.trail, SINGLE_QUOTES);
            }
        }
    }

    // Sentence breaks added between two words the speaker said back to back.
    for w in pairs.windows(2) {
        let ((pc, pr), (nc, nr)) = (w[0], w[1]);
        if nc != pc + 1 || nr != pr + 1 {
            continue;
        }
        if ct[pc].core.contains('.') {
            continue;
        }
        if has_terminator(&ct[pc].trail)
            && !has_terminator(&rt[pr].trail)
            && !splits_two_sentences(&ct, pc)
        {
            ct[pc].trail = rt[pr].trail.clone();
            ct[nc].core = copy_first_case(&ct[nc].core, &rt[nr].core);
        }
    }

    let mut out = String::with_capacity(cleaned.len());
    let mut at = 0;
    for t in &ct {
        out.push_str(&cleaned[at..t.start]);
        out.push_str(&t.lead);
        out.push_str(&t.core);
        out.push_str(&t.trail);
        at = t.end;
    }
    out.push_str(&cleaned[at..]);
    out
}

/// Names of marks. When a speaker talks about one ("an extra comma"), the
/// word is content, not a dictated mark.
const MARK_NAMES: &[&[&str]] = &[
    &["comma"],
    &["period"],
    &["colon"],
    &["semicolon"],
    &["full", "stop"],
    &["question", "mark"],
];

/// Words that mean a mark name after them is a noun being talked about.
const MARK_MODIFIERS: &[&str] = &[
    "a",
    "an",
    "the",
    "this",
    "that",
    "another",
    "extra",
    "additional",
    "one",
    "no",
    "every",
    "each",
    "any",
    "some",
];

/// Puts back a mark name ("comma") that Ghost Edit turned into the mark when
/// the speaker said it as a noun: "an extra comma when" must not become "an
/// extra, when". A dictated "hello comma world" is left to become "hello,
/// world". When the surroundings changed too much to patch cleanly, the
/// speaker's own text is kept.
pub fn keep_spoken_mark_names(raw: &str, cleaned: &str) -> String {
    if cleaned.trim().is_empty() || raw.trim().is_empty() {
        return cleaned.to_string();
    }
    let mut ct = tokenize(cleaned);
    let rt = tokenize(raw);
    if ct.len().saturating_mul(rt.len()) > MAX_GRID {
        return cleaned.to_string();
    }
    let pairs = align(&ct, &rt);
    let mut changed = false;
    for r in 1..rt.len() {
        if !MARK_MODIFIERS.contains(&rt[r - 1].norm.as_str()) {
            continue;
        }
        let Some(name) = MARK_NAMES.iter().find(|n| {
            r + n.len() <= rt.len() && n.iter().enumerate().all(|(k, w)| rt[r + k].norm == *w)
        }) else {
            continue;
        };
        let Some(&(ci, _)) = pairs.iter().find(|&&(_, ri)| ri == r - 1) else {
            continue;
        };
        let last = r + name.len() - 1;
        let present = ct.get(ci + 1).is_some_and(|t| t.norm == name[0]);
        if present {
            continue;
        }
        let tail_ok =
            ci + 1 >= ct.len() || last + 1 >= rt.len() || pairs.contains(&(ci + 1, last + 1));
        if !tail_ok {
            return raw.to_string();
        }
        let words: Vec<&str> = (r..=last).map(|k| rt[k].core.as_str()).collect();
        let trail = rt[last].trail.clone();
        ct[ci].core = format!("{} {}", ct[ci].core, words.join(" "));
        ct[ci].trail = trail.clone();
        if has_terminator(&trail) && ci + 1 < ct.len() && last + 1 < rt.len() {
            ct[ci + 1].core = copy_first_case(&ct[ci + 1].core, &rt[last + 1].core);
        }
        changed = true;
    }
    if !changed {
        return cleaned.to_string();
    }
    let mut out = String::with_capacity(cleaned.len() + 16);
    let mut at = 0;
    for t in &ct {
        out.push_str(&cleaned[at..t.start]);
        out.push_str(&t.lead);
        out.push_str(&t.core);
        out.push_str(&t.trail);
        at = t.end;
    }
    out.push_str(&cleaned[at..]);
    out
}

/// The slashes, backslashes and underscores before the last letter of `token`,
/// each with how many letters and digits are ahead of it.
fn separators(token: &Token) -> Vec<(usize, char)> {
    let mut ahead = 0;
    let mut out = Vec::new();
    for c in token.lead.chars().chain(token.core.chars()) {
        if matches!(c, '/' | '\\' | '_') {
            out.push((ahead, c));
        } else if c.is_alphanumeric() {
            ahead += 1;
        }
    }
    out
}

/// Whether `core` is words joined by a slash, backslash or underscore.
fn is_joined(core: &str) -> bool {
    let mut previous = None;
    let mut chars = core.chars().peekable();
    while let Some(c) = chars.next() {
        if matches!(c, '/' | '\\' | '_')
            && previous.is_some_and(char::is_alphanumeric)
            && chars.peek().is_some_and(|next| next.is_alphanumeric())
        {
            return true;
        }
        previous = Some(c);
    }
    false
}

/// Takes out the double quotes Ghost Edit added that have lost their other half
/// to the rules above: `written` is its text before those rules, `cleaned` the
/// text after them. Where the speaker's own text has a half ("a 12\" pipe"), a
/// half Ghost Edit wrote itself stays, since it can be that measure written
/// another way (4"x6" as 4" x 6"), and only the halves the rules made go.
pub fn drop_half_quotes(raw: &str, written: &str, cleaned: &str) -> String {
    let mut halves = half_quotes(cleaned);
    if !half_quotes(raw).is_empty() {
        let own = half_quotes(written);
        let mut made = halves.len().saturating_sub(own.len());
        let mut own: Vec<_> = own.iter().map(|&at| beside(written, at)).collect();
        halves.retain(|&at| {
            let here = beside(cleaned, at);
            if let Some(same) = own.iter().position(|half| *half == here) {
                own.swap_remove(same);
                return false;
            }
            let goes = made > 0;
            made = made.saturating_sub(1);
            goes
        });
    }
    let kept = cleaned
        .char_indices()
        .filter(|(at, _)| !halves.contains(at));
    kept.map(|(_, c)| c).collect()
}

/// The word the quote at `at` stands against, and whether it is before it.
fn beside(text: &str, at: usize) -> (String, bool) {
    let start = text[..at].rfind(char::is_whitespace).map_or(0, |i| {
        i + text[i..].chars().next().map_or(0, char::len_utf8)
    });
    let end = text[at..].find(char::is_whitespace);
    let before = bare(&text[start..at]);
    if before.is_empty() {
        let after = &text[at..end.map_or(text.len(), |i| at + i)];
        return (bare(after), true);
    }
    (before, false)
}

/// The letters and digits of `word`, in lowercase.
fn bare(word: &str) -> String {
    let letters = word.chars().filter(|c| c.is_alphanumeric());
    letters.flat_map(char::to_lowercase).collect()
}

/// Where the double quotes of `text` are that open or close nothing.
fn half_quotes(text: &str) -> Vec<usize> {
    let is_quote = |c: &char| DOUBLE_QUOTES.contains(c);
    let mut open: Vec<usize> = Vec::new();
    let mut halves: Vec<usize> = Vec::new();
    for token in tokenize(text) {
        let lead = token.lead.char_indices().filter(|(_, c)| is_quote(c));
        open.extend(lead.map(|(at, _)| token.start + at));
        let trail = token.end - token.trail.len();
        for (at, _) in token.trail.char_indices().filter(|(_, c)| is_quote(c)) {
            if open.pop().is_none() {
                halves.push(trail + at);
            }
        }
    }
    halves.extend(open);
    halves
}

fn is_apostrophe(c: char) -> bool {
    matches!(c, '\'' | '\u{2018}' | '\u{2019}')
}

/// A quote mark or a bracket, which means nothing without its other half.
fn is_pair(c: char) -> bool {
    is_apostrophe(c)
        || matches!(
            c,
            '"' | '\u{201C}'
                | '\u{201D}'
                | '\u{201E}'
                | '\u{AB}'
                | '\u{BB}'
                | '('
                | ')'
                | '['
                | ']'
                | '{'
                | '}'
        )
}

/// Puts back words the speaker joined with a symbol ("Mac/Windows/Linux")
/// where Ghost Edit took them apart ("Mac, Windows, and Linux"). Where the
/// words around them changed too, the speaker's text stands.
pub fn keep_joined_words(raw: &str, cleaned: &str) -> String {
    let rt = tokenize(raw);
    if cleaned.trim().is_empty() || !rt.iter().any(|token| is_joined(&token.core)) {
        return cleaned.to_string();
    }
    let ct = tokenize(cleaned);
    if ct.len().saturating_mul(rt.len()) > MAX_GRID {
        return cleaned.to_string();
    }
    let pairs = align(&ct, &rt);
    let cleaned_at = |r: usize| pairs.iter().find(|pair| pair.1 == r).map(|pair| pair.0);
    let mut out = String::with_capacity(cleaned.len() + 16);
    let mut at = 0;
    for (r, token) in rt.iter().enumerate() {
        if !is_joined(&token.core) {
            continue;
        }
        let (from, to) = match cleaned_at(r) {
            Some(c) if separators(&ct[c]) == separators(token) => continue,
            Some(c) => (c, c + 1),
            None => {
                let from = match r.checked_sub(1) {
                    None => Some(0),
                    Some(before) => cleaned_at(before).map(|c| c + 1),
                };
                let to = if r + 1 == rt.len() {
                    Some(ct.len())
                } else {
                    cleaned_at(r + 1)
                };
                match from.zip(to) {
                    Some((from, to)) if from < to => (from, to),
                    _ => return raw.to_string(),
                }
            }
        };
        out.push_str(&cleaned[at..ct[from].start]);
        // Quotes and brackets as Ghost Edit has them, so each keeps its pair.
        // One inside the words that are replaced goes with its other half.
        let (lead, trail) = (&ct[from].lead, &ct[to - 1].trail);
        let inside = &cleaned[ct[from].start + lead.len()..ct[to - 1].end - trail.len()];
        let halved = to - from > 1 && inside.contains(|c| is_pair(c) && !is_apostrophe(c));
        out.extend(lead.chars().filter(|&c| is_pair(c) && !halved));
        out.extend(token.lead.chars().filter(|&c| !is_pair(c)));
        // A sentence Ghost Edit began with a capital keeps it.
        out.push_str(&copy_first_case(&token.core, &ct[from].core));
        out.extend(trail.chars().filter(|&c| !(halved && is_pair(c))));
        at = ct[to - 1].end;
    }
    out.push_str(&cleaned[at..]);
    out
}

#[cfg(test)]
mod tests {
    use super::keep_speaker_boundaries as guard;
    use super::keep_spoken_mark_names as names;

    #[test]
    fn a_spoken_mark_name_survives_ghost_edit() {
        assert_eq!(
            names(
                "the grammar step added an additional comma. So",
                "The grammar step added an additional, so"
            ),
            "The grammar step added an additional comma. So"
        );
        assert_eq!(
            names(
                "it added an extra comma when I spoke",
                "It added an extra, when I spoke."
            ),
            "It added an extra comma when I spoke."
        );
    }

    #[test]
    fn a_dictated_comma_may_still_become_a_mark() {
        assert_eq!(names("hello comma world", "Hello, world"), "Hello, world");
        assert_eq!(
            names("add a comma here", "Add a comma here."),
            "Add a comma here."
        );
    }

    #[test]
    fn an_unpatchable_edit_falls_back_to_the_speakers_text() {
        let raw = "it has an extra comma when we go";
        assert_eq!(names(raw, "It has an extra; then we leave."), raw);
    }

    const RAW: &str = "in the middle of like the what do you mean I want you to flip it, flip what? That's all one sentence.";

    #[test]
    fn the_flip_case_gets_the_speakers_boundaries_back() {
        let post = "in the middle of the \"what do you mean?\" I want you to flip it, flip what? That's all one sentence.";
        assert_eq!(
            guard(RAW, post),
            "in the middle of the what do you mean I want you to flip it, flip what? That's all one sentence."
        );
    }

    #[test]
    fn a_removed_filler_is_kept() {
        let raw = "so you know it works fine";
        assert_eq!(guard(raw, "So it works fine"), "So it works fine");
    }

    #[test]
    fn an_added_comma_is_kept() {
        let raw = "well I think so";
        assert_eq!(guard(raw, "Well, I think so"), "Well, I think so");
    }

    #[test]
    fn a_break_the_speaker_made_stays() {
        let raw = "it works. Then it broke";
        assert_eq!(
            guard(raw, "It works. Then it broke."),
            "It works. Then it broke."
        );
    }

    #[test]
    fn a_merged_break_stays_merged() {
        let raw = "it works. Then it broke";
        assert_eq!(
            guard(raw, "It works, then it broke"),
            "It works, then it broke"
        );
    }

    #[test]
    fn an_invented_break_is_undone_with_casing() {
        let raw = "we went home and then we slept";
        assert_eq!(
            guard(raw, "We went home. And then we slept."),
            "We went home and then we slept."
        );
    }

    #[test]
    fn a_run_on_of_two_whole_sentences_may_be_split() {
        let raw = "I see it a lot I don't understand though.";
        assert_eq!(
            guard(raw, "I see it a lot. I don't understand, though."),
            "I see it a lot. I don't understand, though."
        );
        let raw = "so they're late again we're leaving without them";
        assert_eq!(
            guard(raw, "So they're late again. We're leaving without them."),
            "So they're late again. We're leaving without them."
        );
    }

    #[test]
    fn a_split_with_a_short_or_subjectless_side_is_undone() {
        // Two words before the break: not a whole sentence.
        let raw = "I know you are right about it";
        assert_eq!(
            guard(raw, "I know. You are right about it."),
            "I know you are right about it."
        );
        // Two words after it.
        let raw = "I love that song you know";
        assert_eq!(
            guard(raw, "I love that song. You know."),
            "I love that song you know."
        );
        // The first side opens with a preposition.
        let raw = "after the game ended we went home";
        assert_eq!(
            guard(raw, "After the game ended. We went home."),
            "After the game ended we went home."
        );
        // A dependent lead-in is not a sentence of its own.
        let raw = "because I see it a lot I don't understand";
        assert_eq!(
            guard(raw, "Because I see it a lot. I don't understand."),
            "Because I see it a lot I don't understand."
        );
    }

    #[test]
    fn a_rewritten_region_is_untouched() {
        let raw = "we should ship the thing soon";
        let cleaned = "We must \"deliver\" it. Soon.";
        assert_eq!(guard(raw, cleaned), cleaned);
    }

    #[test]
    fn empty_or_blank_cleaned_comes_back_unchanged() {
        assert_eq!(guard("hello there", ""), "");
        assert_eq!(guard("hello there", "  \n "), "  \n ");
    }

    #[test]
    fn japanese_text_is_not_corrupted() {
        let raw = "今日は晴れです 明日は雨です";
        let cleaned = "今日は晴れです。明日は雨です。";
        assert_eq!(guard(raw, cleaned), cleaned);
        let spaced_raw = "今日は 晴れです 明日は 雨です";
        let spaced = "今日は 晴れです。 明日は 雨です。";
        let out = guard(spaced_raw, spaced);
        assert!(out.contains("晴れです"), "{out}");
        assert!(out.contains("雨です"), "{out}");
    }

    #[test]
    fn whitespace_and_newlines_of_cleaned_are_kept() {
        let raw = "buy milk and eggs";
        let cleaned = "- Buy milk\n- and eggs";
        assert_eq!(guard(raw, cleaned), cleaned);
    }

    #[test]
    fn a_quoted_mention_of_one_word_is_kept() {
        let raw = "I hate the word unfortunately";
        let cleaned = "I hate the word \"unfortunately\".";
        assert_eq!(guard(raw, cleaned), cleaned);
    }

    #[test]
    fn a_quoted_mention_of_two_or_three_words_is_kept() {
        let raw = "he said you know what I mean a lot";
        let two = "He said you know \"what I\" mean a lot";
        assert_eq!(guard(raw, two), two);
        let raw = "the phrase at the end of the day is tired";
        let three = "The phrase \"at the end\" of the day is tired";
        assert_eq!(guard(raw, three), three);
        let three_ok = "The phrase at the \"end of the\" day is tired";
        assert_eq!(guard(raw, three_ok), three_ok);
    }

    #[test]
    fn a_quote_around_four_words_is_stripped() {
        let raw = "he asked what do you mean now";
        let cleaned = "He asked \"what do you mean\" now";
        assert_eq!(guard(raw, cleaned), "He asked what do you mean now");
    }

    #[test]
    fn a_quote_around_a_whole_sentence_is_stripped() {
        assert_eq!(guard("hello there", "\"Hello there.\""), "Hello there.");
        assert_eq!(
            guard("it works. Then it broke", "It works. \"Then it broke.\""),
            "It works. Then it broke."
        );
        assert_eq!(guard("hello", "\"Hello.\""), "Hello.");
    }

    #[test]
    fn a_quote_over_a_changed_word_is_left_as_before() {
        let raw = "we should ship the thing soon";
        let cleaned = "We should \"deliver\" the thing soon";
        assert_eq!(guard(raw, cleaned), cleaned);
    }

    #[test]
    fn added_single_quotes_are_still_stripped() {
        let raw = "I hate the word unfortunately";
        assert_eq!(
            guard(raw, "I hate the word 'unfortunately'"),
            "I hate the word unfortunately"
        );
    }

    #[test]
    fn a_speaker_quote_stays_as_is() {
        let raw = "I hate the word \"unfortunately\"";
        assert_eq!(guard(raw, raw), raw);
    }

    #[test]
    fn quotes_around_a_phrase_spoken_about_survive_ghost_edit() {
        // Real replies of the built-in model to these texts.
        for (raw, cleaned) in [
            (
                "So um when I say \"blue folder\", I uh mean the one on the shelf.",
                "So when I say \"blue folder,\" I mean the one on the shelf.",
            ),
            (
                "You can say things like, \"play some music\", which is nice.",
                "You can say things like, \"Play some music,\" which is nice.",
            ),
            (
                "People say things like \"send a note to my editor\" and uh it goes to the wrong person.",
                "People say things like \"send a note to my editor,\" and it goes to the wrong person.",
            ),
        ] {
            assert_eq!(guard(raw, cleaned), cleaned);
        }
    }

    #[test]
    fn words_joined_by_a_symbol_stay_joined() {
        for (raw, cleaned, want) in [
            (
                "it runs on Mac/Windows/Linux today.",
                "It runs on Mac, Windows, and Linux today.",
                "It runs on Mac/Windows/Linux today.",
            ),
            (
                "it runs on Mac/Windows/Linux",
                "It runs on Mac, Windows, and Linux.",
                "It runs on Mac/Windows/Linux.",
            ),
            (
                "and/or both um please",
                "And or both, please.",
                "And/or both, please.",
            ),
            ("name it user_id", "Name it user ID.", "Name it user_id."),
            // Joined still, but by another symbol or in another place.
            ("name it user_id", "Name it user/ID.", "Name it user_id."),
            (
                "open src\\lib now",
                "Open src/lib now.",
                "Open src\\lib now.",
            ),
            (
                "open /usr/lib now",
                "Open usr/lib now.",
                "Open /usr/lib now.",
            ),
            ("name it user_id", "Name it user_ID.", "Name it user_ID."),
            // Quotes and brackets keep their other half.
            (
                "name it user_id",
                "Name it \"user ID\".",
                "Name it \"user_id\".",
            ),
            (
                "name it \"user_id\"",
                "Name it user ID.",
                "Name it user_id.",
            ),
            (
                "open /usr/lib now",
                "Open \"usr/lib\" now.",
                "Open \"/usr/lib\" now.",
            ),
            (
                "it runs on Mac/Windows/Linux today",
                "It runs on Mac, Windows (and Linux) today.",
                "It runs on Mac/Windows/Linux today.",
            ),
            (
                "a function/API call",
                "A function/API call.",
                "A function/API call.",
            ),
            (
                "we use red/blue paint",
                "Our paint has two colors.",
                "we use red/blue paint",
            ),
            ("no symbols here", "No symbols here.", "No symbols here."),
        ] {
            assert_eq!(super::keep_joined_words(raw, cleaned), want, "{raw}");
        }
    }

    #[test]
    fn no_rule_leaves_half_a_pair_of_quotes() {
        for (raw, cleaned, want) in [
            (
                "name it user_id field",
                "Name it \"user ID field\".",
                "Name it user_id field.",
            ),
            (
                "name it user_id",
                "Name it \"user ID\".",
                "Name it \"user_id\".",
            ),
            (
                "the word slop is in it",
                "The word \"slop\" is in it.",
                "The word \"slop\" is in it.",
            ),
            (
                "Keep \"name\" and the user_id field.",
                "Keep \"name\" and the \"user ID field\".",
                "Keep \"name\" and the user_id field.",
            ),
            (
                "The 12\" pipe and the user_id field.",
                "The 12\" pipe and the \"user ID field\".",
                "The 12\" pipe and the user_id field.",
            ),
            (
                "a .5\" bit and the user_id field",
                "A 0.5\" bit and the \"user ID field\".",
                "A 0.5\" bit and the user_id field.",
            ),
            (
                "a ,5\" bit and the user_id field",
                "A 0,5\" bit and the \"user ID field\".",
                "A 0,5\" bit and the user_id field.",
            ),
            ("say \"red now", "Say \"red now.", "Say \"red now."),
            // Feet and inches written closer together are the same measure.
            (
                "The shelf is 5' 10\" wide.",
                "The shelf is 5'10\" wide.",
                "The shelf is 5'10\" wide.",
            ),
            (
                "a board 2' 6.5\" long and the user_id field",
                "A board 2'6.5\" long and the \"user ID field\".",
                "A board 2'6.5\" long and the user_id field.",
            ),
            // A number written another way before the mark is the same measure.
            (
                "The board is 0.5\" thick.",
                "The board is 1/2\" thick.",
                "The board is 1/2\" thick.",
            ),
            (
                "a 0.25\" gap and the user_id field",
                "A \u{bc}\" gap and the \"user ID field\".",
                "A \u{bc}\" gap and the user_id field.",
            ),
            // Two measures written apart keep both marks.
            (
                "I need a 4\"x6\" frame for this photo.",
                "I need a 4\" x 6\" frame for this photo.",
                "I need a 4\" x 6\" frame for this photo.",
            ),
            (
                "a 4x6\" frame and the user_id field",
                "A 4\" x 6\" frame and the \"user ID field\".",
                "A 4\" x 6\" frame and the user_id field.",
            ),
            // A mark on a number the speaker said without one goes.
            (
                "a 12\" pipe and 5 of the user_id fields",
                "A 12\" pipe and 5\" of the user_id fields.",
                "A 12\" pipe and 5 of the user_id fields.",
            ),
        ] {
            let kept = names(raw, &guard(raw, cleaned));
            let joined = super::keep_joined_words(raw, &kept);
            assert_eq!(
                super::drop_half_quotes(raw, cleaned, &joined),
                want,
                "{raw}"
            );
        }
    }
}
