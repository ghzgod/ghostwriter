//! Loading and unloading the model, and the notices a failed load raises.

use std::sync::atomic::Ordering;
use std::thread;
use std::time::Instant;

use anyhow::Result;
use log::{debug, error, info, warn};
use transcribe_cpp::Backend;

use super::accel::{resolve_gpu_device, select_transcribe_backend};
use super::events::ModelStateEvent;
use super::router::LoadingGuard;
use super::TranscriptionManager;
use crate::engine_supervisor::{DeviceSelector, LoadSpec, Unloading};
use crate::notices::{self, Notice, NoticeCode, NoticeSource};
use crate::settings::{get_settings, ModelUnloadTimeout};

impl TranscriptionManager {
    /// Claims the loading flag in one step. The returned [`LoadingGuard`]
    /// clears it and wakes waiters on drop; `None` means a load already runs.
    pub fn try_start_loading(&self) -> Option<LoadingGuard> {
        let mut flag = self.loading.lock().unwrap();
        let already = *flag;
        *flag = true;
        (!already).then(|| LoadingGuard {
            is_loading: self.loading.clone(),
            loading_condvar: self.load_done.clone(),
        })
    }

    /// Unloads the model and blocks until the worker process is gone, which
    /// is what releases its memory (needed before a model file is removed).
    pub fn unload_model(&self) -> Result<()> {
        let t0 = Instant::now();
        debug!("Starting to unload model");
        self.begin_unload().wait();
        debug!(
            "Model unloaded manually (took {}ms)",
            t0.elapsed().as_millis()
        );
        Ok(())
    }

    /// Fire-and-forget unload: the model reads as gone immediately and the
    /// worker's exit is not awaited, so the event loop never stalls behind a
    /// running transcription.
    pub fn request_unload(&self) {
        drop(self.begin_unload());
    }

    /// Performs every visible state change of an unload on the calling
    /// thread. A dictation that starts afterwards finds no model and queues a
    /// fresh load behind this unload; only the worker's exit stays pending.
    fn begin_unload(&self) -> Unloading {
        let pending = self.engine.unload();
        self.language_detector.unload();
        self.loaded_id.lock().unwrap().take();
        ModelStateEvent::unloaded(None).send(&self.app_handle);
        pending
    }

    /// Called when the engine abandons a model on its own, for instance when
    /// the file vanished or the worker keeps crashing. Bookkeeping and the UI
    /// are brought in line so the next use reloads and surfaces the cause.
    pub(super) fn drop_stale_model(&self, model_id: &str, error: &str) {
        if self.engine.loaded().is_some() {
            return;
        }
        let mut slot = self.loaded_id.lock().unwrap();
        if slot.as_deref() != Some(model_id) {
            return;
        }
        *slot = None;
        drop(slot);
        warn!(
            "Transcription model '{}' is no longer loaded: {}",
            model_id, error
        );
        ModelStateEvent::unloaded(Some(error)).send(&self.app_handle);
    }

    /// Honors the "unload immediately" setting after some work finished.
    /// Never waits on the worker, so any thread may call it.
    pub fn maybe_unload_immediately(&self, context: &str) {
        // File jobs hold the model across their chunks and unload it at the end.
        if self.job_active() {
            return;
        }
        let setting = get_settings(&self.app_handle).model_unload_timeout;
        if setting != ModelUnloadTimeout::Immediately || !self.is_model_loaded() {
            return;
        }
        info!("Immediately unloading model after {}", context);
        self.request_unload();
    }

    pub fn load_model(&self, model_id: &str) -> Result<()> {
        self.load_model_with_device(model_id, None)
    }

    /// Picks the backend and device for one load. A `device_index` forces
    /// that registry entry; without one the saved accelerator choice is read
    /// afresh so a pending reload picks up edits. An unloadable index is
    /// rejected by the worker (hosts without GPU access list none).
    fn choose_device(&self, device_index: Option<usize>) -> (Backend, DeviceSelector) {
        if let Some(index) = device_index {
            return (Backend::Auto, DeviceSelector::Index(index));
        }
        let settings = get_settings(&self.app_handle);
        let preference = settings.transcribe_accelerator;
        let exact = resolve_gpu_device(preference, settings.transcribe_gpu_device.as_deref());
        exact.map_or_else(
            // No usable exact device: backend selection covers the retired
            // generic GPU state and the CPU-only host guard.
            || (select_transcribe_backend(preference), DeviceSelector::Auto),
            |key| (Backend::Auto, DeviceSelector::Key(key)),
        )
    }

