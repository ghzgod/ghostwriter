//! AI cleanup: tidy a transcript (fillers, punctuation, self-corrections) with
//! a model, either one Ghostwriter downloads and runs itself or the user's own
//! OpenAI-compatible server.

pub mod boundary_guard;
pub mod catalog;
pub mod commands;
pub mod engine;
pub mod native;
mod owners;
#[cfg(test)]
mod prompt_snapshots;
mod protected_spellings;
pub mod server;
mod server_health;

use crate::managers::model::download::{HttpDownloadEvent, HttpDownloadOutcome};
use crate::managers::model::{DownloadProgress, ModelManager};
use crate::notices::{self, Notice, NoticeCode, NoticeSource};
use crate::settings::{
    get_settings, update_settings, AppSettings, CleanupRunsOn, WordAlias, DEFAULT_CLEANUP_PROMPT,
};
use catalog::{CatalogModel, PromptFormat};
use hf_hub::api::tokio::CancellationToken;
use log::{debug, error, info, warn};
use serde::{Deserialize, Serialize};
use specta::Type;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager};

/// Strip invisible Unicode characters that some models insert.
pub(crate) fn strip_invisible_chars(s: &str) -> String {
    s.replace(['\u{200B}', '\u{200C}', '\u{200D}', '\u{FEFF}'], "")
}

/// Strip a leading `<think>...</think>` block. Some servers can't disable
/// reasoning, and some put the reasoning text into `content`; without this the
/// user would get the model's chain of thought pasted along with the text.
pub(crate) fn strip_think_block(s: &str) -> &str {
    if let Some(rest) = s.trim_start().strip_prefix("<think>") {
        if let Some(end) = rest.find("</think>") {
            return rest[end + "</think>".len()..].trim_start();
        }
    }
    s
}

/// A system prompt from the user's prompt text. An old `${output}`
/// placeholder is dropped, since the transcript goes in as the user message.
pub(crate) fn build_system_prompt(prompt: &str) -> String {
    prompt.replace("${output}", "").trim().to_string()
}

/// Most High-priority words named to the model; more only crowd the prompt.
const PROTECTED_WORDS_CAP: usize = 40;

/// The line that names the words cleanup must never change: "Never change
/// these words: X, Y". Empty when no word is High priority.
fn protected_words_line(words: &[String]) -> Option<String> {
    if words.is_empty() {
        return None;
    }
    let list = words
        .iter()
        .take(PROTECTED_WORDS_CAP)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    Some(format!("Never change these words: {list}"))
}

/// Most by-context entries named to the model.
const BY_CONTEXT_CAP: usize = 20;

/// Whether Proofreading is on with a model that can be told about by-context
/// entries. A built-in model trained on one fixed prompt can't be, so the text
/// pipeline keeps those entries.
pub(crate) fn decides_by_context(settings: &AppSettings) -> bool {
    let builtin = settings.cleanup_model_id.as_deref().and_then(catalog::find);
    let takes_a_prompt =
        |m: &CatalogModel| m.format == PromptFormat::Chat && m.system_prompt.is_none();
    settings.post_process_enabled
        && match settings.cleanup_runs_on {
            CleanupRunsOn::BuiltIn => builtin.is_some_and(takes_a_prompt),
            // The built-in model proofreads while the server isn't answering.
            CleanupRunsOn::OwnServer if server_health::is_down(&settings.cleanup_server_url) => {
                builtin.is_none_or(takes_a_prompt)
            }
            CleanupRunsOn::OwnServer | CleanupRunsOn::Provider => true,
        }
}

/// The by-context phrases named to the model, each with its word: the first
/// [`BY_CONTEXT_CAP`]. The text pipeline leaves these to it while
/// [`decides_by_context`] and settles the rest itself. An entry with context
/// words is settled by them instead.
pub(crate) fn by_context_pairs(aliases: &[WordAlias]) -> Vec<(&str, &str)> {
    aliases
        .iter()
        .filter(|alias| alias.waits_for_proofreading())
        .flat_map(|alias| {
            let word = alias.word.as_str();
            alias.heard.iter().map(move |heard| (heard.as_str(), word))
        })
        .take(BY_CONTEXT_CAP)
        .collect()
}

/// The line that hands them over: "\"coast writer\" may be Ghostwriter", so the
/// model decides from the sentence. Empty when nothing is left to it.
fn by_context_line(settings: &AppSettings) -> Option<String> {
    let aliases = settings.effective_dictionary().aliases;
    let pairs: Vec<String> = by_context_pairs(&aliases)
        .into_iter()
        .map(|(heard, word)| format!("\"{heard}\" may be {word}"))
        .collect();
    if pairs.is_empty() {
        return None;
    }
    Some(format!(
        "Possibly misheard, write the word only where the sentence means it: {}",
        pairs.join("; ")
    ))
}

/// The lines every prompt gets from the dictionary: the words never to
/// change, then the by-context entries.
fn dictionary_lines(settings: &AppSettings) -> Vec<String> {
    protected_words_line(&settings.protected_words())
        .into_iter()
        .chain(by_context_line(settings))
        .collect()
}

/// The prompt with the "Never change these words" line added after it, when
/// any dictionary word is High priority, and the by-context entries. Every
/// Ghost Edit path uses this.
fn with_protected_words(prompt: String, settings: &AppSettings) -> String {
    let lines = dictionary_lines(settings);
    if lines.is_empty() {
        return prompt;
    }
    format!("{prompt}\n\n{}", lines.join("\n\n"))
}

/// The prompt with the High-priority dictionary words (kept exactly as
/// written) and the learned spellings (see Ask When Unsure) added as short
/// lines, so cleanup keeps them as the person writes them.
fn with_personal_spellings(prompt: String, settings: &AppSettings) -> String {
    let prompt = with_protected_words(prompt, settings);
    match crate::unsure::personal_spellings_line() {
        Some(line) => format!("{prompt}\n\n{line}"),
        None => prompt,
    }
}

