//! What is kept on disk, what a cleanup removes and how entries are found.
//! All text and audio here is invented.

use super::model::{CleanupReport, RetentionKind};
use super::{entries, files, retention, schema, HistoryEntry};
use crate::recordings::{self, StoredAudio};
use crate::settings::HistoryRetention;
use rusqlite::Connection;
use std::fs;
use std::path::Path;

const NOW: i64 = 1_700_000_000;

fn db() -> Connection {
    let mut conn = Connection::open_in_memory().unwrap();
    schema::upgrade(&mut conn).unwrap();
    conn
}

fn add(conn: &Connection, ts: i64, text: &str, audio: &StoredAudio) -> i64 {
    let entry = HistoryEntry {
        timestamp: ts,
        transcription_text: text.into(),
        ..HistoryEntry::draft(audio.file_name.clone())
    };
    entries::insert(conn, &entry, audio.key.as_deref()).unwrap()
}

fn add_import(conn: &Connection, file_name: &str) -> i64 {
    let entry = HistoryEntry {
        timestamp: 1,
        ..HistoryEntry::imported(file_name.into(), "talk.mp3".into())
    };
    entries::insert(conn, &entry, None).unwrap()
}

/// The first run of an import and Transcribe Again both read the entry back to
/// tell whether to proofread.
#[test]
fn an_import_is_never_proofread_even_with_proofreading_on() {
    let conn = db();
    let id = add_import(&conn, "ghostwriter-file-1.wav");
    let proofread = |id, on| {
        let asked = entries::get(&conn, id).unwrap().post_process_requested;
        crate::actions::proofreads_again(asked, on, "a talk of several words")
    };
    assert!(!proofread(id, true));

    let dictated = HistoryEntry {
        post_process_requested: true,
        ..HistoryEntry::draft("ghostwriter-2.wav".into())
    };
    let dictated = entries::insert(&conn, &dictated, None).unwrap();
    assert!(proofread(dictated, true));
    assert!(!proofread(dictated, false));
}

