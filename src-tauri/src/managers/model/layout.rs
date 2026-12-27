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
            .or_else(|| {
                let (sha256, size) = crate::catalog::file_record(repo_id, filename)?;
                hf_cache::find_equivalent(&self.caches, filename, sha256, size)
            })
    }

    /// The cached copies that are this model's, the same way discovery tells
    /// them apart. A cache can hold different files of one name: whatever the
    /// catalog model's own repository holds is the catalog model's, while in
    /// any other, the one it is downloaded from included, only the catalog's
    /// file is, and the rest is a model of its own. Neither may load or delete
    /// the other's, even when only one of the two is there.
    fn copies(&self, info: &ModelInfo) -> Vec<PathBuf> {
        let ModelSource::HuggingFace { repo_id, revision } = &info.source else {
            return Vec::new();
        };
        let name = &info.filename;
        let mut all = hf_cache::pointers(&self.caches, repo_id, revision, name);
        if !crate::catalog::lists(&info.id) {
            all.retain(|copy| !hf_cache::has_catalog_content(copy, name));
            return all;
        }
        let fetched = crate::catalog::download_repository(repo_id);
        if fetched != repo_id {
            let mut theirs = hf_cache::pointers(&self.caches, fetched, revision, name);
            // A link whose file is gone belongs to nothing else.
            theirs.retain(|copy| !copy.is_file() || hf_cache::has_catalog_content(copy, name));
            all.splice(0..0, theirs);
        }
        all
    }

    /// The cached file to load for `info`. For a catalog model the catalog's
    /// own file, wherever it is, comes before another of the same name.
    fn cached_file(&self, info: &ModelInfo) -> Option<PathBuf> {
        let mut copies = self.copies(info);
        copies.retain(|copy| copy.is_file());
        let record = match &info.source {
            ModelSource::HuggingFace { repo_id, .. } if crate::catalog::lists(&info.id) => {
                crate::catalog::file_record(repo_id, &info.filename)
            }
            _ => None,
        };
        let Some((sha256, size)) = record else {
            return copies.into_iter().next();
        };
        copies
            .iter()
            .find(|copy| hf_cache::has_catalog_content(copy, &info.filename))
            .cloned()
            .or_else(|| hf_cache::find_equivalent(&self.caches, &info.filename, sha256, size))
            .or_else(|| match self.local_of(info) {
                Some(_) => None,
                None => copies.into_iter().next(),
            })
    }

    /// The file in the models directory, if it is this model's. A Hugging Face
    /// model has one there only as a mirror download or a file dropped in, both
    /// of catalog files, whose size is known. Any other file of that name is a
    /// different model.
    fn local_of(&self, info: &ModelInfo) -> Option<PathBuf> {
        let local = self.local(&info.filename);
        let size = local.metadata().ok()?.len();
        let ModelSource::HuggingFace { repo_id, .. } = &info.source else {
            return Some(local);
        };
        crate::catalog::file_in_catalog(&info.filename, Some(repo_id))
            .is_some_and(|(_, file)| file.size_bytes == size)
            .then_some(local)
    }

    /// Whether the complete file is on disk.
    pub(super) fn holds_complete(&self, info: &ModelInfo) -> bool {
        let in_models_dir = || self.local_of(info).is_some();
        match &info.source {
            ModelSource::HuggingFace { .. } => self.cached_file(info).is_some() || in_models_dir(),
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
        if let ModelSource::HuggingFace { .. } = &info.source {
            if let Some(found) = self.cached_file(info) {
                return Resolved::Ready(found);
            }
            let Some(local) = self.local_of(info) else {
                return Resolved::Missing(
                    "Complete model file not found in HF cache or models dir",
                );
            };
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

    /// Remove every file belonging to the model: all cached copies of the file
    /// in use (for Hugging Face sources) and the models-directory file and its partial.
    /// A Hugging Face model only takes a models-directory file proven to be its
    /// own, since another model may have one of the same name. Returns whether
    /// anything was removed; files already gone are fine.
    /// Fails when a file of the model is still there afterwards; a different
    /// one of the same name may be.
    pub(super) fn erase(&self, info: &ModelInfo) -> io::Result<bool> {
        let record = match &info.source {
            // Another file of the same name in the catalog's download
            // repository is not the catalog's.
            ModelSource::HuggingFace { repo_id, .. } if crate::catalog::lists(&info.id) => {
                crate::catalog::file_record(repo_id, &info.filename)
            }
            _ => None,
        };
        let mut copies = self.copies(info);
        if record.is_none() {
            // Of several versions in the cache, only the one that was in use.
            if let Some(used) = copies.iter().find(|copy| copy.is_file()).cloned() {
                copies.retain(|copy| !copy.is_file() || hf_cache::same_content(copy, &used));
            }
        }
        let removed = self.remove_files(info, record, &copies)?;
        let elsewhere = record.and_then(|(sha256, size)| {
            hf_cache::find_equivalent(&self.caches, &info.filename, sha256, size)
        });
        if copies.iter().any(|copy| copy.is_file())
            || elsewhere.is_some()
            || self.local_of(info).is_some()
        {
            return Err(io::Error::other(format!(
                "A file of {} is still on disk. It could not be verified as safe to delete.",
                info.filename
            )));
        }
        Ok(removed)
    }

    /// Whether the folder `path` is in really is in the models folder: a linked
    /// subfolder leads to files that belong to something else.
    fn owns_folder_of(&self, path: &Path) -> bool {
        let folder = path.parent().map(fs::canonicalize);
        match (fs::canonicalize(&self.models_dir), folder) {
            (Ok(models), Some(Ok(folder))) => folder.starts_with(models),
            _ => false,
        }
    }

    /// `record` is the catalog's sha256 and size for a catalog model.
    fn remove_files(
        &self,
        info: &ModelInfo,
        record: Option<(&str, u64)>,
        copies: &[PathBuf],
    ) -> io::Result<bool> {
        let local = self.local(&info.filename);
        let partial = self.partial(&info.filename);
        let mut doomed = Vec::new();
        match &info.source {
            ModelSource::HuggingFace { .. } => {
                // Only a catalog model has mirrors, which write here.
                if !crate::catalog::mirror_fallbacks(&info.id).is_empty() {
                    doomed.push(partial);
                }
                let known: Vec<&str> = record.iter().map(|(sha256, _)| *sha256).collect();
                if is_proven_copy(&local, &known, copies) {
                    doomed.push(local);
                }
            }
            _ => doomed.extend([local, partial]),
        }
        let mut removed = match &info.source {
            ModelSource::HuggingFace { .. } => {
                hf_cache::purge(&self.caches, copies)?
                    | match record {
                        Some((sha256, size)) => {
                            hf_cache::purge_equivalents(&self.caches, &info.filename, sha256, size)?
                        }
                        None => false,
                    }
            }
            _ => false,
        };
        for path in doomed {
            if path.exists() && self.owns_folder_of(&path) {
                log::info!("Deleting model file at: {:?}", path);
                fs::remove_file(&path)?;
                removed = true;
            }
        }
        Ok(removed)
    }
}

/// Whether `file` has a digest in `known`, or the size and digest of one of the
/// cached `copies`.
fn is_proven_copy(file: &Path, known: &[&str], copies: &[PathBuf]) -> bool {
    let Ok(size) = file.metadata().map(|m| m.len()) else {
        return false;
    };
    let same_size: Vec<&PathBuf> = copies
        .iter()
        .filter(|copy| copy.metadata().is_ok_and(|m| m.len() == size))
        .collect();
    if known.is_empty() && same_size.is_empty() {
        return false;
    }
    let Ok(digest) = crate::utils::file_sha256(file) else {
        return false;
    };
    known.iter().any(|k| k.eq_ignore_ascii_case(&digest))
        || same_size.into_iter().any(|copy| {
            hf_cache::blob_sha256(copy)
                .or_else(|| crate::utils::file_sha256(copy).ok())
                .is_some_and(|found| found.eq_ignore_ascii_case(&digest))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    fn catalog_model() -> (ModelInfo, u64) {
        let (desc, quant) = crate::catalog::CATALOG
            .iter()
            .filter_map(|d| Some((d, d.default_file()?)))
            .min_by_key(|(_, file)| file.size_bytes)
            .unwrap();
        let info = desc.to_model_info_for_file(quant, &Default::default());
        (info, quant.size_bytes)
    }

    #[test]
    fn a_hand_placed_file_is_deleted_by_checksum_or_the_delete_fails() {
        let dir = tempfile::TempDir::new().unwrap();
        let layout = Layout::over(dir.path().to_path_buf(), Vec::new());
        let (info, size) = catalog_model();
        let local = dir.path().join(&info.filename);

        // The listed size with other bytes: kept, and the delete says so.
        fs::File::create(&local).unwrap().set_len(size).unwrap();
        assert!(layout.erase(&info).is_err());
        assert!(local.exists());

        fs::write(&local, b"model").unwrap();
        let digest = format!("{:x}", Sha256::digest(b"model"));
        assert!(layout
            .remove_files(&info, Some((&digest, 5)), &layout.copies(&info))
            .unwrap());
        assert!(!local.exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_file_behind_a_linked_folder_is_never_deleted() {
        let dir = tempfile::TempDir::new().unwrap();
        let outside = tempfile::TempDir::new().unwrap();
        let layout = Layout::over(dir.path().to_path_buf(), Vec::new());
        let (mut info, _) = catalog_model();
        info.filename = "quants/m.gguf".into();
        let theirs = outside.path().join("m.gguf");
        fs::write(&theirs, b"model").unwrap();
        let digest = format!("{:x}", Sha256::digest(b"model"));

        std::os::unix::fs::symlink(outside.path(), dir.path().join("quants")).unwrap();
        assert!(!layout
            .remove_files(&info, Some((&digest, 5)), &layout.copies(&info))
            .unwrap());
        assert!(theirs.exists());

        // The same file in a folder of its own does go.
        fs::remove_file(dir.path().join("quants")).unwrap();
        fs::create_dir(dir.path().join("quants")).unwrap();
        let own = dir.path().join("quants/m.gguf");
        fs::write(&own, b"model").unwrap();
        assert!(layout
            .remove_files(&info, Some((&digest, 5)), &layout.copies(&info))
            .unwrap());
        assert!(!own.exists());
    }

    #[cfg(unix)]
    #[test]
    fn another_repository_with_the_same_file_name_never_matches() {
        let cache = tempfile::TempDir::new().unwrap();
        let dir = tempfile::TempDir::new().unwrap();
        let layout = Layout::over(dir.path().to_path_buf(), vec![cache.path().to_path_buf()]);
        let (mut other, _) = catalog_model();
        let ModelSource::HuggingFace { repo_id, .. } = &other.source else {
            panic!("not HF sourced");
        };
        let (sha256, _) = crate::catalog::file_record(repo_id, &other.filename).unwrap();
        let repo = cache
            .path()
            .join(format!("models--{}", repo_id.replace('/', "--")));
        let snapshot = repo.join("snapshots/one");
        fs::create_dir_all(&snapshot).unwrap();
        fs::create_dir_all(repo.join("blobs")).unwrap();
        fs::write(repo.join("blobs").join(sha256), b"x").unwrap();
        let listed = snapshot.join(&other.filename);
        std::os::unix::fs::symlink(repo.join("blobs").join(sha256), &listed).unwrap();

        other.id = format!("someone/else/{}", other.filename);
        other.source = ModelSource::HuggingFace {
            repo_id: "someone/else".into(),
            revision: "main".into(),
        };
        assert!(!layout.holds_complete(&other));
        layout.erase(&other).unwrap();
        assert!(listed.exists(), "the catalog model stays");
    }
}