/// One built-in model as the settings page lists it.
#[derive(Clone, Debug, Serialize, Deserialize, Type)]
pub struct CleanupModelInfo {
    pub id: String,
    pub name: String,
    pub size: u64,
    pub downloaded: bool,
    pub downloading: bool,
    /// Percent of the file already on disk from an interrupted download.
    pub partial_progress: Option<f64>,
    /// Why the last download failed.
    pub error: Option<String>,
    /// Percent error on the evaluation set; lower is better.
    pub accuracy_error_pct: f64,
    /// Evaluation cases it failed outright, out of 40.
    pub hard_failures: u32,
    /// Milliseconds to clean 30 words.
    pub ms_30_words: u32,
    pub license: String,
    pub is_default: bool,
    /// This is the model cleanup uses.
    pub in_use: bool,
    /// Added by the user from a Hugging Face link; it has no evaluation scores.
    pub custom: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, Type)]
pub struct CleanupDownloadFailed {
    pub model_id: String,
    pub error: String,
}

/// Owns the built-in cleanup: the engine, the models and their downloads.
pub struct CleanupManager {
    app: AppHandle,
    /// `<app data>/cleanup-engine`
    engine_root: PathBuf,
    /// `<app data>/cleanup-models`
    models_dir: PathBuf,
    /// Which file each added model owns in `models_dir`.
    owners: Mutex<owners::Owners>,
    /// Held while the engine is downloaded and installed: two downloads would
    /// share its files.
    engine_install: tokio::sync::Mutex<()>,
    server: Arc<server::CleanupServer>,
    downloads: Mutex<HashMap<String, CancellationToken>>,
    /// Percent done of each running download, engine and model together.
    percents: Mutex<HashMap<String, f64>>,
    errors: Mutex<HashMap<String, String>>,
}

struct DownloadSlot<'a> {
    manager: &'a CleanupManager,
    id: String,
}

impl Drop for DownloadSlot<'_> {
    fn drop(&mut self) {
        if let Ok(mut downloads) = self.manager.downloads.lock() {
            downloads.remove(&self.id);
        }
        if let Ok(mut percents) = self.manager.percents.lock() {
            percents.remove(&self.id);
        }
    }
}

/// The file records, completed for models installed before there were any.
fn owned_files(dir: &std::path::Path, added: &[catalog::CustomCleanupModel]) -> owners::Owners {
    let mut owned = owners::load(dir);
    let models: Vec<_> = added
        .iter()
        .map(|m| owners::Added {
            id: &m.id,
            plain: m.file.replace('/', "__"),
            size: m.size,
            sha256: &m.sha256,
        })
        .collect();
    let reserved: Vec<_> = catalog::CATALOG.iter().map(|m| m.local_name()).collect();
    let before = owned.clone();
    let length = |name: &str| std::fs::metadata(dir.join(name)).ok().map(|m| m.len());
    let digest = |name: &str| crate::utils::file_sha256(&dir.join(name)).ok();
    owners::drop_wrong(&mut owned, &models, &reserved);
    owners::drop_unproven(&mut owned, &models, length, digest);
    owners::assign(&mut owned, &models, &reserved, length, digest);
    if owned != before {
        owners::save(dir, &owned);
    }
    owned
}

impl CleanupManager {
    pub fn new(app: &AppHandle) -> anyhow::Result<Self> {
        let data = crate::portable::app_data_dir(app)
            .map_err(|e| anyhow::anyhow!("Failed to get app data dir: {e}"))?;
        let engine_root = data.join("cleanup-engine");
        let models_dir = data.join("cleanup-models");
        std::fs::create_dir_all(&engine_root)?;
        std::fs::create_dir_all(&models_dir)?;
        // Leftovers of an interrupted install.
        let _ = std::fs::remove_dir_all(
            engine_root.join(format!("{}.installing", engine::ENGINE_BUILD)),
        );
        // A crash can leave an engine running; end it before anything starts one.
        server::kill_orphan(
            &engine_root.join(server::PID_FILE_NAME),
            &engine::server_binary(&engine_root),
        );
        let added = get_settings(app).cleanup_custom_models;
        catalog::custom::set(&added);
        let owners = owned_files(&models_dir, &added);
        Ok(Self {
            owners: Mutex::new(owners),
            engine_install: tokio::sync::Mutex::new(()),
            app: app.clone(),
            engine_root,
            models_dir,
            server: Arc::new(server::CleanupServer::default()),
            downloads: Mutex::new(HashMap::new()),
            percents: Mutex::new(HashMap::new()),
            errors: Mutex::new(HashMap::new()),
        })
    }

    /// Where Ghost Edit models are stored.
    pub fn models_dir(&self) -> &std::path::Path {
        &self.models_dir
    }

    /// Add a model the user picked from a Hugging Face link. It is listed at
    /// once; the caller starts its download. Two versions of a file share one
    /// place, so the second is refused while the first is there.
    pub fn add_custom_model(
        &self,
        model: catalog::CustomCleanupModel,
    ) -> Result<(), crate::hf_link::LinkError> {
        use crate::hf_link::LinkError;
        let listed = get_settings(&self.app)
            .cleanup_custom_models
            .into_iter()
            .find(|listed| listed.id == model.id);
        if let Some(listed) = listed.filter(|listed| !listed.same_file(&model)) {
            if let Some(known) = catalog::find(&listed.id) {
                if self.is_downloaded(known) || self.is_downloading(known.id) {
                    return Err(LinkError::OtherVersionAdded);
                }
                // The new file can't go on from half of the other one.
                if let Err(err) = std::fs::remove_file(self.partial_path(known)) {
                    if err.kind() != std::io::ErrorKind::NotFound {
                        error!("Could not remove an unfinished download: {err}");
                        return Err(LinkError::SaveFailed);
                    }
                }
            }
        }
        {
            let mut owned = self.owners.lock().unwrap_or_else(|e| e.into_inner());
            if !owners::register(&mut owned, &model.id) {
                error!("No file name is free for '{}'", model.id);
                return Err(LinkError::SaveFailed);
            }
            owners::save(&self.models_dir, &owned);
        }
        update_settings(&self.app, |settings| {
            settings.cleanup_custom_models.retain(|m| m.id != model.id);
            settings.cleanup_custom_models.push(model);
            catalog::custom::set(&settings.cleanup_custom_models);
        });
        let _ = self.app.emit("cleanup-models-updated", ());
        Ok(())
    }