fn plain_wav(path: &Path) -> Vec<u8> {
    let samples: Vec<f32> = (0..1600).map(|i| (i as f32 / 1600.0) - 0.5).collect();
    crate::audio_toolkit::save_wav_file(path, &samples).unwrap();
    fs::read(path).unwrap()
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|item| item.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn frozen(dir: &Path, wav: &[u8]) -> StoredAudio {
    recordings::store_named(dir, zeroize::Zeroizing::new(wav.to_vec()), || {
        recordings::fresh_stem("ghostwriter", NOW)
    })
    .unwrap()
}

fn assert_plays_alone(conn: &Connection, dir: &Path, first: StoredAudio, second: StoredAudio) {
    assert_ne!(first.file_name, second.file_name);
    let a = add(conn, NOW, "first", &first);
    add(conn, NOW, "second", &second);
    assert!(retention::remove_entry(conn, dir, a, &first.file_name).unwrap());
    let path = dir.join(&second.file_name);
    let wav = recordings::read_recording(&path, second.key.as_deref()).unwrap();
    assert_eq!(&wav[..], b"clip two");
}

#[test]
fn a_recording_is_refused_once_either_limit_is_off() {
    use HistoryRetention::{Last25, Off};
    let audio = || StoredAudio {
        file_name: "one.wav".to_string(),
        key: Some("key".to_string()),
    };
    let (kept, refused) = super::kept_audio(audio(), Last25, Last25);
    assert_eq!((kept.file_name.as_str(), refused), ("one.wav", None));
    for (history, recording) in [(Off, Last25), (Last25, Off)] {
        let (kept, refused) = super::kept_audio(audio(), history, recording);
        assert_eq!((kept.file_name.as_str(), kept.key), ("", None));
        assert_eq!(refused.as_deref(), Some("one.wav"));
    }
    // Nothing was written, so there is nothing to erase.
    let (_, refused) = super::kept_audio(StoredAudio::none(), Off, Off);
    assert_eq!(refused, None);
}

#[test]
fn clips_saved_at_one_instant_stay_apart() {
    let dir = tempfile::tempdir().unwrap();
    let first = frozen(dir.path(), b"clip one");
    let second = frozen(dir.path(), b"clip two");
    assert_plays_alone(&db(), dir.path(), first, second);

    let dir = tempfile::tempdir().unwrap();
    let (first, second) = std::thread::scope(|scope| {
        let one = scope.spawn(|| frozen(dir.path(), b"clip one"));
        let two = scope.spawn(|| frozen(dir.path(), b"clip two"));
        (one.join().unwrap(), two.join().unwrap())
    });
    assert_plays_alone(&db(), dir.path(), first, second);
}

#[test]
fn a_shared_legacy_recording_goes_with_its_last_row() {
    let dir = tempfile::tempdir().unwrap();
    let conn = db();
    let shared = StoredAudio {
        file_name: "ghostwriter-7.wav".into(),
        key: None,
    };
    fs::write(dir.path().join(&shared.file_name), b"x").unwrap();
    let a = add(&conn, 7, "one", &shared);
    let b = add(&conn, 7, "two", &shared);
    let c = add(&conn, 7, "three", &shared);

    retention::remove_entry(&conn, dir.path(), a, &shared.file_name).unwrap();
    assert!(dir.path().join(&shared.file_name).exists());
    let stale = [super::model::Stale::new(b, shared.file_name.clone())];
    assert_eq!(
        retention::drop_recordings(&conn, dir.path(), &stale).unwrap(),
        0
    );
    assert!(dir.path().join(&shared.file_name).exists());
    retention::remove_entry(&conn, dir.path(), c, &shared.file_name).unwrap();
    assert!(!dir.path().join(&shared.file_name).exists());
}

#[test]
fn the_sweep_takes_unreferenced_plain_import_copies() {
    let dir = tempfile::tempdir().unwrap();
    let conn = db();
    add_import(&conn, "ghostwriter-file-1.wav");
    for name in [
        "ghostwriter-file-1.wav",
        "ghostwriter-file-2.wav",
        "ghostwriter-file-3.wav.partial",
        "ghostwriter-file-notes.wav",
        "ghostwriter-4.wav",
        "ghostwriter-filed.wav",
    ] {
        fs::write(dir.path().join(name), b"x").unwrap();
    }
    files::sweep_orphans(&conn, dir.path());
    assert_eq!(
        names(dir.path()),
        [
            "ghostwriter-4.wav",
            "ghostwriter-file-1.wav",
            "ghostwriter-file-notes.wav",
            "ghostwriter-filed.wav"
        ]
    );
}

#[test]
fn migration_leaves_unrecognized_files_alone() {
    let dir = tempfile::tempdir().unwrap();
    let conn = db();
    let name = "notes.wav";
    let original = plain_wav(&dir.path().join(name));
    let id = add_import(&conn, name);
    files::encrypt_plain_imports(&conn, dir.path()).unwrap();
    assert_eq!(fs::read(dir.path().join(name)).unwrap(), original);
    assert_eq!(
        entries::recording_ref(&conn, id).unwrap().unwrap(),
        (name.into(), None)
    );
}

#[test]
fn sweeping_imports_preserves_linked_originals() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("original.wav");
    let original = plain_wav(&source);
    #[cfg(unix)]
    std::os::unix::fs::symlink(&source, dir.path().join("ghostwriter-file-1.wav")).unwrap();
    fs::hard_link(&source, dir.path().join("ghostwriter-file-2.wav")).unwrap();
    files::sweep_orphans(&db(), dir.path());
    assert_eq!(fs::read(source).unwrap(), original);
}

