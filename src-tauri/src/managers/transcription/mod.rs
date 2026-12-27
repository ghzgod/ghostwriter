//! Speech to text on the loaded model: model lifecycle, live and batch
//! decoding, and the cleanup that turns a transcript into the pasted text.
//!
//! The manager itself is the shared state in this file. What it does is split
//! by concern: [`load`] (model lifecycle and notices), [`idle`] (unload after
//! inactivity), [`stream`] (a recording's live worker), [`batch`] (whole-clip
//! decoding), plus the pure pieces in [`setup`], [`postprocess`] and
//! [`outcome`].

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::SystemTime;

use anyhow::Result;
use tauri::AppHandle;

use crate::audio_toolkit::SpeechScorer;
use crate::engine_supervisor::EngineSupervisor;
use crate::language_detection::LanguageDetector;
use crate::managers::model::ModelManager;

mod accel;
mod batch;
mod chunked;
mod events;
mod idle;
mod job;
mod live;
mod load;
mod outcome;
mod perf;
pub mod policy;
mod postprocess;
mod preview;
mod router;
mod setup;
mod stream;

#[cfg(test)]
mod contract_tests;
#[cfg(test)]
mod text_matrix;

// Public paths callers (or the bindings export) may name, even when this crate
// does not use every one itself.
pub use accel::{
    describe_compute_devices, get_available_accelerators, report_compute_devices,
    AvailableAccelerators,
};
#[cfg(test)]
pub(crate) use events::send_frame;
pub use events::{ModelStateEvent, StreamPhaseEvent, StreamTextEvent, StreamWorkKind};
pub use job::ChunkControl;
pub(crate) use outcome::panic_payload_message;
pub use outcome::{HeardText, Transcription};
pub use router::StreamRouter;

#[cfg(test)]
use {
    accel::{
        available_transcribe_accelerators, effective_transcribe_accelerator, resolve_gpu_device,
        select_transcribe_backend_for_host, GpuDeviceOption,
    },
    events::StreamPhase,
    outcome::{agreed_language, chunk_confidences, engine_error, join_chunks},
    perf::real_time_factor,
    postprocess::{
        close_match_eligibility, fail_open_text_transform, merged_word_split_applies,
        post_process_transcription_text, CloseMatchEligibility, PreviewScript,
    },
    router::{drain_commands, drain_until_finalize, LoadingGuard, StreamCmd, StreamWorkerGuard},
    setup::{
        confidence_timestamps, cpp_translation_task, echoes_vocabulary,
        resolve_output_language_evidence, run_setup, transcribe_cpp_run_plan, vocabulary_for_model,
        vocabulary_terms, with_model_detected_language,
    },
};

/// What a live preview last heard before any piece of the recording was final.
#[derive(Default)]
struct EarlyWords(Option<Heard>);

struct Heard {
    model: String,
    text: String,
    confidences: Vec<crate::audio_toolkit::WordConfidence>,
}

impl EarlyWords {
    /// A preview's words. One that hears nothing keeps those before it, and
    /// once a piece is final there are none.
    fn hear(&mut self, heard: Heard, piece_is_final: bool) {
        if piece_is_final {
            self.0 = None;
        } else if !heard.text.trim().is_empty() {
            self.0 = Some(heard);
        }
    }
}

/// State shared by everything on the transcription side. All fields are
/// handles, so a clone given to a worker thread sees the same model.
#[derive(Clone)]
pub struct TranscriptionManager {
    app_handle: AppHandle,
    model_manager: Arc<ModelManager>,
    /// Owns the transcribe-cpp worker process and its model, and recovers
    /// from crashes and hangs.
    engine: EngineSupervisor,
    /// Loaded in this process on first use and dropped along with the model.
    language_detector: Arc<LanguageDetector>,
    /// Pause-cap scorer, built the first time it is needed.
    pause_scorer: Arc<Mutex<Option<Box<dyn SpeechScorer>>>>,
    /// What the last live preview heard while nothing was final yet, and how
    /// sure the model was of each word.
    early_words: Arc<Mutex<EarlyWords>>,
    /// Latched once the pause cap fails, so the warning appears once.
    pause_cap_warned: Arc<AtomicBool>,