    /// The file name `model` owns: its recorded one for an added model.
    fn file_name(&self, model: &CatalogModel) -> String {
        if !catalog::is_custom(model.id) {
            return model.local_name();
        }
        self.owners
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(model.id)
            .cloned()
            .unwrap_or_else(|| owners::nowhere(model.id))
    }

    /// Whether `model` has a file of its own to be downloaded to.
    fn has_file_name(&self, model: &CatalogModel) -> bool {
        !catalog::is_custom(model.id)
            || self
                .owners
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains_key(model.id)
    }

    fn model_path(&self, model: &CatalogModel) -> PathBuf {
        self.models_dir.join(self.file_name(model))
    }

    fn partial_path(&self, model: &CatalogModel) -> PathBuf {
        self.models_dir
            .join(format!("{}.partial", self.file_name(model)))
    }

    fn is_downloaded(&self, model: &CatalogModel) -> bool {
        std::fs::metadata(self.model_path(model)).is_ok_and(|m| m.len() == model.size)
    }

    fn is_downloading(&self, id: &str) -> bool {
        self.downloads.lock().is_ok_and(|d| d.contains_key(id))
    }

    /// Percent done (0 to 100) of a running cleanup download, if one is running.
    /// A download that has not reported yet counts as 0.
    pub(crate) fn download_percent(&self) -> Option<u32> {
        let downloads = self.downloads.lock().ok()?;
        let percents = self.percents.lock().ok()?;
        downloads
            .keys()
            .map(|id| percents.get(id).copied().unwrap_or(0.0))
            .reduce(f64::max)
            // Still downloading, so never quite done.
            .map(|p| p.clamp(0.0, 99.0) as u32)
    }

    pub fn get_models(&self) -> Vec<CleanupModelInfo> {
        let settings = get_settings(&self.app);
        catalog::all()
            .into_iter()
            .map(|m| {
                let downloaded = self.is_downloaded(m);
                let partial = std::fs::metadata(self.partial_path(m))
                    .ok()
                    .filter(|_| !downloaded)
                    .map(|meta| (meta.len() as f64 / m.size as f64 * 100.0).min(100.0));
                CleanupModelInfo {
                    id: m.id.to_string(),
                    name: m.name.to_string(),
                    size: m.size,
                    downloaded,
                    downloading: self.is_downloading(m.id),
                    partial_progress: partial,
                    error: self.errors.lock().ok().and_then(|e| e.get(m.id).cloned()),
                    accuracy_error_pct: m.error_pct,
                    hard_failures: m.hard_failures,
                    ms_30_words: m.ms_30_words,
                    license: m.license.to_string(),
                    is_default: m.is_default,
                    in_use: settings.cleanup_model_id.as_deref() == Some(m.id),
                    custom: catalog::is_custom(m.id),
                }
            })
            .collect()
    }

