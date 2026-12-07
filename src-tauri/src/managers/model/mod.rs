//! The model registry: what models exist, which are on disk, and how they are
//! fetched, listed, resolved and removed. `ModelManager` is the app-facing
//! shell; the pieces it composes live in the submodules.

mod fetch;
mod hf_cache;
mod lang;
mod layout;
mod progress;
mod registry;
mod retired;
mod scan;
mod types;

pub(crate) mod download;

use crate::managers::model_capabilities::CapabilityProbe;
use crate::settings::{get_settings, write_settings};
use anyhow::{anyhow, Result};
use hf_hub::api::tokio::CancellationToken;
use layout::{Layout, Resolved};
use log::{debug, info, warn};
use registry::Registry;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager};
use types::Advertised;

pub(crate) use hf_cache::active_hf_cache_dir;
pub use lang::effective_language;
pub(crate) use lang::{canonical_language_code, supported_code};
pub use progress::LANGUAGE_DETECTOR_ID;
pub(crate) use types::default_quant_file;
pub use types::{
    DiskStatus, DownloadProgress, ModelDescriptor, ModelInfo, ModelSource, QuantFile, RetiredModel,
};

use progress::ProgressTarget;

/// Releases the single rescan slot when dropped, on every exit path.
struct RescanSlot<'a>(&'a AtomicBool);

impl Drop for RescanSlot<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

type CancelTable = Mutex<HashMap<String, CancellationToken>>;

/// An active transfer's registration: the model reads as downloading and a
/// cancel token is on file. Unless `complete`d, dropping it undoes both.
struct InFlight<'a> {
    registry: &'a Registry,
    tokens: &'a CancelTable,
    id: String,
    live: bool,
}

impl InFlight<'_> {
    /// The transfer succeeded: drop its cancel token, keep the registry state
    /// the caller set, and tell the page.
    fn complete(mut self, app: &AppHandle) {
        self.live = false;
        self.tokens.lock().unwrap().remove(&self.id);
        let _ = app.emit("model-download-complete", &self.id);
    }
}

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        if self.live {
            self.registry.edit(&self.id, |m| m.is_downloading = false);
            self.tokens.lock().unwrap().remove(&self.id);
        }
    }
}

pub struct ModelManager {
    app_handle: AppHandle,
    layout: Layout,
    registry: Registry,
    tokens: CancelTable,
    rescanning: AtomicBool,
    /// One language detector transfer at a time, however many downloads want it.
    detector_lock: tokio::sync::Mutex<()>,
}

impl ModelManager {
    pub fn new(app_handle: &AppHandle) -> Result<Self> {
        let models_dir = crate::portable::app_data_dir(app_handle)
            .map_err(|e| anyhow!("Failed to get app data dir: {}", e))?
            .join("models");
        fs::create_dir_all(&models_dir)?;

        let layout = Layout::new(models_dir);
        let mut found = HashMap::new();
        scan::seed_catalog(&mut found);
        if let Err(e) = scan::scan_models_dir(layout.models_dir(), &mut found) {
            warn!("Failed to discover custom models: {}", e);
        }
        scan::scan_caches(layout.caches(), &mut found);

        let manager = ModelManager {
            app_handle: app_handle.clone(),
            layout,
            registry: Registry::holding(found),
            tokens: Mutex::new(HashMap::new()),
            rescanning: AtomicBool::new(false),
            detector_lock: tokio::sync::Mutex::new(()),
        };
        manager.migrate_bundled_models()?;
        manager.sync_with_disk();
        manager.settle_selection()?;
        Ok(manager)
    }

    pub fn get_available_models(&self) -> Vec<ModelInfo> {
        self.registry.ranked()
    }

    pub fn get_model_info(&self, model_id: &str) -> Option<ModelInfo> {
        self.registry.get(model_id)
    }

    /// Re-run the disk scans so models dropped in or downloaded elsewhere show
    /// up without a restart. Additive: existing entries keep their values,
    /// including runtime-reconciled capabilities. The walk and header probes
    /// run on a copy, off the registry lock. Concurrent calls coalesce.
    pub fn rescan_local_models(&self) -> Result<()> {
        if self.rescanning.swap(true, Ordering::SeqCst) {
            debug!("Model rescan already in progress; skipping");
            return Ok(());
        }
        let _slot = RescanSlot(&self.rescanning);

        let mut copy = self.registry.copy();
        if let Err(e) = scan::scan_models_dir(self.layout.models_dir(), &mut copy) {
            warn!("Rescan: failed to discover custom models: {}", e);
        }
        scan::scan_caches(self.layout.caches(), &mut copy);
        let added = self.registry.absorb(copy);

        self.sync_with_disk();
        self.settle_selection()?;
        if added > 0 {
            info!("Model rescan discovered {} new model(s)", added);
        }
        let _ = self.app_handle.emit("models-updated", ());
        Ok(())
    }

