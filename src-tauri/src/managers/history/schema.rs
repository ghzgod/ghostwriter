//! Creating and upgrading history.db. Numbered migrations are frozen; every
//! later addition is made without touching `user_version`, so builds that
//! predate it still open the file.

use anyhow::Result;
use log::{debug, info, warn};
use rusqlite::Connection;
use rusqlite_migration::{MigrationDefinitionError, Migrations, M};
use std::path::Path;

const STEPS: [&str; 4] = [
    concat!(
        "CREATE TABLE IF NOT EXISTS transcription_history (\n",
        "            id INTEGER PRIMARY KEY AUTOINCREMENT,\n",
        "            file_name TEXT NOT NULL,\n",
        "            timestamp INTEGER NOT NULL,\n",
        "            saved BOOLEAN NOT NULL DEFAULT 0,\n",
        "            title TEXT NOT NULL,\n",
        "            transcription_text TEXT NOT NULL\n",
        "        );"
    ),
    "ALTER TABLE transcription_history ADD COLUMN post_processed_text TEXT;",
    "ALTER TABLE transcription_history ADD COLUMN post_process_prompt TEXT;",
    "ALTER TABLE transcription_history ADD COLUMN post_process_requested BOOLEAN NOT NULL DEFAULT 0;",
];

/// Nullable text columns appended after the numbered steps, in this order.
/// `recording_key` holds the hex key of an encrypted recording and is never
/// selected into an entry. `outcome` says why a row has no text.
const LATE_COLUMNS: [&str; 6] = [
    "source_name",
    "language",
    "language_source",
    "word_changes",
    "recording_key",
    "outcome",
];

pub const USAGE_TOTALS_DDL: &str = "CREATE TABLE usage_totals (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    words INTEGER NOT NULL DEFAULT 0,
    speech_ms INTEGER NOT NULL DEFAULT 0
)";

fn numbered() -> Migrations<'static> {
    Migrations::new(STEPS.iter().map(|sql| M::up(sql)).collect())
}

#[cfg(test)]
pub fn step_count() -> usize {
    STEPS.len()
}

fn stored_version(conn: &Connection) -> Result<i32> {
    Ok(conn.pragma_query_value(None, "user_version", |row| row.get(0))?)
}

pub fn column_exists(conn: &Connection, name: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT COUNT(*) > 0 FROM pragma_table_info('transcription_history') WHERE name = ?1",
        [name],
        |row| row.get(0),
    )?)
}

pub fn table_exists(conn: &Connection, name: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT COUNT(*) > 0 FROM sqlite_master WHERE type='table' AND name=?1",
        [name],
        |row| row.get(0),
    )?)
}

/// Databases once managed by the SQL plugin carry their progress in a
/// `_sqlx_migrations` table. Translate it to `user_version` once.
fn adopt_plugin_history(conn: &Connection) -> Result<()> {
    if !table_exists(conn, "_sqlx_migrations").unwrap_or(false) {
        return Ok(());
    }
    if stored_version(conn)? > 0 {
        return Ok(());
    }
    let applied: i32 = conn
        .query_row(
            "SELECT COALESCE(MAX(version), 0) FROM _sqlx_migrations WHERE success = 1",
            [],
            |row| row.get(0),
        )
        .unwrap_or(0);
    if applied > 0 {
        info!("Adopting plugin migration state (version {applied})");
        conn.pragma_update(None, "user_version", applied)?;
    }
    Ok(())
}

/// Runs the numbered steps, then appends the late columns. A database from a
/// newer build is left as it is.
pub fn upgrade(conn: &mut Connection) -> Result<()> {
    let outcome = numbered().to_latest(conn);
    if let Err(rusqlite_migration::Error::MigrationDefinition(
        MigrationDefinitionError::DatabaseTooFarAhead,
    )) = &outcome
    {
        warn!("history.db is from a newer version of Ghostwriter; opening it without migrating");
    } else {
        outcome?;
    }

    for column in LATE_COLUMNS {
        if column_exists(conn, column)? {
            continue;
        }
        conn.execute(
            &format!("ALTER TABLE transcription_history ADD COLUMN {column} TEXT"),
            [],
        )?;
        info!("Added the {column} column to transcription history");
    }
    Ok(())
}

/// Full start-up preparation of an opened database.
pub fn prepare(conn: &mut Connection, recordings: &Path) -> Result<()> {
    adopt_plugin_history(conn)?;

    #[cfg(debug_assertions)]
    numbered().validate().expect("Invalid migrations");

    let before = stored_version(conn)?;
    debug!("Database version before migration: {before}");

    upgrade(conn)?;
    super::usage::ensure_table(conn, recordings)?;
    crate::unsure::store::ensure_tables(conn)?;
    super::files::sweep_orphans(conn, recordings);

    let after = stored_version(conn)?;
    if after > before {
        info!("Database migrated from version {before} to {after}");
    } else {
        debug!("Database already at latest version {after}");
    }
    Ok(())
}
