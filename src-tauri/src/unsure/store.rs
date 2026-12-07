//! SQLite storage for learned pairs, their evidence, and mic profiles. The
//! tables live in the history database and are created the way
//! `usage_totals` is: outside the numbered migrations, so a released build
//! that opens the same file does not see a newer `user_version`.

use super::learning::{
    normalize_phrase, strip_edge_punctuation, Evidence, EVIDENCE_MAX_AGE_DAYS,
    EVIDENCE_PER_PAIR_CAP,
};
use super::mic::MicProfile;
use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS learned_pairs (
    heard TEXT NOT NULL,
    meant TEXT NOT NULL COLLATE NOCASE,
    created_at INTEGER NOT NULL,
    last_used INTEGER NOT NULL,
    PRIMARY KEY (heard, meant)
);
CREATE TABLE IF NOT EXISTS learned_evidence (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    heard TEXT NOT NULL,
    meant TEXT NOT NULL COLLATE NOCASE,
    at INTEGER NOT NULL,
    confirmed INTEGER NOT NULL,
    app TEXT NOT NULL DEFAULT '',
    neighbors TEXT NOT NULL DEFAULT '',
    mic_id TEXT NOT NULL DEFAULT '',
    mic_name TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS learned_evidence_pair ON learned_evidence (heard, meant);
CREATE TABLE IF NOT EXISTS mic_profiles (
    mic_id TEXT PRIMARY KEY,
    data TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS learned_quotes (
    cue TEXT NOT NULL,
    open_mark TEXT NOT NULL,
    close_mark TEXT NOT NULL,
    span INTEGER NOT NULL,
    confirmed INTEGER NOT NULL DEFAULT 0,
    rejected INTEGER NOT NULL DEFAULT 0,
    last_seen INTEGER NOT NULL,
    PRIMARY KEY (cue, open_mark, close_mark, span)
);
";

/// Creates the tables when missing. Safe to call on every start.
pub fn ensure_tables(conn: &Connection) -> Result<()> {
    conn.execute_batch(SCHEMA)?;
    Ok(())
}

/// A pair and everything it was learned from.
#[derive(Clone, Debug, PartialEq)]
pub struct PairRecord {
    pub heard: String,
    pub meant: String,
    pub last_used: i64,
    pub evidence: Vec<Evidence>,
}

fn join_neighbors(n: &[String]) -> String {
    n.join(" ")
}

fn split_neighbors(s: &str) -> Vec<String> {
    s.split_whitespace().map(str::to_string).collect()
}

/// Files one answer under `heard` -> `meant`. `heard` is normalized here.
pub fn record_evidence(
    conn: &Connection,
    heard: &str,
    meant: &str,
    evidence: &Evidence,
    now: i64,
) -> Result<()> {
    // Marks alone are not a correction ("workaround" -> "workaround,"), but a
    // change of letters or capitals is ("github" -> "GitHub").
    let meant = strip_edge_punctuation(meant);
    if meant == strip_edge_punctuation(heard) {
        return Ok(());
    }
    let heard = normalize_phrase(heard);
    if heard.is_empty() || meant.is_empty() {
        return Ok(());
    }
    conn.execute(
        "INSERT INTO learned_pairs (heard, meant, created_at, last_used) VALUES (?1, ?2, ?3, ?3)
         ON CONFLICT(heard, meant) DO UPDATE SET last_used = excluded.last_used",
        params![heard, meant, now],
    )?;
    conn.execute(
        "INSERT INTO learned_evidence (heard, meant, at, confirmed, app, neighbors, mic_id, mic_name)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            heard,
            meant,
            evidence.at,
            evidence.confirmed,
            evidence.app,
            join_neighbors(&evidence.neighbors),
            evidence.mic_id,
            evidence.mic_name
        ],
    )?;
    // Keep each pair's newest rows only, and drop what no longer weighs.
    conn.execute(
        "DELETE FROM learned_evidence WHERE heard = ?1 AND meant = ?2 AND id NOT IN (
            SELECT id FROM learned_evidence WHERE heard = ?1 AND meant = ?2
            ORDER BY at DESC, id DESC LIMIT ?3)",
        params![heard, meant, EVIDENCE_PER_PAIR_CAP as i64],
    )?;
    conn.execute(
        "DELETE FROM learned_evidence WHERE at < ?1",
        params![now - EVIDENCE_MAX_AGE_DAYS * 86_400],
    )?;
    Ok(())
}