    /// Replace a model's advertised capabilities with what the loaded engine
    /// reports. This matters most for streaming, language detection and the
    /// language set, which feed [`effective_language`] and the streaming gate.
    pub fn set_runtime_capabilities(
        &self,
        id: &str,
        streaming: bool,
        translation: bool,
        detection: bool,
        languages: Vec<String>,
    ) {
        self.registry
            .apply_runtime(id, streaming, translation, detection, languages);
    }

    fn migrate_bundled_models(&self) -> Result<()> {
        for filename in ["ggml-small.bin"] {
            let shipped = self.app_handle.path().resolve(
                format!("resources/models/{filename}"),
                tauri::path::BaseDirectory::Resource,
            );
            let Ok(shipped) = shipped else { continue };
            let target = self.layout.local(filename);
            if shipped.exists() && !target.exists() {
                info!("Migrating bundled model {} to user directory", filename);
                fs::copy(&shipped, &target)?;
                info!("Successfully migrated {}", filename);
            }
        }
        Ok(())
    }

    pub fn get_retired_models(&self) -> Vec<RetiredModel> {
        retired::listing(self.layout.models_dir())
    }

    pub fn delete_retired_model(&self, model_id: &str) -> Result<()> {
        retired::purge(self.layout.models_dir(), model_id)
    }

    /// Recompute every entry's disk-derived fields.
    fn sync_with_disk(&self) {
        let in_flight: HashSet<String> = self.tokens.lock().unwrap().keys().cloned().collect();
        self.registry.refresh(&self.layout, &in_flight);
    }

    /// Drop a saved selection whose files are gone, and, once onboarding is
    /// done, pick the best downloaded model when nothing is selected.
    fn settle_selection(&self) -> Result<()> {
        let mut settings = get_settings(&self.app_handle);
        let mut chosen = settings.selected_model.clone();

        // A saved id from when this catalog file was listed under another
        // repo owner now maps to the catalog entry.
        if let Some(catalog_id) = self.registry.catalog_id_for(&chosen) {
            info!(
                "Selected model '{}' is catalog model '{}'; remapping",
                chosen, catalog_id
            );
            settings.selected_model = catalog_id.clone();
            write_settings(&self.app_handle, settings.clone());
            chosen = catalog_id;
        }

        // A retired model on disk stays selected so the frontend can offer its
        // replacement; it is not in the registry and cannot load.
        if !chosen.is_empty()
            && !self.registry.is_available(&chosen)
            && !retired::is_retired_and_present(self.layout.models_dir(), &chosen)
        {
            info!(
                "Selected model '{}' is not available on disk; clearing selection",
                chosen
            );
            settings.selected_model.clear();
            write_settings(&self.app_handle, settings.clone());
        }

        // Onboarding presents the first choice explicitly.
        if !settings.onboarding_completed {
            debug!("Skipping model auto-selection until onboarding is complete");
            return Ok(());
        }
        if settings.selected_model.is_empty() {
            if let Some(best) = self.registry.ranked().into_iter().find(|m| m.is_downloaded) {
                info!("Auto-selecting model: {} ({})", best.id, best.name);
                settings.selected_model = best.id.clone();
                write_settings(&self.app_handle, settings);
                info!("Successfully auto-selected model: {}", best.id);
            }
        }
        Ok(())
    }

    /// Mark the model as downloading and file a cancel token for it.
    fn begin_transfer(&self, id: &str) -> (CancellationToken, InFlight<'_>) {
        self.registry.edit(id, |m| m.is_downloading = true);
        let token = CancellationToken::new();
        self.tokens
            .lock()
            .unwrap()
            .insert(id.to_owned(), token.clone());
        let claim = InFlight {
            registry: &self.registry,
            tokens: &self.tokens,
            id: id.to_owned(),
            live: true,
        };
        (token, claim)
    }

    pub async fn download_model(&self, model_id: &str) -> Result<()> {
        let info = self
            .registry
            .get(model_id)
            .ok_or_else(|| anyhow!("Model not found: {}", model_id))?;
        let (url, sha256) = match &info.source {
            ModelSource::HuggingFace { repo_id, revision } => {
                return self.download_hf_model(&info, repo_id, revision).await;
            }
            ModelSource::Local => return Err(anyhow!("No download source for model")),
            ModelSource::Url { url, sha256 } => (url, sha256),
        };
        let finished = self.layout.local(&info.filename);
        let partial = self.layout.partial(&info.filename);
        if finished.exists() {
            let _ = fs::remove_file(&partial);
            self.sync_with_disk();
            return Ok(());
        }

        let (token, claim) = self.begin_transfer(model_id);
        // A URL source has no authoritative size: the server's content-length
        // stands in for it.
        let outcome = self
            .download_http_resumable(
                &ProgressTarget::own(model_id),
                url,
                &partial,
                None,
                sha256.as_deref(),
                &token,
            )
            .await?;
        if matches!(outcome, download::HttpDownloadOutcome::Cancelled) {
            info!("Download cancelled for: {}", model_id);
            return Ok(());
        }
        fs::rename(&partial, &finished)?;

        self.registry.set_status(
            model_id,
            DiskStatus {
                is_downloaded: true,
                ..DiskStatus::default()
            },
        );
        claim.complete(&self.app_handle);
        info!(
            "Successfully downloaded model {} to {:?}",
            model_id, finished
        );
        Ok(())
    }

