//! Which entries and recordings the retention settings have expired, and how
//! they are erased. Starred entries are never chosen. Transcribed files keep
//! their text under every limit, and their audio until Keep Recordings is off.

use super::entries;
use super::files::shred_unreferenced;
use super::model::{CleanupReport, RetentionImpact, RetentionKind, Stale};
use crate::settings::HistoryRetention;
use anyhow::Result;
use rusqlite::{params, Connection};
use std::collections::HashSet;
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// Whole dictations, text included.
    Dictations,
    /// Only entries that still have audio; their text is kept.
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

/// What `policy` has expired at `now` (unix seconds). Recordings: with the
/// limit off every unstarred recording goes, transcribed files included;
/// otherwise the same count or age rule applies, counted among dictations that
/// still have audio.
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
            "SELECT id, file_name FROM transcription_history WHERE saved = 0 AND file_name != ''",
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

/// What one cleanup removes: whole entries, and recordings whose text stays.
pub struct Plan {
    pub entries: Vec<Stale>,
    pub recordings: Vec<Stale>,
}

/// The one selection behind both the cleanup and its preview, so the two
/// cannot disagree. `history` is `None` when only recordings are cleaned.
pub fn plan(
    conn: &Connection,
    history: Option<HistoryRetention>,
    recording: HistoryRetention,
    now: i64,
) -> Result<Plan> {
    let entries = match history {
        Some(policy) => expired(conn, policy, now, Target::Dictations)?,
        None => Vec::new(),
    };
    // Entries go oldest first, so leaving them out here picks the same
    // recordings as selecting again after they are gone.
    let gone: HashSet<i64> = entries.iter().map(|item| item.id).collect();
    let mut recordings = expired(conn, recording, now, Target::Recordings)?;
    recordings.retain(|item| !gone.contains(&item.id));
    Ok(Plan {
        entries,
        recordings,
    })
}

impl Plan {
    /// Identify the rows and recordings, without sending file names to the UI.
    /// A star change can replace a row without changing either count.
    pub fn impact(&self) -> RetentionImpact {
        use sha2::{Digest, Sha256};

        if self.entries.is_empty() && self.recordings.is_empty() {
            return RetentionImpact::default();
        }
        let mut digest = Sha256::new();
        for group in [&self.entries, &self.recordings] {
            let mut rows: Vec<_> = group.iter().collect();
            rows.sort_unstable_by_key(|row| row.id);
            digest.update(rows.len().to_le_bytes());
            for row in rows {
                digest.update(row.id.to_le_bytes());
                digest.update(row.file.len().to_le_bytes());
                digest.update(row.file.as_bytes());
            }
        }
        RetentionImpact {
            entries: self.entries.len() as u32,
            recordings: self.recordings.len() as u32,
            selection: Some(format!("{:x}", digest.finalize())),
        }
    }
}

/// What choosing `retention` for `kind` would remove now.
pub fn change_plan(
    conn: &Connection,
    kind: RetentionKind,
    retention: HistoryRetention,
    current_recording: HistoryRetention,
    now: i64,
) -> Result<Plan> {
    match kind {
        RetentionKind::History => plan(conn, Some(retention), current_recording, now),
        RetentionKind::Recording => plan(conn, None, retention, now),
    }
}

/// Carries out `plan`, telling `removed` about each entry that went.
pub fn apply(
    conn: &Connection,
    dir: &Path,
    plan: &Plan,
    mut removed: impl FnMut(i64),
) -> Result<CleanupReport> {
    let mut report = CleanupReport::default();
    for item in &plan.entries {
        if !remove_entry(conn, dir, item.id, &item.file)? {
            report.failed += 1;
        }
        report.removed_entries += 1;
        removed(item.id);
    }
    if !plan.entries.is_empty() {
        flush_wal(conn)?;
    }
    report.failed += drop_recordings(conn, dir, &plan.recordings)?;
    report.removed_recordings = plan.recordings.len() as u32;
    Ok(report)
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
/// unreadable), then the row goes, then the file is shredded. `false` when the
/// file could not be erased.
pub fn remove_entry(conn: &Connection, dir: &Path, id: i64, file_name: &str) -> Result<bool> {
    conn.execute(
        "UPDATE transcription_history SET recording_key = NULL WHERE id = ?1",
        [id],
    )?;
    conn.execute("DELETE FROM transcription_history WHERE id = ?1", [id])?;
    shred_unreferenced(conn, dir, file_name)
}

/// Drops the recordings of `stale` and keeps their text. Returns how many
/// files could not be erased.
pub fn drop_recordings(conn: &Connection, dir: &Path, stale: &[Stale]) -> Result<u32> {
    let mut failed = 0;
    for item in stale {
        conn.execute(
            "UPDATE transcription_history SET recording_key = NULL, file_name = '' WHERE id = ?1",
            params![item.id],
        )?;
        if !shred_unreferenced(conn, dir, &item.file)? {
            failed += 1;
        }
    }
    if !stale.is_empty() {
        flush_wal(conn)?;
    }
    Ok(failed)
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
