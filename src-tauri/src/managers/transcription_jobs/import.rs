//! Turning a file on disk into a history entry that can be transcribed.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;

use anyhow::{anyhow, Result};

use super::types::NO_STORED_AUDIO;
use crate::audio_toolkit::decode_audio_file;
use crate::managers::transcription::panic_payload_message;
use crate::recordings::{self, StoredAudio};

/// Reads `path` into samples. A malformed file may panic the decoder, which
/// is reported as a read failure instead of unwinding the caller.
pub(super) fn read_samples(path: &Path) -> Result<Vec<f32>> {
    let read = catch_unwind(AssertUnwindSafe(|| decode_audio_file(path)));
    let samples = match read {
        Ok(result) => result?,
        Err(payload) => {
            return Err(anyhow!(
                "Failed to read the file: {}",
                panic_payload_message(payload.as_ref())
            ))
        }
    };
    if samples.is_empty() {
        return Err(anyhow!("The file has no audio"));
    }
    Ok(samples)
}

/// Decodes `path` once, so an unreadable file is reported at once, and seals a
/// copy into `dir` when audio is kept. Nothing is written otherwise, and the
/// samples are not held for the queue.
pub(super) fn import_audio(path: &Path, dir: &Path, keep: bool) -> Result<StoredAudio> {
    let samples = read_samples(path)?;
    if !keep {
        return Ok(StoredAudio::none());
    }
    recordings::store_recording(dir, recordings::IMPORT_PREFIX, &samples)
}

/// The samples a job transcribes: the stored recording, else the file it was
/// imported from, which is only known until Ghostwriter quits.
pub(super) fn job_samples(
    file_name: &str,
    source: Option<&Path>,
    stored: impl FnOnce() -> Result<Vec<f32>>,
) -> Result<Vec<f32>> {
    if !file_name.is_empty() {
        return stored().map_err(|e| anyhow!("Failed to load audio: {}", e));
    }
    match source.filter(|path| path.is_file()) {
        Some(path) => read_samples(path),
        None => Err(anyhow!(NO_STORED_AUDIO)),
    }
}

/// What the entry shows as its source: the file's name, or the whole path
/// when it has none.
pub(super) fn source_label(path: &Path) -> String {
    match path.file_name() {
        Some(name) => name.to_string_lossy().into_owned(),
        None => path.display().to_string(),
    }
}
