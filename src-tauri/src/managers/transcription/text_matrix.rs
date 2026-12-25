//! Text matrix: a corpus of transcripts pushed through the real post-process
//! pipeline under a pairwise set of settings, with golden outputs and
//! invariants. It runs the same function dictation uses after the speech model.
//!
//! Fixtures: `tests/fixtures/text_matrix/` (`corpus.txt`, `dictionaries.json`,
//! `golden.txt`, `known_violations.txt`). `GW_WRITE_FIXTURES=1` re-records the
//! goldens and the known-violation list.
//!
//! `known_violations.txt` holds invariant failures the pipeline has today, one
//! `invariant|input` per line. The test fails on a new violation and on a stale
//! entry, so the list only shrinks when someone fixes the pipeline.

use super::postprocess::post_process_transcription_text;
use crate::audio_toolkit::{ChangeKind, OutputLanguageEvidence, WordChange, WordConfidence};
use crate::settings::{get_default_settings, AppSettings, CloseMatchMode, WordPriority};
use crate::text_matrix_fixtures::{
    check_golden, corpus, dictionaries, fixture_dir, writing, DictFixture, Line,
};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Once;

#[derive(Clone, Copy, Debug)]
enum Lang {
    /// The model reported English and the user picked English.
    En,
    /// No evidence, language on auto.
    Unknown,
    /// No evidence, but the user picked French.
    UnknownPicked,
    /// The model reported German and the user picked German.
    De,
}

impl Lang {
    const ALL: [Lang; 4] = [Lang::En, Lang::Unknown, Lang::UnknownPicked, Lang::De];

    fn evidence(self) -> OutputLanguageEvidence {
        match self {
            Lang::En => OutputLanguageEvidence::ModelDetected("en".into()),
            Lang::Unknown | Lang::UnknownPicked => OutputLanguageEvidence::Unknown,
            Lang::De => OutputLanguageEvidence::ModelDetected("de".into()),
        }
    }

    fn selected(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Unknown => "auto",
            Lang::UnknownPicked => "fr",
            Lang::De => "de",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Unknown => "unknown",
            Lang::UnknownPicked => "unknown-picked-fr",
            Lang::De => "de",
        }
    }
}

const MODES: [CloseMatchMode; 3] = [
    CloseMatchMode::Off,
    CloseMatchMode::WhenUnsure,
    CloseMatchMode::Always,
];
const THRESHOLDS: [f64; 3] = [0.10, 0.18, 0.30];

#[derive(Clone, Debug)]
struct Config {
    spoken: bool,
    filler: bool,
    mode: CloseMatchMode,
    threshold: f64,
    lang: Lang,
    /// Per-word confidences present (mixed sure and unsure) or absent.
    confidences: bool,
    /// The speech model was handed the dictionary.
    prompted: bool,
    numbers: bool,
    dict: usize,
}

impl Config {
    fn describe(&self, dicts: &[DictFixture]) -> String {
        format!(
            "spoken={} filler={} close={:?} threshold={} lang={} confidence={} prompted={} numbers={} dict={}",
            self.spoken,
            self.filler,
            self.mode,
            self.threshold,
            self.lang.name(),
            self.confidences,
            self.prompted,
            self.numbers,
            dicts[self.dict].name
        )
    }

    fn settings(&self, dicts: &[DictFixture]) -> AppSettings {
        let mut s = get_default_settings();
        dicts[self.dict].apply(&mut s);
        s.spoken_punctuation = self.spoken;
        s.filler_word_removal_enabled = self.filler;
        s.close_match_mode = self.mode;
        s.word_correction_threshold = self.threshold;
        s.selected_language = self.lang.selected().to_string();
        s.number_format.enabled = self.numbers;
        // Quote cues come from a process-wide table other tests may touch.
        s.learn_from_edits = false;
        s
    }
}

