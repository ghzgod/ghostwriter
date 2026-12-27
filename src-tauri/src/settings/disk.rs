//! The settings file: one JSON object, kept in memory and written whole.
//! Nothing about it is broadcast, because it holds keys and private words.

use super::store::SETTINGS_KEY;
use log::error;
use serde_json::{Map, Value};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

/// Changes made close together share one write.
const SAVE_DELAY: Duration = Duration::from_millis(100);
/// How soon a failed write is tried again.
const RETRY_DELAY: Duration = Duration::from_secs(10);

/// What became of a settings file that could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Loss {
    /// Its contents are beside it, so the next save may replace it.
    KeptBeside,
    /// It is not there, though this has been used before.
    Gone,
    /// It is the only copy, so it is never written over.
    OnlyCopy,
}

pub(super) struct SettingsFile {
    path: PathBuf,
    values: Mutex<Map<String, Value>>,
    loss: Option<Loss>,
    /// Another process owns the file, so changes stay in memory.
    read_only: bool,
    /// Memory holds something the file does not.
    dirty: AtomicBool,
    scheduled: AtomicBool,
    /// The last write failed, so a restart loses what memory holds.
    failing: AtomicBool,
    /// Called when writes begin to fail and when they work again.
    on_change: OnceLock<Box<dyn Fn() + Send + Sync>>,
    /// One write at a time: they share the temporary file.
    writing: Mutex<()>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Another program can hold the file for a moment.
fn read_patiently(path: &Path) -> io::Result<Vec<u8>> {
    let mut tries = 0;
    loop {
        match std::fs::read(path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound && tries < 4 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(50));
            }
            done => return done,
        }
    }
}

fn read(path: &Path, read_only: bool) -> (Map<String, Value>, Option<Loss>) {
    let bytes = match read_patiently(path) {
        Ok(bytes) => bytes,
        // A link to a file that is gone, such as one on a disk that is not
        // connected, is not a first start.
        Err(e) if e.kind() == io::ErrorKind::NotFound && !path.is_symlink() => {
            let used_before = crate::managers::history::has_entries_beside(path);
            if used_before {
                error!("The settings file is gone, though History has entries");
            }
            return (Map::new(), used_before.then_some(Loss::Gone));
        }
        Err(e) => {
            error!("The settings file could not be opened: {e}");
            return (Map::new(), Some(Loss::OnlyCopy));
        }
    };
    let problem = match serde_json::from_slice::<Map<String, Value>>(&bytes) {
        Ok(values)
            if values
                .get(SETTINGS_KEY)
                .and_then(Value::as_object)
                .is_some_and(|settings| !settings.is_empty()) =>
        {
            return (values, None)
        }
        Ok(_) => "it holds no settings".to_string(),
        Err(e) => e.to_string(),
    };
    error!("The settings file could not be read: {problem}");
    if read_only {
        return (Map::new(), Some(Loss::OnlyCopy));
    }
    // Written from what was read: the file itself may change meanwhile.
    let loss = match replace_file(&path.with_extension("json.damaged"), &bytes) {
        Ok(()) => Loss::KeptBeside,
        Err(e) => {
            error!("The damaged settings file could not be kept: {e}");
            Loss::OnlyCopy
        }
    };
    (Map::new(), Some(loss))
}

impl SettingsFile {
    pub fn open(path: PathBuf, read_only: bool) -> Self {
        let (values, loss) = read(&path, read_only);
        Self {
            path,
            values: Mutex::new(values),
            loss,
            read_only,
            dirty: AtomicBool::new(false),
            scheduled: AtomicBool::new(false),
            failing: AtomicBool::new(false),
            on_change: OnceLock::new(),
            writing: Mutex::new(()),
        }
    }

    /// There were settings, and they could not be read.
    pub fn lost(&self) -> bool {
        self.loss.is_some()
    }

    pub fn get(&self, key: &str) -> Option<Value> {
        lock(&self.values).get(key).cloned()
    }

