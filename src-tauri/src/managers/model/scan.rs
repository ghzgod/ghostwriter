//! Discovery of models on disk: the models directory and the Hugging Face
//! caches. Every scan only adds ids the map does not have yet.

use super::hf_cache;
use super::types::Advertised;
use super::{DiskStatus, ModelInfo, ModelSource};
use crate::managers::model_capabilities::{
    CapabilityProbe, CapabilityProber, Compatibility, GgufHeaderProber,
};
use anyhow::Result;
use log::{info, warn};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

type Models = HashMap<String, ModelInfo>;

/// A header's own name for the model, when it has a non-blank one.
pub(super) fn display_name(probe: &CapabilityProbe) -> Option<String> {
    let name = probe.display_name.as_deref()?.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

fn present() -> DiskStatus {
    DiskStatus {
        is_downloaded: true,
        ..DiskStatus::default()
    }
}

/// Every bundled catalog default. Legacy URL entries and HF catalog entries
/// stay separate (different files, ids and runtimes); the UI hides legacy
/// downloads that are not on disk. Runs before the disk scans so a cached
/// model lands on its catalog entry.
pub(super) fn seed_catalog(models: &mut Models) {
    let before = models.len();
    for desc in crate::catalog::CATALOG.iter() {
        models
            .entry(desc.id.clone())
            .or_insert_with(|| desc.to_model_info(&DiskStatus::default()));
    }
    info!(
        "Seeded {} catalog model(s) into the registry",
        models.len() - before
    );
}

/// "my-model_v2" becomes "My Model V2".
fn title_case(stem: &str) -> String {
    stem.split(['-', '_'])
        .flat_map(str::split_whitespace)
        .map(|word| {
            let mut letters = word.chars();
            letters
                .next()
                .map(|first| first.to_uppercase().chain(letters).collect::<String>())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn megabytes(path: &Path) -> u64 {
    path.metadata().map_or(0, |m| m.len() >> 20)
}

/// Loose `.bin` (legacy GGML) and `.gguf` files in the models directory.
/// Files that belong to a catalog entry, and the language detector, are
/// skipped or mapped onto their catalog listing.
pub(super) fn scan_models_dir(dir: &Path, models: &mut Models) -> Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    let known_files: HashSet<String> = models.values().map(|m| m.filename.clone()).collect();
    let detector_file = crate::catalog::LANGUAGE_DETECTOR
        .as_ref()
        .map(|d| d.filename.as_str());

    for entry in fs::read_dir(dir)? {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => {
                warn!("Failed to read directory entry: {}", e);
                continue;
            }
        };
        let path = entry.path();
        let Some(file) = path.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
            continue;
        };
        if !path.is_file() || file.starts_with('.') {
            continue;
        }
        let (id, gguf) = match (file.strip_suffix(".bin"), file.strip_suffix(".gguf")) {
            (Some(stem), _) => (stem.to_owned(), false),
            (None, Some(stem)) => (stem.to_owned(), true),
            (None, None) => continue,
        };
        if known_files.contains(&file) || detector_file == Some(file.as_str()) {
            continue;
        }

        if let Some((desc, quant)) = crate::catalog::file_in_catalog(&file, None)
            .filter(|_| hf_cache::is_catalog_file(&path, &file))
        {
            let listed = desc.to_model_info_for_file(quant, &present());
            if !models.contains_key(&listed.id) {
                info!(
                    "Discovered catalog quant in models dir: {} ({})",
                    listed.id, file
                );
                models.insert(listed.id.clone(), listed);
            }
            continue;
        }
        if models.contains_key(&id) {
            continue;
        }

        let probe = if gguf {
            GgufHeaderProber.probe_file(&path)
        } else {
            CapabilityProbe::default()
        };
        let advertised = Advertised::from_probe(&probe);
        let name = display_name(&probe).unwrap_or_else(|| title_case(&id));
        let size_mb = megabytes(&path);
        info!(
            "Discovered custom transcribe-cpp model: {} ({}, {} MB, streaming={})",
            id, file, size_mb, advertised.streaming
        );
        let mut found = ModelInfo::unrated(
            id.clone(),
            name,
            "Not officially supported".to_owned(),
            file,
            ModelSource::Local,
            size_mb << 20,
            advertised,
        );
        found.is_downloaded = true;
        found.is_custom = true;
        models.insert(id, found);
    }
    Ok(())
}

/// Scan every cache root.
pub(super) fn scan_caches(roots: &[PathBuf], models: &mut Models) {
    for root in roots {
        scan_cache(root, models);
    }
}

/// Scan one cache root (`<root>/models--*`) for GGUF snapshots that
/// transcribe-cpp can run; other GGUFs sharing the cache are ignored.
pub(super) fn scan_cache(root: &Path, models: &mut Models) {
    if !root.is_dir() {
        return;
    }
    let Ok(listing) = fs::read_dir(root) else {
        return;
    };
    let represented: HashSet<(String, String)> = models
        .values()
        .filter_map(|m| match &m.source {
            ModelSource::HuggingFace { repo_id, .. } => Some((repo_id.clone(), m.filename.clone())),
            _ => None,
        })
        .collect();

    for folder in listing.flatten() {
        let folder = folder.file_name().to_string_lossy().into_owned();
        let Some(repo_id) = hf_cache::repo_id_of_folder(&folder) else {
            continue;
        };
        let here = [root.to_path_buf()];
        for snapshot in hf_cache::snapshot_dirs(&here, &repo_id, "main") {
            let Some(revision) = snapshot.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let Ok(files) = fs::read_dir(&snapshot) else {
                continue;
            };
            for file in files.flatten() {
                let name = file.file_name().to_string_lossy().into_owned();
                if !name.ends_with(".gguf") || !file.path().is_file() {
                    continue;
                }
                if represented.contains(&(repo_id.clone(), name.clone())) {
                    continue;
                }
                let id = format!("{repo_id}/{name}");
                if models.contains_key(&id) {
                    continue;
                }
                if let Some(found) = cache_entry(&repo_id, revision, &snapshot, &name) {
                    match models.get_mut(&found.id) {
                        // A catalog model held under another owner's repo.
                        Some(listed) => listed.is_downloaded = true,
                        None => {
                            models.insert(found.id.clone(), found);
                        }
                    }
                }
            }
        }
    }
}

/// The listing for one cached file: its catalog entry when the catalog knows
/// the file (no probe needed), otherwise a probed entry if the engine
/// recognises the architecture.
fn cache_entry(repo_id: &str, revision: &str, snapshot: &Path, name: &str) -> Option<ModelInfo> {
    if let Some((desc, quant)) = crate::catalog::file_in_catalog(name, Some(repo_id)) {
        let listed = desc.to_model_info_for_file(quant, &present());
        info!(
            "Discovered catalog quant in HF cache: {} ({})",
            listed.id, repo_id
        );
        return Some(listed);
    }
    let path = snapshot.join(name);
    if hf_cache::is_catalog_file(&path, name) {
        if let Some((desc, quant)) = crate::catalog::file_in_catalog(name, None) {
            info!(
                "Recognised catalog file in HF cache under another repo: {} ({})",
                quant.filename, repo_id
            );
            return Some(desc.to_model_info_for_file(quant, &present()));
        }
    }
    let probe = GgufHeaderProber.probe_file(&path);
    if probe.verdict != Compatibility::Compatible {
        return None;
    }
    let id = format!("{repo_id}/{name}");
    info!("Discovered HF cache model: {} ({})", id, repo_id);
    let mut found = ModelInfo::unrated(
        id,
        display_name(&probe).unwrap_or_else(|| name.trim_end_matches(".gguf").to_owned()),
        format!("From Hugging Face cache: {repo_id}"),
        name.to_owned(),
        ModelSource::HuggingFace {
            repo_id: repo_id.to_owned(),
            revision: revision.to_owned(),
        },
        megabytes(&path) << 20,
        Advertised::from_probe(&probe),
    );
    found.is_downloaded = true;
    Some(found)
}
