//! The worker thread of the job manager: takes entries off the queue and
//! transcribes them one at a time.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::{anyhow, Result};
use log::warn;
use tauri::Manager;

use super::control::JobControl;
use super::queue::Running;
use super::types::NO_STORED_AUDIO;
use super::{import, TranscriptionJobManager, TranscriptionJobStatus};
use crate::actions::{complete_unless_cancelled, process_transcription_output};
use crate::managers::history::HistoryManager;
use crate::managers::transcription::{panic_payload_message, Transcription, TranscriptionManager};
use crate::notices::{self, Notice, NoticeCode, NoticeSource};

/// How a job that did not fail ended.
enum JobEnd {
    Finished {
        cleanup_notice: Option<Notice>,
    },
    /// A cancelled job changes no notices.
    Cancelled,
}

pub(super) fn crashed(payload: &(dyn std::any::Any + Send)) -> anyhow::Error {
    anyhow!("Transcription crashed: {}", panic_payload_message(payload))
}

impl TranscriptionJobManager {
    /// Blocks until an entry is waiting, marks it running and returns it with
    /// its cancel flag.
    fn claim_next(&self) -> (i64, Arc<AtomicBool>) {
        let mut jobs = self.lock();
        let entry_id = loop {
            if let Some(waiting) = jobs.next_waiting() {
                break waiting;
            }
            jobs = self
                .wake
                .wait(jobs)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        jobs.running = Some(Running {
            entry_id,
            cancelled: cancelled.clone(),
            committing: false,
        });
        (entry_id, cancelled)
    }

    /// Clears the running slot; whether nothing else is queued.
    fn release_running(&self) -> bool {
        let mut jobs = self.lock();
        jobs.running = None;
        self.sync_job_active(&jobs);
        jobs.is_idle()
    }

    pub(super) fn run_jobs(&self) {
        loop {
            let (entry_id, cancelled) = self.claim_next();
            self.emit(entry_id, TranscriptionJobStatus::Running { percent: 0 });

            // A panic fails only this job. The loop has to carry on, or the
            // model would stay held and the queue stuck.
            let attempt = catch_unwind(AssertUnwindSafe(|| self.run_job(entry_id, &cancelled)));
            let result = attempt.unwrap_or_else(|payload| Err(crashed(payload.as_ref())));

            if self.release_running() {
                self.wind_down();
            }
            let status = self.settle(entry_id, result, cancelled.load(Ordering::Acquire));
            self.emit(entry_id, status);
        }
    }

    /// The queue just ran dry: let the model go and refresh the tray.
    fn wind_down(&self) {
        // A dictation under way unloads the model itself when it ends.
        if !crate::tray::dictation_in_progress(&self.app) {
            self.app
                .state::<Arc<TranscriptionManager>>()
                .maybe_unload_immediately("background transcription");
        }
        crate::tray::update_tray_menu(&self.app);
    }

    /// Reports the end of a job in the notices and returns its final status.
    fn settle(
        &self,
        entry_id: i64,
        result: Result<JobEnd>,
        was_cancelled: bool,
    ) -> TranscriptionJobStatus {
        match result {
            Err(e) if !was_cancelled => {
                warn!("Transcription of history entry {} failed: {}", entry_id, e);
                let notice = if e.to_string() == NO_STORED_AUDIO {
                    Notice::new(NoticeCode::FileAudioNotKept, NoticeSource::File)
                } else {
                    Notice::new(NoticeCode::FileTranscriptionFailed, NoticeSource::File)
                        .with_detail(e.to_string())
                };
                notices::raise(&self.app, notice);
                TranscriptionJobStatus::Failed {
                    error: e.to_string(),
                }
            }
            Ok(JobEnd::Finished { cleanup_notice }) => {
                // Clear first, so the warning about this job survives it.
                notices::clear(&self.app, NoticeSource::File);
                if let Some(notice) = cleanup_notice {
                    notices::raise(&self.app, notice);
                }
                TranscriptionJobStatus::Finished
            }
            Err(_) | Ok(JobEnd::Cancelled) => TranscriptionJobStatus::Finished,
        }
    }

    fn run_job(&self, entry_id: i64, cancelled: &AtomicBool) -> Result<JobEnd> {
        let history = Arc::clone(&self.app.state::<Arc<HistoryManager>>());
        let transcriber = Arc::clone(&self.app.state::<Arc<TranscriptionManager>>());
        let entry = tauri::async_runtime::block_on(history.get_entry_by_id(entry_id))?
            .ok_or_else(|| anyhow!("History entry {} not found", entry_id))?;
        // Decrypted in memory; no temporary file.
        let source = self.sources().get(&entry.id).cloned();
        let samples = import::job_samples(&entry.file_name, source.as_ref(), || {
            history.recording_samples(entry.id)
        })?;
        if samples.is_empty() {
            return Err(anyhow!("Recording has no audio samples"));
        }

        let control = JobControl::new(self, entry.id, cancelled);
        let done =
            transcriber.transcribe_in_chunks(samples, entry.post_process_requested, &control)?;
        let Some(Transcription {
            text,
            language,
            word_changes,
            ..
        }) = done
        else {
            return Ok(JobEnd::Cancelled);
        };
        if text.is_empty() {
            return Err(anyhow!("Recording contains no speech"));
        }
        let stopped = || cancelled.load(Ordering::Acquire);
        if stopped() {
            return Ok(JobEnd::Cancelled);
        }

        // Post-processing can take a while; a cancel ends it, and nothing more
        // is sent.
        let processed = tauri::async_runtime::block_on(complete_unless_cancelled(
            process_transcription_output(&self.app, &text, entry.post_process_requested),
            stopped,
        ));
        let Some(processed) = processed.filter(|_| !stopped()) else {
            return Ok(JobEnd::Cancelled);
        };
        let cleanup_notice = crate::actions::file_cleanup_notice(&processed);
        if !self.lock().begin_commit() {
            return Ok(JobEnd::Cancelled);
        }
        let saved = history.update_transcription(
            entry.id,
            text,
            processed.post_processed_text,
            processed.post_process_prompt,
            language,
            word_changes,
        );
        if let Err(e) = saved {
            // Deleted while the save was under way: nothing to report.
            if tauri::async_runtime::block_on(history.get_entry_by_id(entry_id))?.is_none() {
                return Ok(JobEnd::Cancelled);
            }
            return Err(e);
        }
        Ok(JobEnd::Finished { cleanup_notice })
    }
}
