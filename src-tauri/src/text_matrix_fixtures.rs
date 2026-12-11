//! Shared plumbing for the text matrix and the Ghost Edit prompt snapshots:
//! the synthetic dictionaries, the transcript corpus and the golden files.
//! Everything lives in `tests/fixtures/text_matrix/`. Set `GW_WRITE_FIXTURES=1`
//! to re-record goldens, so a behaviour change shows up as a reviewable diff.

use crate::settings::{AppSettings, BlockedSwap, DictionaryFolder, WordAlias, WordMeta};
use serde::Deserialize;
use std::path::PathBuf;

pub(crate) fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("text_matrix")
}

/// One synthetic dictionary: the settings fields that hold it.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct DictFixture {
    pub name: String,
    #[serde(default)]
    pub custom_words: Vec<String>,
    #[serde(default)]
    pub word_aliases: Vec<WordAlias>,
    #[serde(default)]
    pub dictionary_meta: Vec<WordMeta>,
    #[serde(default)]
    pub dictionary_folders: Vec<DictionaryFolder>,
    #[serde(default)]
    pub blocked_swaps: Vec<BlockedSwap>,
}

impl DictFixture {
    pub(crate) fn apply(&self, settings: &mut AppSettings) {
        settings.custom_words = self.custom_words.clone();
        settings.word_aliases = self.word_aliases.clone();
        settings.dictionary_meta = self.dictionary_meta.clone();
        settings.dictionary_folders = self.dictionary_folders.clone();
        settings.blocked_swaps = self.blocked_swaps.clone();
    }
}

pub(crate) fn dictionaries() -> Vec<DictFixture> {
    let path = fixture_dir().join("dictionaries.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("missing {}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("bad {}: {e}", path.display()))
}

#[derive(Clone, Debug)]
pub(crate) struct Line {
    pub category: String,
    pub text: String,
}

/// Reads `category|text` lines. `\n`, `\t` and `\u{XXXX}` are escapes, so the
/// file itself holds no raw control characters or dashes.
pub(crate) fn corpus() -> Vec<Line> {
    let path = fixture_dir().join("corpus.txt");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("missing {}: {e}", path.display()));
    text.lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .map(|l| {
            let (category, text) = l.split_once('|').expect("corpus line needs a |");
            Line {
                category: category.to_string(),
                text: unescape(text),
            }
        })
        .collect()
}

fn unescape(raw: &str) -> String {
    let mut out = String::new();
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('u') => {
                let hex: String = if chars.peek() == Some(&'{') {
                    chars.next();
                    chars.by_ref().take_while(|c| *c != '}').collect()
                } else {
                    chars.by_ref().take(4).collect()
                };
                let code = u32::from_str_radix(&hex, 16).expect("bad \\u escape");
                out.push(char::from_u32(code).expect("bad code point"));
            }
            other => panic!("unknown escape \\{other:?} in the corpus"),
        }
    }
    out
}

pub(crate) fn writing() -> bool {
    std::env::var_os("GW_WRITE_FIXTURES").is_some()
}

/// For a file of cases that each start with a "== " line: every case whose
/// lines changed, was added or was removed, matched by that line, so one
/// changed case does not shift every line after it. Empty for other files or
/// when only the order differs.
fn case_report(expected: &str, rendered: &str) -> String {
    fn cases(text: &str) -> Vec<(&str, Vec<&str>)> {
        let mut out: Vec<(&str, Vec<&str>)> = Vec::new();
        for line in text.lines() {
            if line.starts_with("== ") {
                out.push((line, Vec::new()));
            } else if let Some(case) = out.last_mut() {
                case.1.push(line);
            }
        }
        out
    }
    let (golden, live) = (cases(expected), cases(rendered));
    let live_by: std::collections::HashMap<&str, &Vec<&str>> =
        live.iter().map(|(head, body)| (*head, body)).collect();
    let golden_heads: std::collections::HashSet<&str> =
        golden.iter().map(|(head, _)| *head).collect();
    let mut report = String::new();
    let mut shown = 0;
    for (head, body) in &golden {
        if shown == 40 {
            break;
        }
        match live_by.get(head) {
            Some(now) if *now == body => {}
            Some(now) => {
                report.push_str(&format!(
                    "{head}\n  golden:\n    {}\n  live:\n    {}\n",
                    body.join("\n    "),
                    now.join("\n    ")
                ));
                shown += 1;
            }
            None => {
                report.push_str(&format!("{head}\n  only in the golden\n"));
                shown += 1;
            }
        }
    }
    for (head, _) in &live {
        if shown < 40 && !golden_heads.contains(head) {
            report.push_str(&format!("{head}\n  only in the live output\n"));
            shown += 1;
        }
    }
    report
}

/// Compares `rendered` with the stored file, or rewrites it when
/// `GW_WRITE_FIXTURES` is set. A mismatch panics with the first differing lines.
pub(crate) fn check_golden(name: &str, rendered: &str) {
    let path = fixture_dir().join(name);
    if writing() {
        std::fs::create_dir_all(path.parent().expect("has a parent")).expect("create dir");
        std::fs::write(&path, rendered).expect("write golden");
        return;
    }
    let expected = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "missing golden {}: {e}. Run with GW_WRITE_FIXTURES=1 to record it.",
            path.display()
        )
    });
    if expected == rendered {
        return;
    }
    let mut report = case_report(&expected, rendered);
    let mut shown = 0;
    let (a, b): (Vec<&str>, Vec<&str>) = (expected.lines().collect(), rendered.lines().collect());
    for i in 0..a.len().max(b.len()) {
        if !report.is_empty() {
            break;
        }
        let (x, y) = (a.get(i).copied(), b.get(i).copied());
        if x != y {
            report.push_str(&format!(
                "line {}:\n  golden: {}\n  live:   {}\n",
                i + 1,
                x.unwrap_or("<none>"),
                y.unwrap_or("<none>")
            ));
            shown += 1;
            if shown == 8 {
                break;
            }
        }
    }
    panic!(
        "golden {name} differs from the live output (review, then GW_WRITE_FIXTURES=1 to accept):\n{report}"
    );
}
