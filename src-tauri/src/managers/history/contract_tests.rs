//! Pins the on-disk contract of history.db: schema text, row shapes,
//! retention selection, paging, usage totals and word-change helpers.
//! Only the `seam` module knows how the manager is organised internally.

use super::*;
use crate::audio_toolkit::{ChangeKind, WordChange};
use crate::language_detection::LanguageSource;
use crate::managers::history::usage;
use crate::settings::HistoryRetention;
use rusqlite::Connection;
use std::path::{Path, PathBuf};

mod seam {
    use super::*;
    use crate::managers::history::{entries, files, retention, schema, usage, words};
    use retention::Target;

    fn pairs(v: Vec<crate::managers::history::model::Stale>) -> Vec<(i64, String)> {
        v.into_iter().map(|s| (s.id, s.file)).collect()
    }
    fn stale(v: &[(i64, String)]) -> Vec<crate::managers::history::model::Stale> {
        v.iter()
            .map(|(id, file)| crate::managers::history::model::Stale {
                id: *id,
                file: file.clone(),
            })
            .collect()
    }

    pub fn fresh_db(conn: &mut Connection, recordings: &Path) {
        schema::upgrade(conn).unwrap();
        usage::ensure_table(conn, recordings).unwrap();
        crate::unsure::store::ensure_tables(conn).unwrap();
    }
    pub fn open_existing(conn: &mut Connection, recordings: &Path) {
        schema::prepare(conn, recordings).unwrap();
    }
    pub fn migrate_only(conn: &mut Connection) {
        schema::upgrade(conn).unwrap();
    }
    pub fn insert(conn: &Connection, e: &HistoryEntry, key: Option<&str>) -> i64 {
        entries::insert(conn, e, key).unwrap()
    }
    pub fn page(
        conn: &Connection,
        cursor: Option<i64>,
        limit: Option<usize>,
        files: bool,
    ) -> PaginatedHistory {
        entries::page(conn, cursor, limit, files, None).unwrap()
    }
    pub fn search(conn: &Connection, query: &str) -> PaginatedHistory {
        entries::page(conn, None, None, false, Some(query)).unwrap()
    }
    pub fn latest_completed(conn: &Connection) -> Option<HistoryEntry> {
        entries::latest_completed(conn).unwrap()
    }
    pub fn latest_any(conn: &Connection) -> Option<HistoryEntry> {
        entries::latest_any(conn).unwrap()
    }
    pub fn expired_dictations(
        conn: &Connection,
        r: HistoryRetention,
        now: i64,
    ) -> Vec<(i64, String)> {
        pairs(retention::expired(conn, r, now, Target::Dictations).unwrap())
    }
    pub fn expired_recordings(
        conn: &Connection,
        r: HistoryRetention,
        now: i64,
    ) -> Vec<(i64, String)> {
        pairs(retention::expired(conn, r, now, Target::Recordings).unwrap())
    }
    pub fn clear_recordings(conn: &Connection, dir: &Path, v: &[(i64, String)]) {
        retention::drop_recordings(conn, dir, &stale(v)).unwrap();
    }
    pub fn erase_entry(conn: &Connection, dir: &Path, id: i64, name: &str) {
        retention::remove_entry(conn, dir, id, name).unwrap();
    }
    pub fn sweep(conn: &Connection, dir: &Path) {
        files::sweep_orphans(conn, dir)
    }
    pub fn totals(conn: &Connection) -> UsageTotals {
        usage::read(conn).unwrap()
    }
    pub fn totals_add(conn: &Connection, w: u64, ms: u64) {
        usage::add(conn, w, ms).unwrap()
    }
    pub fn usage_of(e: &HistoryEntry) -> Option<(u64, u64)> {
        usage::contribution(e)
    }
    pub fn undo(text: &str, from: &str, to: &str) -> Option<String> {
        let change = WordChange {
            from: from.into(),
            to: to.into(),
            kind: ChangeKind::Alias,
            at: None,
        };
        let done = words::revert(text, None, &[change], (from, to, None));
        done.restored.then_some(done.text)
    }
    pub fn changes_json(c: &[WordChange]) -> Option<String> {
        words::encode(c)
    }
    pub fn changes_parse(j: Option<String>) -> Vec<WordChange> {
        words::decode(j)
    }
    pub fn dict_counts(w: &[String], entries: &[(String, Vec<WordChange>)]) -> Vec<WordCount> {
        words::tally(w, entries)
    }
    pub fn has_column(conn: &Connection, name: &str) -> bool {
        schema::column_exists(conn, name).unwrap()
    }
    pub fn migration_count() -> i32 {
        schema::step_count() as i32
    }
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/history")
}