#[test]
fn a_plain_import_is_encrypted_then_erased() {
    let dir = tempfile::tempdir().unwrap();
    let conn = db();
    let old = "ghostwriter-file-1.wav";
    let original = plain_wav(&dir.path().join(old));
    let id = add_import(&conn, old);
    let twin = add_import(&conn, old);

    files::encrypt_plain_imports(&conn, dir.path()).unwrap();

    assert!(!dir.path().join(old).exists());
    for row in [id, twin] {
        let (name, key) = entries::recording_ref(&conn, row).unwrap().unwrap();
        assert!(name.ends_with(".gwa"));
        let wav = recordings::read_recording(&dir.path().join(name), key.as_deref()).unwrap();
        assert_eq!(&wav[..], &original[..]);
    }
    assert_eq!(names(dir.path()).len(), 2);
}

#[test]
fn a_failed_conversion_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let conn = db();
    // One file that is not a WAV, one row that refuses the update.
    fs::write(dir.path().join("ghostwriter-file-1.wav"), b"not audio").unwrap();
    let broken = add_import(&conn, "ghostwriter-file-1.wav");
    plain_wav(&dir.path().join("ghostwriter-file-2.wav"));
    let locked = add_import(&conn, "ghostwriter-file-2.wav");
    conn.execute_batch(
        "CREATE TRIGGER refuse BEFORE UPDATE ON transcription_history
             BEGIN SELECT RAISE(ABORT, 'refused'); END;",
    )
    .unwrap();
    // Its file is gone, so there is nothing left to encrypt.
    add_import(&conn, "ghostwriter-file-3.wav");

    let failed = files::encrypt_plain_imports(&conn, dir.path()).unwrap();

    assert_eq!(failed, 2);
    assert_eq!(
        names(dir.path()),
        ["ghostwriter-file-1.wav", "ghostwriter-file-2.wav"]
    );
    for (row, name) in [(broken, 1), (locked, 2)] {
        let stored = entries::recording_ref(&conn, row).unwrap().unwrap();
        assert_eq!(stored, (format!("ghostwriter-file-{name}.wav"), None));
    }
}

/// Seven ordinary recordings, one starred, one entry without audio and one
/// import.
fn library(dir: &Path) -> Connection {
    let conn = db();
    let audio = |name: String| {
        fs::write(dir.join(&name), b"x").unwrap();
        StoredAudio {
            file_name: name,
            key: None,
        }
    };
    for i in 1..=7 {
        add(&conn, i * 10, "ordinary", &audio(format!("{i}.gwa")));
    }
    let starred = add(&conn, 1, "starred", &audio("starred.gwa".into()));
    entries::set_saved(&conn, starred, true).unwrap();
    add(&conn, 2, "no audio", &StoredAudio::none());
    add_import(&conn, &audio("import.gwa".into()).file_name);
    conn
}

#[test]
fn the_same_count_does_not_authorize_different_recordings() {
    use HistoryRetention::*;
    let dir = tempfile::tempdir().unwrap();
    let conn = library(dir.path());
    let preview = || {
        retention::change_plan(&conn, RetentionKind::Recording, Last5, Forever, NOW)
            .unwrap()
            .impact()
    };
    let before = preview();
    assert_eq!(before, preview());
    conn.execute("UPDATE transcription_history SET saved = 1 - saved WHERE file_name IN ('1.gwa', 'starred.gwa')", []).unwrap();
    let changed = preview();
    assert_eq!(before.recordings, changed.recordings);
    assert_ne!(before.selection, changed.selection);
}

