//! Headless audio benchmark runner. Each clip of a manifest goes through the
//! speech model the way dictation runs it (transcribe-cpp, whole clip, word
//! confidence when the settings ask for it, the dictionary sent as vocabulary)
//! and then through the same text pipeline dictation uses afterwards. The
//! hypotheses are written as JSON for `scripts/audio-bench/score.py`.
//!
//! The app's own batch path needs a running Tauri app handle, so this calls the
//! same pieces directly. Clips of up to 40 s are one decode in the app too (see
//! `policy::batch_decode`), so no VAD pass is involved for them.
//!
//! ```text
//! cargo run --release --example gw_bench -- \
//!     --model path/to/model.gguf --model-id parakeet-tdt-0.6b-v2 \
//!     --manifest tests/audio/real.jsonl [--manifest more.jsonl ...] \
//!     --profile ../scripts/audio-bench/profiles/default.json \
//!     --out out/parakeet-default.json [--language en] [--limit 5]
//! ```
//!
//! A manifest line is JSON with `id`, `path` (relative to the manifest), `set`,
//! `reference`, optional `tags`, and optional `profiles` (profile file names,
//! without `.json`, the clip runs under; no field means every profile). Every
//! other field is passed through to the output.

use ghostwriter_lib::audio_toolkit::{decode_audio_file, word_confidences};
use ghostwriter_lib::bench_support::TextProfile;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Instant;
use transcribe_cpp::{Feature, Model, RunOptions, TimestampKind};

struct Args {
    model: PathBuf,
    model_id: String,
    manifests: Vec<PathBuf>,
    profile: PathBuf,
    out: PathBuf,
    language: String,
    limit: Option<usize>,
}

fn parse_args() -> Result<Args, String> {
    let mut it = std::env::args().skip(1);
    let (mut model, mut model_id, mut profile, mut out) = (None, None, None, None);
    let mut manifests = Vec::new();
    let mut language = "en".to_string();
    let mut limit = None;
    while let Some(flag) = it.next() {
        let mut value = || it.next().ok_or_else(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--model" => model = Some(PathBuf::from(value()?)),
            "--model-id" => model_id = Some(value()?),
            "--manifest" => manifests.push(PathBuf::from(value()?)),
            "--profile" => profile = Some(PathBuf::from(value()?)),
            "--out" => out = Some(PathBuf::from(value()?)),
            "--language" => language = value()?,
            "--limit" => limit = Some(value()?.parse().map_err(|_| "--limit is a number")?),
            other => return Err(format!("unknown flag {other}")),
        }
    }
    let model = model.ok_or("--model is required")?;
    Ok(Args {
        model_id: model_id.unwrap_or_else(|| {
            model
                .file_stem()
                .map_or_else(|| "model".into(), |s| s.to_string_lossy().into_owned())
        }),
        model,
        manifests: if manifests.is_empty() {
            return Err("at least one --manifest is required".into());
        } else {
            manifests
        },
        profile: profile.ok_or("--profile is required")?,
        out: out.ok_or("--out is required")?,
        language,
        limit,
    })
}

fn main() {
    if let Err(e) = run() {
        eprintln!("gw_bench: {e}");
        std::process::exit(2);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args = parse_args()?;
    let profile_name = args
        .profile
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let profile = TextProfile::from_json(&serde_json::from_str(&std::fs::read_to_string(
        &args.profile,
    )?)?)?;

    // Clips this profile runs.
    let mut clips: Vec<(PathBuf, Value)> = Vec::new();
    for manifest in &args.manifests {
        let dir = manifest.parent().unwrap_or(Path::new("."));
        for line in std::fs::read_to_string(manifest)?.lines() {
            if line.trim().is_empty() {
                continue;
            }
            let entry: Value = serde_json::from_str(line)?;
            let listed = entry["profiles"].as_array().is_none_or(|names| {
                names
                    .iter()
                    .any(|n| n.as_str() == Some(profile_name.as_str()))
            });
            if listed {
                clips.push((
                    dir.join(entry["path"].as_str().ok_or("clip without a path")?),
                    entry,
                ));
            }
        }
    }
    if let Some(limit) = args.limit {
        clips.truncate(limit);
    }

    // Linux and Windows load the compute code from files beside the library.
    transcribe_cpp::init_backends_default()?;
    let model = Model::load(&args.model)?;
    let caps = model.capabilities()?;
    let vocabulary = if model.supports(Feature::Vocabulary) {
        profile.vocabulary()
    } else {
        Vec::new()
    };
    // Per-word confidence, at the finest level the model offers.
    let timestamps = match caps.max_timestamp_kind {
        kind @ (TimestampKind::Token | TimestampKind::Word)
            if profile.wants_word_confidence() && !caps.supports_streaming =>
        {
            kind
        }
        _ => TimestampKind::Auto,
    };
    let language = caps
        .languages
        .iter()
        .any(|l| l == &args.language)
        .then(|| args.language.clone());
    let options = RunOptions {
        timestamps,
        language,
        vocabulary: vocabulary.clone(),
        ..Default::default()
    };
    eprintln!(
        "model {} ({}) | profile {} | clips {} | vocabulary {} | timestamps {:?}",
        args.model_id,
        model.arch(),
        profile_name,
        clips.len(),
        vocabulary.len(),
        timestamps
    );
    let mut session = model.session()?;

    let mut results = Vec::new();
    for (path, entry) in &clips {
        let mut row = entry.clone();
        let began = Instant::now();
        let outcome = decode_audio_file(path)
            .map_err(|e| e.to_string())
            .and_then(|pcm| {
                let secs = pcm.len() as f64 / 16_000.0;
                session
                    .run(&pcm, &options)
                    .map(|t| (secs, t))
                    .map_err(|e| e.to_string())
            });
        match outcome {
            Ok((audio_secs, t)) => {
                let raw = t.text.trim().to_string();
                let confidences = word_confidences(&t.words, &t.tokens);
                let (hyp, changes) = profile.process(
                    &raw,
                    &confidences,
                    Some(&args.language),
                    !vocabulary.is_empty(),
                );
                row["raw"] = json!(raw);
                row["hyp"] = json!(hyp);
                row["changes"] = json!(changes
                    .iter()
                    .map(|c| json!({"from": c.from, "to": c.to, "kind": c.kind}))
                    .collect::<Vec<_>>());
                row["audio_secs"] = json!((audio_secs * 100.0).round() / 100.0);
                row["decode_secs"] =
                    json!((began.elapsed().as_secs_f64() * 1000.0).round() / 1000.0);
            }
            Err(e) => {
                row["raw"] = json!("");
                row["hyp"] = json!("");
                row["error"] = json!(e);
            }
        }
        eprintln!(
            "{} -> {}",
            row["id"].as_str().unwrap_or("?"),
            row["hyp"].as_str().unwrap_or("")
        );
        results.push(row);
    }

    let doc = json!({
        "model_id": args.model_id,
        "model_file": args.model.file_name().map(|n| n.to_string_lossy().into_owned()),
        "profile": profile_name,
        "language": args.language,
        "results": results,
    });
    if let Some(dir) = args.out.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&args.out, serde_json::to_string_pretty(&doc)? + "\n")?;
    eprintln!("wrote {}", args.out.display());
    Ok(())
}
