//! What a running job tells the transcriber: when it may continue, and how
//! far it has got.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use super::{TranscriptionJobManager, TranscriptionJobStatus};
use crate::managers::transcription::ChunkControl;

/// How often a waiting piece checks whether dictation has finished.
const DICTATION_POLL: Duration = Duration::from_millis(200);

pub(super) struct JobControl<'a> {
    pub(super) manager: &'a TranscriptionJobManager,
    pub(super) entry_id: i64,
    pub(super) cancelled: &'a AtomicBool,
    /// The last percent reported; a job starts at 0.
    pub(super) last_percent: Cell<u8>,
}

impl<'a> JobControl<'a> {
    pub(super) fn new(
        manager: &'a TranscriptionJobManager,
        entry_id: i64,
        cancelled: &'a AtomicBool,
    ) -> Self {
        JobControl {
            manager,
            entry_id,
            cancelled,
            last_percent: Cell::new(0),
        }
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}

impl ChunkControl for JobControl<'_> {
    fn proceed(&self) -> bool {
        // Dictation goes first: wait out a recording and its transcription.
        // A piece started while a stream is open would end that stream.
        while !self.is_cancelled() {
            if !crate::tray::dictation_in_progress(&self.manager.app) {
                return true;
            }
            thread::sleep(DICTATION_POLL);
        }
        false
    }

    fn progress(&self, done: usize, total: usize) {
        // The piece a cancel caught still finishes; it is not reported as
        // running.
        if self.is_cancelled() {
            return;
        }
        let percent = (done * 100 / total.max(1)).min(100) as u8;
        let previous = self.last_percent.replace(percent);
        if previous != percent {
            self.manager
                .emit(self.entry_id, TranscriptionJobStatus::Running { percent });
        }
    }
}