fn entry(ts: i64, text: &str) -> HistoryEntry {
    HistoryEntry {
        id: 0,
        file_name: format!("ghostwriter-{ts}.wav"),
        timestamp: ts,
        saved: false,
        title: format!("T{ts}"),
        transcription_text: text.into(),
        post_processed_text: None,
        post_process_prompt: None,
        post_process_requested: false,
        source_name: None,
        language: None,
        language_source: None,
        outcome: None,
        word_changes: Vec::new(),
        duration_ms: None,
    }
}

fn sample_rows(conn: &Connection) {
    let mut a = entry(1_700_000_100, "first dictation");
    a.post_processed_text = Some("First dictation.".into());
    a.post_process_prompt = Some("tidy".into());
    a.post_process_requested = true;
    a.language = Some("en".into());
    a.language_source = Some(LanguageSource::Detected);
    seam::insert(conn, &a, Some("aabbcc"));

    let mut b = entry(1_700_000_200, "second one here");
    b.saved = true;
    b.word_changes = vec![WordChange {
        from: "post grass".into(),
        to: "PostgreSQL".into(),
        kind: ChangeKind::CloseMatch,
        at: None,
    }];
    seam::insert(conn, &b, None);

    let mut c = entry(1_700_000_300, "");
    c.file_name = String::new();
    seam::insert(conn, &c, None);

    let mut d = entry(1_700_000_400, "transcript of a file");
    d.source_name = Some("talk.mp3".into());
    d.file_name = "ghostwriter-file-1.wav".into();
    seam::insert(conn, &d, None);

    seam::insert(
        conn,
        &entry(1_700_000_500, "newest words go here now"),
        Some("ddeeff"),
    );
}

const RETENTIONS: [(&str, HistoryRetention); 11] = [
    ("off", HistoryRetention::Off),
    ("forever", HistoryRetention::Forever),
    ("last5", HistoryRetention::Last5),
    ("last25", HistoryRetention::Last25),
    ("last100", HistoryRetention::Last100),
    ("last500", HistoryRetention::Last500),
    ("day1", HistoryRetention::Day1),
    ("week1", HistoryRetention::Week1),
    ("weeks2", HistoryRetention::Weeks2),
    ("month1", HistoryRetention::Month1),
    ("year1", HistoryRetention::Year1),
];

fn read_snapshot(conn: &Connection) -> serde_json::Value {
    let mut expired = serde_json::Map::new();
    for (name, r) in RETENTIONS {
        let now = 1_700_000_500 + 3 * 86_400;
        expired.insert(
            name.into(),
            serde_json::json!({
                "dictations": seam::expired_dictations(conn, r, now),
                "recordings": seam::expired_recordings(conn, r, now),
            }),
        );
    }
    serde_json::json!({
        "dictations": seam::page(conn, None, None, false),
        "files": seam::page(conn, None, None, true),
        "paged": seam::page(conn, None, Some(2), false),
        "paged_next": seam::page(conn, Some(4), Some(2), false),
        "latest_completed": seam::latest_completed(conn),
        "latest_any": seam::latest_any(conn),
        "usage": seam::totals(conn),
        "expired": expired,
    })
}

fn schema_dump(conn: &Connection) -> String {
    let mut stmt = conn
        .prepare(
            "SELECT type, name, tbl_name, COALESCE(sql, '') FROM sqlite_master ORDER BY type, name",
        )
        .unwrap();
    let mut out: Vec<String> = stmt
        .query_map([], |r| {
            Ok(format!(
                "{}|{}|{}|{}",
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?
            ))
        })
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    let uv: i32 = conn
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    out.push(format!("user_version={uv}"));
    out.join("\n") + "\n"
}

fn write_mode() -> bool {
    std::env::var_os("GW_WRITE_FIXTURES").is_some()
}