    /// Id of the model the engine holds; `None` while it holds none.
    loaded_id: Arc<Mutex<Option<String>>>,
    /// Set while a load runs; anyone who must wait blocks on `load_done`.
    loading: Arc<Mutex<bool>>,
    load_done: Arc<Condvar>,
    /// Some setting needs a new engine, so the next use reloads.
    reload_pending: Arc<AtomicBool>,
    /// True while a queued or running file job holds the model, which keeps
    /// two models from writing one transcript.
    file_job_held: Arc<AtomicBool>,

    /// Clock reading (ms) of the latest use, read by the idle unload.
    last_used_ms: Arc<AtomicU64>,
    stop_watcher: Arc<AtomicBool>,
    watcher: Arc<Mutex<Option<thread::JoinHandle<()>>>>,

    /// Carries live audio frames to the active stream worker (see
    /// [`StreamRouter`]); the recorder holds it too, so per-frame feeds avoid
    /// Tauri state and the manager lock.
    router: Arc<StreamRouter>,
    /// Three flags describe a live session: the router being open means
    /// frames route, a taken worker slot means no second worker may start,
    /// and `live_running` means the UI should show a live session. The last
    /// is true only once the worker actually began decoding.
    live_running: Arc<AtomicBool>,
    /// Hands out worker ids; zero is reserved for "no worker".
    worker_ids: Arc<AtomicU64>,
    /// Nonzero while a worker exists, even before it holds the engine. That
    /// blocks a second worker between a finalize or cancel closing the router
    /// and the first worker finishing its exit.
    worker_slot: Arc<AtomicU64>,
}

impl TranscriptionManager {
    pub fn new(app_handle: &AppHandle, model_manager: Arc<ModelManager>) -> Result<Self> {
        let engine = EngineSupervisor::new(!accel::transcribe_gpu_disabled_for_host());
        let manager = Self {
            router: Arc::new(StreamRouter::new()),
            worker_ids: Arc::new(AtomicU64::new(1)),
            last_used_ms: Arc::new(AtomicU64::new(Self::now_ms())),
            language_detector: Arc::new(LanguageDetector::default()),
            app_handle: app_handle.clone(),
            engine,
            model_manager,
            watcher: Arc::default(),
            stop_watcher: Arc::default(),
            loaded_id: Arc::default(),
            loading: Arc::default(),
            load_done: Arc::default(),
            reload_pending: Arc::default(),
            file_job_held: Arc::default(),
            live_running: Arc::default(),
            worker_slot: Arc::default(),
            pause_scorer: Arc::default(),
            early_words: Arc::default(),
            pause_cap_warned: Arc::default(),
        };
        let handle = idle::spawn_watcher(&manager);
        manager.watcher.lock().unwrap().replace(handle);
        Ok(manager)
    }

    fn now_ms() -> u64 {
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64
    }

    /// Restarts the idle clock.
    fn mark_used(&self) {
        let now = Self::now_ms();
        self.last_used_ms.store(now, Ordering::Relaxed);
    }

    pub fn is_model_loaded(&self) -> bool {
        // A model that is busy still counts as loaded, so a batch run or a
        // stream in progress never looks like an unload.
        self.engine.loaded().is_some_and(|_| true)
    }

    pub fn get_current_model(&self) -> Option<String> {
        let guard = self.loaded_id.lock().unwrap();
        (*guard).clone()
    }

    /// Backend the loaded engine is bound to, for diagnostics such as checking
    /// that `--device-index` really bound a GPU and did not fall back to the
    /// CPU. `None` when nothing is loaded.
    pub fn current_backend(&self) -> Option<String> {
        let loaded = self.engine.loaded()?;
        Some(loaded.backend)
    }