/// A greedy pairwise cover: every pair of values from two different axes
/// shares a row. Deterministic.
fn pairwise(sizes: &[usize]) -> Vec<Vec<usize>> {
    let n = sizes.len();
    let mut uncovered: BTreeSet<(usize, usize, usize, usize)> = BTreeSet::new();
    for a in 0..n {
        for b in a + 1..n {
            for va in 0..sizes[a] {
                for vb in 0..sizes[b] {
                    uncovered.insert((a, va, b, vb));
                }
            }
        }
    }
    let mut rows = Vec::new();
    while let Some(&(a, va, b, vb)) = uncovered.iter().next() {
        let mut row = vec![usize::MAX; n];
        row[a] = va;
        row[b] = vb;
        for axis in 0..n {
            if row[axis] != usize::MAX {
                continue;
            }
            let gain = |v: usize| -> usize {
                (0..n)
                    .filter(|&o| o != axis && row[o] != usize::MAX)
                    .filter(|&o| {
                        let key = if o < axis {
                            (o, row[o], axis, v)
                        } else {
                            (axis, v, o, row[o])
                        };
                        uncovered.contains(&key)
                    })
                    .count()
            };
            row[axis] = (0..sizes[axis])
                .max_by_key(|&v| (gain(v), usize::MAX - v))
                .unwrap_or(0);
        }
        for x in 0..n {
            for y in x + 1..n {
                uncovered.remove(&(x, row[x], y, row[y]));
            }
        }
        rows.push(row);
    }
    rows
}

fn configs(dicts: &[DictFixture]) -> Vec<Config> {
    // Axes: spoken, filler, mode, threshold, lang, confidences, prompted, numbers, dict.
    let sizes = [
        2,
        2,
        MODES.len(),
        THRESHOLDS.len(),
        Lang::ALL.len(),
        2,
        2,
        2,
        dicts.len(),
    ];
    let make = |r: &[usize]| Config {
        spoken: r[0] == 0,
        filler: r[1] == 0,
        mode: MODES[r[2]],
        threshold: THRESHOLDS[r[3]],
        lang: Lang::ALL[r[4]],
        confidences: r[5] == 1,
        prompted: r[6] == 1,
        numbers: r[7] == 0,
        dict: r[8],
    };
    let mut out: Vec<Config> = pairwise(&sizes).iter().map(|r| make(r)).collect();
    // One production-like row per dictionary: defaults, English, confidences in.
    for dict in 0..dicts.len() {
        out.push(Config {
            spoken: true,
            filler: true,
            mode: CloseMatchMode::WhenUnsure,
            threshold: 0.18,
            lang: Lang::En,
            confidences: true,
            prompted: true,
            numbers: true,
            dict,
        });
    }
    out
}

/// A stable pseudo-random confidence per word: about a third are unsure.
fn confidences_for(text: &str) -> Vec<WordConfidence> {
    text.split_whitespace()
        .map(|w| {
            let key: String = w
                .chars()
                .filter(|c| c.is_alphanumeric())
                .flat_map(char::to_lowercase)
                .collect();
            let mut h: u32 = 2_166_136_261;
            for b in key.bytes() {
                h = (h ^ u32::from(b)).wrapping_mul(16_777_619);
            }
            WordConfidence {
                key,
                p: if h.is_multiple_of(3) { 0.5 } else { 0.99 },
            }
        })
        .collect()
}

thread_local! {
    static PANICS: Cell<usize> = const { Cell::new(0) };
    static QUIET: Cell<bool> = const { Cell::new(false) };
}

/// The pipeline fails open: a panic inside it returns the raw text. Count
/// panics on this thread so the matrix can tell that apart from a clean run.
fn count_panics_on_this_thread() {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            PANICS.with(|p| p.set(p.get() + 1));
            if !QUIET.with(Cell::get) {
                previous(info);
            }
        }));
    });
}

struct Run {
    text: String,
    changes: Vec<WordChange>,
    panicked: bool,
}

fn run(raw: &str, config: &Config, settings: &AppSettings) -> Run {
    let conf = if config.confidences {
        confidences_for(raw)
    } else {
        Vec::new()
    };
    let supported = ["en".to_string(), "de".to_string(), "fr".to_string()];
    let before = PANICS.with(Cell::get);
    let done = post_process_transcription_text(
        raw.to_string(),
        settings,
        config.prompted,
        &conf,
        &config.lang.evidence(),
        &supported,
    );
    Run {
        text: done.text,
        changes: done.word_changes,
        panicked: PANICS.with(Cell::get) > before,
    }
}

