//! ONNX models the app can no longer load. They may still sit in the models
//! directory; the update screen offers each one's GGUF replacement and then
//! deletes it. This table is the only list of them: the frontend renders what
//! [`listing`] reports.

use super::RetiredModel;
use anyhow::{anyhow, Result};
use log::info;
use std::fs;
use std::path::{Path, PathBuf};

pub(super) struct Retired {
    pub id: &'static str,
    name: &'static str,
    /// Every name the model has been stored under: a folder, or for GigaAM in
    /// earlier releases a single `.onnx` file.
    folders: &'static [&'static str],
    size_mb: u64,
    pub replacement_repo: &'static str,
}

impl Retired {
    const fn new(
        id: &'static str,
        name: &'static str,
        folders: &'static [&'static str],
        size_mb: u64,
        replacement_repo: &'static str,
    ) -> Self {
        Retired {
            id,
            name,
            folders,
            size_mb,
            replacement_repo,
        }
    }

    fn paths<'a>(&'a self, models_dir: &'a Path) -> impl Iterator<Item = PathBuf> + 'a {
        self.folders.iter().map(move |name| models_dir.join(name))
    }

    pub(super) fn is_on_disk(&self, models_dir: &Path) -> bool {
        self.paths(models_dir).any(|path| path.exists())
    }
}

pub(super) const TABLE: &[Retired] = &[
    Retired::new(
        "parakeet-tdt-0.6b-v2",
        "Parakeet V2",
        &["parakeet-tdt-0.6b-v2-int8"],
        451,
        "ghostwriter-app/parakeet-tdt-0.6b-v2-gguf",
    ),
    Retired::new(
        "parakeet-tdt-0.6b-v3",
        "Parakeet V3",
        &["parakeet-tdt-0.6b-v3-int8"],
        456,
        "ghostwriter-app/parakeet-tdt-0.6b-v3-gguf",
    ),
    Retired::new(
        "moonshine-base",
        "Moonshine Base",
        &["moonshine-base"],
        55,
        "ghostwriter-app/moonshine-base-gguf",
    ),
    Retired::new(
        "moonshine-tiny-streaming-en",
        "Moonshine V2 Tiny",
        &["moonshine-tiny-streaming-en"],
        31,
        "ghostwriter-app/moonshine-streaming-tiny-gguf",
    ),
    Retired::new(
        "moonshine-small-streaming-en",
        "Moonshine V2 Small",
        &["moonshine-small-streaming-en"],
        99,
        "ghostwriter-app/moonshine-streaming-small-gguf",
    ),
    Retired::new(
        "moonshine-medium-streaming-en",
        "Moonshine V2 Medium",
        &["moonshine-medium-streaming-en"],
        192,
        "ghostwriter-app/moonshine-streaming-medium-gguf",
    ),
    Retired::new(
        "sense-voice-int8",
        "SenseVoice",
        &["sense-voice-int8"],
        152,
        "ghostwriter-app/SenseVoiceSmall-gguf",
    ),
    Retired::new(
        "gigaam-v3-e2e-ctc",
        "GigaAM v3",
        &["giga-am-v3-int8", "giga-am-v3.int8.onnx"],
        151,
        "ghostwriter-app/gigaam-v3-e2e-ctc-gguf",
    ),
    Retired::new(
        "canary-180m-flash",
        "Canary 180M Flash",
        &["canary-180m-flash"],
        146,
        "ghostwriter-app/canary-180m-flash-gguf",
    ),
    Retired::new(
        "canary-1b-v2",
        "Canary 1B v2",
        &["canary-1b-v2"],
        691,
        "ghostwriter-app/canary-1b-v2-gguf",
    ),
    Retired::new(
        "cohere-int8",
        "Cohere",
        &["cohere-int8"],
        1708,
        "ghostwriter-app/cohere-transcribe-03-2026-gguf",
    ),
];

/// Whether `model_id` names a retired model that is still on disk.
pub(super) fn is_retired_and_present(models_dir: &Path, model_id: &str) -> bool {
    TABLE
        .iter()
        .any(|entry| entry.id == model_id && entry.is_on_disk(models_dir))
}

/// The retired models present in `models_dir`, in table order.
pub(super) fn listing(models_dir: &Path) -> Vec<RetiredModel> {
    TABLE
        .iter()
        .filter(|entry| entry.is_on_disk(models_dir))
        .map(|entry| RetiredModel {
            id: entry.id.into(),
            name: entry.name.into(),
            size_mb: entry.size_mb,
            replacement_repo: entry.replacement_repo.into(),
        })
        .collect()
}

/// Remove everything a retired model left behind, including interrupted
/// downloads (`.partial`) and extractions (`.extracting`).
pub(super) fn purge(models_dir: &Path, model_id: &str) -> Result<()> {
    let entry = TABLE
        .iter()
        .find(|entry| entry.id == model_id)
        .ok_or_else(|| anyhow!("Not a retired model: {}", model_id))?;
    for base in entry.paths(models_dir) {
        for suffix in ["", ".partial", ".extracting"] {
            let mut name = base.clone().into_os_string();
            name.push(suffix);
            let path = PathBuf::from(name);
            if path.is_dir() {
                fs::remove_dir_all(&path)?;
            } else if path.exists() {
                fs::remove_file(&path)?;
            } else {
                continue;
            }
            info!("Deleted retired model files at {:?}", path);
        }
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn rows() -> Vec<(
    &'static str,
    &'static str,
    Vec<&'static str>,
    u64,
    &'static str,
)> {
    TABLE
        .iter()
        .map(|r| {
            (
                r.id,
                r.name,
                r.folders.to_vec(),
                r.size_mb,
                r.replacement_repo,
            )
        })
        .collect()
}
