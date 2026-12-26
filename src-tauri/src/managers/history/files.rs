//! Recording files that sit next to history.db.

use crate::audio_toolkit::audio::wav_sample_count;
use crate::recordings::{self, IMPORT_PREFIX};
use anyhow::Result;
use log::error;
use rusqlite::{params, Connection};
use std::collections::HashSet;
use std::fs;
use std::io::Cursor;
use std::path::Path;
use zeroize::Zeroizing;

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
/// `false` when the file could not be erased.
pub fn shred(dir: &Path, file_name: &str) -> bool {
    if file_name.is_empty() {
        return true;
    }
    if Path::new(file_name).file_name().and_then(|n| n.to_str()) != Some(file_name) {
        return false;
    }
    match recordings::erase_file(&dir.join(file_name)) {
        Ok(()) => true,
        Err(e) => {
            error!("Failed to erase recording {}: {}", file_name, e);
            false
        }
    }
}

/// [`shred`], unless a row still names the file: rows saved by older builds
/// within one second share a recording.
pub fn shred_unreferenced(conn: &Connection, dir: &Path, file_name: &str) -> Result<bool> {
    let shared: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM transcription_history WHERE file_name = ?1)",
        [file_name],
        |row| row.get(0),
    )?;
    Ok(shared || shred(dir, file_name))
}

/// Earlier imports were named ghostwriter-file-<unix milliseconds>.wav.
/// A prefix alone is insufficient to identify a recording we own.
fn plain_import_name(name: &str) -> bool {
    name.strip_prefix(IMPORT_PREFIX)
        .and_then(|tail| tail.strip_prefix('-'))
        .and_then(|tail| tail.strip_suffix(".wav"))
        .is_some_and(|stamp| !stamp.is_empty() && stamp.bytes().all(|b| b.is_ascii_digit()))
}

/// Encrypted recordings and their partial writes, plus the plain copies
/// imports used to leave.
fn is_sweepable(name: &str) -> bool {
    let ext = recordings::ENCRYPTED_EXT;
    let encrypted =
        name.ends_with(&format!(".{ext}")) || name.ends_with(&format!(".{ext}.partial"));
    encrypted || plain_import_name(name.strip_suffix(".partial").unwrap_or(name))
}

/// Removes recordings that no row names: leftovers of a dictation or import
/// that never finished. Other plain WAVs are left alone, and nothing is removed
/// when the table cannot be read.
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
        .filter(|name| is_sweepable(name) && !referenced.contains(name))
        .for_each(|name| {
            shred(dir, &name);
        });
}

/// Encrypts the plain WAVs that earlier builds stored for imports. An entry
/// that fails keeps its plain file and row as they were.
pub fn encrypt_plain_imports(conn: &Connection, dir: &Path) -> Result<()> {
    let plain: Vec<(i64, String)> = conn
        .prepare(
            "SELECT id, file_name FROM transcription_history
                 WHERE source_name IS NOT NULL AND recording_key IS NULL
                   AND file_name LIKE '%.wav'",
        )?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<std::result::Result<_, _>>()?;
    for (id, name) in plain {
        if !plain_import_name(&name) {
            continue;
        }
        if let Err(e) = encrypt_plain_import(conn, dir, id, &name) {
            error!("Failed to encrypt the recording of history entry {id}: {e}");
        }
    }
    Ok(())
}

fn encrypt_plain_import(conn: &Connection, dir: &Path, id: i64, name: &str) -> Result<()> {
    let path = dir.join(name);
    if !fs::symlink_metadata(&path)?.is_file() {
        return Ok(());
    }
    let wav = Zeroizing::new(fs::read(path)?);
    wav_sample_count(Cursor::new(&wav[..]))?;
    // Reads the copy back and compares it before returning.
    let stored = recordings::store_wav(dir, IMPORT_PREFIX, &wav)?;
    let moved = conn.execute(
        "UPDATE transcription_history SET file_name = ?1, recording_key = ?2
             WHERE id = ?3 AND file_name = ?4 AND recording_key IS NULL",
        params![stored.file_name, stored.key, id, name],
    );
    if !matches!(moved, Ok(1)) {
        // Failed, or the entry was deleted meanwhile.
        shred(dir, &stored.file_name);
        moved?;
        return Ok(());
    }
    shred_unreferenced(conn, dir, name)?;
    Ok(())
}