fn key(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Whether `phrase` is in `text` as whole words, ignoring case and any
/// punctuation around the phrase.
fn has_phrase(text: &str, phrase: &str) -> bool {
    let clean = |s: &str| -> String {
        s.chars()
            .map(|c| if c.is_alphanumeric() { c } else { ' ' })
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };
    let (t, p) = (clean(text), clean(phrase));
    !p.is_empty() && format!(" {t} ").contains(&format!(" {p} "))
}

/// Whole-word, case-exact occurrences of `word` in `text`.
fn count_exact(text: &str, word: &str) -> usize {
    let chars: Vec<char> = text.chars().collect();
    let w: Vec<char> = word.chars().collect();
    let mut n = 0;
    let mut i = 0;
    while i + w.len() <= chars.len() {
        if chars[i..i + w.len()] == w[..] {
            let before_ok = i == 0 || !chars[i - 1].is_alphanumeric();
            let after_ok = i + w.len() == chars.len() || !chars[i + w.len()].is_alphanumeric();
            if before_ok && after_ok {
                n += 1;
                i += w.len();
                continue;
            }
        }
        i += 1;
    }
    n
}

fn space_before_punctuation(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    chars.windows(2).any(|p| {
        p[0] == ' '
            && matches!(
                p[1],
                ',' | '.'
                    | ';'
                    | ':'
                    | '!'
                    | '?'
                    | '\u{3001}'
                    | '\u{3002}'
                    | '\u{FF01}'
                    | '\u{FF1F}'
            )
    })
}

fn is_blocked(settings: &AppSettings, from: &str, to: &str) -> bool {
    settings
        .blocked_swaps
        .iter()
        .any(|b| key(&b.heard) == key(from) && key(&b.word) == key(to))
}

/// A cycle in the settled dictionary: heard phrase -> word -> ... -> heard.
fn alias_cycle(settings: &AppSettings) -> Option<String> {
    let flat = key;
    let mut edges: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for alias in settings.effective_dictionary().aliases {
        for heard in &alias.heard {
            edges
                .entry(flat(heard))
                .or_default()
                .insert(flat(&alias.word));
        }
    }
    for start in edges.keys() {
        let mut seen = BTreeSet::new();
        let mut stack = vec![start.clone()];
        while let Some(node) = stack.pop() {
            for next in edges.get(&node).into_iter().flatten() {
                if next == start {
                    return Some(format!("{start} leads back to itself"));
                }
                if seen.insert(next.clone()) {
                    stack.push(next.clone());
                }
            }
        }
    }
    None
}

/// Every invariant for one run. Returns the names of those that failed.
fn invariants(
    line: &Line,
    config: &Config,
    settings: &AppSettings,
    got: &Run,
) -> Vec<&'static str> {
    let mut bad = Vec::new();
    let (input, out) = (&line.text, &got.text);
    let effective = settings.effective_dictionary();

    if got.panicked {
        bad.push("no_panic");
    }
    if out.contains("  ") {
        bad.push("no_double_space");
    }
    if line.category != "rawspace" && space_before_punctuation(out) {
        bad.push("no_space_before_punctuation");
    }

    // A run that changed nothing is trivially stable. Foreign text read under
    // another picked language is exempt: that language's number rules read
    // words like "Cent" as numbers, and each pass changes what the next sees.
    let wrong_language =
        line.category == "nonenglish" && matches!(config.lang, Lang::UnknownPicked);
    if out != input && !wrong_language && run(out, config, settings).text != *out {
        bad.push("idempotent");
    }

    // A High word is never respelled, recased or deleted outright. Adjacent
    // exact copies may collapse to one ("Kubernetes Kubernetes"), so only the
    // presence of one copy is required, not the count.
    for word in settings.protected_words() {
        let (in_exact, out_exact) = (count_exact(input, &word), count_exact(out, &word));
        let (lower_in, lower_out) = (input.to_lowercase(), out.to_lowercase());
        let lower = word.to_lowercase();
        let in_clean = count_exact(&lower_in, &lower) == in_exact;
        if in_exact > 0 && out_exact == 0 {
            bad.push("high_word_untouched");
            break;
        }
        if in_clean && count_exact(&lower_out, &lower) != out_exact {
            bad.push("high_word_untouched");
            break;
        }
    }

    let low: Vec<String> = settings
        .custom_words
        .iter()
        .filter(|w| settings.priority_of(w) == WordPriority::Low)
        .cloned()
        .collect();
    if got.changes.iter().any(|c| {
        matches!(
            c.kind,
            ChangeKind::CloseMatch | ChangeKind::Spelling | ChangeKind::Name
        ) && low.iter().any(|w| key(w) == key(&c.to))
            && !effective.words.iter().any(|w| key(w) == key(&c.to))
    }) {
        bad.push("low_word_not_close_matched");
    }

    if got
        .changes
        .iter()
        .any(|c| is_blocked(settings, &c.from, &c.to))
        || settings.blocked_swaps.iter().any(|b| {
            has_phrase(input, &b.heard) && !has_phrase(input, &b.word) && has_phrase(out, &b.word)
        })
    {
        bad.push("blocked_swap_not_made");
    }

    if line.category == "stable" && (out != input || !got.changes.is_empty()) {
        bad.push("unmatched_text_identical");
    }
    // Each change names a phrase that was there and a result that is there.
    let mut seen = key(input);
    let mut real = true;
    for (i, change) in got.changes.iter().enumerate() {
        let later_from = got.changes[i + 1..]
            .iter()
            .any(|c| key(&c.from) == key(&change.to));
        let from_ok = has_phrase(input, &change.from) || has_phrase(&seen, &change.from);
        let to_ok = has_phrase(out, &change.to) || later_from || out.is_empty();
        if change.from.trim().is_empty()
            || change.to.trim().is_empty()
            || change.from == change.to
            || !from_ok
            || !to_ok
        {
            real = false;
        }
        seen.push(' ');
        seen.push_str(&key(&change.to));
    }
    if !real {
        bad.push("word_change_is_a_real_edit");
    }
    bad
}

