//! Row-level access to `transcription_history`.

use super::model::{HistoryEntry, HistoryOutcome, PaginatedHistory};
use super::words;
use crate::language_detection::{LanguageDecision, LanguageSource};
use anyhow::Result;
use icu_normalizer::ComposingNormalizerBorrowed;
use rusqlite::functions::FunctionFlags;
use rusqlite::{params, Connection, OptionalExtension, Row, TransactionBehavior};

/// Columns read into an entry, in the order `from_row` expects them.
const FIELDS: [&str; 14] = [
    "id",
    "file_name",
    "timestamp",
    "saved",
    "title",
    "transcription_text",
    "post_processed_text",
    "post_process_prompt",
    "post_process_requested",
    "source_name",
    "language",
    "language_source",
    "word_changes",
    "outcome",
];

fn select_list() -> String {
    FIELDS.join(", ")
}

fn from_row(row: &Row<'_>) -> rusqlite::Result<HistoryEntry> {
    let source: Option<String> = row.get(11)?;
    let outcome: Option<String> = row.get(13)?;
    Ok(HistoryEntry {
        id: row.get(0)?,
        file_name: row.get(1)?,
        timestamp: row.get(2)?,
        saved: row.get(3)?,
        title: row.get(4)?,
        transcription_text: row.get(5)?,
        post_processed_text: row.get(6)?,
        post_process_prompt: row.get(7)?,
        post_process_requested: row.get(8)?,
        source_name: row.get(9)?,
        language: row.get(10)?,
        language_source: source.as_deref().and_then(LanguageSource::parse),
        word_changes: words::decode(row.get(12)?),
        outcome: outcome.as_deref().and_then(HistoryOutcome::parse),
        duration_ms: None,
    })
}

/// A language decision as the pair of columns it is stored in.
pub fn language_columns(
    decision: Option<LanguageDecision>,
) -> (Option<String>, Option<LanguageSource>) {
    decision.map_or((None, None), |d| (d.language, Some(d.source)))
}

/// Columns written for a new row; `recording_key` is the only one that is
/// never read back into an entry.
const WRITTEN: [&str; 14] = [
    "file_name",
    "timestamp",
    "saved",
    "title",
    "transcription_text",
    "post_processed_text",
    "post_process_prompt",
    "post_process_requested",
    "source_name",
    "language",
    "language_source",
    "word_changes",
    "recording_key",
    "outcome",
];

