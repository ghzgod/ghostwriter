//! Which entries wait for a background transcription, and which one runs.

use std::collections::VecDeque;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

/// The job on the worker thread.
pub(super) struct Running {
    pub(super) entry_id: i64,
    /// Raised by a cancel; the job stops before its next piece.
    pub(super) cancelled: Arc<AtomicBool>,
    /// The save has begun, so it can no longer be cancelled.
    pub(super) committing: bool,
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
        let running = self.running.as_ref();
        if let Some(job) = running.filter(|job| job.entry_id == entry_id && !job.committing) {
            job.cancelled
                .store(true, std::sync::atomic::Ordering::Release);
        }
    }

    /// Starts the running job's save unless it was cancelled. Under the same
    /// lock as [`Jobs::stop_if_running`], so exactly one of them wins.
    pub(super) fn begin_commit(&mut self) -> bool {
        match self.running.as_mut() {
            Some(job) if !job.cancelled.load(std::sync::atomic::Ordering::Acquire) => {
                job.committing = true;
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    fn running() -> (Jobs, Arc<AtomicBool>) {
        let cancelled = Arc::new(AtomicBool::new(false));
        let jobs = Jobs {
            running: Some(Running {
                entry_id: 1,
                cancelled: cancelled.clone(),
                committing: false,
            }),
            ..Jobs::default()
        };
        (jobs, cancelled)
    }

    #[test]
    fn a_cancel_and_the_save_cannot_both_win() {
        let (mut jobs, _) = running();
        jobs.stop_if_running(1);
        assert!(!jobs.begin_commit());

        let (mut jobs, cancelled) = running();
        assert!(jobs.begin_commit());
        jobs.stop_if_running(1);
        assert!(!cancelled.load(Ordering::Acquire));
    }
}