/// Debug-quotes `text` for the golden file.
fn esc(text: &str) -> String {
    format!("{text:?}")
}

fn render_changes(changes: &[WordChange]) -> String {
    if changes.is_empty() {
        return String::new();
    }
    let parts: Vec<String> = changes
        .iter()
        .map(|c| {
            format!(
                "{}:{}>{}",
                match c.kind {
                    ChangeKind::Alias => "alias",
                    ChangeKind::CloseMatch => "close",
                    ChangeKind::Spelling => "spelling",
                    ChangeKind::Name => "name",
                    ChangeKind::Split => "split",
                    ChangeKind::Learned => "learned",
                },
                esc(&c.from),
                esc(&c.to)
            )
        })
        .collect();
    format!(" +[{}]", parts.join(" "))
}

fn ids(set: &[usize], total: usize) -> String {
    if set.len() == total {
        "all".into()
    } else {
        set.iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(",")
    }
}

#[test]
fn text_matrix_goldens_and_invariants() {
    count_panics_on_this_thread();
    let started = std::time::Instant::now();
    let dicts = dictionaries();
    let corpus = corpus();
    let configs = configs(&dicts);
    let all_settings: Vec<AppSettings> = configs.iter().map(|c| c.settings(&dicts)).collect();

    for settings in &all_settings {
        assert_eq!(alias_cycle(settings), None, "the settled dictionary loops");
    }

    let mut golden = String::new();
    golden.push_str("# Text matrix goldens. Re-record with GW_WRITE_FIXTURES=1.\n");
    golden.push_str(&format!(
        "# {} inputs x {} configs = {} runs\n#\n",
        corpus.len(),
        configs.len(),
        corpus.len() * configs.len()
    ));
    for (i, c) in configs.iter().enumerate() {
        golden.push_str(&format!("# config {i}: {}\n", c.describe(&dicts)));
    }
    golden.push('\n');

    // One worker per core, each taking every n-th input.
    type Outcomes = BTreeMap<String, Vec<usize>>;
    type WorkerRow = (usize, Outcomes, Vec<(String, usize)>);
    let workers = std::thread::available_parallelism()
        .map_or(4, usize::from)
        .min(8);
    let mut per_line: Vec<Option<Outcomes>> = vec![None; corpus.len()];
    // invariant|input -> the configs it failed in
    let mut violations: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|w| {
                let (corpus, configs, all_settings) = (&corpus, &configs, &all_settings);
                scope.spawn(move || {
                    QUIET.with(|q| q.set(true));
                    let mut mine: Vec<WorkerRow> = Vec::new();
                    for (n, line) in corpus.iter().enumerate().skip(w).step_by(workers) {
                        let mut outcomes: Outcomes = BTreeMap::new();
                        let mut failed = Vec::new();
                        for (ci, config) in configs.iter().enumerate() {
                            let settings = &all_settings[ci];
                            let got = run(&line.text, config, settings);
                            for name in invariants(line, config, settings, &got) {
                                failed.push((format!("{name}|{}", esc(&line.text)), ci));
                            }
                            outcomes
                                .entry(format!(
                                    "{}{}",
                                    esc(&got.text),
                                    render_changes(&got.changes)
                                ))
                                .or_default()
                                .push(ci);
                        }
                        mine.push((n, outcomes, failed));
                    }
                    mine
                })
            })
            .collect();
        for handle in handles {
            for (n, outcomes, failed) in handle.join().expect("matrix worker") {
                per_line[n] = Some(outcomes);
                for (key, ci) in failed {
                    violations.entry(key).or_default().push(ci);
                }
            }
        }
    });
    for (n, line) in corpus.iter().enumerate() {
        let outcomes = per_line[n].take().expect("every line ran");
        golden.push_str(&format!("== {n} [{}] {}\n", line.category, esc(&line.text)));
        let mut rows: Vec<_> = outcomes.into_iter().collect();
        rows.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then(a.0.cmp(&b.0)));
        let many = rows.len() > 1;
        for (i, (outcome, set)) in rows.into_iter().enumerate() {
            // The commonest outcome is the default; the rest name their configs.
            let who = if i == 0 && many {
                "otherwise".to_string()
            } else {
                ids(&set, configs.len())
            };
            golden.push_str(&format!("  {outcome}  {{{who}}}\n"));
        }
    }
    check_golden("golden.txt", &golden);

    // Known violations: today's pipeline bugs, kept visible and not allowed to grow.
    let live: BTreeSet<String> = violations.keys().cloned().collect();
    let known_path = fixture_dir().join("known_violations.txt");
    if writing() {
        let mut body = String::from(
            "# Invariant failures the pipeline has today, as invariant|input.\n# The text matrix fails on a new one and on one that no longer reproduces.\n",
        );
        for v in &live {
            body.push_str(v);
            body.push('\n');
        }
        std::fs::write(&known_path, body).expect("write known violations");
    } else {
        let text = std::fs::read_to_string(&known_path).unwrap_or_default();
        let known: BTreeSet<String> = text
            .lines()
            .filter(|l| !l.starts_with('#') && !l.is_empty())
            .map(String::from)
            .collect();
        let new: Vec<String> = live
            .difference(&known)
            .map(|v| format!("{v}  (configs {:?})", violations[v]))
            .collect();
        let stale: Vec<&String> = known.difference(&live).collect();
        assert!(
            new.is_empty() && stale.is_empty(),
            "invariant failures changed.\nnew:\n{}\nno longer failing (remove from known_violations.txt):\n{}",
            new.join("\n"),
            stale.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\n")
        );
    }
    eprintln!(
        "text matrix: {} inputs x {} configs = {} runs in {:?}",
        corpus.len(),
        configs.len(),
        corpus.len() * configs.len(),
        started.elapsed()
    );
}

#[test]
fn pairwise_covers_every_pair() {
    let sizes = [2, 3, 4, 2];
    let rows = pairwise(&sizes);
    for a in 0..sizes.len() {
        for b in a + 1..sizes.len() {
            for va in 0..sizes[a] {
                for vb in 0..sizes[b] {
                    assert!(rows.iter().any(|r| r[a] == va && r[b] == vb));
                }
            }
        }
    }
    assert!(rows.len() < 2 * 3 * 4 * 2);
}