    /// The downloaded model cleanup would use, if any.
    fn selected_model(&self, settings: &AppSettings) -> Option<&'static CatalogModel> {
        let model = catalog::find(settings.cleanup_model_id.as_deref()?)?;
        self.is_downloaded(model).then_some(model)
    }

    /// Whether the built-in cleanup has nothing to run on: the engine or the
    /// selected model is not downloaded.
    pub(crate) fn builtin_not_installed(&self, settings: &AppSettings) -> bool {
        not_installed(
            engine::is_installed(&self.engine_root),
            self.selected_model(settings).is_some(),
        )
    }

    /// Quietly turns AI cleanup off when the built-in cleanup has nothing to
    /// run on and nothing is being downloaded. Returns whether it did.
    pub(crate) fn switch_off_if_missing(&self) -> bool {
        let settings = get_settings(&self.app);
        // A lock failure counts as "a download may be running".
        let idle = self.downloads.lock().is_ok_and(|d| d.is_empty());
        if !should_switch_off(
            settings.post_process_enabled,
            settings.cleanup_runs_on,
            self.builtin_not_installed(&settings),
            idle,
        ) {
            return false;
        }
        update_settings(&self.app, |settings| settings.post_process_enabled = false);
        let _ = self.app.emit(
            "settings-changed",
            serde_json::json!({ "setting": "post_process_enabled", "value": false }),
        );
        info!("Proofreading turned off: no model is downloaded");
        true
    }

    /// Whether the built-in engine should be up now.
    /// That is when it runs on the built-in model, or on the user's server while
    /// the server isn't answering.
    fn engine_wanted(&self, settings: &AppSettings) -> Option<&'static CatalogModel> {
        let wanted = match settings.cleanup_runs_on {
            CleanupRunsOn::BuiltIn => true,
            CleanupRunsOn::OwnServer => server_health::is_down(&settings.cleanup_server_url),
            CleanupRunsOn::Provider => false,
        };
        if !settings.post_process_enabled || !wanted {
            return None;
        }
        if !engine::is_installed(&self.engine_root) {
            return None;
        }
        self.selected_model(settings)
    }

    /// Starts the engine for `model` in a task of its own, so a caller that gives
    /// up (a time limit) doesn't cancel the load half way.
    async fn ensure_engine(
        self: &Arc<Self>,
        model: &'static CatalogModel,
    ) -> Result<server::Endpoint, String> {
        let me = Arc::clone(self);
        let task = tauri::async_runtime::spawn(async move {
            let result = me
                .server
                .ensure(
                    &me.engine_root,
                    &engine::server_binary(&me.engine_root),
                    &me.model_path(model),
                    model.id,
                )
                .await;
            match &result {
                Ok(_) => notices::clear_matching(
                    &me.app,
                    NoticeSource::Model,
                    Some(NoticeCode::CleanupEngineFailed),
                ),
                Err(e) => {
                    error!("Cleanup engine failed to start: {e}");
                    notices::raise(
                        &me.app,
                        Notice::new(NoticeCode::CleanupEngineFailed, NoticeSource::Model)
                            .with_detail(e.clone()),
                    );
                }
            }
            result
        });
        task.await
            .map_err(|e| format!("The Proofreading engine task failed: {e}"))?
    }

    /// Brings the engine in line with the settings: up when wanted, else stopped.
    pub fn reconcile(self: &Arc<Self>) {
        let me = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            let settings = get_settings(&me.app);
            match me.engine_wanted(&settings) {
                Some(model) => {
                    let _ = me.ensure_engine(model).await;
                }
                None => me.server.stop(&me.engine_root).await,
            }
        });
    }

    /// Loads the engine ahead of need. Never blocks the caller.
    pub fn prewarm(self: &Arc<Self>) {
        let settings = get_settings(&self.app);
        if let Some(model) = self.engine_wanted(&settings) {
            let me = Arc::clone(self);
            tauri::async_runtime::spawn(async move {
                let _ = me.ensure_engine(model).await;
            });
        }
    }

    /// Stops the engine for good; called as the app exits.
    pub fn shutdown(&self) {
        self.server.stop_now(&self.engine_root);
    }

    /// Cleans `raw` on the built-in model.
    pub(crate) async fn clean_builtin(
        self: &Arc<Self>,
        settings: &AppSettings,
        raw: &str,
    ) -> Result<String, String> {
        if !engine::is_installed(&self.engine_root) {
            return Err("The Proofreading engine is not downloaded".to_string());
        }
        let model = self
            .selected_model(settings)
            .ok_or_else(|| "No Proofreading model is downloaded".to_string())?;
        let endpoint = self.ensure_engine(model).await?;
        match model.format {
            PromptFormat::Native => {
                let (base, key) = (endpoint.base_url, endpoint.api_key);
                native::clean_chunked(raw, |chunk, before| {
                    let (base, key) = (base.clone(), key.clone());
                    async move { native::complete(&base, &key, &chunk, before.as_deref()).await }
                })
                .await
            }
            PromptFormat::Chat => crate::llm_client::send_chat_completion(
                &endpoint.base_url,
                &endpoint.api_key,
                model.id,
                Some(match model.system_prompt {
                    // A model with its own fixed system prompt (S1-mini) takes
                    // nothing added.
                    Some(fixed) => fixed.to_string(),
                    None => with_personal_spellings(DEFAULT_CLEANUP_PROMPT.to_string(), settings),
                }),
                format!("{}{raw}", model.user_prefix),
                builtin_chat_options(raw),
            )
            .await
            // The size of what was asked for is the only evidence left of a
            // run-on once the log rolls over, so it travels with the error.
            .map_err(|e| {
                format!(
                    "{e} ({} characters in, {} tokens allowed)",
                    raw.chars().count(),
                    native::max_new_tokens(raw)
                )
            })?
            .ok_or_else(|| "The Proofreading model sent no text".to_string()),
        }
    }

    fn emit_failed(&self, id: &str, error: &str) {
        let _ = self.app.emit(
            "cleanup-download-failed",
            CleanupDownloadFailed {
                model_id: id.to_string(),
                error: error.to_string(),
            },
        );
    }

    /// Downloads a cleanup model, and the engine first when it is missing. The
    /// two report as one progress: bytes done and total across both.
    pub async fn download_model(self: &Arc<Self>, id: &str) -> Result<(), String> {
        let model =
            catalog::find(id).ok_or_else(|| format!("Unknown Proofreading model '{id}'"))?;
        let token = CancellationToken::new();
        {
            let mut downloads = self
                .downloads
                .lock()
                .map_err(|_| "Lock poisoned".to_string())?;
            // Asking again while it runs is not an error: the first call carries on.
            if !claim_download(&mut downloads, id, &token) {
                return Ok(());
            }
        }
        let _slot = DownloadSlot {
            manager: self,
            id: id.to_string(),
        };
        if let Ok(mut errors) = self.errors.lock() {
            errors.remove(id);
        }
        let result = self.download_inner(model, &token).await;
        match result {
            Ok(true) => {
                let _ = self.app.emit("cleanup-download-complete", id);
                self.adopt_first_model(model);
                let _ = self.app.emit("cleanup-models-updated", ());
                Ok(())
            }
            Ok(false) => {
                let _ = self.app.emit("cleanup-download-cancelled", id);
                Ok(())
            }
            Err(e) => {
                error!("Cleanup model download failed for {id}: {e}");
                if let Ok(mut errors) = self.errors.lock() {
                    errors.insert(id.to_string(), e.clone());
                }
                self.emit_failed(id, &e);
                Err(e)
            }
        }
    }

    /// The first model to finish becomes the one in use.
    fn adopt_first_model(self: &Arc<Self>, model: &CatalogModel) {
        update_settings(&self.app, |settings| {
            if settings.cleanup_model_id.is_none() {
                settings.cleanup_model_id = Some(model.id.to_string());
            }
        });
        self.reconcile();
    }

    /// `Ok(true)` finished, `Ok(false)` cancelled.
    async fn download_inner(
        &self,
        model: &'static CatalogModel,
        token: &CancellationToken,
    ) -> Result<bool, String> {
        if !self.has_file_name(model) {
            return Err(format!("No file name is free for '{}'", model.id));
        }
        let engine_archive = if engine::is_installed(&self.engine_root) {
            None
        } else {
            Some(engine::current_archive().ok_or_else(|| {
                "The Proofreading engine is not available for this computer".to_string()
            })?)
        };
        let engine_bytes = engine_archive.map_or(0, |a| a.size);
        let total = engine_bytes + model.size;
        let app = self.app.clone();
        let id = model.id.to_string();
        let percents = &self.percents;
        // One progress for engine and model: bytes done over bytes of both.
        let report = |downloaded: u64, bytes_per_sec: Option<f64>| {
            let progress = DownloadProgress::new(id.clone(), downloaded, total, bytes_per_sec);
            if let Ok(mut percents) = percents.lock() {
                percents.insert(id.clone(), progress.percentage);
            }
            let _ = app.emit("cleanup-download-progress", progress);
        };
        // Tell the page now, so its row shows progress while the engine
        // starts, and picks up where an interrupted download stopped.
        let on_disk = |path: PathBuf| std::fs::metadata(path).map_or(0, |m| m.len());
        let resumed = on_disk(self.partial_path(model))
            + engine_archive.map_or(0, |a| {
                on_disk(self.engine_root.join(format!("{}.partial", a.name)))
            });
        report(resumed.min(total), None);
        let progress = |offset: u64, event: HttpDownloadEvent<'_>| match event {
            HttpDownloadEvent::Progress(p) => report(offset + p.downloaded, p.bytes_per_sec),
            HttpDownloadEvent::VerificationStarted => {
                let _ = app.emit("cleanup-verification-started", &id);
            }
            HttpDownloadEvent::VerificationCompleted => {
                let _ = app.emit("cleanup-verification-completed", &id);
            }
        };

        let installing = match engine_archive {
            Some(_) => tokio::select! {
                turn = self.engine_install.lock() => Some(turn),
                () = token.cancelled() => return Ok(false),
            },
            None => None,
        };
        // Another download can have installed it meanwhile.
        let missing = engine_archive.filter(|_| !engine::is_installed(&self.engine_root));
        if let Some(archive) = missing {
            let archive_path = self.engine_root.join(format!("{}.partial", archive.name));
            let outcome = ModelManager::download_http_resumable_with_events(
                model.id,
                &engine::archive_url(archive),
                &archive_path,
                Some(archive.size),
                None, // checked as a whole in install_archive, which deletes on a mismatch
                token,
                None, // the Hugging Face token never goes to GitHub
                &|e| progress(0, e),
            )
            .await
            .map_err(|e| format!("Engine download failed: {e}"))?;
            if matches!(outcome, HttpDownloadOutcome::Cancelled) {
                return Ok(false);
            }
            let root = self.engine_root.clone();
            tokio::task::spawn_blocking(move || {
                engine::install_archive(&archive_path, archive, &root)
            })
            .await
            .map_err(|e| format!("Engine install task failed: {e}"))?
            .map_err(|e| e.to_string())?;
            info!("Cleanup engine {} installed", engine::ENGINE_BUILD);
        }
        drop(installing);

        let partial = self.partial_path(model);
        let hf_token = crate::hf_auth::saved_token(&self.app);
        let outcome = ModelManager::download_http_resumable_with_events(
            model.id,
            &model.download_url(),
            &partial,
            Some(model.size),
            (!model.sha256.is_empty()).then_some(model.sha256),
            token,
            hf_token.as_deref(),
            &|e| progress(engine_bytes, e),
        )
        .await
        .map_err(|e| e.to_string())?;
        if matches!(outcome, HttpDownloadOutcome::Cancelled) {
            return Ok(false);
        }
        std::fs::rename(&partial, self.model_path(model)).map_err(|e| e.to_string())?;
        Ok(true)
    }

    pub fn cancel_download(&self, id: &str) {
        if let Ok(downloads) = self.downloads.lock() {
            if let Some(token) = downloads.get(id) {
                token.cancel();
                debug!("Cleanup download cancelled: {id}");
            }
        }
    }

    pub fn delete_model(self: &Arc<Self>, id: &str) -> Result<(), String> {
        let model =
            catalog::find(id).ok_or_else(|| format!("Unknown Proofreading model '{id}'"))?;
        self.cancel_download(id);
        for path in [self.model_path(model), self.partial_path(model)] {
            match std::fs::remove_file(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("Could not delete the model: {e}")),
            }
        }
        if get_settings(&self.app).cleanup_model_id.as_deref() == Some(id) {
            let next = catalog::all()
                .into_iter()
                .find(|m| m.id != id && self.is_downloaded(m))
                .map(|m| m.id.to_string());
            update_settings(&self.app, |settings| {
                if settings.cleanup_model_id.as_deref() == Some(id) {
                    settings.cleanup_model_id = next;
                }
            });
        }
        if catalog::is_custom(id) {
            update_settings(&self.app, |settings| {
                settings.cleanup_custom_models.retain(|m| m.id != id);
                catalog::custom::set(&settings.cleanup_custom_models);
            });
            let mut owned = self.owners.lock().unwrap_or_else(|e| e.into_inner());
            owned.remove(id);
            owners::save(&self.models_dir, &owned);
        }
        if let Ok(mut errors) = self.errors.lock() {
            errors.remove(id);
        }
        let _ = self.app.emit("cleanup-model-deleted", id);
        let _ = self.app.emit("cleanup-models-updated", ());
        self.reconcile();
        Ok(())
    }

    pub fn set_model(self: &Arc<Self>, id: &str) -> Result<(), String> {
        let model =
            catalog::find(id).ok_or_else(|| format!("Unknown Proofreading model '{id}'"))?;
        if !self.is_downloaded(model) {
            return Err("Download this model first".to_string());
        }
        update_settings(&self.app, |settings| {
            settings.cleanup_model_id = Some(model.id.to_string())
        });
        let _ = self.app.emit("cleanup-models-updated", ());
        self.reconcile();
        Ok(())
    }
}