    /// Changes the value in memory, and on disk shortly after.
    pub fn set(&'static self, key: &str, value: Value) {
        if !self.put(key, value) || self.read_only {
            return;
        }
        let mut delay = SAVE_DELAY;
        // The app can be ended at any moment then, or go on after all.
        if crate::restart_hold::is_held() {
            let Err(e) = self.save() else {
                return;
            };
            error!("The settings could not be saved: {e}");
            if self.is_stuck() {
                return;
            }
            delay = RETRY_DELAY;
        }
        if self.scheduled.swap(true, Ordering::SeqCst) {
            return;
        }
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(delay);
                self.scheduled.store(false, Ordering::SeqCst);
                let Err(e) = self.save() else {
                    return;
                };
                error!("The settings could not be saved: {e}");
                // A full disk may have room later.
                if self.is_stuck() || self.scheduled.swap(true, Ordering::SeqCst) {
                    return;
                }
                delay = RETRY_DELAY;
            }
        });
    }

    /// Changes made in this run are not on disk, and writing them fails.
    pub fn is_failing(&self) -> bool {
        self.failing.load(Ordering::SeqCst)
    }

    /// Calls `told` when [`Self::is_failing`] changes.
    pub fn on_failing_changed(&self, told: impl Fn() + Send + Sync + 'static) {
        let _ = self.on_change.set(Box::new(told));
    }

    fn note(&self, failing: bool) {
        // A file that can never be written to has its own notice.
        let failing = failing && !self.is_stuck();
        if self.failing.swap(failing, Ordering::SeqCst) != failing {
            if let Some(told) = self.on_change.get() {
                told();
            }
        }
    }

    /// Puts the value on disk first, and in memory only once it is there.
    pub fn set_saved(&self, key: &str, value: Value) -> io::Result<()> {
        if self.read_only {
            self.put(key, value);
            return Ok(());
        }
        let _writing = lock(&self.writing);
        let mut next = lock(&self.values).clone();
        next.insert(key.to_string(), value);
        self.write(&next)?;
        *lock(&self.values) = next;
        self.dirty.store(false, Ordering::SeqCst);
        self.note(false);
        Ok(())
    }

    fn write(&self, values: &Map<String, Value>) -> io::Result<()> {
        if self.is_stuck() {
            return Err(io::Error::other("the old settings file is in the way"));
        }
        let bytes = serde_json::to_vec_pretty(values).map_err(io::Error::other)?;
        replace_file(&self.path, &bytes)
    }

    /// Nothing can be saved in this run: the file holds settings that could be
    /// neither read nor copied.
    pub fn is_stuck(&self) -> bool {
        self.loss == Some(Loss::OnlyCopy)
    }

    /// Whether there is something to write now.
    fn put(&self, key: &str, value: Value) -> bool {
        let before = lock(&self.values).insert(key.to_string(), value.clone());
        if before == Some(value) {
            // An earlier save may have failed.
            return self.dirty.load(Ordering::SeqCst);
        }
        self.dirty.store(true, Ordering::SeqCst);
        true
    }

    /// Writes what memory holds. When it fails the file keeps what it had.
    pub fn save(&self) -> io::Result<()> {
        if self.read_only {
            return Ok(());
        }
        let _writing = lock(&self.writing);
        if !self.dirty.swap(false, Ordering::SeqCst) {
            return Ok(());
        }
        let values = lock(&self.values).clone();
        let written = self.write(&values);
        if written.is_err() {
            self.dirty.store(true, Ordering::SeqCst);
        }
        self.note(written.is_err());
        written
    }
}