#[test]
fn schema_matches_the_recorded_snapshot() {
    let mut conn = Connection::open_in_memory().unwrap();
    seam::fresh_db(&mut conn, Path::new("/nonexistent"));
    let dump = schema_dump(&conn);
    let path = fixtures().join("schema.txt");
    if write_mode() {
        std::fs::write(&path, &dump).unwrap();
    }
    assert_eq!(dump, std::fs::read_to_string(&path).unwrap());
}

#[test]
fn a_database_written_by_the_earlier_code_reads_back_identically() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("history.db");
    if write_mode() {
        let mut conn = Connection::open(&db).unwrap();
        seam::fresh_db(&mut conn, dir.path());
        sample_rows(&conn);
        seam::totals_add(&conn, 12, 3_400);
        drop(conn);
        std::fs::copy(&db, fixtures().join("old_written.db")).unwrap();
        let conn = Connection::open(&db).unwrap();
        std::fs::write(
            fixtures().join("old_written_snapshot.json"),
            serde_json::to_string_pretty(&read_snapshot(&conn)).unwrap() + "\n",
        )
        .unwrap();
    }
    std::fs::copy(fixtures().join("old_written.db"), &db).unwrap();
    let mut conn = Connection::open(&db).unwrap();
    seam::open_existing(&mut conn, dir.path());
    assert_eq!(
        schema_dump(&conn),
        std::fs::read_to_string(fixtures().join("schema.txt")).unwrap(),
        "an older database must open into the current schema"
    );
    let expected: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(fixtures().join("old_written_snapshot.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(read_snapshot(&conn), expected);
}

#[test]
fn rows_written_now_are_readable_with_the_original_column_list() {
    let mut conn = Connection::open_in_memory().unwrap();
    seam::fresh_db(&mut conn, Path::new("/nonexistent"));
    sample_rows(&conn);
    type Row12 = (
        String,
        i64,
        bool,
        String,
        String,
        Option<String>,
        Option<String>,
        bool,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    );
    let row: Row12 = conn
        .query_row(
            "SELECT file_name, timestamp, saved, title, transcription_text, post_processed_text,
                    post_process_prompt, post_process_requested, source_name, language,
                    language_source, word_changes
             FROM transcription_history WHERE id = 1",
            [],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                    r.get(9)?,
                    r.get(10)?,
                    r.get(11)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(row.0, "ghostwriter-1700000100.wav");
    assert_eq!(row.4, "first dictation");
    assert_eq!(row.5.as_deref(), Some("First dictation."));
    assert!(row.7);
    assert_eq!(row.10.as_deref(), Some("detected"));
    assert_eq!(row.11, None);
    let key: Option<String> = conn
        .query_row(
            "SELECT recording_key FROM transcription_history WHERE id = 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(key.as_deref(), Some("aabbcc"));
}

#[test]
fn migrations_are_four_and_the_extra_columns_leave_the_version_alone() {
    assert_eq!(seam::migration_count(), 4);
    let mut conn = Connection::open_in_memory().unwrap();
    seam::migrate_only(&mut conn);
    for c in [
        "source_name",
        "language",
        "language_source",
        "word_changes",
        "recording_key",
        "outcome",
    ] {
        assert!(seam::has_column(&conn, c), "{c}");
    }
    let uv: i32 = conn
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(uv, 4);
}

#[test]
fn a_legacy_database_gets_its_missing_columns() {
    let mut conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "CREATE TABLE transcription_history (
            id INTEGER PRIMARY KEY AUTOINCREMENT, file_name TEXT NOT NULL, timestamp INTEGER NOT NULL,
            saved BOOLEAN NOT NULL DEFAULT 0, title TEXT NOT NULL, transcription_text TEXT NOT NULL,
            post_processed_text TEXT, post_process_prompt TEXT,
            post_process_requested BOOLEAN NOT NULL DEFAULT 0);
         PRAGMA user_version = 4;
         INSERT INTO transcription_history (file_name, timestamp, title, transcription_text)
            VALUES ('a.wav', 5, 't', 'legacy text');",
    )
    .unwrap();
    seam::migrate_only(&mut conn);
    let latest = seam::latest_any(&conn).unwrap();
    assert_eq!(latest.transcription_text, "legacy text");
    assert!(seam::has_column(&conn, "recording_key"));
}

#[test]
fn usage_totals_seed_counts_dictations_only_and_never_reseeds() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = Connection::open_in_memory().unwrap();
    seam::migrate_only(&mut conn);
    let mut e = entry(1, "alpha beta gamma");
    seam::insert(&conn, &e, None);
    e = entry(2, "raw words here");
    e.post_processed_text = Some("cleaned text".into());
    seam::insert(&conn, &e, None);
    e = entry(3, "a long file with many words");
    e.source_name = Some("talk.mp3".into());
    seam::insert(&conn, &e, None);
    usage::ensure_table(&conn, dir.path()).unwrap();
    assert_eq!(
        seam::totals(&conn),
        UsageTotals {
            words: 5,
            speech_ms: 0
        }
    );
    seam::insert(&conn, &entry(4, "more words"), None);
    usage::ensure_table(&conn, dir.path()).unwrap();
    assert_eq!(seam::totals(&conn).words, 5);
    seam::totals_add(&conn, 3, 700);
    assert_eq!(
        seam::totals(&conn),
        UsageTotals {
            words: 8,
            speech_ms: 700
        }
    );
}