/// The user's own server: system prompt from settings, raw text as the user message.
async fn clean_on_own_server(settings: &AppSettings, raw: &str) -> Result<String, String> {
    let url = settings.cleanup_server_url.trim();
    if url.is_empty() {
        return Err("No server address is set".to_string());
    }
    let model = settings.cleanup_server_model.trim();
    if model.is_empty() {
        return Err("No server model is set".to_string());
    }
    let prompt = with_personal_spellings(
        build_system_prompt(settings.effective_cleanup_prompt()),
        settings,
    );
    ask_own_server(settings, url, model, prompt, raw).await
}

/// Whether the user's own server proofreads a word. Neither the user's prompt
/// nor their words go along: nothing was dictated.
async fn own_server_proofreads(settings: &AppSettings) -> bool {
    let url = settings.cleanup_server_url.trim();
    let model = settings.cleanup_server_model.trim();
    let prompt = "Reply with the same word.".to_string();
    !url.is_empty()
        && !model.is_empty()
        && ask_own_server(settings, url, model, prompt, "Hello.")
            .await
            .is_ok()
}

/// One request to the user's own server. A reply without any text is an error,
/// so another model can take over.
async fn ask_own_server(
    settings: &AppSettings,
    url: &str,
    model: &str,
    prompt: String,
    text: &str,
) -> Result<String, String> {
    crate::llm_client::send_chat_completion(
        url,
        settings.cleanup_server_api_key.as_str(),
        model,
        Some(prompt),
        text.to_string(),
        crate::llm_client::ChatOptions {
            disable_reasoning: true,
            ..Default::default()
        },
    )
    .await?
    .filter(|reply| {
        !strip_invisible_chars(strip_think_block(reply))
            .trim()
            .is_empty()
    })
    .ok_or_else(|| "The server sent no text".to_string())
}