    /// List a file picked from a Hugging Face link, ready for
    /// [`Self::download_model`]. Same id and shape as the cache scan gives it
    /// after a restart. Returns the id.
    pub fn register_hf_link_model(
        &self,
        repo_id: &str,
        revision: &str,
        filename: &str,
        size_bytes: u64,
        probe: &CapabilityProbe,
    ) -> String {
        let id = format!("{repo_id}/{filename}");
        let entry = ModelInfo::unrated(
            id.clone(),
            scan::display_name(probe)
                .unwrap_or_else(|| filename.trim_end_matches(".gguf").to_owned()),
            format!("From Hugging Face: {repo_id}"),
            filename.to_owned(),
            ModelSource::HuggingFace {
                repo_id: repo_id.to_owned(),
                revision: revision.to_owned(),
            },
            size_bytes,
            Advertised::from_probe(probe),
        );
        self.registry.add_if_absent(entry);
        self.sync_with_disk();
        id
    }

    pub fn delete_model(&self, model_id: &str) -> Result<()> {
        debug!("ModelManager: delete_model called for: {}", model_id);
        let info = self
            .registry
            .get(model_id)
            .ok_or_else(|| anyhow!("Model not found: {}", model_id))?;

        // Only this entry's own file goes (every cached copy of it); other
        // quants of the repo are separate entries. A file that cannot be
        // removed fails the delete, and the entry keeps reading as downloaded
        // while any copy remains. Files already gone are not a failure.
        if !self.layout.erase(&info)? {
            debug!(
                "ModelManager: no files found on disk for {}; clearing stale entry",
                model_id
            );
        }
        let (forget, resync) = match &info.source {
            ModelSource::HuggingFace { repo_id, .. } => (
                registry::is_catalog_alternate_quant(repo_id, &info.filename),
                true,
            ),
            _ => (info.is_custom, !info.is_custom),
        };
        if forget {
            self.registry.remove(model_id);
        }
        if resync {
            self.sync_with_disk();
        }
        let _ = self.app_handle.emit("model-deleted", model_id);
        Ok(())
    }

    pub fn get_model_path(&self, model_id: &str) -> Result<PathBuf> {
        let info = self
            .registry
            .get(model_id)
            .ok_or_else(|| anyhow!("Model not found: {}", model_id))?;
        if !info.is_downloaded {
            return Err(anyhow!("Model not available: {}", model_id));
        }
        if info.is_downloading {
            return Err(anyhow!("Model is currently downloading: {}", model_id));
        }
        match self.layout.resolve(&info) {
            Resolved::Ready(path) => Ok(path),
            Resolved::Incomplete => Err(anyhow!("Model file is incomplete: {}", model_id)),
            Resolved::Missing(what) => {
                self.forget_vanished(model_id);
                Err(anyhow!("{}: {}", what, model_id))
            }
        }
    }

    /// React to a model whose file turned out to be gone. Narrower than a
    /// rescan, so an unrelated in-flight download is left alone.
    fn forget_vanished(&self, model_id: &str) {
        match self.registry.mark_gone(model_id) {
            None => return,
            Some(true) => info!("Removing vanished discovered model '{}'", model_id),
            Some(false) => info!("Marking model '{}' as unavailable on disk", model_id),
        }
        // The saved selection stays: a loaded engine may still work, and a
        // re-download restores the model. Startup and Rescan clean up.
        let _ = self.app_handle.emit("models-updated", ());
    }

    /// The spoken-language detector's file, when fully on disk.
    pub fn language_detector_path(&self) -> Option<PathBuf> {
        let det = crate::catalog::LANGUAGE_DETECTOR.as_ref()?;
        self.layout
            .cached(&det.repo_id, &det.revision, &det.filename)
            .or_else(|| Some(self.layout.local(&det.filename)).filter(|p| p.is_file()))
    }

    pub fn cancel_download(&self, model_id: &str) -> Result<()> {
        debug!("ModelManager: cancel_download called for: {}", model_id);
        match self.tokens.lock().unwrap().get(model_id) {
            Some(token) => {
                token.cancel();
                info!("Cancellation token triggered for: {}", model_id);
            }
            None => warn!("No active download found for: {}", model_id),
        }
        self.registry.edit(model_id, |m| m.is_downloading = false);
        self.sync_with_disk();
        let _ = self.app_handle.emit("model-download-cancelled", model_id);
        info!("Download cancellation initiated for: {}", model_id);
        Ok(())
    }
}

#[cfg(test)]
mod behaviour_tests;
