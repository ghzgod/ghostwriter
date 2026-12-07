//! Turning a file on disk into a history entry that can be transcribed.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;

use anyhow::{anyhow, Result};
use log::error;

use crate::audio_toolkit::{decode_audio_file, save_wav_file};
use crate::managers::transcription::panic_payload_message;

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

/// Name the stored recording of an import gets.
pub(super) fn recording_name() -> String {
    format!(
        "ghostwriter-file-{}.wav",
        chrono::Utc::now().timestamp_millis()
    )
}

/// Writes `samples` to `target`. The data goes to a sibling file that is then
/// renamed, so a crash never leaves a partial recording under the real name.
pub(super) fn store_recording(target: &Path, samples: &[f32]) -> Result<()> {
    let partial = target.with_extension("wav.partial");
    let stored = save_wav_file(&partial, samples)
        .and_then(|()| std::fs::rename(&partial, target).map_err(Into::into));
    if stored.is_err() {
        remove_recording(&partial);
    }
    stored
}

/// What the entry shows as its source: the file's name, or the whole path
/// when it has none.
pub(super) fn source_label(path: &Path) -> String {
    match path.file_name() {
        Some(name) => name.to_string_lossy().into_owned(),
        None => path.display().to_string(),
    }
}

/// Best-effort cleanup; the caller is already reporting the failure.
pub(super) fn remove_recording(path: &Path) {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            error!("Failed to remove {}: {}", path.display(), e);
        }
        _ => {}
    }
}