/// The built-in model that proofreads when the user's own server doesn't
/// answer, if one is downloaded.
fn server_fallback<'a>(
    settings: &AppSettings,
    builtin: Option<&'a Arc<CleanupManager>>,
) -> Option<&'a Arc<CleanupManager>> {
    builtin.filter(|manager| !manager.builtin_not_installed(settings))
}

/// The time limit ended a run: with a built-in model to use instead, a server
/// that kept it waiting is skipped until it answers again. A run the user
/// canceled says nothing about the server and doesn't come here.
pub(crate) fn ran_out_of_time(settings: &AppSettings, builtin: Option<&Arc<CleanupManager>>) {
    let url = settings.cleanup_server_url.trim();
    if settings.cleanup_runs_on == CleanupRunsOn::OwnServer
        && !url.is_empty()
        && server_fallback(settings, builtin).is_some()
    {
        server_health::record(url, false);
    }
}

/// The user's server, or the built-in model when the server isn't answering
/// and a built-in model is downloaded. A server that fails is skipped until a
/// check finds it answering again (see [`server_health`]).
async fn clean_on_own_server_or_builtin(
    settings: &AppSettings,
    builtin: Option<&Arc<CleanupManager>>,
    raw: &str,
) -> Result<String, String> {
    let url = settings.cleanup_server_url.trim();
    let Some(manager) = server_fallback(settings, builtin) else {
        return clean_on_own_server(settings, raw).await;
    };
    if !server_health::is_down(url) {
        match clean_on_own_server(settings, raw).await {
            Ok(text) => return Ok(text),
            Err(e) => warn!(
                "Proofreading server failed, using the built-in model: {}",
                crate::llm_client::without_server_reply(&e)
            ),
        }
        server_health::record(url, false);
    }
    manager.clean_builtin(settings, raw).await
}

/// Field name of the structured output JSON schema.
const TRANSCRIPTION_FIELD: &str = "transcription";

/// The text of a structured-output reply: its `transcription` field, or the
/// reply as it came when it is not the JSON asked for.
pub(crate) fn extract_structured_text(content: &str) -> String {
    let content = strip_think_block(content);
    match serde_json::from_str::<serde_json::Value>(content) {
        Ok(json) => match json.get(TRANSCRIPTION_FIELD).and_then(|t| t.as_str()) {
            Some(text) => text.to_string(),
            None => content.to_string(),
        },
        Err(_) => content.to_string(),
    }
}

/// The provider's single-prompt text with the protected words line in front,
/// so it never lands after the transcription the prompt ends with.
fn provider_user_prompt(prompt: &str, settings: &AppSettings) -> String {
    let lines = dictionary_lines(settings);
    if lines.is_empty() {
        return prompt.to_string();
    }
    format!("{}\n\n{prompt}", lines.join("\n\n"))
}

/// `prompt` with the transcript in its place, or after it when the prompt was
/// saved without one.
fn with_transcript(prompt: &str, raw: &str) -> String {
    if prompt.contains("${output}") {
        prompt.replace("${output}", raw)
    } else {
        format!("{prompt}\n\n{raw}")
    }
}

