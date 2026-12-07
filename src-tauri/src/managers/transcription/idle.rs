//! Unloads the model after a stretch of inactivity.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use log::{debug, error, info};
use tauri::Manager;

use super::TranscriptionManager;
use crate::managers::audio::AudioRecordingManager;
use crate::settings::{get_settings, ModelUnloadTimeout};

/// How often the watcher looks at the clock.
const POLL: Duration = Duration::from_secs(10);

/// Starts the watcher thread. It runs until the manager's stop flag is set.
pub(super) fn spawn_watcher(manager: &TranscriptionManager) -> JoinHandle<()> {
    let tm = manager.clone();
    let stop = Arc::clone(&manager.stop_watcher);
    thread::spawn(move || {
        debug!("Idle watcher thread started");
        loop {
            thread::sleep(POLL);
            // The flag may have been raised during the sleep.
            if stop.load(Ordering::Relaxed) {
                break;
            }
            check_once(&tm);
        }
        debug!("Idle watcher thread shutting down gracefully");
    })
}

/// One look at whether the model has sat unused for too long.
fn check_once(tm: &TranscriptionManager) {
    let timeout = get_settings(&tm.app_handle).model_unload_timeout;
    // `Immediately` is handled by `maybe_unload_immediately` after each
    // transcription; read as 0 s here it would unload mid-recording.
    if timeout == ModelUnloadTimeout::Immediately {
        return;
    }

    // While recording or transcribing a file, keep the idle timer fresh so
    // the model is never unloaded mid-session.
    let recording = tm
        .app_handle
        .try_state::<Arc<AudioRecordingManager>>()
        .is_some_and(|audio| audio.is_recording());
    if recording || tm.job_active() {
        tm.mark_used();
        return;
    }

    let Some(limit_secs) = timeout.to_seconds() else {
        return;
    };
    let idle_ms =
        TranscriptionManager::now_ms().saturating_sub(tm.last_used_ms.load(Ordering::Relaxed));
    if idle_ms <= limit_secs * 1000 || !tm.is_model_loaded() {
        return;
    }

    info!(
        "Model idle for {}s (limit: {}s), unloading",
        idle_ms / 1000,
        limit_secs
    );
    let began = Instant::now();
    match tm.unload_model() {
        Ok(()) => info!(
            "Model unloaded due to inactivity (took {}ms)",
            began.elapsed().as_millis()
        ),
        Err(e) => error!("Failed to unload idle model: {}", e),
    }
}
