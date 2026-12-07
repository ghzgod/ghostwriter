//! Shows how dictation text is transformed automatically between the model and
//! the paste, and how long-form chunking changes it.
//!
//! For every clip `name.wav` (16-bit PCM, 16 kHz mono) with a reference
//! `name.txt` in `GW_EVAL_DIR` it decodes
//!   * the whole file in one run (no chunking),
//!   * chunked as dictation does it, cut at every pause, joined the old way
//!     (each chunk decoded alone), and
//!   * chunked with left-context decoding (the fix), at each context length
//!     in `GW_EVAL_CONTEXT_S`.
//!
//! It then pushes each text through the app's automatic transforms in order and
//! prints every stage that changed it, as a word diff.
//!
//! Stages, in the order `post_process_transcription_text` applies them:
//! aliases, merged-word split, custom-word spelling, close match (confidence
//! gated), filler removal, number formatting, output normalisation (stutters,
//! spelled letters, "etcetera", questions), then the paste step's fragment
//! period. Ghost Edit (cleanup model) is not run; it is reported as skipped.
//!
//! ```text
//! GW_EVAL_MODEL=/path/to/model.gguf GW_EVAL_DIR=/tmp/gw_transform_corpus \
//! [GW_EVAL_CONTEXT_S=4]           # one value, or a comma list to sweep (first one is shown per clip)
//! [GW_EVAL_MIN_CHUNK_S=1]         # live rule minimum chunk, so every pause cuts
//! [GW_EVAL_QUIET=1]               # totals only
//! [GW_EVAL_CLEANUP_MODEL=path]    # recognised; Ghost Edit is not wired into this harness
//! cargo run --example transform_eval
//! ```
//!
//! `GW_EVAL_DIR` may hold `words.txt` (custom words, one per line) and
//! `aliases.json` (`[{"word": "...", "heard": ["..."]}]`).

use ghostwriter_lib::audio_toolkit::chunking::{
    join_transcripts, Chunker, ContextDecoder, LiveCuts, CONTEXT_S,
};
use ghostwriter_lib::audio_toolkit::pauses::trim_edge_silence;
use ghostwriter_lib::audio_toolkit::{
    apply_custom_words, apply_term_spelling, apply_word_aliases, cap_pauses_counted,
    format_numbers, normalize_transcription_output, read_wav_samples, remove_filler_words,
    split_merged_words, strip_fragment_period, unsure_word_flags, word_confidences, EarshotVad,
    NumberFormat, OutputLanguageEvidence, SileroVad, SpeechScorer, VoiceActivityDetector,
    MAX_PAUSE_MS,
};
use std::path::{Path, PathBuf};
use transcribe_cpp::{Model, RunOptions, Transcript};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn key(word: &str) -> String {
    word.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn ends_sentence(word: &str) -> bool {
    word.trim_end_matches(['"', '\'', '\u{201D}', ')'])
        .chars()
        .last()
        .is_some_and(|c| matches!(c, '.' | '!' | '?' | '\u{2026}'))
}

#[derive(Clone, Copy, PartialEq)]
enum Op {
    Same(usize, usize),
    Del(usize),
    Ins(usize),
}

/// Longest-common-subsequence edit script between two token lists.
fn diff<T: PartialEq>(a: &[T], b: &[T]) -> Vec<Op> {
    let (n, m) = (a.len(), b.len());
    let mut t = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            t[i][j] = if a[i] == b[j] {
                t[i + 1][j + 1] + 1
            } else {
                t[i + 1][j].max(t[i][j + 1])
            };
        }
    }
    let (mut i, mut j, mut ops) = (0, 0, Vec::new());
    while i < n || j < m {
        if i < n && j < m && a[i] == b[j] {
            ops.push(Op::Same(i, j));
            i += 1;
            j += 1;
        } else if j >= m || (i < n && t[i + 1][j] >= t[i][j + 1]) {
            ops.push(Op::Del(i));
            i += 1;
        } else {
            ops.push(Op::Ins(j));
            j += 1;
        }
    }
    ops
}

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_string).collect()
}