/// A provider preset (OpenAI, Anthropic, OpenRouter, ...) or the custom
/// provider: the selected prompt and model, with structured output where the
/// provider supports it and the single-prompt format otherwise.
async fn clean_on_provider(settings: &AppSettings, raw: &str) -> Result<String, String> {
    let provider = settings
        .active_post_process_provider()
        .cloned()
        .ok_or_else(|| "No provider is selected".to_string())?;
    let model = settings
        .post_process_models
        .get(&provider.id)
        .cloned()
        .unwrap_or_default();
    if model.trim().is_empty() {
        return Err(format!("Provider '{}' has no model set", provider.id));
    }
    let prompt = settings
        .selected_post_process_prompt()
        .map(|p| p.prompt.clone())
        .filter(|p| !p.trim().is_empty())
        .ok_or_else(|| "No prompt is selected".to_string())?;
    let api_key = settings
        .post_process_api_keys
        .get(&provider.id)
        .cloned()
        .unwrap_or_default();
    // Reasoning adds seconds of latency and rarely helps cleanup.
    let disable_reasoning = matches!(provider.id.as_str(), "custom" | "openrouter");

    if provider.supports_structured_output {
        let json_schema = serde_json::json!({
            "type": "object",
            "properties": {
                (TRANSCRIPTION_FIELD): {
                    "type": "string",
                    "description": "The cleaned and processed transcription text"
                }
            },
            "required": [TRANSCRIPTION_FIELD],
            "additionalProperties": false
        });
        match crate::llm_client::send_provider_chat_with_schema(
            &provider,
            api_key.clone(),
            &model,
            raw.to_string(),
            Some(with_protected_words(build_system_prompt(&prompt), settings)),
            Some(json_schema),
            disable_reasoning,
        )
        .await
        {
            Ok(Some(content)) => return Ok(extract_structured_text(&content)),
            Ok(None) => return Err("The provider sent no text".to_string()),
            Err(e) => warn!(
                "Structured output failed for provider '{}': {}. Falling back to a plain request",
                provider.id,
                crate::llm_client::without_server_reply(&e)
            ),
        }
    }

    crate::llm_client::send_provider_chat(
        &provider,
        api_key,
        &model,
        with_transcript(&provider_user_prompt(&prompt, settings), raw),
        disable_reasoning,
    )
    .await?
    .ok_or_else(|| "The provider sent no text".to_string())
}

/// Cleans `raw` as the settings say: on the built-in model or the user's server.
/// The reply has any think block and invisible characters removed.
pub(crate) async fn run_cleanup(
    settings: &AppSettings,
    builtin: Option<&Arc<CleanupManager>>,
    raw: &str,
) -> Result<String, String> {
    let text = match settings.cleanup_runs_on {
        CleanupRunsOn::OwnServer => clean_on_own_server_or_builtin(settings, builtin, raw).await?,
        CleanupRunsOn::Provider => clean_on_provider(settings, raw).await?,
        CleanupRunsOn::BuiltIn => match builtin {
            Some(manager) => manager.clean_builtin(settings, raw).await?,
            None => return Err("Proofreading is not available".to_string()),
        },
    };
    let written = strip_invisible_chars(strip_think_block(&text));
    let cleaned = boundary_guard::keep_speaker_boundaries(raw, &written);
    let cleaned = boundary_guard::keep_spoken_mark_names(raw, &cleaned);
    let cleaned = boundary_guard::keep_joined_words(raw, &cleaned);
    let cleaned = boundary_guard::drop_half_quotes(raw, &written, &cleaned);
    // Every path ends here, so a High word is spelled as written whatever the
    // model did, including the built-in model that takes no prompt lines.
    Ok(protected_spellings::restore_protected_spellings(
        raw,
        &cleaned,
        &settings.protected_words(),
    ))
}

/// Takes the download slot for `id`. False when it is already downloading.
fn claim_download(
    downloads: &mut HashMap<String, CancellationToken>,
    id: &str,
    token: &CancellationToken,
) -> bool {
    if downloads.contains_key(id) {
        return false;
    }
    downloads.insert(id.to_string(), token.clone());
    true
}

/// What a built-in chat model is asked for. Thinking is off: the Qwen3-based
/// cleanup model otherwise opens a think block and stops, leaving no text.
fn builtin_chat_options(raw: &str) -> crate::llm_client::ChatOptions {
    crate::llm_client::ChatOptions {
        temperature: Some(0.0),
        max_tokens: Some(native::max_new_tokens(raw)),
        disable_reasoning: true,
    }
}

/// Cleanup can't run when the engine or a downloaded model is missing.
fn not_installed(engine_installed: bool, model_downloaded: bool) -> bool {
    !engine_installed || !model_downloaded
}

/// AI cleanup is on, runs built in, has nothing to run on, and no download
/// could fix that: turn it off.
fn should_switch_off(
    enabled: bool,
    runs_on: CleanupRunsOn,
    builtin_missing: bool,
    no_download_running: bool,
) -> bool {
    enabled && runs_on == CleanupRunsOn::BuiltIn && builtin_missing && no_download_running
}

