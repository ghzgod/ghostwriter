//! Background transcriptions: an imported file, or an entry transcribed again.
//! They run one at a time, piece by piece, giving way to dictation between
//! pieces. Progress is kept in memory only.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;

use log::{error, info};
use tauri::{AppHandle, Manager};
use tauri_specta::Event;

mod control;
mod import;
mod queue;
mod runner;
mod types;

use crate::managers::history::{HistoryEntry, HistoryManager};
use crate::managers::transcription::TranscriptionManager;
use queue::{Jobs, Lane};
pub use types::{FileImportFailure, TranscriptionJob, TranscriptionJobStatus};

/// Owns the job queue and the thread that works through it.
pub struct TranscriptionJobManager {
    wake: Condvar,
    jobs: Mutex<Jobs>,
    /// Source files of the imports of this run, for when no audio is stored.
    sources: Mutex<HashMap<i64, import::Source>>,
    app: AppHandle,
}

impl TranscriptionJobManager {
    /// Starts the thread that runs the jobs.
    pub fn new(app: &AppHandle) -> Arc<Self> {
        let manager = Arc::new(Self {
            wake: Condvar::new(),
            jobs: Mutex::default(),
            sources: Mutex::default(),
            app: app.clone(),
        });
        let worker = manager.clone();
        thread::Builder::new()
            .name("transcription-jobs".into())
            .spawn(move || worker.run_jobs())
            .expect("Failed to start the transcription job thread");
        manager
    }

    fn lock(&self) -> MutexGuard<'_, Jobs> {
        self.jobs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Imports `path`: an entry is created for it and queued behind any
    /// running job. Its audio is stored encrypted when recordings are kept;
    /// otherwise the job reads the file again when it runs.
    pub fn transcribe_file(&self, path: PathBuf) -> Result<HistoryEntry, FileImportFailure> {
        let Some(_starting) = crate::restart_hold::start() else {
            return Err(FileImportFailure::NotAdded);
        };
        let history = self.app.state::<Arc<HistoryManager>>();
        let keep = || crate::settings::get_recording_retention(&self.app).saves_dictations();
        let (audio, fingerprint) = import::import_audio(&path, history.recordings_dir(), keep)?;

        let label = import::source_label(&path);
        let entry = match history.save_file_entry(audio.clone(), label) {
            Ok(entry) => entry,
            Err(err) => {
                history.discard_recording(&audio.file_name);
                error!("Failed to save the entry of an imported file: {err}");
                return Err(FileImportFailure::NotAdded);
            }
        };
        // Kept for a stored copy too: turning Keep Recordings off erases it,
        // also while the file waits its turn.
        let source = import::Source { path, fingerprint };
        self.sources().insert(entry.id, source);
        info!("Queued file transcription for history entry {}", entry.id);
        self.queue(entry.id, Lane::File);
        Ok(entry)
    }

    fn sources(&self) -> MutexGuard<'_, HashMap<i64, import::Source>> {
        self.sources
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Whether an entry is queued or running.
    pub fn is_busy(&self) -> bool {
        !self.lock().is_idle()
    }

    /// Drops what is remembered about a deleted entry.
    pub fn forget(&self, entry_id: i64) {
        self.sources().remove(&entry_id);
    }

    /// Transcribes an existing entry again from its recording. Retries are
    /// served before imported files. `false` while an update restarts the app.
    pub fn retry(&self, entry_id: i64) -> bool {
        // Held until the queue counts as busy.
        let Some(_starting) = crate::restart_hold::start() else {
            return false;
        };
        self.queue(entry_id, Lane::Retry);
        true
    }

    /// Adds the entry to a lane, unless it is already queued or running.
    fn queue(&self, entry_id: i64, lane: Lane) {
        let added = {
            let mut jobs = self.lock();
            let fresh = !jobs.has(entry_id);
            if fresh {
                jobs.enqueue(entry_id, lane);
                self.sync_job_active(&jobs);
            }
            fresh
        };
        if !added {
            return;
        }
        self.emit(entry_id, TranscriptionJobStatus::Queued);
        self.wake.notify_one();
        crate::tray::update_tray_menu(&self.app);
    }

    /// Cancels the entry's job. A waiting one is removed on the spot; a
    /// running one halts ahead of its next piece. One already saving its
    /// text finishes.
    pub fn cancel(&self, entry_id: i64) {
        let mut jobs = self.lock();
        let removed = jobs.unqueue(entry_id);
        jobs.stop_if_running(entry_id);
        self.sync_job_active(&jobs);
        let nothing_left = jobs.is_idle();
        drop(jobs);

        // The worker loop announces the end of a running job itself; one that
        // never started has to be announced from here.
        if removed {
            if nothing_left && !crate::tray::dictation_in_progress(&self.app) {
                let transcriber = self.app.state::<Arc<TranscriptionManager>>();
                transcriber.maybe_unload_immediately("background transcription");
            }
            crate::tray::update_tray_menu(&self.app);
            self.emit(entry_id, TranscriptionJobStatus::Finished);
        }
    }

    /// Tells the transcriber to keep its model while any job is pending.
    fn sync_job_active(&self, jobs: &Jobs) {
        let held = !jobs.is_idle();
        self.app
            .state::<Arc<TranscriptionManager>>()
            .set_job_active(held);
    }

    fn emit(&self, entry_id: i64, status: TranscriptionJobStatus) {
        let sent = TranscriptionJob { entry_id, status }.emit(&self.app);
        if let Err(e) = sent {
            error!("Failed to emit transcription job event: {}", e);
        }
    }
}

#[cfg(test)]
mod contract_tests;
