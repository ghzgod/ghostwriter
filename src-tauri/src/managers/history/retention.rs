//! Which entries and recordings the retention settings have expired, and how
//! they are erased. Starred entries and transcribed files are never chosen.

use super::entries;
use super::files::shred;
use super::model::Stale;
use crate::settings::HistoryRetention;
use anyhow::Result;
use rusqlite::{params, Connection};
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// Whole dictations, text included.
    Dictations,
    /// Only dictations that still have audio; their text is kept.
    Recordings,
}

const UNSTARRED_DICTATIONS: &str = "saved = 0 AND source_name IS NULL";

fn collect(conn: &Connection, sql: &str, args: impl rusqlite::Params) -> Result<Vec<Stale>> {
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt
        .query_map(args, |row| {
            Ok(Stale::new(row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// What `policy` has expired at `now` (unix seconds). Recordings: with
/// history off every unstarred recording goes; otherwise the same count or
/// age rule applies, counted among dictations that still have audio.
pub fn expired(
    conn: &Connection,
    policy: HistoryRetention,
    now: i64,
    target: Target,
) -> Result<Vec<Stale>> {
    let scope = match target {
        Target::Dictations => UNSTARRED_DICTATIONS.to_string(),
        Target::Recordings => format!("{UNSTARRED_DICTATIONS} AND file_name != ''"),
    };

    if target == Target::Recordings && !policy.saves_dictations() {
        return collect(
            conn,
            &format!("SELECT id, file_name FROM transcription_history WHERE {scope}"),
            [],
        );
    }
    if let Some(keep) = policy.keep_count() {
        return collect(
            conn,
            &format!(
                "SELECT id, file_name FROM transcription_history WHERE {scope}
                 ORDER BY timestamp DESC, id DESC LIMIT -1 OFFSET ?1"
            ),
            [keep as i64],
        );
    }
    if let Some(age) = policy.max_age_secs() {
        return collect(
            conn,
            &format!(
                "SELECT id, file_name FROM transcription_history WHERE {scope} AND timestamp < ?1"
            ),
            [now - age],
        );
    }
    Ok(Vec::new())
}

/// Folds a write-ahead log into the main file so wiped keys leave no copy.
pub fn flush_wal(conn: &Connection) -> Result<()> {
    let mode: String = conn.pragma_query_value(None, "journal_mode", |row| row.get(0))?;
    if mode.eq_ignore_ascii_case("wal") {
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
    }
    Ok(())
}

/// Removes an entry. The key is nulled first (that is what makes the file
/// unreadable), then the row goes, then the file is shredded.
pub fn remove_entry(conn: &Connection, dir: &Path, id: i64, file_name: &str) -> Result<()> {
    conn.execute(
        "UPDATE transcription_history SET recording_key = NULL WHERE id = ?1",
        [id],
    )?;
    conn.execute("DELETE FROM transcription_history WHERE id = ?1", [id])?;
    shred(dir, file_name);
    Ok(())
}

/// Drops the recordings of `stale` and keeps their text.
pub fn drop_recordings(conn: &Connection, dir: &Path, stale: &[Stale]) -> Result<()> {
    for item in stale {
        conn.execute(
            "UPDATE transcription_history SET recording_key = NULL, file_name = '' WHERE id = ?1",
            params![item.id],
        )?;
        shred(dir, &item.file);
    }
    if stale.is_empty() {
        Ok(())
    } else {
        flush_wal(conn)
    }
}

/// Entries after their recording was dropped, in `stale` order, skipping any
/// that vanished.
pub fn survivors(conn: &Connection, stale: &[Stale]) -> Result<Vec<super::model::HistoryEntry>> {
    let mut out = Vec::new();
    for item in stale {
        if let Some(entry) = entries::find(conn, item.id)? {
            out.push(entry);
        }
    }
    Ok(out)
}
