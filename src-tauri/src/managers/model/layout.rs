//! Where model files live: the app's models directory plus the Hugging Face
//! cache roots. Pure path logic and file operations, no app handle, so it can
//! be tested against temporary folders.

use super::hf_cache;
use super::{ModelInfo, ModelSource};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub(super) struct Layout {
    models_dir: PathBuf,
    caches: Vec<PathBuf>,
}

/// The outcome of looking for the file behind a model that claims to be
/// downloaded.
pub(super) enum Resolved {
    Ready(PathBuf),
    /// The file is gone; the message says where it was looked for.
    Missing(&'static str),
    /// A `.partial` sits next to a non-HF file, so the file cannot be trusted.
    Incomplete,
}

impl Layout {
    pub(super) fn new(models_dir: PathBuf) -> Self {
        Self::over(models_dir, hf_cache::cache_roots())
    }

    pub(super) fn over(models_dir: PathBuf, caches: Vec<PathBuf>) -> Self {
        Layout { models_dir, caches }
    }

    pub(super) fn models_dir(&self) -> &Path {
        &self.models_dir
    }

    pub(super) fn caches(&self) -> &[PathBuf] {
        &self.caches
    }

    pub(super) fn local(&self, filename: &str) -> PathBuf {
        self.models_dir.join(filename)
    }

    pub(super) fn partial(&self, filename: &str) -> PathBuf {
        self.models_dir.join(format!("{filename}.partial"))
    }

    pub(super) fn cached(&self, repo_id: &str, revision: &str, filename: &str) -> Option<PathBuf> {
        let fetched = crate::catalog::download_repository(repo_id);
        hf_cache::find(&self.caches, fetched, revision, filename)
            .or_else(|| hf_cache::find(&self.caches, repo_id, revision, filename))
            .or_else(|| hf_cache::find_equivalent(&self.caches, filename))
    }

    /// Whether the complete file is on disk. For Hugging Face models the
    /// models directory counts too: mirror downloads land there, and so do
    /// manual drop-ins of catalog files.
    pub(super) fn holds_complete(&self, info: &ModelInfo) -> bool {
        let in_models_dir = || self.local(&info.filename).exists();
        match &info.source {
            ModelSource::HuggingFace { repo_id, revision } => {
                self.cached(repo_id, revision, &info.filename).is_some() || in_models_dir()
            }
            _ => in_models_dir(),
        }
    }

    pub(super) fn partial_bytes(&self, filename: &str) -> u64 {
        self.partial(filename).metadata().map_or(0, |m| m.len())
    }

    /// Find the usable file for a model the registry believes is downloaded.
    pub(super) fn resolve(&self, info: &ModelInfo) -> Resolved {
        let local = self.local(&info.filename);
        let partial = self.partial(&info.filename);
        if let ModelSource::HuggingFace { repo_id, revision } = &info.source {
            if let Some(found) = self.cached(repo_id, revision, &info.filename) {
                return Resolved::Ready(found);
            }
            if !local.exists() {
                return Resolved::Missing(
                    "Complete model file not found in HF cache or models dir",
                );
            }
            // The finished file only appears after verification, so a leftover
            // partial next to it is noise.
            let _ = fs::remove_file(&partial);
            return Resolved::Ready(local);
        }
        match (local.exists(), partial.exists()) {
            (false, _) => Resolved::Missing("Complete model file not found"),
            (true, true) => Resolved::Incomplete,
            (true, false) => Resolved::Ready(local),
        }
    }

    /// Remove every file belonging to the model: all cached copies (for
    /// Hugging Face sources) and the models-directory file and its partial.
    /// Returns whether anything was removed; files already gone are fine.
    pub(super) fn erase(&self, info: &ModelInfo) -> io::Result<bool> {
        let mut removed = match &info.source {
            ModelSource::HuggingFace { repo_id, revision } => {
                hf_cache::purge(
                    &self.caches,
                    crate::catalog::download_repository(repo_id),
                    revision,
                    &info.filename,
                )? | hf_cache::purge(&self.caches, repo_id, revision, &info.filename)?
                    | hf_cache::purge_equivalents(&self.caches, &info.filename)?
            }
            _ => false,
        };
        for path in [self.local(&info.filename), self.partial(&info.filename)] {
            if path.exists() {
                log::info!("Deleting model file at: {:?}", path);
                fs::remove_file(&path)?;
                removed = true;
            }
        }
        Ok(removed)
    }
}