/// Deletes pairs whose meant text is the heard text plus marks ("workaround"
/// -> "workaround,"), which an earlier version learned. They fix nothing.
fn purge_trivial_pairs(conn: &Connection) -> Result<()> {
    let mut stmt = conn.prepare("SELECT heard, meant FROM learned_pairs")?;
    let rows: Vec<(String, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (heard, meant) in rows {
        let stripped = strip_edge_punctuation(&meant);
        let only_marks_added = stripped != meant && normalize_phrase(stripped) == heard;
        if only_marks_added || normalize_phrase(&meant).is_empty() {
            forget(conn, &heard, &meant)?;
        }
    }
    Ok(())
}

fn load(conn: &Connection, only_heard: Option<&str>) -> Result<Vec<PairRecord>> {
    purge_trivial_pairs(conn)?;
    let mut pairs = conn.prepare(
        "SELECT heard, meant, last_used FROM learned_pairs
         WHERE (?1 IS NULL OR heard = ?1) ORDER BY heard, meant",
    )?;
    let rows: Vec<(String, String, i64)> = pairs
        .query_map(params![only_heard], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut evidence = conn.prepare(
        "SELECT at, confirmed, app, neighbors, mic_id, mic_name FROM learned_evidence
         WHERE heard = ?1 AND meant = ?2 ORDER BY at, id",
    )?;
    let mut out = Vec::new();
    for (heard, meant, last_used) in rows {
        let ev: Vec<Evidence> = evidence
            .query_map(params![heard, meant], |r| {
                Ok(Evidence {
                    at: r.get(0)?,
                    confirmed: r.get::<_, i64>(1)? != 0,
                    app: r.get(2)?,
                    neighbors: split_neighbors(&r.get::<_, String>(3)?),
                    mic_id: r.get(4)?,
                    mic_name: r.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        if !ev.is_empty() {
            out.push(PairRecord {
                heard,
                meant,
                last_used,
                evidence: ev,
            });
        }
    }
    Ok(out)
}

/// Every learned pair with its evidence.
pub fn all_pairs(conn: &Connection) -> Result<Vec<PairRecord>> {
    load(conn, None)
}

/// The pairs filed under one heard phrase (normalized here).
pub fn pairs_for(conn: &Connection, heard: &str) -> Result<Vec<PairRecord>> {
    load(conn, Some(&normalize_phrase(heard)))
}

/// Forgets a pair and all its evidence. Returns whether it existed.
pub fn forget(conn: &Connection, heard: &str, meant: &str) -> Result<bool> {
    let heard = normalize_phrase(heard);
    let meant = meant.trim();
    conn.execute(
        "DELETE FROM learned_evidence WHERE heard = ?1 AND meant = ?2",
        params![heard, meant],
    )?;
    let gone = conn.execute(
        "DELETE FROM learned_pairs WHERE heard = ?1 AND meant = ?2",
        params![heard, meant],
    )?;
    Ok(gone > 0)
}

/// The profile kept for a microphone, or an empty one.
pub fn load_mic(conn: &Connection, mic_id: &str) -> Result<MicProfile> {
    let data: Option<String> = conn
        .query_row(
            "SELECT data FROM mic_profiles WHERE mic_id = ?1",
            params![mic_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(data
        .and_then(|d| serde_json::from_str(&d).ok())
        .unwrap_or_default())
}

pub fn save_mic(conn: &Connection, mic_id: &str, profile: &MicProfile, now: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO mic_profiles (mic_id, data, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(mic_id) DO UPDATE SET data = excluded.data, updated_at = excluded.updated_at",
        params![mic_id, serde_json::to_string(profile)?, now],
    )?;
    Ok(())
}

/// A quote cue the person taught by editing the pill: the words before the
/// quote, the marks used, and how often it was kept or taken off.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuoteRow {
    pub cue: String,
    pub open: String,
    pub close: String,
    pub span: usize,
    pub confirmed: i64,
    pub rejected: i64,
    pub last_seen: i64,
}

/// Counts one more time the person wrapped `span` words after `cue` in the
/// marks `open` and `close`.
pub fn record_quote_confirmed(
    conn: &Connection,
    cue: &str,
    open: char,
    close: char,
    span: usize,
    now: i64,
) -> Result<()> {
    conn.execute(
        "INSERT INTO learned_quotes (cue, open_mark, close_mark, span, confirmed, rejected, last_seen)
         VALUES (?1, ?2, ?3, ?4, 1, 0, ?5)
         ON CONFLICT (cue, open_mark, close_mark, span)
         DO UPDATE SET confirmed = confirmed + 1, last_seen = ?5",
        params![cue, open.to_string(), close.to_string(), span as i64, now],
    )?;
    Ok(())
}

/// Counts one more time the person took the quotes off after `cue`. Every
/// row of the cue is counted against; a cue with no row yet gets one that
/// starts at zero confirmed, so the rejection is remembered.
pub fn record_quote_rejected(
    conn: &Connection,
    cue: &str,
    open: char,
    close: char,
    span: usize,
    now: i64,
) -> Result<()> {
    let changed = conn.execute(
        "UPDATE learned_quotes SET rejected = rejected + 1, last_seen = ?2 WHERE cue = ?1",
        params![cue, now],
    )?;
    if changed == 0 {
        conn.execute(
            "INSERT INTO learned_quotes (cue, open_mark, close_mark, span, confirmed, rejected, last_seen)
             VALUES (?1, ?2, ?3, ?4, 0, 1, ?5)",
            params![cue, open.to_string(), close.to_string(), span as i64, now],
        )?;
    }
    Ok(())
}

/// Every learned quote cue.
pub fn all_quotes(conn: &Connection) -> Result<Vec<QuoteRow>> {
    let mut stmt = conn.prepare(
        "SELECT cue, open_mark, close_mark, span, confirmed, rejected, last_seen
         FROM learned_quotes ORDER BY cue, confirmed DESC",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok(QuoteRow {
                cue: r.get(0)?,
                open: r.get(1)?,
                close: r.get(2)?,
                span: r.get::<_, i64>(3)?.max(1) as usize,
                confirmed: r.get(4)?,
                rejected: r.get(5)?,
                last_seen: r.get(6)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(at: i64, confirmed: bool, mic: &str) -> Evidence {
        Evidence {
            at,
            confirmed,
            app: "app.a".into(),
            neighbors: vec!["deploy".into(), "prod".into()],
            mic_id: mic.into(),
            mic_name: "Mic".into(),
        }
    }

    #[test]
    fn evidence_round_trips_and_keys_ignore_case_and_punctuation() {
        let conn = Connection::open_in_memory().unwrap();
        ensure_tables(&conn).unwrap();
        record_evidence(
            &conn,
            "Cooper Nettys,",
            "Kubernetes",
            &ev(100, true, "m1"),
            100,
        )
        .unwrap();
        record_evidence(
            &conn,
            "cooper nettys",
            "kubernetes",
            &ev(200, false, "m2"),
            200,
        )
        .unwrap();
        let pairs = pairs_for(&conn, "COOPER NETTYS").unwrap();
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].heard, "cooper nettys");
        assert_eq!(pairs[0].meant, "Kubernetes");
        assert_eq!(pairs[0].last_used, 200);
        assert_eq!(pairs[0].evidence.len(), 2);
        assert_eq!(pairs[0].evidence[0].neighbors, vec!["deploy", "prod"]);
        assert!(pairs[0].evidence[0].confirmed && !pairs[0].evidence[1].confirmed);
        assert!(forget(&conn, "cooper nettys", "KUBERNETES").unwrap());
        assert!(all_pairs(&conn).unwrap().is_empty());
        assert!(!forget(&conn, "cooper nettys", "Kubernetes").unwrap());
    }

    #[test]
    fn mark_only_pairs_are_never_filed_and_old_ones_are_purged() {
        let dir = tempfile::tempdir().unwrap();
        let conn = Connection::open(dir.path().join("t.db")).unwrap();
        ensure_tables(&conn).unwrap();
        record_evidence(&conn, "workaround", "workaround,", &ev(1, true, ""), 1).unwrap();
        assert!(all_pairs(&conn).unwrap().is_empty());
        // Plant what an old build wrote, then read it back.
        conn.execute(
            "INSERT INTO learned_pairs VALUES ('workaround', 'workaround,', 1, 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO learned_evidence (heard, meant, at, confirmed) VALUES ('workaround', 'workaround,', 1, 1)",
            [],
        )
        .unwrap();
        record_evidence(&conn, "cooper nettys", "Kubernetes.", &ev(2, true, ""), 2).unwrap();
        let pairs = all_pairs(&conn).unwrap();
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].meant, "Kubernetes");
        let left: i64 = conn
            .query_row("SELECT COUNT(*) FROM learned_pairs", [], |r| r.get(0))
            .unwrap();
        let ev_left: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM learned_evidence WHERE heard = 'workaround'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!((left, ev_left), (1, 0));
    }

    #[test]
    fn a_change_of_capitals_is_still_learned() {
        let conn = Connection::open_in_memory().unwrap();
        ensure_tables(&conn).unwrap();
        record_evidence(&conn, "github", "GitHub", &ev(1, true, ""), 1).unwrap();
        record_evidence(&conn, "github", "GitHub.", &ev(2, true, ""), 2).unwrap();
        let pairs = all_pairs(&conn).unwrap();
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].meant, "GitHub");
    }

    #[test]
    fn evidence_is_capped_and_aged_out() {
        let conn = Connection::open_in_memory().unwrap();
        ensure_tables(&conn).unwrap();
        let day = 86_400;
        record_evidence(&conn, "old", "Older", &ev(1, true, ""), 1).unwrap();
        let now = (EVIDENCE_MAX_AGE_DAYS + 10) * day;
        for i in 0..(EVIDENCE_PER_PAIR_CAP as i64 + 5) {
            record_evidence(&conn, "many", "Many", &ev(now - 1000 + i, true, ""), now).unwrap();
        }
        let pairs = all_pairs(&conn).unwrap();
        // The old pair lost its only evidence, so it no longer lists.
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].evidence.len(), EVIDENCE_PER_PAIR_CAP);
        assert_eq!(
            pairs[0].evidence.last().unwrap().at,
            now - 1000 + EVIDENCE_PER_PAIR_CAP as i64 + 4
        );
    }

    #[test]
    fn mic_profiles_round_trip() {
        let conn = Connection::open_in_memory().unwrap();
        ensure_tables(&conn).unwrap();
        assert_eq!(load_mic(&conn, "m").unwrap(), MicProfile::default());
        let profile = MicProfile {
            name: "Desk".into(),
            dictations: 7,
            last_volume: Some(0.4),
            ..Default::default()
        };
        save_mic(&conn, "m", &profile, 5).unwrap();
        save_mic(&conn, "m", &profile, 6).unwrap();
        assert_eq!(load_mic(&conn, "m").unwrap(), profile);
    }

    #[test]
    fn the_tables_are_added_to_an_existing_database_without_touching_it() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE transcription_history (id INTEGER PRIMARY KEY, transcription_text TEXT);
             INSERT INTO transcription_history VALUES (1, 'kept');
             PRAGMA user_version = 4;",
        )
        .unwrap();
        ensure_tables(&conn).unwrap();
        ensure_tables(&conn).unwrap();
        let kept: String = conn
            .query_row(
                "SELECT transcription_text FROM transcription_history",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(kept, "kept");
        let version: i32 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(version, 4);
        for table in ["learned_pairs", "learned_evidence", "mic_profiles"] {
            let n: i32 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
                    [table],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(n, 1, "{table}");
        }
    }

    #[test]
    fn quote_cues_count_up_and_survive_a_second_ensure() {
        let conn = Connection::open_in_memory().unwrap();
        ensure_tables(&conn).unwrap();
        ensure_tables(&conn).unwrap();
        record_quote_confirmed(&conn, "the word", '"', '"', 1, 10).unwrap();
        record_quote_confirmed(&conn, "the word", '"', '"', 1, 20).unwrap();
        record_quote_rejected(&conn, "the word", '"', '"', 1, 30).unwrap();
        record_quote_rejected(&conn, "a term", '\'', '\'', 2, 40).unwrap();
        let rows = all_quotes(&conn).unwrap();
        assert_eq!(rows.len(), 2);
        let word = rows.iter().find(|r| r.cue == "the word").unwrap();
        assert_eq!((word.confirmed, word.rejected, word.last_seen), (2, 1, 30));
        let term = rows.iter().find(|r| r.cue == "a term").unwrap();
        assert_eq!((term.confirmed, term.rejected, term.span), (0, 1, 2));
    }
}
