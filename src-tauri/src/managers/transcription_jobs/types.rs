//! Payloads the frontend receives about background transcriptions.

use serde::{Deserialize, Serialize};
use specta::Type;

/// The `Failed` error of an entry with no audio to transcribe: none was kept,
/// and the file it came from is no longer known.
pub const NO_STORED_AUDIO: &str = "no_stored_audio";

/// Why a file was not added to History.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum FileImportFailure {
    /// No audio could be read from it.
    Unreadable,
    /// Longer than the longest file that can be transcribed.
    TooLong,
    /// It was read, but not saved.
    NotAdded,
}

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