#[test]
fn dictation_usage_prefers_cleaned_text_and_skips_empty() {
    let mut e = entry(1, "one two");
    e.post_processed_text = Some("one two three".into());
    e.duration_ms = Some(900);
    assert_eq!(seam::usage_of(&e), Some((3, 900)));
    e.duration_ms = Some(-5);
    assert_eq!(seam::usage_of(&e), Some((3, 0)));
    assert_eq!(seam::usage_of(&entry(1, "  \n")), None);
}

#[test]
fn retention_selection_table() {
    let mut conn = Connection::open_in_memory().unwrap();
    seam::migrate_only(&mut conn);
    let day = 86_400;
    let now = 1_000 * day;
    let mut ids = Vec::new();
    for i in 0..8 {
        let mut e = entry(now - i * day - 60, "x");
        e.saved = i == 7;
        ids.push(seam::insert(&conn, &e, None));
    }
    let mut f = entry(now - 400 * day, "file");
    f.source_name = Some("f.mp3".into());
    let file = seam::insert(&conn, &f, None);
    let mut none_audio = entry(now - 500 * day, "no audio");
    none_audio.file_name = String::new();
    let na = seam::insert(&conn, &none_audio, None);

    let pick = |r| {
        let mut v: Vec<i64> = seam::expired_dictations(&conn, r, now)
            .into_iter()
            .map(|x| x.0)
            .collect();
        v.sort();
        v
    };
    assert_eq!(pick(HistoryRetention::Forever), Vec::<i64>::new());
    assert_eq!(pick(HistoryRetention::Off), Vec::<i64>::new());
    let mut want5 = vec![ids[5], ids[6], na];
    want5.sort();
    assert_eq!(pick(HistoryRetention::Last5), want5);
    let mut want_day = vec![ids[1], ids[2], ids[3], ids[4], ids[5], ids[6], na];
    want_day.sort();
    assert_eq!(pick(HistoryRetention::Day1), want_day);
    let rec = |r| {
        let mut v: Vec<i64> = seam::expired_recordings(&conn, r, now)
            .into_iter()
            .map(|x| x.0)
            .collect();
        v.sort();
        v
    };
    assert!(
        !rec(HistoryRetention::Off).contains(&na),
        "no-audio entry never listed for recordings"
    );
    let mut unstarred = ids[..7].to_vec();
    unstarred.push(file);
    assert_eq!(rec(HistoryRetention::Off), unstarred);
    assert!(!rec(HistoryRetention::Day1).contains(&file));
    assert_eq!(rec(HistoryRetention::Forever), Vec::<i64>::new());
}

