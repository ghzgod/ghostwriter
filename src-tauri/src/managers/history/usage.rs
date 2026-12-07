//! The `usage_totals` table: one row, created outside the numbered steps.

use super::files::wav_length_ms;
use super::model::{HistoryEntry, UsageTotals};
use super::schema::{table_exists, USAGE_TOTALS_DDL};
use anyhow::Result;
use log::info;
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;

pub fn words_in(text: &str) -> u64 {
    text.split_whitespace().count() as u64
}

/// Creates the table when absent and fills it from the dictations already in
/// history (transcribed files do not count).
pub fn ensure_table(conn: &Connection, recordings: &Path) -> Result<()> {
    if table_exists(conn, "usage_totals")? {
        return Ok(());
    }
    conn.execute(USAGE_TOTALS_DDL, [])?;

    let mut stmt = conn.prepare(
        "SELECT file_name, COALESCE(post_processed_text, transcription_text)
         FROM transcription_history WHERE source_name IS NULL",
    )?;
    let past = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    drop(stmt);

    let (words, speech_ms) = past
        .iter()
        .map(|(file, text)| (file, words_in(text)))
        .filter(|(_, n)| *n > 0)
        .fold((0u64, 0u64), |(w, ms), (file, n)| {
            let len = wav_length_ms(&recordings.join(file))
                .and_then(|v| u64::try_from(v).ok())
                .unwrap_or(0);
            (w + n, ms + len)
        });

    conn.execute(
        "INSERT INTO usage_totals (id, words, speech_ms) VALUES (1, ?1, ?2)",
        params![words as i64, speech_ms as i64],
    )?;
    info!("Seeded usage totals: {words} words, {speech_ms} ms");
    Ok(())
}

/// What a new dictation contributes, or `None` when it produced no text.
pub fn contribution(entry: &HistoryEntry) -> Option<(u64, u64)> {
    let words = words_in(entry.final_text());
    (words > 0).then(|| {
        let speech = entry.duration_ms.and_then(|ms| u64::try_from(ms).ok());
        (words, speech.unwrap_or(0))
    })
}

pub fn read(conn: &Connection) -> Result<UsageTotals> {
    let stored = conn
        .query_row(
            "SELECT words, speech_ms FROM usage_totals WHERE id = 1",
            [],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
        )
        .optional()?;
    let clamp = |v: i64| v.max(0) as u64;
    Ok(stored
        .map(|(w, ms)| UsageTotals {
            words: clamp(w),
            speech_ms: clamp(ms),
        })
        .unwrap_or_default())
}

pub fn add(conn: &Connection, words: u64, speech_ms: u64) -> Result<()> {
    conn.execute(
        "UPDATE usage_totals SET words = words + ?1, speech_ms = speech_ms + ?2 WHERE id = 1",
        params![words as i64, speech_ms as i64],
    )?;
    Ok(())
}
