//! Calibration harness for the dictionary pipeline (aliases, then the
//! close-match pass gated on the model's per-word confidence).
//!
//! Runs every clip in a directory through the engine the way dictation does and
//! prints, per clip, the reference, the raw model text, the final text, and
//! every word the dictionary changed with its kind and the model's confidence
//! `p`. Totals: correct fixes (the `to` is in the reference), wrong swaps (it is
//! not), missed terms (a dictionary term in the reference that the final text
//! lacks), injected terms (dictionary words in the final text, not in the
//! reference), and hint damage (dictionary words present in the vocabulary-on
//! raw text but not in the vocabulary-off raw text, absent from the reference).
//!
//! Each clip is run twice (vocabulary on and off) and every configuration is
//! evaluated from those two raw outputs, so a sweep costs two model runs per
//! clip. Word-level confidence is always requested when the model offers it.
//!
//! ```text
//! GW_EVAL_MODEL=/path/to/model.gguf GW_EVAL_DIR=/path/to/clips \
//! [GW_EVAL_MODE=off|when_unsure|always]   # default when_unsure
//! [GW_EVAL_VOCAB=on|off]                  # custom words sent to the model; default on
//! [GW_EVAL_UNSURE_P=0.5]                  # example-only override of UNSURE_P
//! [GW_EVAL_THRESHOLD=0.18]                # fuzzy match threshold
//! [GW_EVAL_ALIASES=file.json]             # [{"word": "...", "heard": ["..."]}]
//! [GW_EVAL_SWEEP=1]                       # compact table over every configuration
//! [GW_EVAL_QUIET=1]                       # no per-clip output
//! [GW_EVAL_JSON=out.jsonl]                # dump every configuration as JSON lines and exit
//! [GW_EVAL_NUMBERS=1]                     # write numbers as digits (default number settings, English)
//! cargo run --example dictionary_eval
//! ```
//!
//! `GW_EVAL_DIR` holds `name.wav` (16-bit PCM, 16 kHz mono) with a same-name
//! `name.txt` reference, an optional `words.txt` (one custom word per line; a `name.words.txt` overrides it for that clip)  and
//! an optional `aliases.json` (used when `GW_EVAL_ALIASES` is unset).

use ghostwriter_lib::audio_toolkit::{
    align_confidences, apply_custom_words, apply_word_aliases, format_numbers,
    normalize_transcription_output, read_wav_samples, word_confidences, ChangeKind, NumberFormat,
    WordChange, WordConfidence, UNSURE_P,
};
use std::path::{Path, PathBuf};
use transcribe_cpp::{Feature, Model, RunOptions, TimestampKind};

fn kind_name(kind: ChangeKind) -> &'static str {
    match kind {
        ChangeKind::Alias => "alias",
        ChangeKind::CloseMatch => "close",
        ChangeKind::Spelling => "spelling",
        ChangeKind::Name => "name",
        ChangeKind::Split => "split",
        ChangeKind::Learned => "learned",
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    Off,
    WhenUnsure,
    Always,
}

/// Lowercase letters and digits of each whitespace-separated word.
fn keys(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|w| {
            w.chars()
                .filter(|c| c.is_alphanumeric())
                .flat_map(|c| c.to_lowercase())
                .collect::<String>()
        })
        .filter(|k| !k.is_empty())
        .collect()
}

/// Whether `phrase` appears in `reference` as whole words, ignoring case.
fn in_reference(reference: &str, phrase: &str) -> bool {
    let reference = keys(reference);
    let phrase = keys(phrase);
    !phrase.is_empty()
        && reference
            .windows(phrase.len())
            .any(|w| w == phrase.as_slice())
}

/// One model run: the text and the confidence of each word.
#[derive(Clone)]
struct Raw {
    text: String,
    conf: Vec<WordConfidence>,
}

struct Clip {
    name: String,
    reference: String,
    /// Custom words for this clip (`<clip>.words.txt`, else `words.txt`).
    words: Vec<String>,
    on: Raw,
    off: Raw,
}

#[derive(Clone, Copy)]
struct Config {
    mode: Mode,
    vocab: bool,
    unsure_p: f32,
}

#[derive(Default, Clone)]
struct Totals {
    close_ok: usize,
    close_bad: usize,
    alias_ok: usize,
    alias_bad: usize,
    missed: usize,
    terms: usize,
    injected: usize,
}