#[test]
fn paging_cursor_and_limit_rules() {
    let mut conn = Connection::open_in_memory().unwrap();
    seam::migrate_only(&mut conn);
    for i in 1..=5 {
        seam::insert(&conn, &entry(i, "t"), None);
    }
    let ids = |p: PaginatedHistory| {
        (
            p.entries.iter().map(|e| e.id).collect::<Vec<_>>(),
            p.has_more,
        )
    };
    assert_eq!(
        ids(seam::page(&conn, None, None, false)),
        (vec![5, 4, 3, 2, 1], false)
    );
    assert_eq!(
        ids(seam::page(&conn, None, Some(2), false)),
        (vec![5, 4], true)
    );
    assert_eq!(
        ids(seam::page(&conn, Some(2), Some(2), false)),
        (vec![1], false)
    );
    assert_eq!(
        ids(seam::page(&conn, Some(4), Some(3), false)),
        (vec![3, 2, 1], false)
    );
    assert_eq!(seam::page(&conn, None, Some(1000), false).entries.len(), 5);
}

#[test]
fn search_matches_text_and_ghost_edit_and_escapes_wildcards() {
    let mut conn = Connection::open_in_memory().unwrap();
    seam::migrate_only(&mut conn);
    seam::insert(&conn, &entry(1, "Buy Milk and eggs"), None);
    let mut edited = entry(2, "send the invoice");
    edited.post_processed_text = Some("Send the Invoice today.".into());
    seam::insert(&conn, &edited, None);
    seam::insert(&conn, &entry(3, "50% off_sale"), None);
    seam::insert(&conn, &entry(4, "fifty percent offxsale"), None);
    let mut file = entry(5, "milk from a file");
    file.source_name = Some("a.mp3".into());
    seam::insert(&conn, &file, None);

    let ids = |q: &str| {
        seam::search(&conn, q)
            .entries
            .iter()
            .map(|e| e.id)
            .collect::<Vec<_>>()
    };
    // Case-insensitive, newest first, files left out.
    assert_eq!(ids("MILK"), vec![1]);
    // The Ghost Edit text is searched too.
    assert_eq!(ids("invoice today"), vec![2]);
    // % and _ are literal, not wildcards.
    assert_eq!(ids("50%"), vec![3]);
    assert_eq!(ids("off_sale"), vec![3]);
    assert_eq!(ids("%"), vec![3]);
    // A blank query lists everything.
    assert_eq!(ids("   "), vec![4, 3, 2, 1]);
    assert!(ids("nothing like this").is_empty());
}

#[test]
fn latest_entry_rules() {
    let mut conn = Connection::open_in_memory().unwrap();
    seam::migrate_only(&mut conn);
    assert!(seam::latest_completed(&conn).is_none());
    seam::insert(&conn, &entry(100, "done"), None);
    seam::insert(&conn, &entry(200, ""), None);
    let mut f = entry(300, "file text");
    f.source_name = Some("a.mp3".into());
    seam::insert(&conn, &f, None);
    assert_eq!(seam::latest_completed(&conn).unwrap().timestamp, 100);
    assert_eq!(seam::latest_any(&conn).unwrap().timestamp, 300);
}

#[test]
fn erasing_removes_key_row_and_file_but_clearing_keeps_text() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = Connection::open_in_memory().unwrap();
    seam::migrate_only(&mut conn);
    let mk = |ts: i64, name: &str| {
        std::fs::write(dir.path().join(name), b"x").unwrap();
        let mut e = entry(ts, "kept text");
        e.file_name = name.into();
        seam::insert(&conn, &e, Some("k"))
    };
    let a = mk(1, "a.gwa");
    let b = mk(2, "b.gwa");
    seam::clear_recordings(&conn, dir.path(), &[(a, "a.gwa".into())]);
    let (name, key): (String, Option<String>) = conn
        .query_row(
            "SELECT file_name, recording_key FROM transcription_history WHERE id=?1",
            [a],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((name.as_str(), key), ("", None));
    assert!(!dir.path().join("a.gwa").exists());
    seam::erase_entry(&conn, dir.path(), b, "b.gwa");
    let n: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM transcription_history WHERE id=?1",
            [b],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 0);
    assert!(!dir.path().join("b.gwa").exists());
}

#[test]
fn startup_sweep_only_erases_unreferenced_encrypted_files() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = Connection::open_in_memory().unwrap();
    seam::migrate_only(&mut conn);
    let mut e = entry(1, "t");
    e.file_name = "keep.gwa".into();
    seam::insert(&conn, &e, Some("k"));
    for n in ["keep.gwa", "orphan.gwa", "half.gwa.partial", "plain.wav"] {
        std::fs::write(dir.path().join(n), b"x").unwrap();
    }
    seam::sweep(&conn, dir.path());
    let mut left: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    left.sort();
    assert_eq!(left, vec!["keep.gwa", "plain.wav"]);
}

