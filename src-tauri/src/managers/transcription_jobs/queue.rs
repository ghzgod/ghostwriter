//! Which entries wait for a background transcription, and which one runs.

use std::collections::VecDeque;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

/// The job on the worker thread.
pub(super) struct Running {
    pub(super) entry_id: i64,
    /// Raised by a cancel; the job stops before its next piece.
    pub(super) cancelled: Arc<AtomicBool>,
}

/// Which waiting line an entry joins.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Lane {
    /// Transcribed again from its recording; someone is waiting on it.
    Retry,
    /// A file that was just imported.
    File,
}

#[derive(Default)]
pub(super) struct Jobs {
    /// Entries to transcribe again. They go ahead of files.
    pub(super) retries: VecDeque<i64>,
    /// Entries of imported files.
    pub(super) files: VecDeque<i64>,
    pub(super) running: Option<Running>,
}

impl Jobs {
    /// Whether the entry is queued or running.
    pub(super) fn has(&self, entry_id: i64) -> bool {
        let running = matches!(&self.running, Some(job) if job.entry_id == entry_id);
        running
            || [&self.retries, &self.files]
                .iter()
                .any(|line| line.contains(&entry_id))
    }

    pub(super) fn is_idle(&self) -> bool {
        self.running.is_none() && self.retries.is_empty() && self.files.is_empty()
    }

    pub(super) fn enqueue(&mut self, entry_id: i64, lane: Lane) {
        match lane {
            Lane::Retry => self.retries.push_back(entry_id),
            Lane::File => self.files.push_back(entry_id),
        }
    }

    /// Takes the next waiting entry, retries first.
    pub(super) fn next_waiting(&mut self) -> Option<i64> {
        match self.retries.pop_front() {
            Some(id) => Some(id),
            None => self.files.pop_front(),
        }
    }

    /// Drops the entry from the waiting lines; whether it was in one.
    pub(super) fn unqueue(&mut self, entry_id: i64) -> bool {
        let mut dropped = false;
        for line in [&mut self.retries, &mut self.files] {
            let len = line.len();
            line.retain(|&queued| queued != entry_id);
            dropped |= line.len() < len;
        }
        dropped
    }

    /// Raises the running job's cancel flag if it is for `entry_id`.
    pub(super) fn stop_if_running(&self, entry_id: i64) {
        if let Some(job) = self.running.as_ref().filter(|job| job.entry_id == entry_id) {
            job.cancelled
                .store(true, std::sync::atomic::Ordering::Release);
        }
    }
}