/// `a` to `b` as a word diff: `[-gone-]` and `{+new+}`.
fn word_diff(a: &str, b: &str) -> String {
    let (wa, wb) = (words(a), words(b));
    let mut out: Vec<String> = Vec::new();
    for op in diff(&wa, &wb) {
        out.push(match op {
            Op::Same(i, _) => wa[i].clone(),
            Op::Del(i) => format!("[-{}-]", wa[i]),
            Op::Ins(j) => format!("{{+{}+}}", wb[j]),
        });
    }
    out.join(" ")
}

/// Words (by letters and digits) removed and added going from `a` to `b`.
fn lost_added(a: &str, b: &str) -> (usize, usize) {
    let keys = |t: &str| -> Vec<String> {
        t.split_whitespace()
            .map(key)
            .filter(|k| !k.is_empty())
            .collect()
    };
    let (ka, kb) = (keys(a), keys(b));
    let ops = diff(&ka, &kb);
    (
        ops.iter().filter(|o| matches!(o, Op::Del(_))).count(),
        ops.iter().filter(|o| matches!(o, Op::Ins(_))).count(),
    )
}

/// (words that match by letters but differ in case or punctuation, words
/// missing or extra) between a text and the reference.
fn against_reference(text: &str, reference: &str) -> (usize, usize) {
    let (wt, wr) = (words(text), words(reference));
    let (kt, kr): (Vec<_>, Vec<_>) = (
        wt.iter().map(|w| key(w)).collect(),
        wr.iter().map(|w| key(w)).collect(),
    );
    let (mut format_diffs, mut word_errors) = (0, 0);
    for op in diff(&kt, &kr) {
        match op {
            Op::Same(i, j) if wt[i] != wr[j] => format_diffs += 1,
            Op::Same(..) => {}
            _ => word_errors += 1,
        }
    }
    (format_diffs, word_errors)
}

/// Applies the aliases to a text, given which words the model was unsure of.
type AliasFn = Box<dyn Fn(&str, &[bool]) -> String>;

struct Dict {
    words: Vec<String>,
    alias_words: Vec<String>,
    /// Applies the aliases to a text, given which words the model was unsure of.
    alias: AliasFn,
}

/// The app's automatic text transforms, in its order. Each entry is the stage
/// name and the text after it.
fn transforms(
    raw: &str,
    dict: &Dict,
    confidences: &[ghostwriter_lib::audio_toolkit::WordConfidence],
) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    let lang = OutputLanguageEvidence::UserSelected("en".into());
    let flags = unsure_word_flags(raw, confidences, true);
    let t = (dict.alias)(raw, &flags);
    out.push(("aliases", t.clone()));
    let keep: Vec<String> = dict
        .words
        .iter()
        .cloned()
        .chain(dict.alias_words.iter().cloned())
        .collect();
    let (t, _) = split_merged_words(&t, &keep, &[]);
    out.push(("split merged words", t.clone()));
    let (t, _) = apply_term_spelling(&t, &dict.words, &[]);
    out.push(("custom word spelling", t.clone()));
    let flags = unsure_word_flags(&t, confidences, false);
    let eligible = flags.iter().any(|&f| f).then_some(flags);
    let t = match (&eligible, dict.words.is_empty()) {
        (Some(flags), false) => apply_custom_words(&t, &dict.words, 0.18, Some(flags), &[]).0,
        _ => t,
    };
    out.push(("close match", t.clone()));
    let t = remove_filler_words(&t, &lang, &None, true);
    out.push(("filler removal", t.clone()));
    let t = format_numbers(&t, "en", &NumberFormat::default());
    out.push(("number formatting", t.clone()));
    let t = normalize_transcription_output(&t, Some("en"));
    out.push(("normalize (stutters, letters, questions)", t.clone()));
    let t = strip_fragment_period(&t);
    out.push(("fragment period (paste step)", t));
    out
}

struct Cleaner {
    vad: SileroVad,
}

impl Cleaner {
    /// The silence at the join of a context decode cut to half the pause cap.
    fn trim(&mut self, pcm: Vec<f32>, start: bool) -> Vec<f32> {
        if pcm.is_empty() {
            return pcm;
        }
        self.vad.reset();
        let frame = self.vad.frame_samples();
        let whole = pcm.len() / frame * frame;
        let Ok(probs) = self.vad.score(&pcm[..whole]) else {
            return pcm;
        };
        let half = (MAX_PAUSE_MS * 16 / 2) as usize;
        let (a, b) = if start {
            (half, usize::MAX)
        } else {
            (usize::MAX, half)
        };
        trim_edge_silence(&pcm, &probs, frame, a, b)
    }