    /// Loads `model_id`, optionally pinning the compute device by the index
    /// `--list-devices` prints. `None` follows the saved accelerator setting.
    /// The pin applies to this load only and is never stored.
    pub fn load_model_with_device(
        &self,
        model_id: &str,
        device_index: Option<usize>,
    ) -> Result<()> {
        let t0 = Instant::now();
        debug!("Starting to load model: {}", model_id);
        ModelStateEvent::loading_started(model_id).send(&self.app_handle);

        // Whatever goes wrong, the frontend must get a terminal event.
        let name = match self.try_load(model_id, device_index) {
            Ok(name) => name,
            Err((name, err)) => {
                let text = err.to_string();
                // A load that failed early left the old model in place, and the
                // next transcription must not run on it.
                if self.engine.loaded().is_some() {
                    self.request_unload();
                }
                ModelStateEvent::loading_failed(model_id, name.as_deref(), &text)
                    .send(&self.app_handle);
                return Err(err);
            }
        };
        ModelStateEvent::loading_completed(model_id, &name).send(&self.app_handle);
        self.clear_load_notices();
        debug!(
            "Successfully loaded transcription model: {} (took {}ms)",
            model_id,
            t0.elapsed().as_millis()
        );
        Ok(())
    }

    /// The fallible middle of a load. On success yields the display name; on
    /// failure the name (when the registry knows the model) and the error.
    fn try_load(
        &self,
        model_id: &str,
        device_index: Option<usize>,
    ) -> Result<String, (Option<String>, anyhow::Error)> {
        let Some(entry) = self.model_manager.get_model_info(model_id) else {
            return Err((None, anyhow::anyhow!("Model not found: {}", model_id)));
        };
        let named = |err: anyhow::Error| (Some(entry.name.clone()), err);
        if !entry.is_downloaded {
            return Err(named(anyhow::anyhow!("Model not downloaded")));
        }
        let path = self.model_manager.get_model_path(model_id).map_err(named)?;

        // Forget the old id first, so a failed load reads as "nothing loaded"
        // instead of naming the model the worker was replacing.
        self.loaded_id.lock().unwrap().take();

        let (backend, device) = self.choose_device(device_index);
        let asked_device = format!("{:?}", device);
        let info = self
            .engine
            .load(LoadSpec {
                path,
                backend,
                device,
            })
            // The worker's message already says the load failed.
            .map_err(|e| named(anyhow::anyhow!(e.to_string())))?;

        // Replace the registry's pre-download guesses with what the loaded
        // model really supports; the completion event makes the UI refresh.
        let real = &info.capabilities;
        let (streams, translates, detects) = (
            real.supports_streaming,
            real.supports_translate,
            real.supports_language_detect,
        );
        self.model_manager.set_runtime_capabilities(
            model_id,
            streams,
            translates,
            detects,
            real.languages.clone(),
        );
        // What got bound can differ from what was asked (CPU fallback under
        // Auto, or after a GPU crash), so record both.
        info!(
            "Loaded transcribe-cpp model '{}' (asked for {:?} on {}; got backend '{}', \
             device '{}'; streaming={}, translate={}, language_detect={})",
            model_id,
            backend,
            asked_device,
            info.backend,
            info.device,
            streams,
            translates,
            detects
        );

        *self.loaded_id.lock().unwrap() = Some(model_id.to_string());
        // Restart the idle clock so the watcher spares this fresh model.
        self.mark_used();
        Ok(entry.name)
    }

    /// Retires the load-related notices once a load works. Other notices on
    /// the same sources are about something else and stay.
    fn clear_load_notices(&self) {
        for source in [NoticeSource::Dictation, NoticeSource::Model] {
            for code in [NoticeCode::ModelLoadFailed, NoticeCode::NoModelSelected] {
                notices::clear_matching(&self.app_handle, source, Some(code));
            }
        }
    }