/// Called once the managers exist: starts the engine when it is wanted.
pub fn init(app: &AppHandle) {
    match CleanupManager::new(app) {
        Ok(manager) => {
            let manager = Arc::new(manager);
            app.manage(manager.clone());
            manager.switch_off_if_missing();
            manager.prewarm();
            server_health::start_checks(app);
        }
        Err(e) => warn!("Cleanup manager unavailable: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leading_think_block_is_stripped() {
        assert_eq!(
            strip_think_block("<think>pondering...</think>Cleaned text."),
            "Cleaned text."
        );
        assert_eq!(strip_think_block("Cleaned text."), "Cleaned text.");
        assert_eq!(
            strip_think_block("<think>never closed"),
            "<think>never closed"
        );
    }

    #[test]
    fn structured_output_yields_the_transcription_field_or_the_raw_reply() {
        assert_eq!(
            extract_structured_text(r#"{"transcription":"Hello."}"#),
            "Hello."
        );
        assert_eq!(
            extract_structured_text("<think>hm</think>{\"transcription\":\"Hi\"}"),
            "Hi"
        );
        assert_eq!(extract_structured_text("plain text"), "plain text");
        assert_eq!(extract_structured_text(r#"{"other":1}"#), r#"{"other":1}"#);
    }

    #[test]
    fn missing_engine_or_model_means_not_installed() {
        assert!(not_installed(false, false));
        assert!(not_installed(false, true));
        assert!(not_installed(true, false));
        assert!(!not_installed(true, true));
    }

    #[test]
    fn cleanup_switches_off_only_when_builtin_is_missing_and_idle() {
        let b = CleanupRunsOn::BuiltIn;
        assert!(should_switch_off(true, b, true, true));
        // A download is running: it may fix the gap.
        assert!(!should_switch_off(true, b, true, false));
        // The model is present.
        assert!(!should_switch_off(true, b, false, true));
        // Already off.
        assert!(!should_switch_off(false, b, true, true));
        // Not the built-in cleanup.
        assert!(!should_switch_off(
            true,
            CleanupRunsOn::OwnServer,
            true,
            true
        ));
        assert!(!should_switch_off(
            true,
            CleanupRunsOn::Provider,
            true,
            true
        ));
    }

    #[test]
    fn nothing_downloaded_and_idle_switches_cleanup_off() {
        // No engine and no model, no download running: cleanup goes off.
        let missing = not_installed(false, false);
        assert!(should_switch_off(
            true,
            CleanupRunsOn::BuiltIn,
            missing,
            true
        ));
        // The same gap while a download runs is left alone.
        assert!(!should_switch_off(
            true,
            CleanupRunsOn::BuiltIn,
            missing,
            false
        ));
    }

    #[test]
    fn built_in_chat_requests_disable_reasoning() {
        let options = builtin_chat_options("um hello");
        assert!(options.disable_reasoning);
        assert_eq!(options.temperature, Some(0.0));
    }

    #[test]
    fn a_second_download_request_is_not_an_error() {
        let mut downloads = HashMap::new();
        let token = CancellationToken::new();
        assert!(claim_download(&mut downloads, "m", &token));
        // Already downloading: the caller returns success and starts nothing.
        assert!(!claim_download(&mut downloads, "m", &token));
        assert!(claim_download(&mut downloads, "other", &token));
        assert_eq!(downloads.len(), 2);
    }

    #[test]
    fn the_old_placeholder_is_dropped_from_a_system_prompt() {
        assert_eq!(build_system_prompt("Tidy:\n${output}\n"), "Tidy:");
    }

    #[test]
    fn high_priority_words_are_named_as_never_changed() {
        use crate::settings::{get_default_settings, WordMeta, WordPriority};
        let mut settings = get_default_settings();
        settings.custom_words = vec!["Postgres".into(), "Zed".into(), "Siobhan".into()];
        settings.dictionary_meta = ["Postgres", "Siobhan"]
            .iter()
            .map(|word| WordMeta {
                word: (*word).into(),
                priority: Some(WordPriority::High),
                origin: None,
                added_at: None,
            })
            .collect();
        let prompt = with_personal_spellings("Tidy.".into(), &settings);
        assert!(prompt.starts_with("Tidy.\n\nNever change these words: Postgres, Siobhan"));
        assert!(!prompt.contains("Zed"));
        // No High word, no line.
        assert_eq!(
            with_personal_spellings("Tidy.".into(), &get_default_settings()),
            "Tidy."
        );
        // The hosted-provider paths name them too: after a system prompt,
        // before a single prompt that ends with the transcription.
        assert!(with_protected_words("Tidy.".into(), &settings)
            .ends_with("Never change these words: Postgres, Siobhan"));
        assert!(provider_user_prompt("Tidy: ${output}", &settings)
            .starts_with("Never change these words: Postgres, Siobhan\n\nTidy:"));
        assert_eq!(
            provider_user_prompt("Tidy: ${output}", &get_default_settings()),
            "Tidy: ${output}"
        );
        assert_eq!(with_transcript("Tidy: ${output}", "um hi"), "Tidy: um hi");
        // A prompt saved without the placeholder still sends the words.
        assert_eq!(
            with_transcript("Tidy this.", "um hi"),
            "Tidy this.\n\num hi"
        );
    }

    #[test]
    fn a_by_context_entry_is_handed_to_the_model_to_decide() {
        use crate::settings::{get_default_settings, AliasReplace, WordAlias};
        let mut settings = get_default_settings();
        let alias = |replace| WordAlias {
            word: "Ghostwriter".into(),
            heard: vec!["coast writer".into()],
            replace,
            only_with: Vec::new(),
        };
        settings.word_aliases = vec![alias(Some(AliasReplace::ByContext))];
        let line = "Possibly misheard, write the word only where the sentence means it: \
                    \"coast writer\" may be Ghostwriter";
        assert!(with_personal_spellings("Tidy.".into(), &settings).ends_with(line));
        assert!(provider_user_prompt("Tidy: ${output}", &settings).starts_with(line));
        // Any other rule is the text pipeline's alone.
        settings.word_aliases = vec![alias(Some(AliasReplace::Always))];
        assert!(by_context_line(&settings).is_none());
        // Context words decide in the pipeline too.
        let mut defined = alias(Some(AliasReplace::ByContext));
        defined.only_with = vec!["app".into()];
        settings.word_aliases = vec![defined];
        assert!(by_context_line(&settings).is_none());
    }

    #[test]
    fn only_a_model_that_takes_a_prompt_decides_by_context() {
        use crate::settings::get_default_settings;
        let mut settings = get_default_settings();
        settings.cleanup_runs_on = CleanupRunsOn::BuiltIn;
        settings.post_process_enabled = true;
        for model in catalog::CATALOG {
            settings.cleanup_model_id = Some(model.id.to_string());
            assert_eq!(
                decides_by_context(&settings),
                model.format == PromptFormat::Chat && model.system_prompt.is_none(),
                "{}",
                model.id
            );
        }
        settings.cleanup_model_id = Some("s1-mini".into());
        assert!(!decides_by_context(&settings));
        settings.cleanup_runs_on = CleanupRunsOn::OwnServer;
        settings.cleanup_server_url = "http://context.test:8080/v1".into();
        assert!(decides_by_context(&settings));
        // While it isn't answering, the built-in model proofreads.
        let _alone = server_health::ONE_TEST.lock();
        server_health::record(&settings.cleanup_server_url, false);
        assert!(!decides_by_context(&settings));
        settings.cleanup_model_id = None;
        assert!(decides_by_context(&settings));
        settings.cleanup_model_id = Some("s1-mini".into());
        server_health::record(&settings.cleanup_server_url, true);
        assert!(decides_by_context(&settings));
        settings.post_process_enabled = false;
        assert!(!decides_by_context(&settings));
    }
}