    /// `pcm` with long interior pauses shortened, as the decode sees it.
    fn cap(&mut self, pcm: &[f32]) -> Vec<f32> {
        if pcm.is_empty() {
            return Vec::new();
        }
        self.vad.reset();
        let frame = self.vad.frame_samples();
        let whole = pcm.len() / frame * frame;
        match self.vad.score(&pcm[..whole]) {
            Ok(probs) => cap_pauses_counted(pcm, &probs, frame, (MAX_PAUSE_MS * 16) as usize)
                .map(|(c, _)| c)
                .unwrap_or_else(|| pcm.to_vec()),
            Err(_) => pcm.to_vec(),
        }
    }
}

fn chunks_of(pcm: &[f32], min_chunk_s: f64) -> Vec<Vec<f32>> {
    let make = Box::new(|| Ok(Box::new(EarshotVad::new(0.5)?) as Box<dyn SpeechScorer>));
    let rule = LiveCuts {
        min_chunk: (min_chunk_s * 16_000.0) as usize,
        ..LiveCuts::DEFAULT
    };
    let mut chunker = Chunker::live(make, rule);
    let mut chunks = chunker.push(pcm.to_vec());
    chunks.extend(chunker.finish());
    chunks
}

fn decode_chunks(
    session: &mut transcribe_cpp::Session,
    cleaner: &mut Cleaner,
    opts: &RunOptions,
    chunks: &[Vec<f32>],
    context_s: Option<f64>,
) -> Res<Vec<Transcript>> {
    let mut decoder =
        ContextDecoder::new(context_s.is_some()).with_context_secs(context_s.unwrap_or(CONTEXT_S));
    let mut done = Vec::new();
    for chunk in chunks {
        decoder.push(&mut done, chunk.clone(), |ctx, chunk| -> Res<_> {
            if ctx.is_empty() {
                return Ok((session.run(&cleaner.cap(&chunk), opts)?, 0));
            }
            let trimmed = cleaner.trim(ctx.to_vec(), false);
            let mut pcm = cleaner.cap(&trimmed);
            let ctx_ms = (pcm.len() / 16) as i64;
            let trimmed = cleaner.trim(chunk, true);
            pcm.extend(cleaner.cap(&trimmed));
            Ok((session.run(&pcm, opts)?, ctx_ms))
        })?;
    }
    Ok(done)
}

#[derive(Default, Clone)]
struct Totals {
    clips: usize,
    junctions: usize,
    /// A sentence end at a chunk junction that the whole-file decode lacks.
    breaks_added: usize,
    /// The whole-file decode ends a sentence there and the chunked one does not.
    breaks_lost: usize,
    /// A capital opens the next chunk where the whole-file decode has none.
    capitals_added: usize,
    format_diffs: usize,
    word_errors: usize,
    exact: usize,
    lost: usize,
    added: usize,
}

struct Variant {
    name: String,
    texts: Vec<String>,
    totals: Totals,
    stage: Vec<(String, usize, usize, usize)>,
}

fn junctions(parts: &[String], whole: &str) -> (usize, usize, usize, usize) {
    let whole_words = words(whole);
    let (mut n, mut added, mut lost, mut caps) = (0, 0, 0, 0);
    let mut count = 0;
    let live: Vec<&String> = parts.iter().filter(|p| !p.trim().is_empty()).collect();
    for (i, part) in live.iter().enumerate() {
        let pw = words(part);
        count += pw.len();
        let Some(last) = pw.last() else { continue };
        let Some(next) = live.get(i + 1).and_then(|p| words(p).into_iter().next()) else {
            continue;
        };
        n += 1;
        let want = key(last);
        let at = (count.saturating_sub(1)) as isize;
        let found = (-4isize..=3)
            .map(|d| at + d)
            .filter(|&j| j >= 0 && (j as usize) < whole_words.len())
            .filter(|&j| key(&whole_words[j as usize]) == want)
            .min_by_key(|&j| (j - at).abs());
        let Some(j) = found else { continue };
        let whole_end = ends_sentence(&whole_words[j as usize]);
        let here_end = ends_sentence(last);
        added += (here_end && !whole_end) as usize;
        lost += (!here_end && whole_end) as usize;
        let whole_next = whole_words.get(j as usize + 1);
        let upper = next.chars().next().is_some_and(char::is_uppercase) && key(&next) != "i";
        let whole_upper = whole_next
            .and_then(|w| w.chars().next())
            .is_some_and(char::is_uppercase);
        caps += (upper && whole_next.is_some() && !whole_upper) as usize;
    }
    (n, added, lost, caps)
}