struct Outcome {
    final_text: String,
    changes: Vec<(WordChange, Option<f32>, bool)>,
    missed: Vec<String>,
    injected: Vec<String>,
}

/// Mirrors `unsure_word_flags` with the threshold passed in.
fn flags_at(text: &str, conf: &[WordConfidence], prompted: bool, unsure_p: f32) -> Vec<bool> {
    let words: Vec<&str> = text.split_whitespace().collect();
    align_confidences(&words, conf)
        .into_iter()
        .map(|p| match p {
            Some(p) => p < unsure_p,
            None => !prompted,
        })
        .collect()
}

struct Dict<A> {
    words: Vec<String>,
    aliases: Vec<A>,
    /// Every dictionary spelling (custom words and alias words).
    terms: Vec<String>,
    threshold: f64,
    prompted: bool,
}

fn evaluate<A>(
    clip: &Clip,
    cfg: Config,
    dict: &Dict<A>,
    alias_fn: &dyn Fn(&str) -> (String, Vec<WordChange>),
) -> Outcome
where
    A: Clone,
{
    let (raw, prompted) = if cfg.vocab && dict.prompted {
        (&clip.on, true)
    } else {
        (&clip.off, false)
    };
    let (text, mut changes) = alias_fn(&raw.text);
    let (text, close) = match cfg.mode {
        Mode::Off => (text, Vec::new()),
        Mode::Always => apply_custom_words(&text, &dict.words, dict.threshold, None, &[]),
        Mode::WhenUnsure => {
            let flags = flags_at(&text, &raw.conf, prompted, cfg.unsure_p);
            if flags.iter().any(|&f| f) {
                apply_custom_words(&text, &dict.words, dict.threshold, Some(&flags), &[])
            } else {
                (text, Vec::new())
            }
        }
    };
    changes.extend(close);
    let text = if std::env::var_os("GW_EVAL_NUMBERS").is_some() {
        format_numbers(&text, "en", &NumberFormat::default())
    } else {
        text
    };
    let final_text = normalize_transcription_output(&text, Some("en"));
    // Confidence of the word a change replaced, looked up in the raw text.
    let raw_words: Vec<&str> = raw.text.split_whitespace().collect();
    let known = align_confidences(&raw_words, &raw.conf);
    let raw_keys = keys(&raw.text);
    let changes = changes
        .into_iter()
        .map(|c| {
            let first = keys(&c.from).into_iter().next().unwrap_or_default();
            let p = raw_keys
                .iter()
                .position(|k| *k == first)
                .and_then(|i| known.get(i).copied().flatten());
            let good = in_reference(&clip.reference, &c.to);
            (c, p, good)
        })
        .collect();
    let missed = dict
        .terms
        .iter()
        .filter(|t| in_reference(&clip.reference, t) && !in_reference(&final_text, t))
        .cloned()
        .collect();
    let injected = dict
        .terms
        .iter()
        .filter(|t| in_reference(&final_text, t) && !in_reference(&clip.reference, t))
        .cloned()
        .collect();
    Outcome {
        final_text,
        changes,
        missed,
        injected,
    }
}

fn tally(t: &mut Totals, dict_terms: &[String], clip: &Clip, o: &Outcome) {
    for (c, _, good) in &o.changes {
        match (c.kind, good) {
            (ChangeKind::Alias, true) => t.alias_ok += 1,
            (ChangeKind::Alias, false) => t.alias_bad += 1,
            (_, true) => t.close_ok += 1,
            (_, false) => t.close_bad += 1,
        }
    }
    t.missed += o.missed.len();
    t.injected += o.injected.len();
    t.terms += dict_terms
        .iter()
        .filter(|term| in_reference(&clip.reference, term))
        .count();
}

/// Dictionary words the vocabulary-on raw text has and the off text lacks,
/// that are not in the reference.
fn hint_damage(clip: &Clip, terms: &[String]) -> Vec<String> {
    terms
        .iter()
        .filter(|t| {
            in_reference(&clip.on.text, t)
                && !in_reference(&clip.off.text, t)
                && !in_reference(&clip.reference, t)
        })
        .cloned()
        .collect()
}