    /// True while a file job is queued or running, which holds the model.
    pub fn job_active(&self) -> bool {
        let held = &self.file_job_held;
        held.load(Ordering::Acquire)
    }

    pub fn set_job_active(&self, active: bool) {
        let held = &self.file_job_held;
        held.store(active, Ordering::Release)
    }

    /// Errors out when a file job holds the model, which blocks switching,
    /// unloading and deleting it.
    pub fn ensure_model_unlocked(&self) -> std::result::Result<(), String> {
        if self.job_active() {
            return Err("The model can't change while a file is transcribing".to_string());
        }
        Ok(())
    }

    /// True while a live decode is running.
    pub fn is_streaming(&self) -> bool {
        let running = &self.live_running;
        running.load(Ordering::Acquire)
    }

    /// A handle on the stream router. The audio recorder keeps it so each
    /// frame is fed without a trip through Tauri state.
    pub fn stream_router(&self) -> Arc<StreamRouter> {
        Arc::clone(&self.router)
    }

    /// Flags the cached engine as stale after an accelerator change instead of
    /// disturbing a transcription in flight; the next use reloads with the
    /// current settings.
    pub fn reload_model_on_next_use(&self) {
        let pending = &self.reload_pending;
        pending.store(true, Ordering::Release)
    }

    /// Choosing a transcribe.cpp accelerator or GPU device explicitly means
    /// the user wants the GPU tried again, so every earlier GPU failure is
    /// forgotten and the next load may use and list it.
    pub fn retry_transcribe_gpu(&self, reason: &str) {
        self.engine.retry_gpu(reason)
    }

    /// Parks the caller until no model load is running.
    fn wait_for_load(&self) {
        let flag = self.loading.lock().unwrap();
        let _idle = self.load_done.wait_while(flag, |busy| *busy).unwrap();
    }
}

impl Drop for TranscriptionManager {
    fn drop(&mut self) {
        // Only the final clone stops the watcher. The watcher thread owns a
        // clone itself, so while it runs `loaded_id` has two or more owners;
        // `stop_watcher` cannot serve for this check because the watcher also
        // keeps a separate clone of it. A single remaining owner is the last.
        if Arc::strong_count(&self.loaded_id) > 1 {
            return;
        }
        self.stop_watcher.store(true, Ordering::Relaxed);

        // Recover from poisoning rather than unwrap: panicking in Drop would
        // abort the process.
        let handle = self
            .watcher
            .lock()
            .unwrap_or_else(|poisoned| {
                log::warn!(
                    "Idle watcher mutex was poisoned earlier this session; recovering in drop"
                );
                poisoned.into_inner()
            })
            .take();
        if let Some(handle) = handle {
            match handle.join() {
                Ok(()) => log::debug!("Idle watcher thread joined successfully"),
                Err(e) => log::warn!("Failed to join idle watcher thread: {:?}", e),
            }
        }
    }
}

/// Runs the dictation text pipeline outside the app, for the audio benchmark
/// (`examples/gw_bench.rs`). The same function dictation calls after the model.
pub(crate) fn run_text_pipeline(
    raw: String,
    settings: &crate::settings::AppSettings,
    custom_words_prompted: bool,
    confidences: &[crate::audio_toolkit::WordConfidence],
    output_language: &crate::audio_toolkit::OutputLanguageEvidence,
) -> (String, Vec<crate::audio_toolkit::WordChange>) {
    let supported = ["en".to_string()];
    let done = postprocess::post_process_transcription_text(
        raw,
        settings,
        custom_words_prompted,
        confidences,
        output_language,
        &supported,
    );
    (done.text, done.word_changes)
}

/// The words dictation hands the speech model as vocabulary.
pub(crate) fn run_vocabulary(settings: &crate::settings::AppSettings) -> Vec<String> {
    setup::vocabulary_terms(settings)
}