#[test]
fn a_preview_counts_what_the_cleanup_removes() {
    use HistoryRetention::*;
    use RetentionKind::{History, Recording};
    let cases = [
        (Recording, Last5, Forever, (0, 2)),
        // Off is the one limit that takes a transcribed file's audio too.
        (Recording, Off, Forever, (0, 8)),
        (Recording, Forever, Forever, (0, 0)),
        // The entry without audio counts toward the five kept entries.
        (History, Last5, Forever, (3, 0)),
        (History, Last5, Last5, (3, 0)),
        (History, Last25, Last5, (0, 2)),
        (History, Off, Forever, (0, 0)),
        (History, Last5, Off, (3, 6)),
        (History, Day1, Forever, (8, 0)),
    ];
    for (kind, chosen, current, (entries, recordings)) in cases {
        let dir = tempfile::tempdir().unwrap();
        let conn = library(dir.path());
        let shown = retention::change_plan(&conn, kind, chosen, current, NOW)
            .unwrap()
            .impact();
        assert_eq!(
            (shown.entries, shown.recordings),
            (entries, recordings),
            "{kind:?} {chosen:?} with recordings {current:?}"
        );
        assert_eq!(shown.selection.is_some(), entries + recordings > 0);

        let plan = match kind {
            History => retention::plan(&conn, Some(chosen), current, NOW).unwrap(),
            Recording => retention::plan(&conn, None, chosen, NOW).unwrap(),
        };
        let files_before = names(dir.path()).len();
        let mut removed = 0;
        let report = retention::apply(&conn, dir.path(), &plan, |_| removed += 1).unwrap();
        assert_eq!(
            report,
            CleanupReport {
                removed_entries: entries,
                removed_recordings: recordings,
                failed: 0
            }
        );
        assert_eq!(removed, entries);
        assert!(files_before - names(dir.path()).len() >= recordings as usize);
    }
}

#[test]
fn recordings_off_leaves_only_starred_audio_and_every_entry() {
    let dir = tempfile::tempdir().unwrap();
    let conn = library(dir.path());
    let starred_import = add_import(&conn, "starred_import.gwa");
    fs::write(dir.path().join("starred_import.gwa"), b"x").unwrap();
    entries::set_saved(&conn, starred_import, true).unwrap();
    let clean = || {
        let plan = retention::plan(&conn, None, HistoryRetention::Off, NOW).unwrap();
        retention::apply(&conn, dir.path(), &plan, |_| {}).unwrap()
    };
    let rows = || -> i64 {
        let all = "SELECT COUNT(*) FROM transcription_history";
        conn.query_row(all, [], |row| row.get(0)).unwrap()
    };
    let before = rows();
    clean();
    assert_eq!(names(dir.path()), ["starred.gwa", "starred_import.gwa"]);
    assert_eq!(rows(), before);

    // A star taken off later gives the audio up at the next cleanup.
    entries::set_saved(&conn, starred_import, false).unwrap();
    assert_eq!(clean().removed_recordings, 1);
    assert_eq!(names(dir.path()), ["starred.gwa"]);
    assert_eq!(rows(), before);

    // Clicked again once it's gone, the star is refused: it would keep nothing.
    assert!(entries::set_saved(&conn, starred_import, true).is_err());
    assert!(!entries::find(&conn, starred_import).unwrap().unwrap().saved);
    // A dictation's star keeps its text too.
    let dictation = add(&conn, 3, "no audio either", &StoredAudio::none());
    entries::set_saved(&conn, dictation, true).unwrap();
    // Asked twice, it stays.
    entries::set_saved(&conn, dictation, true).unwrap();
    assert!(entries::find(&conn, dictation).unwrap().unwrap().saved);
}

#[test]
fn a_file_that_cannot_be_erased_is_counted() {
    let dir = tempfile::tempdir().unwrap();
    let conn = db();
    // A folder where the recording should be cannot be erased as a file.
    fs::create_dir(dir.path().join("stuck.gwa")).unwrap();
    let audio = StoredAudio {
        file_name: "stuck.gwa".into(),
        key: None,
    };
    add(&conn, 1, "kept", &audio);
    let plan = retention::plan(&conn, None, HistoryRetention::Off, NOW).unwrap();
    let report = retention::apply(&conn, dir.path(), &plan, |_| {}).unwrap();
    assert_eq!((report.removed_recordings, report.failed), (1, 1));
}

