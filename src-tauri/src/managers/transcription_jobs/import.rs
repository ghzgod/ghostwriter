//! Turning a file on disk into a history entry that can be transcribed.

use std::collections::TryReserveError;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Result};
use sha2::{Digest, Sha256};

use super::types::{FileImportFailure, NO_STORED_AUDIO};
use crate::audio_toolkit::{decode_audio_blocks, TooLong};
use crate::managers::transcription::panic_payload_message;
use crate::recordings::{self, StoredAudio, WavBuffer};

/// Reads `path` a block of samples at a time and returns their fingerprint. A
/// malformed file may panic the decoder, which is reported as a read failure
/// instead of unwinding the caller.
fn read_blocks(path: &Path, take: &mut dyn FnMut(&[f32]) -> Result<()>) -> Result<Fingerprint> {
    let mut digest = Sha256::new();
    let mut empty = true;
    let read = catch_unwind(AssertUnwindSafe(|| {
        decode_audio_blocks(path, &mut |block| {
            empty = false;
            for sample in block {
                digest.update(sample.to_le_bytes());
            }
            take(block)
        })
    }));
    match read {
        Ok(result) => result?,
        Err(payload) => {
            return Err(anyhow!(
                "Failed to read the file: {}",
                panic_payload_message(payload.as_ref())
            ))
        }
    }
    if empty {
        return Err(anyhow!("The file has no audio"));
    }
    Ok(digest.finalize().into())
}

/// The samples of `path` and their fingerprint.
pub(super) fn read_samples(path: &Path) -> Result<(Vec<f32>, Fingerprint)> {
    let mut samples = Vec::new();
    let seen = read_blocks(path, &mut |block| {
        samples.try_reserve(block.len())?;
        samples.extend_from_slice(block);
        Ok(())
    })?;
    Ok((samples, seen))
}

/// Tells one decoded audio from another.
pub(super) type Fingerprint = [u8; 32];

/// A file imported without keeping its audio.
#[derive(Clone)]
pub(super) struct Source {
    pub(super) path: PathBuf,
    pub(super) fingerprint: Fingerprint,
}

fn failure(error: anyhow::Error) -> FileImportFailure {
    log::error!("Failed to read a file to import: {error:#}");
    if error.is::<TooLong>() {
        FileImportFailure::TooLong
    } else if error.is::<TryReserveError>() {
        FileImportFailure::NotAdded
    } else {
        FileImportFailure::Unreadable
    }
}

/// Decodes `path` once, so an unreadable file is reported at once, and seals a
/// copy into `dir` when audio is kept. `keep` is asked again once the file is
/// read, since that takes a while. Nothing is written otherwise, and the
/// samples are not held for the queue, only their fingerprint.
pub(super) fn import_audio(
    path: &Path,
    dir: &Path,
    keep: impl Fn() -> bool,
) -> Result<(StoredAudio, Fingerprint), FileImportFailure> {
    if !keep() {
        let seen = read_blocks(path, &mut |_| Ok(())).map_err(failure)?;
        return Ok((StoredAudio::none(), seen));
    }
    let mut wav = WavBuffer::new();
    let seen = read_blocks(path, &mut |block| wav.push(block)).map_err(failure)?;
    if !keep() {
        return Ok((StoredAudio::none(), seen));
    }
    let not_added = |e: anyhow::Error| {
        log::error!("Failed to store an imported recording: {e}");
        FileImportFailure::NotAdded
    };
    let audio = wav
        .finish()
        .and_then(|wav| recordings::store_wav(dir, recordings::IMPORT_PREFIX, wav))
        .map_err(not_added)?;
    Ok((audio, seen))
}

/// The samples a job transcribes: the stored recording, else the file it was
/// imported from, which is only known until Ghostwriter quits and must still
/// hold the same audio.
pub(super) fn job_samples(
    file_name: &str,
    source: Option<&Source>,
    stored: impl FnOnce() -> Result<Vec<f32>>,
) -> Result<Vec<f32>> {
    // What to report when the original can't be read either.
    let mut unread = None;
    if !file_name.is_empty() {
        match stored() {
            Ok(samples) => return Ok(samples),
            Err(e) if source.is_none() => return Err(anyhow!("Failed to load audio: {}", e)),
            Err(e) => {
                log::warn!("Reading the original, the stored copy failed: {e}");
                // Missing, it was erased since the entry was read.
                let erased = e
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound);
                unread = (!erased).then_some(e);
            }
        }
    }
    let no_audio = || match &unread {
        Some(e) => anyhow!("Failed to load audio: {}", e),
        None => anyhow!(NO_STORED_AUDIO),
    };
    let Some(source) = source.filter(|source| source.path.is_file()) else {
        return Err(no_audio());
    };
    let (samples, seen) = read_samples(&source.path).map_err(|e| match unread {
        Some(_) => no_audio(),
        None => e,
    })?;
    if seen != source.fingerprint {
        return Err(no_audio());
    }
    Ok(samples)
}

/// What the entry shows as its source: the file's name, or the whole path
/// when it has none.
pub(super) fn source_label(path: &Path) -> String {
    match path.file_name() {
        Some(name) => name.to_string_lossy().into_owned(),
        None => path.display().to_string(),
    }
}