/// JSON-lines dump for external scoring (`GW_EVAL_JSON=out.jsonl`): one `clip`
/// record per clip (reference, its words, both raw texts with per-word p), then
/// one `result` record per clip and configuration (mode off|when_unsure|always,
/// vocabulary on|off, unsure_p over 0.8/0.85/0.9/0.95), each with the final text
/// and every change. Uses each clip's own word list.
fn write_json(
    path: &str,
    clips: &[Clip],
    alias_fn: &dyn Fn(&str) -> (String, Vec<WordChange>),
    threshold: f64,
    supports_vocab: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    use std::io::Write;
    let mut out = std::io::BufWriter::new(std::fs::File::create(path)?);
    let per_word = |r: &Raw| -> serde_json::Value {
        let ws: Vec<&str> = r.text.split_whitespace().collect();
        let ps = align_confidences(&ws, &r.conf);
        serde_json::json!(ws
            .iter()
            .zip(ps)
            .map(|(w, p)| (w.to_string(), p))
            .collect::<Vec<_>>())
    };
    let mut cfgs: Vec<(&str, bool, f32)> = Vec::new();
    for v in [true, false] {
        cfgs.push(("off", v, 0.9));
        cfgs.push(("always", v, 0.9));
        for p in [0.8f32, 0.85, 0.9, 0.95] {
            cfgs.push(("when_unsure", v, p));
        }
    }
    for clip in clips {
        let prompted = supports_vocab && !clip.words.is_empty();
        writeln!(
            out,
            "{}",
            serde_json::json!({
                "type": "clip", "clip": clip.name, "reference": clip.reference,
                "words": clip.words, "on": per_word(&clip.on), "off": per_word(&clip.off),
            })
        )?;
        let dict = Dict {
            words: clip.words.clone(),
            aliases: Vec::<()>::new(),
            terms: clip.words.clone(),
            threshold,
            prompted,
        };
        for (m, v, p) in &cfgs {
            let mode = match *m {
                "off" => Mode::Off,
                "always" => Mode::Always,
                _ => Mode::WhenUnsure,
            };
            let o = evaluate(
                clip,
                Config {
                    mode,
                    vocab: *v,
                    unsure_p: *p,
                },
                &dict,
                alias_fn,
            );
            let changes: Vec<serde_json::Value> = o
                .changes
                .iter()
                .map(|(c, p, good)| {
                    serde_json::json!({
                        "from": c.from, "to": c.to, "p": p, "good": good,
                        "kind": kind_name(c.kind),
                    })
                })
                .collect();
            writeln!(
                out,
                "{}",
                serde_json::json!({
                    "type": "result", "clip": clip.name, "mode": m, "vocab": v, "p": p,
                    "final": o.final_text, "changes": changes,
                })
            )?;
        }
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (Some(model_path), Some(dir)) = (
        std::env::var_os("GW_EVAL_MODEL"),
        std::env::var_os("GW_EVAL_DIR"),
    ) else {
        eprintln!("set GW_EVAL_MODEL (model path) and GW_EVAL_DIR (clips directory)");
        std::process::exit(2);
    };
    let dir = PathBuf::from(dir);
    let env = |k: &str| std::env::var(k).ok();
    let mode = match env("GW_EVAL_MODE").as_deref() {
        Some("off") => Mode::Off,
        Some("always") => Mode::Always,
        _ => Mode::WhenUnsure,
    };
    let vocab = env("GW_EVAL_VOCAB").as_deref() != Some("off");
    let unsure_p: f32 = env("GW_EVAL_UNSURE_P")
        .and_then(|t| t.parse().ok())
        .unwrap_or(UNSURE_P);
    let threshold: f64 = env("GW_EVAL_THRESHOLD")
        .and_then(|t| t.parse().ok())
        .unwrap_or(0.18);
    let sweep = env("GW_EVAL_SWEEP").is_some();
    let quiet = env("GW_EVAL_QUIET").is_some();
    let words: Vec<String> = std::fs::read_to_string(dir.join("words.txt"))
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect();
    let alias_path = env("GW_EVAL_ALIASES")
        .map(PathBuf::from)
        .unwrap_or_else(|| dir.join("aliases.json"));
    let alias_json = std::fs::read_to_string(&alias_path).unwrap_or_else(|_| "[]".into());
    // Keep the eval's behaviour: every alias replaces regardless of confidence.
    let mut alias_values: Vec<serde_json::Value> = serde_json::from_str(&alias_json)?;
    for a in &mut alias_values {
        if let Some(obj) = a.as_object_mut() {
            obj.insert("replace".into(), "always".into());
        }
    }
    let aliases: Vec<_> = serde_json::from_value(serde_json::Value::Array(alias_values.clone()))?;
    let mut terms = words.clone();
    for a in &alias_values {
        if let Some(w) = a.get("word").and_then(|w| w.as_str()) {
            if !terms.iter().any(|t| t.eq_ignore_ascii_case(w)) {
                terms.push(w.to_string());
            }
        }
    }

    let model = Model::load(Path::new(&model_path))?;
    let caps = model.capabilities()?;
    let supports_vocab = model.supports(Feature::Vocabulary);
    let prompted = supports_vocab && !words.is_empty();
    let timestamps = match caps.max_timestamp_kind {
        kind @ (TimestampKind::Token | TimestampKind::Word) if !caps.supports_streaming => kind,
        _ => TimestampKind::Auto,
    };
    let opts_on = RunOptions {
        timestamps,
        vocabulary: if prompted { words.clone() } else { Vec::new() },
        ..Default::default()
    };
    let opts_off = RunOptions {
        timestamps,
        ..Default::default()
    };
    println!(
        "model {} | vocabulary supported {} | streaming {} | timestamps {:?} | words {} | aliases {} | UNSURE_P const {}",
        model.arch(),
        supports_vocab,
        caps.supports_streaming,
        timestamps,
        words.len(),
        alias_values.len(),
        UNSURE_P
    );
    let mut session = model.session()?;

    let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "wav"))
        .collect();
    paths.sort();
    let mut clips = Vec::new();
    for path in &paths {
        let reference = std::fs::read_to_string(path.with_extension("txt")).unwrap_or_default();
        let pcm = read_wav_samples(path)?;
        let cw: Vec<String> = match std::fs::read_to_string(path.with_extension("words.txt")) {
            Ok(t) => t
                .lines()
                .map(str::trim)
                .filter(|w| !w.is_empty())
                .map(str::to_string)
                .collect(),
            Err(_) => words.clone(),
        };
        let clip_prompted = supports_vocab && !cw.is_empty();
        let opts_on = RunOptions {
            vocabulary: if clip_prompted {
                cw.clone()
            } else {
                Vec::new()
            },
            ..opts_on.clone()
        };
        let mut run = |o: &RunOptions| -> Result<Raw, Box<dyn std::error::Error>> {
            let t = session.run(&pcm, o)?;
            Ok(Raw {
                text: t.text.trim().to_string(),
                conf: word_confidences(&t.words, &t.tokens),
            })
        };
        let on = run(&opts_on)?;
        let off = if clip_prompted {
            run(&opts_off)?
        } else {
            on.clone()
        };
        clips.push(Clip {
            name: path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_string(),
            reference: reference.trim().to_string(),
            words: cw,
            on,
            off,
        });
    }

    let dict = Dict {
        words: words.clone(),
        aliases: aliases.clone(),
        terms: terms.clone(),
        threshold,
        prompted,
    };
    let alias_fn = |text: &str| apply_word_aliases(text, &dict.aliases, &[], None);

    if let Some(path) = env("GW_EVAL_JSON") {
        write_json(&path, &clips, &alias_fn, threshold, supports_vocab)?;
        return Ok(());
    }

    let damage: Vec<Vec<String>> = clips.iter().map(|c| hint_damage(c, &terms)).collect();
    let damage_total: usize = damage.iter().map(Vec::len).sum();
    let damaged_clips = damage.iter().filter(|d| !d.is_empty()).count();

    if !quiet && !sweep {
        let cfg = Config {
            mode,
            vocab,
            unsure_p,
        };
        println!(
            "config: mode {mode:?} | vocabulary {vocab} | unsure_p {unsure_p} | threshold {threshold}"
        );
        let mut t = Totals::default();
        for (clip, dmg) in clips.iter().zip(&damage) {
            let o = evaluate(clip, cfg, &dict, &alias_fn);
            tally(&mut t, &terms, clip, &o);
            println!("\n{}", clip.name);
            println!("  reference: {}", clip.reference);
            println!("  raw (vocab on):  {}", clip.on.text);
            println!("  raw (vocab off): {}", clip.off.text);
            println!("  final:     {}", o.final_text);
            for (c, p, good) in &o.changes {
                let kind = kind_name(c.kind);
                println!(
                    "  {} {kind}: '{}' -> '{}' p={}",
                    if *good { "ok " } else { "BAD" },
                    c.from,
                    c.to,
                    p.map_or("n/a".to_string(), |p| format!("{p:.2}"))
                );
            }
            if !dmg.is_empty() {
                println!("  HINT DAMAGE: {}", dmg.join(", "));
            }
            if !o.missed.is_empty() {
                println!("  missed: {}", o.missed.join(", "));
            }
        }
        println!(
            "\n{} clips | close ok {} bad {} | alias ok {} bad {} | missed {}/{} | injected {} | hint damage {} in {} clips",
            clips.len(), t.close_ok, t.close_bad, t.alias_ok, t.alias_bad, t.missed, t.terms, t.injected, damage_total, damaged_clips
        );
    }

    if sweep {
        // Raw confidence distribution, vocabulary on: words in the reference vs not.
        for (label, pick) in [("vocab on", true), ("vocab off", false)] {
            let mut good = [0usize; 10];
            let mut bad = [0usize; 10];
            let (mut none_good, mut none_bad) = (0usize, 0usize);
            for c in &clips {
                let raw = if pick { &c.on } else { &c.off };
                let rk = keys(&c.reference);
                let ws: Vec<&str> = raw.text.split_whitespace().collect();
                let ps = align_confidences(&ws, &raw.conf);
                for (w, p) in ws.iter().zip(ps) {
                    let k = keys(w).into_iter().next().unwrap_or_default();
                    if k.is_empty() {
                        continue;
                    }
                    let ok = rk.contains(&k);
                    match p {
                        Some(p) => {
                            let b = ((p * 10.0) as usize).min(9);
                            if ok {
                                good[b] += 1
                            } else {
                                bad[b] += 1
                            }
                        }
                        None => {
                            if ok {
                                none_good += 1
                            } else {
                                none_bad += 1
                            }
                        }
                    }
                }
            }
            println!("p histogram ({label}), bucket: heard-in-reference / not-in-reference");
            for b in 0..10 {
                println!(
                    "  {:.1}-{:.1}: {} / {}",
                    b as f32 / 10.0,
                    (b + 1) as f32 / 10.0,
                    good[b],
                    bad[b]
                );
            }
            println!("  no p: {none_good} / {none_bad}");
        }
        println!(
            "clips {} | terms in reference {} | hint damage {} words in {} clips",
            clips.len(),
            clips
                .iter()
                .map(|c| terms
                    .iter()
                    .filter(|t| in_reference(&c.reference, t))
                    .count())
                .sum::<usize>(),
            damage_total,
            damaged_clips
        );
        println!(
            "config                    | closeOK closeBAD | aliasOK aliasBAD | missed | injected"
        );
        let mut configs: Vec<(String, Config)> = Vec::new();
        for v in [true, false] {
            let vl = if v { "vocab" } else { "novoc" };
            configs.push((
                format!("{vl} off"),
                Config {
                    mode: Mode::Off,
                    vocab: v,
                    unsure_p,
                },
            ));
            configs.push((
                format!("{vl} always"),
                Config {
                    mode: Mode::Always,
                    vocab: v,
                    unsure_p,
                },
            ));
            for p in [0.2f32, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 0.95, 0.99] {
                configs.push((
                    format!("{vl} when_unsure p={p}"),
                    Config {
                        mode: Mode::WhenUnsure,
                        vocab: v,
                        unsure_p: p,
                    },
                ));
            }
        }
        for (name, cfg) in configs {
            let mut t = Totals::default();
            for c in &clips {
                let o = evaluate(c, cfg, &dict, &alias_fn);
                tally(&mut t, &terms, c, &o);
            }
            println!(
                "{name:<25} | {:>7} {:>8} | {:>7} {:>8} | {:>6} | {:>8}",
                t.close_ok, t.close_bad, t.alias_ok, t.alias_bad, t.missed, t.injected
            );
        }
    }
    Ok(())
}