pub fn insert(conn: &Connection, e: &HistoryEntry, key: Option<&str>) -> Result<i64> {
    let marks = (1..=WRITTEN.len())
        .map(|n| format!("?{n}"))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "INSERT INTO transcription_history ({}) VALUES ({marks})",
        WRITTEN.join(", ")
    );
    let source = e.language_source.map(LanguageSource::as_str);
    let changes = words::encode(&e.word_changes);
    let outcome = e.outcome.map(HistoryOutcome::as_str);
    conn.execute(
        &sql,
        params![
            e.file_name,
            e.timestamp,
            e.saved,
            e.title,
            e.transcription_text,
            e.post_processed_text,
            e.post_process_prompt,
            e.post_process_requested,
            e.source_name,
            e.language,
            source,
            changes,
            key,
            outcome,
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

pub struct Retranscription {
    pub text: String,
    pub cleaned: Option<String>,
    pub prompt: Option<String>,
    pub language: Option<LanguageDecision>,
    pub changes: Vec<crate::audio_toolkit::WordChange>,
}

/// Number of rows touched.
pub fn overwrite_transcription(conn: &Connection, id: i64, r: Retranscription) -> Result<usize> {
    let (language, source) = language_columns(r.language);
    Ok(conn.execute(
        "UPDATE transcription_history
             SET transcription_text = ?1,
                 post_processed_text = ?2,
                 post_process_prompt = ?3,
                 language = ?4,
                 language_source = ?5,
                 word_changes = ?6
             WHERE id = ?7",
        params![
            r.text,
            r.cleaned,
            r.prompt,
            language,
            source.map(LanguageSource::as_str),
            words::encode(&r.changes),
            id
        ],
    )?)
}

/// Takes one rewrite back in an entry. `false` when its place could not be
/// told and the words stay as they are. An entry that no longer lists the
/// rewrite, after a retry or an earlier undo, is refused.
pub fn undo_change(
    conn: &mut Connection,
    id: i64,
    from: &str,
    to: &str,
    at: Option<u32>,
) -> Result<bool> {
    // Nothing else may write between the read and the write.
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let before = find(&tx, id)?.ok_or_else(|| super::not_found(id))?;
    let listed = |c: &crate::audio_toolkit::WordChange| c.from == from && c.to == to && c.at == at;
    if !before.word_changes.iter().any(listed) {
        return Err(anyhow::anyhow!("the entry no longer has this replacement"));
    }
    let done = words::revert(
        &before.transcription_text,
        before.post_processed_text.as_deref(),
        &before.word_changes,
        (from, to, at),
    );
    tx.execute(
        "UPDATE transcription_history
             SET transcription_text = ?1, post_processed_text = ?2, word_changes = ?3
             WHERE id = ?4",
        params![done.text, done.cleaned, words::encode(&done.changes), id],
    )?;
    tx.commit()?;
    Ok(done.restored)
}

pub fn find(conn: &Connection, id: i64) -> Result<Option<HistoryEntry>> {
    let sql = format!(
        "SELECT {} FROM transcription_history WHERE id = ?1",
        select_list()
    );
    Ok(conn.query_row(&sql, [id], from_row).optional()?)
}

/// Like `find`, but a missing row is an error from the database layer.
pub fn get(conn: &Connection, id: i64) -> Result<HistoryEntry> {
    let sql = format!(
        "SELECT {} FROM transcription_history WHERE id = ?1",
        select_list()
    );
    Ok(conn.query_row(&sql, [id], from_row)?)
}

/// The one rule history search compares text by; the frontend implements the
/// same one for live entries and highlighting. Both sides of a comparison go
/// through: NFC, then Unicode lowercase (not locale-specific), then final sigma
/// to sigma, then NFC. A match is a literal substring of the folded text, and
/// the query is trimmed first.
pub fn fold(text: &str) -> String {
    let nfc = ComposingNormalizerBorrowed::new_nfc();
    let lower = nfc
        .normalize(text)
        .to_lowercase()
        .replace('\u{3c2}', "\u{3c3}");
    nfc.normalize(&lower).into_owned()
}

/// Makes [`fold`] callable from SQL as `history_fold`; NULL stays NULL.
fn register_fold(conn: &Connection) -> rusqlite::Result<()> {
    conn.create_scalar_function(
        "history_fold",
        1,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| Ok(ctx.get::<Option<String>>(0)?.map(|text| fold(&text))),
    )
}

/// Newest-first page of dictations (`files == false`) or transcribed files.
/// `limit` is clamped to 100; `None` reads everything after the cursor.
/// A non-blank `query` keeps only entries whose heard text or Ghost Edit text
/// contains it, as [`fold`] compares them.
pub fn page(
    conn: &Connection,
    cursor: Option<i64>,
    limit: Option<usize>,
    files: bool,
    query: Option<&str>,
) -> Result<PaginatedHistory> {
    let cap = limit.map(|l| l.min(100));
    let take = cap.map_or(-1, |l| l as i64 + 1);
    let origin = if files { "IS NOT NULL" } else { "IS NULL" };
    let needle = query.map(str::trim).filter(|q| !q.is_empty()).map(fold);
    register_fold(conn)?;
    let sql = format!(
        "SELECT {} FROM transcription_history
             WHERE source_name {origin} AND id < ?1
               AND (?3 IS NULL
                    OR instr(history_fold(transcription_text), ?3) > 0
                    OR instr(history_fold(post_processed_text), ?3) > 0)
             ORDER BY id DESC
             LIMIT ?2",
        select_list()
    );
    let mut stmt = conn.prepare(&sql)?;
    let mut entries = stmt
        .query_map(params![cursor.unwrap_or(i64::MAX), take, needle], from_row)?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let has_more = cap.is_some_and(|c| entries.len() > c);
    if has_more {
        entries.pop();
    }
    Ok(PaginatedHistory { entries, has_more })
}

#[cfg(test)]
fn newest_where(conn: &Connection, condition: &str) -> Result<Option<HistoryEntry>> {
    let sql = format!(
        "SELECT {} FROM transcription_history {condition}
             ORDER BY timestamp DESC, id DESC LIMIT 1",
        select_list()
    );
    Ok(conn.query_row(&sql, [], from_row).optional()?)
}

/// Latest dictation that has text. Files never count.
#[cfg(test)]
pub fn latest_completed(conn: &Connection) -> Result<Option<HistoryEntry>> {
    newest_where(
        conn,
        "WHERE transcription_text != '' AND source_name IS NULL",
    )
}

#[cfg(test)]
pub fn latest_any(conn: &Connection) -> Result<Option<HistoryEntry>> {
    newest_where(conn, "")
}

/// Sets `saved`. Errors when the row is missing, and when a file's transcript
/// would get a star with no audio left for it to keep: the audio can be erased
/// while the star is being clicked.
pub fn set_saved(conn: &Connection, id: i64, saved: bool) -> Result<()> {
    let (current, nothing_to_keep): (bool, bool) = conn.query_row(
        "SELECT saved, source_name IS NOT NULL AND file_name = ''
         FROM transcription_history WHERE id = ?1",
        [id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if saved && !current && nothing_to_keep {
        anyhow::bail!("The audio of entry {id} was erased");
    }
    conn.execute(
        "UPDATE transcription_history SET saved = ?1 WHERE id = ?2",
        params![saved, id],
    )?;
    Ok(())
}

pub fn file_of(conn: &Connection, id: i64) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT file_name FROM transcription_history WHERE id = ?1",
            [id],
            |row| row.get(0),
        )
        .optional()?)
}

/// File name and hex key of an entry's recording.
pub fn recording_ref(conn: &Connection, id: i64) -> Result<Option<(String, Option<String>)>> {
    Ok(conn
        .query_row(
            "SELECT file_name, recording_key FROM transcription_history WHERE id = ?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?)
}

/// (id, timestamp, raw word_changes) of entries that have rewrites, newest
/// first, from `since_secs` on.
pub fn with_rewrites(
    conn: &Connection,
    since_secs: i64,
) -> Result<Vec<(i64, i64, Option<String>)>> {
    let mut stmt = conn.prepare(
        "SELECT id, timestamp, word_changes FROM transcription_history
             WHERE word_changes IS NOT NULL AND timestamp >= ?1
             ORDER BY timestamp DESC, id DESC",
    )?;
    let rows = stmt
        .query_map([since_secs], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Every entry's final text with its rewrites, for dictionary statistics.
pub fn texts_with_rewrites(
    conn: &Connection,
) -> Result<Vec<(String, Vec<crate::audio_toolkit::WordChange>)>> {
    let mut stmt = conn.prepare(
        "SELECT transcription_text, post_processed_text, word_changes
             FROM transcription_history",
    )?;
    let rows = stmt
        .query_map([], |row| {
            let raw: String = row.get(0)?;
            let cleaned: Option<String> = row.get(1)?;
            Ok((cleaned.unwrap_or(raw), words::decode(row.get(2)?)))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}
