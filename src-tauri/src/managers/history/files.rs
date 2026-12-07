//! Recording files that sit next to history.db.

use crate::recordings;
use log::error;
use rusqlite::Connection;
use std::collections::HashSet;
use std::fs;
use std::path::Path;

/// Length of the PCM WAV at `path`, if its header can be read.
pub fn wav_length_ms(path: &Path) -> Option<i64> {
    let reader = hound::WavReader::open(path).ok()?;
    let rate = i64::from(reader.spec().sample_rate);
    if rate <= 0 {
        return None;
    }
    Some(i64::from(reader.duration()) * 1000 / rate)
}

/// Shreds one recording; an empty name means there is nothing to shred.
pub fn shred(dir: &Path, file_name: &str) {
    if file_name.is_empty() {
        return;
    }
    if let Err(e) = recordings::erase_file(&dir.join(file_name)) {
        error!("Failed to erase recording {}: {}", file_name, e);
    }
}

fn is_encrypted_name(name: &str) -> bool {
    let ext = recordings::ENCRYPTED_EXT;
    name.ends_with(&format!(".{ext}")) || name.ends_with(&format!(".{ext}.partial"))
}

/// Removes encrypted recordings (and their partial writes) that no row names:
/// leftovers of a dictation that never finished. Plain WAVs are left alone,
/// and nothing is removed when the table cannot be read.
pub fn sweep_orphans(conn: &Connection, dir: &Path) {
    let Ok(listing) = fs::read_dir(dir) else {
        return;
    };
    let referenced: Result<HashSet<String>, rusqlite::Error> = conn
        .prepare("SELECT file_name FROM transcription_history")
        .and_then(|mut q| q.query_map([], |r| r.get(0))?.collect());
    let Ok(referenced) = referenced else {
        return;
    };
    listing
        .flatten()
        .map(|item| item.file_name().to_string_lossy().into_owned())
        .filter(|name| is_encrypted_name(name) && !referenced.contains(name))
        .for_each(|name| shred(dir, &name));
}