#[test]
fn search_folds_case_accents_and_sigma_and_takes_wildcards_literally() {
    let conn = db();
    let none = StoredAudio::none();
    let texts = [
        "\u{c9}COLE",
        "E\u{301}TUDE",
        "\u{41c}\u{418}\u{420}",
        "\u{130}stanbul",
        "\u{39f}\u{394}\u{39f}\u{3a3}",
        "a_b 100% c\\d",
        "axb 1000 cd",
    ];
    for (i, text) in texts.iter().enumerate() {
        add(&conn, i as i64, text, &none);
    }
    let ids = |query: &str| {
        entries::page(&conn, None, None, false, Some(query))
            .unwrap()
            .entries
            .iter()
            .map(|e| e.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(ids("\u{e9}cole"), [1]);
    assert_eq!(ids("e\u{301}cole"), [1]);
    assert_eq!(ids("  \u{e9}tude "), [2]);
    assert_eq!(ids("\u{43c}\u{438}\u{440}"), [3]);
    // Turkish dotted I lowercases to i and a combining dot, not to plain i.
    assert_eq!(ids("i\u{307}stanbul"), [4]);
    assert_eq!(ids("\u{130}STANBUL"), [4]);
    assert!(ids("istanbul").is_empty());
    // Final and medial sigma are one letter.
    assert_eq!(ids("\u{3bf}\u{3b4}\u{3bf}\u{3c2}"), [5]);
    assert_eq!(ids("\u{3bf}\u{3b4}\u{3bf}\u{3c3}"), [5]);
    assert_eq!(ids("a_b"), [6]);
    assert_eq!(ids("100%"), [6]);
    assert_eq!(ids("c\\d"), [6]);
}

#[test]
fn search_applies_before_pagination_and_to_edited_text() {
    let conn = db();
    let none = StoredAudio::none();
    let edited = add(&conn, 1, "plain words", &none);
    conn.execute(
        "UPDATE transcription_history SET post_processed_text = ?1 WHERE id = ?2",
        rusqlite::params!["Caf\u{e9}", edited],
    )
    .unwrap();
    add(&conn, 2, "other", &none);
    add(&conn, 3, "other", &none);
    let page = entries::page(&conn, None, Some(1), false, Some("CAF\u{c9}")).unwrap();
    assert_eq!(page.entries.len(), 1);
    assert_eq!(page.entries[0].id, edited);
    assert!(!page.has_more);
}

#[test]
fn the_latest_of_equal_timestamps_is_the_newest_row() {
    let conn = db();
    let none = StoredAudio::none();
    for text in ["one", "two", "three"] {
        add(&conn, 50, text, &none);
    }
    let latest = entries::latest_completed(&conn).unwrap().unwrap();
    assert_eq!(latest.transcription_text, "three");
}

#[test]
fn an_undo_is_refused_once_the_entry_no_longer_lists_the_change() {
    let mut conn = db();
    let id = add(&conn, 1, "the blue one", &StoredAudio::none());
    let change = crate::audio_toolkit::WordChange {
        from: "blew".into(),
        to: "blue".into(),
        kind: crate::audio_toolkit::ChangeKind::Alias,
        at: Some(0),
    };
    conn.execute(
        "UPDATE transcription_history SET word_changes = ?1 WHERE id = ?2",
        rusqlite::params![super::words::encode(&[change]), id],
    )
    .unwrap();

    assert!(entries::undo_change(&mut conn, id, "blew", "blue", Some(0)).unwrap());
    let text = |conn: &Connection| entries::get(conn, id).unwrap().transcription_text;
    assert_eq!(text(&conn), "the blew one");
    // Asked twice, or after a retry replaced the text.
    assert!(entries::undo_change(&mut conn, id, "blew", "blue", Some(0)).is_err());
    assert_eq!(text(&conn), "the blew one");
}