#[test]
fn word_change_helpers() {
    let c = vec![WordChange {
        from: "a b".into(),
        to: "AB".into(),
        kind: ChangeKind::Alias,
        at: None,
    }];
    assert_eq!(seam::changes_parse(seam::changes_json(&c)), c);
    assert_eq!(seam::changes_json(&[]), None);
    assert!(seam::changes_parse(Some("{".into())).is_empty());
    assert_eq!(
        seam::changes_json(&c).unwrap(),
        r#"[{"from":"a b","to":"AB","kind":"alias"}]"#
    );
    // No stored position: the one spelled as the rewrite writes it.
    assert_eq!(
        seam::undo("use PostgreSQL and postgresql", "pg", "PostgreSQL"),
        Some("use pg and postgresql".into())
    );
    // Two of those: neither is guessed.
    assert_eq!(
        seam::undo("use PostgreSQL and PostgreSQL", "pg", "PostgreSQL"),
        None
    );
    assert_eq!(
        seam::undo("use PostgreSQL today", "pg", "PostgreSQL"),
        Some("use pg today".into())
    );
    assert_eq!(seam::undo("MyPostgreSQLs", "x", "PostgreSQL"), None);
    assert_eq!(seam::undo("anything", "x", "  "), None);
    assert_eq!(
        seam::undo("Ünï café ok", "x", "café"),
        Some("Ünï x ok".into())
    );

    let words = vec![
        "Kubernetes".to_string(),
        " kubernetes ".to_string(),
        "Siobhan".to_string(),
        "".to_string(),
    ];
    let entries = vec![
        (
            "we run Kubernetes".to_string(),
            vec![WordChange {
                from: "q".into(),
                to: " kubernetes".into(),
                kind: ChangeKind::Alias,
                at: None,
            }],
        ),
        ("Kubernetesx".to_string(), vec![]),
        ("hi siobhan.".to_string(), vec![]),
    ];
    let counts = seam::dict_counts(&words, &entries);
    assert_eq!(counts.len(), 2);
    assert_eq!(
        (counts[0].word.as_str(), counts[0].replaced, counts[0].seen),
        ("Kubernetes", 1, 1)
    );
    assert_eq!(
        (counts[1].word.as_str(), counts[1].replaced, counts[1].seen),
        ("Siobhan", 0, 1)
    );
}

#[test]
fn a_database_from_a_newer_build_still_opens_and_reads() {
    let mut conn = Connection::open_in_memory().unwrap();
    seam::migrate_only(&mut conn);
    conn.execute(
        "ALTER TABLE transcription_history ADD COLUMN from_the_future TEXT",
        [],
    )
    .unwrap();
    conn.pragma_update(None, "user_version", seam::migration_count() + 3)
        .unwrap();
    seam::migrate_only(&mut conn);
    seam::insert(&conn, &entry(100, "still works"), None);
    assert_eq!(
        seam::latest_any(&conn).unwrap().transcription_text,
        "still works"
    );
}

#[test]
fn unknown_language_source_reads_as_none_and_known_ones_round_trip() {
    let mut conn = Connection::open_in_memory().unwrap();
    seam::migrate_only(&mut conn);
    let mut e = entry(1, "hallo");
    e.language = Some("de".into());
    e.language_source = Some(LanguageSource::Detected);
    seam::insert(&conn, &e, None);
    let got = seam::latest_any(&conn).unwrap();
    assert_eq!(
        (got.language.as_deref(), got.language_source),
        (Some("de"), Some(LanguageSource::Detected))
    );
    conn.execute(
        "UPDATE transcription_history SET language_source = 'from_the_future'",
        [],
    )
    .unwrap();
    assert_eq!(seam::latest_any(&conn).unwrap().language_source, None);
}

