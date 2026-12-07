//! Payloads the frontend receives about background transcriptions.

use serde::{Deserialize, Serialize};
use specta::Type;

/// Where a background transcription stands.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum TranscriptionJobStatus {
    /// Another job is ahead of it.
    Queued,
    /// Underway, with `percent` of the audio already decoded.
    Running {
        percent: u8,
    },
    /// Done: the entry holds its new text, or the job was cancelled.
    Finished,
    Failed {
        error: String,
    },
}

/// Progress of the background transcription of one History entry.
#[derive(Clone, Debug, Serialize, Deserialize, Type, tauri_specta::Event)]
pub struct TranscriptionJob {
    pub entry_id: i64,
    pub status: TranscriptionJobStatus,
}