    /// Kicks off a background load unless the selected model is loaded or a load is
    /// already running; the result says whether one was started. Only
    /// dictation sets `raise_notice`, since file jobs and Settings report
    /// their own failures.
    pub fn initiate_model_load(&self, raise_notice: bool) -> bool {
        let mut flag = self.loading.lock().unwrap();
        let reload = self.reload_pending.load(Ordering::Acquire);
        let selected = get_settings(&self.app_handle).selected_model;
        let resident = self.get_current_model().filter(|_| self.is_model_loaded());
        if *flag || !needs_load(reload, resident.as_deref(), &selected) {
            return false;
        }
        *flag = true;
        drop(flag);

        let tm = self.clone();
        thread::spawn(move || {
            crate::helpers::priority::raise_current_thread();
            if reload {
                tm.reload_pending.store(false, Ordering::Release);
            }
            let target = get_settings(&tm.app_handle).selected_model;
            if let Err(err) = tm.load_model(&target) {
                error!("Failed to load model {}: {}", target, err);
                if raise_notice {
                    tm.raise_model_load_failed(&target, &err);
                }
            }
            *tm.loading.lock().unwrap() = false;
            tm.load_done.notify_all();
        });
        true
    }

    /// Waits out any load, then loads the selected model unless it is resident:
    /// a load can be skipped while the selection is still changing. Returns
    /// whether it took the place of another model.
    pub(super) fn require_selected_model(&self) -> Result<bool> {
        self.wait_for_load();
        let selected = get_settings(&self.app_handle).selected_model;
        reload_if_other(
            || self.get_current_model().filter(|_| self.is_model_loaded()),
            &selected,
            || {
                self.initiate_model_load(false);
                self.wait_for_load();
            },
        )
    }

    /// The notice shown when `id` fails to load; any later load clears it.
    pub fn model_load_notice(
        &self,
        id: &str,
        failure: &anyhow::Error,
        source: NoticeSource,
    ) -> Notice {
        let named = self
            .model_manager
            .get_model_info(id)
            .map(|model| model.name);
        let detail = match named {
            Some(name) => format!("{name}: {failure}"),
            None => failure.to_string(),
        };
        Notice::new(NoticeCode::ModelLoadFailed, source).with_detail(detail)
    }

    pub fn raise_model_load_failed(&self, id: &str, failure: &anyhow::Error) {
        let notice = self.model_load_notice(id, failure, NoticeSource::Dictation);
        self.raise_dictation_notice(notice);
    }

    /// No model is selected, usually because its files were gone at startup,
    /// so there is nothing to load. Any later load clears this.
    pub fn raise_no_model_selected(&self) {
        let code = NoticeCode::NoModelSelected;
        self.raise_dictation_notice(Notice::new(code, NoticeSource::Dictation));
    }

    fn raise_dictation_notice(&self, notice: Notice) {
        // The overlay keeps any recording running; that recording's own
        // transcription fails afterwards and reports it.
        notices::raise(&self.app_handle, notice);
    }
}

/// Whether the next use has to load `selected` over what is `resident`.
fn needs_load(reload: bool, resident: Option<&str>, selected: &str) -> bool {
    reload || resident != Some(selected)
}

fn reload_if_other(
    resident: impl Fn() -> Option<String>,
    selected: &str,
    load: impl FnOnce(),
) -> Result<bool> {
    let before = resident();
    if selected.is_empty() || before.as_deref() == Some(selected) {
        return Ok(false);
    }
    load();
    anyhow::ensure!(
        resident().as_deref() == Some(selected),
        "The selected model could not be loaded."
    );
    Ok(before.is_some())
}

#[cfg(test)]
mod tests {
    use super::{needs_load, reload_if_other};

    #[test]
    fn another_resident_model_is_replaced_before_decoding() {
        let resident = std::cell::RefCell::new(Some("a".to_string()));
        let read = || resident.borrow().clone();
        let load = || *resident.borrow_mut() = Some("b".to_string());
        assert!(reload_if_other(read, "b", load).unwrap());
        assert!(!reload_if_other(read, "b", || panic!("already loaded")).unwrap());
        assert!(reload_if_other(read, "c", || {}).is_err());
    }

    #[test]
    fn a_missing_model_is_loaded_without_counting_as_replaced() {
        let resident = std::cell::RefCell::new(None);
        let read = || resident.borrow().clone();
        assert!(!reload_if_other(read, "", || panic!("nothing is selected")).unwrap());
        let load = || *resident.borrow_mut() = Some("b".to_string());
        assert!(!reload_if_other(read, "b", load).unwrap());
        assert_eq!(read().as_deref(), Some("b"));
    }

    #[test]
    fn only_the_selected_model_skips_the_load() {
        assert!(!needs_load(false, Some("b"), "b"));
        assert!(needs_load(false, Some("a"), "b"));
        assert!(needs_load(false, None, "b"));
        assert!(needs_load(true, Some("b"), "b"));
    }
}