#[test]
fn outcome_column_is_added_and_every_outcome_round_trips() {
    use crate::managers::history::HistoryOutcome;

    // A database from before the column gains it, and its rows read as None.
    let mut legacy = Connection::open_in_memory().unwrap();
    legacy
        .execute_batch(
            "CREATE TABLE transcription_history (
                id INTEGER PRIMARY KEY AUTOINCREMENT, file_name TEXT NOT NULL, timestamp INTEGER NOT NULL,
                saved BOOLEAN NOT NULL DEFAULT 0, title TEXT NOT NULL, transcription_text TEXT NOT NULL,
                post_processed_text TEXT, post_process_prompt TEXT,
                post_process_requested BOOLEAN NOT NULL DEFAULT 0);
             PRAGMA user_version = 4;
             INSERT INTO transcription_history (file_name, timestamp, title, transcription_text)
                VALUES ('a.wav', 5, 't', '');",
        )
        .unwrap();
    assert!(!seam::has_column(&legacy, "outcome"));
    seam::migrate_only(&mut legacy);
    assert!(seam::has_column(&legacy, "outcome"));
    assert_eq!(seam::latest_any(&legacy).unwrap().outcome, None);

    let mut conn = Connection::open_in_memory().unwrap();
    seam::migrate_only(&mut conn);
    for (ts, outcome) in [
        (1, Some(HistoryOutcome::Failed)),
        (2, Some(HistoryOutcome::NoAudio)),
        (3, Some(HistoryOutcome::NothingHeard)),
        (4, None),
    ] {
        let mut e = entry(ts, "");
        e.outcome = outcome;
        seam::insert(&conn, &e, None);
        assert_eq!(seam::latest_any(&conn).unwrap().outcome, outcome);
    }
    let stored: Vec<Option<String>> = conn
        .prepare("SELECT outcome FROM transcription_history ORDER BY id")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<std::result::Result<_, _>>()
        .unwrap();
    assert_eq!(
        stored,
        vec![
            Some("failed".to_string()),
            Some("no_audio".to_string()),
            Some("nothing_heard".to_string()),
            None
        ]
    );

    conn.execute(
        "UPDATE transcription_history SET outcome = 'from_the_future'",
        [],
    )
    .unwrap();
    assert_eq!(seam::latest_any(&conn).unwrap().outcome, None);
}

#[test]
fn secure_delete_pragma_zeroes_freed_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("h.db");
    let conn = Connection::open(&path).unwrap();
    conn.pragma_update(None, "secure_delete", "ON").unwrap();
    conn.execute_batch(
        "CREATE TABLE t (v TEXT); INSERT INTO t VALUES ('deadbeefcafe0123456789key');",
    )
    .unwrap();
    conn.execute("DELETE FROM t", []).unwrap();
    drop(conn);
    let bytes = std::fs::read(&path).unwrap();
    assert!(!bytes.windows(14).any(|w| w == b"deadbeefcafe01"));
}

/// Old entries call every rewrite but an alias a close match; the list tells
/// spelling fixes and split words apart from real ones.
#[test]
fn old_close_matches_get_their_real_reason() {
    use crate::managers::history::words::reason;
    let dictionary = ["quillmark".to_string()].into();
    for (from, to, stored, want) in [
        (
            "BlueLamp",
            "Blue Lamp",
            ChangeKind::CloseMatch,
            ChangeKind::Split,
        ),
        (
            "quill mark",
            "Quillmark",
            ChangeKind::CloseMatch,
            ChangeKind::Spelling,
        ),
        (
            "quilmarc",
            "Quillmark",
            ChangeKind::CloseMatch,
            ChangeKind::CloseMatch,
        ),
        (
            "quill mark",
            "Quillmark",
            ChangeKind::Alias,
            ChangeKind::Alias,
        ),
    ] {
        let change = WordChange {
            from: from.into(),
            to: to.into(),
            kind: stored,
            at: None,
        };
        assert_eq!(reason(&change, &dictionary), want, "{from}");
    }
}

#[test]
fn equal_timestamps_page_the_later_entry_first() {
    let mut conn = Connection::open_in_memory().unwrap();
    seam::migrate_only(&mut conn);
    seam::insert(&conn, &entry(100, "first"), None);
    let second = seam::insert(&conn, &entry(100, "second"), None);
    assert_eq!(
        seam::page(&conn, None, Some(1), false).entries[0].id,
        second
    );
}