/// Puts `bytes` at `path` in one step: a write that fails half way never
/// touches the file that was there.
fn replace_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    // A linked settings file stays a link.
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let partial = path.with_extension("json.partial");
    let written = (|| {
        let _ = std::fs::remove_file(&partial);
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        // It holds access keys.
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&partial)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&partial, &path)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&partial);
        return written;
    }
    // The new name has to survive a power cut too.
    #[cfg(unix)]
    if let Err(e) = std::fs::File::open(dir).and_then(|dir| dir.sync_all()) {
        log::debug!("The settings folder could not be synced: {e}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn values_come_back_after_a_save() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new").join("settings_store.json");
        let file = SettingsFile::open(path.clone(), false);
        file.put("settings", json!({ "a": 1 }));
        file.save().unwrap();
        let again = SettingsFile::open(path, false);
        assert_eq!(again.get("settings"), Some(json!({ "a": 1 })));
    }

    #[test]
    fn a_change_that_must_be_kept_shows_only_once_it_is_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings_store.json");
        let file = SettingsFile::open(path.clone(), false);
        file.set_saved("settings", json!({ "a": "old" })).unwrap();
        let on_disk = || SettingsFile::open(path.clone(), false).get("settings");
        assert_eq!(on_disk(), Some(json!({ "a": "old" })));

        let blocker = dir.path().join("settings_store.json.partial");
        std::fs::create_dir(&blocker).unwrap();
        assert!(file.set_saved("settings", json!({ "a": "new" })).is_err());
        assert_eq!(file.get("settings"), Some(json!({ "a": "old" })));
        assert_eq!(on_disk(), Some(json!({ "a": "old" })));
        // Nothing is left over that a later save would write.
        std::fs::remove_dir(&blocker).unwrap();
        file.save().unwrap();
        assert_eq!(on_disk(), Some(json!({ "a": "old" })));
    }

    #[test]
    fn a_failing_save_is_told_once_and_again_when_it_works() {
        let dir = tempfile::tempdir().unwrap();
        let file = SettingsFile::open(dir.path().join("settings_store.json"), false);
        let told = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = told.clone();
        file.on_failing_changed(move || {
            count.fetch_add(1, Ordering::SeqCst);
        });
        let blocker = dir.path().join("settings_store.json.partial");
        std::fs::create_dir(&blocker).unwrap();
        for value in [1, 2] {
            file.put("settings", json!(value));
            assert!(file.save().is_err());
            assert!(file.is_failing());
            assert_eq!(told.load(Ordering::SeqCst), 1);
        }
        std::fs::remove_dir(&blocker).unwrap();
        file.save().unwrap();
        assert!(!file.is_failing());
        assert_eq!(told.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_failed_save_keeps_the_old_file_and_is_tried_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings_store.json");
        let file = SettingsFile::open(path.clone(), false);
        file.put("settings", json!({ "a": "old" }));
        file.save().unwrap();

        // A folder in the way of the temporary file makes the write fail.
        let blocker = dir.path().join("settings_store.json.partial");
        std::fs::create_dir(&blocker).unwrap();
        file.put("settings", json!({ "a": "new" }));
        assert!(file.save().is_err());
        assert_eq!(
            SettingsFile::open(path.clone(), false).get("settings"),
            Some(json!({ "a": "old" }))
        );

        std::fs::remove_dir(&blocker).unwrap();
        file.save().unwrap();
        assert_eq!(
            SettingsFile::open(path, false).get("settings"),
            Some(json!({ "a": "new" }))
        );
    }

    #[test]
    fn a_read_only_file_is_never_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings_store.json");
        for bytes in [r#"{"settings": {"a": 1}}"#, "{ half"] {
            std::fs::write(&path, bytes).unwrap();
            let file = SettingsFile::open(path.clone(), true);
            file.put("settings", json!({ "a": 2 }));
            file.save().unwrap();
            assert_eq!(file.get("settings"), Some(json!({ "a": 2 })));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), bytes);
        }
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn an_unchanged_value_needs_no_write() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings_store.json");
        std::fs::write(&path, r#"{"settings": {"a": 1}}"#).unwrap();
        let file = SettingsFile::open(path.clone(), false);
        assert!(!file.put("settings", json!({ "a": 1 })));
        // What another process wrote meanwhile stays.
        std::fs::write(&path, r#"{"settings": {"a": 3}}"#).unwrap();
        file.save().unwrap();
        assert_eq!(
            SettingsFile::open(path, false).get("settings"),
            Some(json!({ "a": 3 }))
        );
        assert!(file.put("settings", json!({ "a": 2 })));
        assert!(file.put("settings", json!({ "a": 2 })), "still not saved");
    }

    #[test]
    fn a_damaged_file_is_kept_beside() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings_store.json");
        std::fs::write(&path, b"{ half").unwrap();
        let file = SettingsFile::open(path.clone(), false);
        assert_eq!(file.get("settings"), None);
        assert!(file.lost());
        file.put("settings", json!({ "a": 1 }));
        file.save().unwrap();
        let kept = dir.path().join("settings_store.json.damaged");
        assert_eq!(std::fs::read(kept).unwrap(), b"{ half");
        assert!(!SettingsFile::open(path, false).lost());
    }

    #[test]
    fn a_file_without_settings_counts_as_damaged_and_a_missing_one_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings_store.json");
        assert!(!SettingsFile::open(path.clone(), false).lost());
        for bytes in ["{}", r#"{"settings": 1}"#, r#"{"settings": {}}"#, "[]", ""] {
            std::fs::write(&path, bytes).unwrap();
            let file = SettingsFile::open(path.clone(), false);
            assert!(file.lost(), "{bytes:?}");
            assert_eq!(file.get("settings"), None);
        }
    }

    #[test]
    fn a_missing_file_beside_a_filled_history_is_a_loss() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings_store.json");
        let history = rusqlite::Connection::open(dir.path().join("history.db")).unwrap();
        history
            .execute_batch("CREATE TABLE transcription_history (id INTEGER PRIMARY KEY)")
            .unwrap();
        assert!(!SettingsFile::open(path.clone(), false).lost());

        history
            .execute_batch("INSERT INTO transcription_history DEFAULT VALUES")
            .unwrap();
        let file = SettingsFile::open(path.clone(), false);
        assert!(file.lost() && !file.is_stuck());
        file.put("settings", json!({ "a": 1 }));
        file.save().unwrap();
        assert!(!SettingsFile::open(path.clone(), false).lost());

        // One that can't be read may hold something.
        std::fs::remove_file(&path).unwrap();
        drop(history);
        std::fs::write(dir.path().join("history.db"), b"not a database, only text").unwrap();
        assert!(SettingsFile::open(path, false).lost());
    }

    #[test]
    fn a_file_that_could_not_be_opened_or_copied_is_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        // Reading a folder fails with something other than "not found".
        let folder = dir.path().join("settings_store.json");
        std::fs::create_dir(&folder).unwrap();
        let file = SettingsFile::open(folder.clone(), false);
        assert!(file.lost());
        file.put("settings", json!({ "a": 1 }));
        assert!(file.save().is_err());
        assert_eq!(file.get("settings"), Some(json!({ "a": 1 })));
        assert!(folder.is_dir());

        let path = dir.path().join("other.json");
        std::fs::write(&path, b"{ half").unwrap();
        std::fs::create_dir(dir.path().join("other.json.damaged")).unwrap();
        let file = SettingsFile::open(path.clone(), false);
        file.put("settings", json!({ "a": 1 }));
        assert!(file.save().is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"{ half");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_file_that_is_gone_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("settings_store.json");
        std::os::unix::fs::symlink(dir.path().join("gone.json"), &link).unwrap();
        let file = SettingsFile::open(link.clone(), false);
        file.put("settings", json!({ "a": 1 }));
        assert!(file.save().is_err());
        assert!(link.is_symlink());
    }

    #[cfg(unix)]
    #[test]
    fn only_the_owner_can_read_it_and_a_link_stays_a_link() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real.json");
        std::fs::write(&real, b"{}").unwrap();
        let link = dir.path().join("settings_store.json");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let file = SettingsFile::open(link.clone(), false);
        file.put("settings", json!(1));
        file.save().unwrap();
        assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
        let mode = std::fs::metadata(&real).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