fn main() -> Res<()> {
    let (Some(model_path), Some(dir)) = (
        std::env::var_os("GW_EVAL_MODEL"),
        std::env::var_os("GW_EVAL_DIR"),
    ) else {
        eprintln!("set GW_EVAL_MODEL (model path) and GW_EVAL_DIR (clips directory)");
        std::process::exit(2);
    };
    let dir = PathBuf::from(dir);
    let env = |k: &str| std::env::var(k).ok();
    let contexts: Vec<f64> = env("GW_EVAL_CONTEXT_S")
        .map(|v| v.split(',').filter_map(|s| s.trim().parse().ok()).collect())
        .filter(|v: &Vec<f64>| !v.is_empty())
        .unwrap_or_else(|| vec![CONTEXT_S]);
    let min_chunk_s: f64 = env("GW_EVAL_MIN_CHUNK_S")
        .and_then(|v| v.parse().ok())
        .unwrap_or(1.0);
    let quiet = env("GW_EVAL_QUIET").is_some();

    let dict_words: Vec<String> = std::fs::read_to_string(dir.join("words.txt"))
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect();
    let alias_json =
        std::fs::read_to_string(dir.join("aliases.json")).unwrap_or_else(|_| "[]".into());
    let mut alias_values: Vec<serde_json::Value> = serde_json::from_str(&alias_json)?;
    for a in &mut alias_values {
        if let Some(obj) = a.as_object_mut() {
            obj.insert("replace".into(), "always".into());
        }
    }
    let alias_words: Vec<String> = alias_values
        .iter()
        .filter_map(|a| a.get("word").and_then(|w| w.as_str()).map(str::to_string))
        .collect();
    let aliases: Vec<_> = serde_json::from_value(serde_json::Value::Array(alias_values))?;
    let dict = Dict {
        words: dict_words,
        alias_words,
        alias: Box::new(move |text, flags| apply_word_aliases(text, &aliases, &[], Some(flags)).0),
    };

    // The VAD sets up the CPU backends, so it comes before the model.
    let vad_path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/models/silero-vad-v6.2-F32.gguf");
    let mut cleaner = Cleaner {
        vad: SileroVad::new(vad_path, 0.3)?,
    };
    let model = Model::load(Path::new(&model_path))?;
    let caps = model.capabilities()?;
    let opts = RunOptions::default();
    let mut session = model.session()?;
    println!(
        "model {} | timestamps {:?} | min chunk {min_chunk_s}s | contexts {contexts:?}",
        model.arch(),
        caps.max_timestamp_kind
    );
    match env("GW_EVAL_CLEANUP_MODEL") {
        Some(p) => println!("Ghost Edit: skipped (a cleanup model path ({p}) is recognised but its engine is not wired into this harness)"),
        None => println!("Ghost Edit: skipped (no GW_EVAL_CLEANUP_MODEL)"),
    }

    let mut variants: Vec<Variant> = ["whole file", "chunked, old join"]
        .iter()
        .map(|n| n.to_string())
        .chain(contexts.iter().map(|c| format!("chunked, context {c}s")))
        .map(|name| Variant {
            name,
            texts: Vec::new(),
            totals: Totals::default(),
            stage: Vec::new(),
        })
        .collect();

    let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "wav"))
        .collect();
    paths.sort();

    for path in &paths {
        let name = path.file_stem().and_then(|n| n.to_str()).unwrap_or("");
        let reference = std::fs::read_to_string(path.with_extension("txt"))
            .unwrap_or_default()
            .trim()
            .to_string();
        let pcm = read_wav_samples(path)?;
        let chunks = chunks_of(&pcm, min_chunk_s);

        let whole = {
            let capped = cleaner.cap(&pcm);
            session.run(&capped, &opts)?
        };
        let whole_text = whole.text.trim().to_string();
        let mut runs: Vec<(Vec<String>, Vec<_>)> = vec![(
            vec![whole_text.clone()],
            word_confidences(&whole.words, &whole.tokens),
        )];
        let old = decode_chunks(&mut session, &mut cleaner, &opts, &chunks, None)?;
        runs.push((
            old.iter().map(|t| t.text.trim().to_string()).collect(),
            old.iter()
                .flat_map(|t| word_confidences(&t.words, &t.tokens))
                .collect(),
        ));
        for &c in &contexts {
            let fixed = decode_chunks(&mut session, &mut cleaner, &opts, &chunks, Some(c))?;
            runs.push((
                fixed.iter().map(|t| t.text.trim().to_string()).collect(),
                fixed
                    .iter()
                    .flat_map(|t| word_confidences(&t.words, &t.tokens))
                    .collect(),
            ));
        }

        if !quiet {
            println!("\n=== {name} ({} chunks) ===", chunks.len());
            println!("reference: {reference}");
        }
        for (v, (parts, conf)) in variants.iter_mut().zip(&runs) {
            let raw = join_transcripts(parts);
            let stages = transforms(&raw, &dict, conf);
            let final_text = stages.last().map(|s| s.1.clone()).unwrap_or_default();
            let t = &mut v.totals;
            t.clips += 1;
            let (n, added, lost_b, caps) = junctions(parts, &whole_text);
            if v.name != "whole file" {
                t.junctions += n;
                t.breaks_added += added;
                t.breaks_lost += lost_b;
                t.capitals_added += caps;
            }
            let (fmt, errs) = against_reference(&final_text, &reference);
            t.format_diffs += fmt;
            t.word_errors += errs;
            t.exact += (final_text == reference) as usize;
            let show = !quiet
                && (v.name == "whole file"
                    || v.name == "chunked, old join"
                    || v.name.ends_with(&format!("context {}s", contexts[0])));
            if show {
                println!("--- {} | raw: {raw}", v.name);
                if v.name != "whole file" && n > 0 {
                    println!("    junctions {n}: sentence ends not in whole-file {added}, lost {lost_b}, capitals added {caps}");
                }
            }
            let mut prev = raw.clone();
            for (stage, text) in &stages {
                let (lost, add) = lost_added(&prev, text);
                if *text != prev {
                    t.lost += lost;
                    t.added += add;
                    match v.stage.iter_mut().find(|s| s.0 == *stage) {
                        Some(s) => {
                            s.1 += 1;
                            s.2 += lost;
                            s.3 += add;
                        }
                        None => v.stage.push((stage.to_string(), 1, lost, add)),
                    }
                    if show {
                        println!("    {stage}: {}", word_diff(&prev, text));
                    }
                }
                prev = text.clone();
            }
            v.texts.push(final_text);
        }
    }

    println!("\n=== totals over {} clips ===", paths.len());
    println!(
        "{:<26} {:>9} {:>11} {:>10} {:>9} {:>11} {:>10} {:>6} {:>10} {:>10}",
        "variant",
        "junctions",
        "breaks+",
        "breaks-",
        "capitals+",
        "fmt vs ref",
        "word errs",
        "exact",
        "words lost",
        "words add"
    );
    for v in &variants {
        let t = &v.totals;
        println!(
            "{:<26} {:>9} {:>11} {:>10} {:>9} {:>11} {:>10} {:>6} {:>10} {:>10}",
            v.name,
            t.junctions,
            t.breaks_added,
            t.breaks_lost,
            t.capitals_added,
            t.format_diffs,
            t.word_errors,
            t.exact,
            t.lost,
            t.added
        );
    }
    println!(
        "\nstages over the corpus (variant: {}): clips changed, words removed, words added",
        variants.last().map(|v| v.name.as_str()).unwrap_or("")
    );
    if let Some(v) = variants.last() {
        for (stage, clips, lost, added) in &v.stage {
            println!("  {stage}: {clips} clips, -{lost} +{added}");
        }
    }
    Ok(())
}
