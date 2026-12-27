//! The in-memory table of known models and the rules for keeping it in step
//! with the disk.

use super::layout::Layout;
use super::types::dedupe_languages;
use super::{DiskStatus, ModelInfo, ModelSource};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

/// A catalog quant other than the default: the catalog only offers defaults
/// for download, so these entries exist purely because a file was found.
pub(super) fn is_catalog_alternate_quant(repo_id: &str, filename: &str) -> bool {
    crate::catalog::file_in_catalog(filename, Some(repo_id)).is_some_and(|(desc, file)| {
        desc.default_file()
            .is_some_and(|standard| standard.filename != file.filename)
    })
}

/// Entries found only by scanning disk disappear with their file. Catalog
/// defaults and legacy URL models stay, so they can be offered for download.
pub(super) fn vanishes_with_file(model: &ModelInfo) -> bool {
    match &model.source {
        _ if model.is_custom => true,
        ModelSource::HuggingFace { repo_id, .. } => {
            is_catalog_alternate_quant(repo_id, &model.filename)
        }
        _ => false,
    }
}

pub(super) struct Registry {
    models: Mutex<HashMap<String, ModelInfo>>,
    /// Added by link and waiting for a first download: kept without a file.
    held: Mutex<HashSet<String>>,
}

impl Registry {
    pub(super) fn holding(models: HashMap<String, ModelInfo>) -> Self {
        Registry {
            models: Mutex::new(models),
            held: Mutex::default(),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, ModelInfo>> {
        self.models.lock().unwrap()
    }

    pub(super) fn hold(&self, id: &str) {
        self.held.lock().unwrap().insert(id.to_owned());
    }

    pub(super) fn release(&self, id: &str) {
        self.held.lock().unwrap().remove(id);
    }

    pub(super) fn get(&self, id: &str) -> Option<ModelInfo> {
        self.lock().get(id).cloned()
    }

    pub(super) fn copy(&self) -> HashMap<String, ModelInfo> {
        self.lock().clone()
    }

    pub(super) fn remove(&self, id: &str) -> Option<ModelInfo> {
        self.lock().remove(id)
    }

    /// Apply `change` to one entry, returning whether it existed.
    pub(super) fn edit(&self, id: &str, change: impl FnOnce(&mut ModelInfo)) -> bool {
        self.lock().get_mut(id).map(change).is_some()
    }

    /// Add the entries of `found` whose ids are new; returns how many were.
    pub(super) fn absorb(&self, found: HashMap<String, ModelInfo>) -> usize {
        let mut live = self.lock();
        let mut added = 0;
        for (id, info) in found {
            if let std::collections::hash_map::Entry::Vacant(slot) = live.entry(id) {
                slot.insert(info);
                added += 1;
            }
        }
        added
    }

    /// The catalog id a saved id stands for: ids written when a catalog file
    /// was listed under whichever repo owner held it (`<owner>/<repo>/<file>`)
    /// now live under the catalog's own id. `None` when the id is known as it
    /// is, or names no catalog file.
    pub(super) fn catalog_id_for(&self, saved: &str) -> Option<String> {
        let models = self.lock();
        if models.contains_key(saved) {
            return None;
        }
        let (_, filename) = saved.rsplit_once('/')?;
        let (desc, quant) = crate::catalog::file_in_catalog(filename, None)?;
        let ModelSource::HuggingFace { repo_id, .. } = &desc.source else {
            return None;
        };
        let id = format!("{repo_id}/{}", quant.filename);
        models.contains_key(&id).then_some(id)
    }

    pub(super) fn add_if_absent(&self, info: ModelInfo) {
        self.lock().entry(info.id.clone()).or_insert(info);
    }

    /// Add `info`, in place of an entry with its id.
    pub(super) fn put(&self, info: ModelInfo) {
        self.lock().insert(info.id.clone(), info);
    }

    pub(super) fn is_available(&self, id: &str) -> bool {
        self.lock().get(id).is_some_and(|m| m.is_downloaded)
    }

    /// Catalog rank first, then recommended, then accuracy, speed and name.
    pub(super) fn ranked(&self) -> Vec<ModelInfo> {
        let mut all: Vec<ModelInfo> = self.lock().values().cloned().collect();
        all.sort_by(|a, b| {
            crate::catalog::rank_of(&a.id)
                .cmp(&crate::catalog::rank_of(&b.id))
                .then(b.is_recommended.cmp(&a.is_recommended))
                .then(b.accuracy_score.total_cmp(&a.accuracy_score))
                .then(b.speed_score.total_cmp(&a.speed_score))
                .then_with(|| a.name.cmp(&b.name))
        });
        all
    }

    /// Recompute every entry's disk-derived fields. Downloading flags are
    /// cleared (the live download keeps going and the UI re-syncs from its
    /// events); entries that exist only as files and whose file is gone are
    /// dropped unless a download of theirs is in flight.
    pub(super) fn refresh(&self, layout: &Layout, in_flight: &HashSet<String>) {
        // Read under the registry lock: an entry registered while this waited
        // for it is already held by then.
        let mut models = self.lock();
        let held = self.held.lock().unwrap().clone();
        let mut gone = Vec::new();
        for model in models.values_mut() {
            model.is_downloaded = layout.holds_complete(model);
            model.is_downloading = false;
            model.partial_size = layout.partial_bytes(&model.filename);
            let abandoned =
                !model.is_downloaded && !in_flight.contains(&model.id) && !held.contains(&model.id);
            if abandoned && vanishes_with_file(model) {
                gone.push(model.id.clone());
            }
        }
        models.retain(|id, _| !gone.contains(id));
    }

    /// Replace advertised capabilities with what the loaded engine reported.
    /// An empty language list is also what a failed read leaves, so it never
    /// overwrites a known one.
    pub(super) fn apply_runtime(
        &self,
        id: &str,
        streaming: bool,
        translation: bool,
        detection: bool,
        languages: Vec<String>,
    ) {
        let languages = dedupe_languages(languages);
        self.edit(id, |model| {
            model.supports_streaming = streaming;
            model.supports_translation = translation;
            model.supports_language_detection = detection;
            if !languages.is_empty() {
                model.supports_language_selection = languages.len() > 1;
                model.supported_languages = languages;
            }
        });
    }

    /// Mark a model whose file vanished: scan-only entries are removed, the
    /// rest just stop reading as downloaded. Returns `None` for an unknown id,
    /// otherwise whether the entry was removed.
    pub(super) fn mark_gone(&self, id: &str) -> Option<bool> {
        let mut models = self.lock();
        let remove = vanishes_with_file(models.get(id)?);
        if remove {
            models.remove(id);
        } else if let Some(model) = models.get_mut(id) {
            model.is_downloaded = false;
        }
        Some(remove)
    }

    /// Flag a model as downloading or settled after a successful fetch.
    pub(super) fn set_status(&self, id: &str, status: DiskStatus) {
        self.edit(id, |m| {
            m.is_downloading = status.is_downloading;
            m.is_downloaded = status.is_downloaded;
            m.partial_size = status.partial_size;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_added_while_a_rescan_waits_is_kept() {
        let registry = Registry::holding(HashMap::new());
        let dir = tempfile::TempDir::new().unwrap();
        let layout = Layout::over(dir.path().to_path_buf(), Vec::new());
        let (desc, quant) = crate::catalog::CATALOG
            .iter()
            .find_map(|d| Some((d, d.default_file()?)))
            .unwrap();
        let mut entry = desc.to_model_info_for_file(quant, &Default::default());
        entry.id = "someone/added/model.gguf".into();
        entry.filename = "model.gguf".into();
        entry.is_custom = true;
        let id = entry.id.clone();

        std::thread::scope(|scope| {
            let mut models = registry.lock();
            scope.spawn(|| registry.refresh(&layout, &Default::default()));
            std::thread::sleep(std::time::Duration::from_millis(200));
            registry.hold(&id);
            models.insert(id.clone(), entry);
        });
        assert!(registry.get(&id).is_some());
    }
}
