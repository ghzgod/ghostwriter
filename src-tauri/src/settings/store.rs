//! Reading and writing the settings store.

use super::disk::SettingsFile;
use super::migrations::read_stored;
use super::retention::HistoryRetention;
use super::schema::AppSettings;
use super::shortcuts::ShortcutBinding;
use crate::notices::{self, Notice, NoticeCode, NoticeSource};
use log::debug;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use tauri::AppHandle;

pub const SETTINGS_STORE_PATH: &str = "settings_store.json";

pub(super) const SETTINGS_KEY: &str = "settings";

static STORE: OnceLock<SettingsFile> = OnceLock::new();

static READ_ONLY: AtomicBool = AtomicBool::new(false);

/// Keeps every change of this process in memory. For a command line run beside
/// the app, whose older copy would replace what the app saves. Call before the
/// settings are first read.
pub fn keep_settings_read_only() {
    READ_ONLY.store(true, Ordering::SeqCst);
}

fn open_store(app: &AppHandle) -> &'static SettingsFile {
    STORE.get_or_init(|| {
        let path = crate::portable::resolve_app_data(app, SETTINGS_STORE_PATH)
            .expect("the app data directory is known");
        let file = SettingsFile::open(path, READ_ONLY.load(Ordering::SeqCst));
        let app = app.clone();
        // On its own thread: a write can hold the lock a notice needs.
        file.on_failing_changed(move || {
            let app = app.clone();
            std::thread::spawn(move || show_settings_notice(&app));
        });
        file
    })
}

/// Shows the notice for what is wrong with the settings now, or clears it.
/// Call when that may have changed.
pub fn show_settings_notice(app: &AppHandle) {
    let code = if open_store(app).is_failing() {
        Some(NoticeCode::SettingsNotSaved)
    } else {
        loss_notice(open_store(app).is_stuck(), &get_settings(app))
    };
    match code {
        Some(code) => {
            notices::raise(app, Notice::new(code, NoticeSource::Settings));
        }
        None => notices::clear(app, NoticeSource::Settings),
    }
}

/// Puts a change still waiting to be written on disk. Call before quitting.
/// An error means a later try may work: a file that can never be written in
/// this run, which a notice already told, is none.
pub fn flush_settings() -> Result<(), String> {
    let Some(file) = STORE.get() else {
        return Ok(());
    };
    file.save().or_else(|e| {
        log::error!("The settings could not be saved: {e}");
        if file.is_stuck() {
            Ok(())
        } else {
            Err(e.to_string())
        }
    })
}

fn to_stored(settings: &AppSettings) -> serde_json::Value {
    serde_json::to_value(settings).expect("settings serialize")
}

/// Whether the settings file could not be read, so this run began with defaults.
pub fn file_was_lost(app: &AppHandle) -> bool {
    open_store(app).lost()
}

/// What is still wrong after stored settings could not be read in full, now or
/// in an earlier run: nothing once both limits have been chosen again.
fn loss_notice(stuck: bool, settings: &AppSettings) -> Option<NoticeCode> {
    if stuck {
        Some(NoticeCode::SettingsNotKept)
    } else if settings.history_retention_lost {
        Some(NoticeCode::SettingsNotLoaded)
    } else if settings.recording_retention_lost {
        Some(NoticeCode::RecordingLimitLost)
    } else {
        None
    }
}

/// The settings used when none are stored.
fn first_settings(after_loss: bool) -> AppSettings {
    let mut settings = get_default_settings();
    if after_loss {
        settings.lose_history_retention();
        settings.lose_recording_retention();
    }
    settings
}

/// Settings for a fresh install.
pub fn get_default_settings() -> AppSettings {
    AppSettings::fresh()
}

/// Startup entry point: the same load-or-create as [`get_settings`], plus one
/// debug line. Never dump the settings: they hold the dictionary and other
/// private text, and the log is shared in bug reports.
pub fn load_or_create_app_settings(app: &AppHandle) -> AppSettings {
    let settings = get_settings(app);
    debug!(
        "Loaded settings: schema {}, shortcuts {:?}, log level {:?}",
        settings.settings_schema_version, settings.keyboard_implementation, settings.log_level
    );
    settings
}

/// One writer at a time, so a change made from an older copy can't overwrite
/// another one. Held only for the in-memory read, change and write (and the
/// disk save in [`update_settings_saved`]), never across slow work.
static WRITE_LOCK: Mutex<()> = Mutex::new(());

fn lock_writes() -> MutexGuard<'static, ()> {
    WRITE_LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The read behind [`get_settings`]. The caller holds `WRITE_LOCK` whenever
/// this may write.
fn load(store: &'static SettingsFile) -> AppSettings {
    let Some(stored) = store.get(SETTINGS_KEY) else {
        let fresh = first_settings(store.lost());
        store.set(SETTINGS_KEY, to_stored(&fresh));
        return fresh;
    };

    let (settings, rewrite) = read_stored(&stored);
    if rewrite {
        store.set(SETTINGS_KEY, to_stored(&settings));
    }
    settings
}

/// Loads the settings, creating the store entry on first run. Upgrades are
/// idempotent, so reading an older store writes the upgraded form back once
/// and later reads find nothing left to do.
pub fn get_settings(app: &AppHandle) -> AppSettings {
    let store = open_store(app);
    if let Some(stored) = store.get(SETTINGS_KEY) {
        let (settings, rewrite) = read_stored(&stored);
        if !rewrite {
            return settings;
        }
    }
    let _guard = lock_writes();
    load(store)
}

/// Reads the latest settings, lets `change` edit them and writes them back, as
/// one step. `change` must not call any of the update functions: the lock is
/// not reentrant.
pub fn update_settings<R>(app: &AppHandle, change: impl FnOnce(&mut AppSettings) -> R) -> R {
    let store = open_store(app);
    change_locked(
        || load(store),
        |settings| store.set(SETTINGS_KEY, to_stored(settings)),
        change,
    )
}

/// [`update_settings`] for a change that may be refused: nothing is written
/// when `change` returns an error.
pub fn try_update_settings<R, E>(
    app: &AppHandle,
    change: impl FnOnce(&mut AppSettings) -> Result<R, E>,
) -> Result<R, E> {
    let store = open_store(app);
    try_change_locked(
        || load(store),
        |settings| store.set(SETTINGS_KEY, to_stored(settings)),
        change,
    )
}

/// [`update_settings`] that also puts the file on disk before returning, for a
/// change that is followed by erasing data. Nobody sees the change before it is
/// on disk, so nothing acts on one that was not kept.
pub fn update_settings_saved(
    app: &AppHandle,
    change: impl FnOnce(&mut AppSettings),
) -> Result<(), String> {
    try_update_settings_saved(app, |settings| {
        change(settings);
        Ok(())
    })
}

/// [`update_settings_saved`] for a change that may be refused.
pub fn try_update_settings_saved<R>(
    app: &AppHandle,
    change: impl FnOnce(&mut AppSettings) -> Result<R, String>,
) -> Result<R, String> {
    let store = open_store(app);
    change_and_save(
        || load(store),
        |settings| {
            store
                .set_saved(SETTINGS_KEY, to_stored(settings))
                .map_err(|e| e.to_string())
        },
        change,
    )
}

fn change_locked<R>(
    read: impl FnOnce() -> AppSettings,
    write: impl FnOnce(&AppSettings),
    change: impl FnOnce(&mut AppSettings) -> R,
) -> R {
    let _guard = lock_writes();
    let mut settings = read();
    let out = change(&mut settings);
    write(&settings);
    out
}

fn try_change_locked<R, E>(
    read: impl FnOnce() -> AppSettings,
    write: impl FnOnce(&AppSettings),
    change: impl FnOnce(&mut AppSettings) -> Result<R, E>,
) -> Result<R, E> {
    let _guard = lock_writes();
    let mut settings = read();
    let out = change(&mut settings)?;
    write(&settings);
    Ok(out)
}

fn change_and_save<R>(
    read: impl FnOnce() -> AppSettings,
    save: impl FnOnce(&AppSettings) -> Result<(), String>,
    change: impl FnOnce(&mut AppSettings) -> Result<R, String>,
) -> Result<R, String> {
    let _guard = lock_writes();
    let mut settings = read();
    let out = change(&mut settings)?;
    save(&settings).map_err(|error| format!("Settings could not be saved: {error}"))?;
    Ok(out)
}

pub fn get_stored_binding(settings: &AppSettings, id: &str) -> Result<ShortcutBinding, String> {
    match settings.bindings.get(id) {
        Some(found) => Ok(found.clone()),
        None => Err(format!("Binding with id '{id}' not found")),
    }
}

pub fn get_bindings(app: &AppHandle) -> HashMap<String, ShortcutBinding> {
    get_settings(app).bindings
}

pub fn get_recording_retention(app: &AppHandle) -> HistoryRetention {
    get_settings(app).recording_retention
}

#[cfg(test)]
mod write_tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn concurrent_changes_to_different_fields_both_survive() {
        let slot = Arc::new(Mutex::new(AppSettings::fresh()));
        let change = |slot: &Arc<Mutex<AppSettings>>, edit: fn(&mut AppSettings)| {
            change_locked(
                || {
                    let read = slot.lock().unwrap().clone();
                    // Widen the window another writer would slip into.
                    std::thread::sleep(std::time::Duration::from_millis(20));
                    read
                },
                |s| *slot.lock().unwrap() = s.clone(),
                edit,
            )
        };
        std::thread::scope(|scope| {
            scope.spawn(|| change(&slot, |s| s.custom_words.push("alpha".into())));
            scope.spawn(|| change(&slot, |s| s.hold_threshold_ms = 1234));
        });
        let end = slot.lock().unwrap();
        assert!(end.custom_words.iter().any(|w| w == "alpha"));
        assert_eq!(end.hold_threshold_ms, 1234);
    }

    #[test]
    fn a_refused_change_writes_nothing() {
        let writes = std::cell::Cell::new(0);
        let out: Result<(), &str> = try_change_locked(
            AppSettings::fresh,
            |_| writes.set(writes.get() + 1),
            |_| Err("no"),
        );
        assert_eq!(out, Err("no"));
        assert_eq!(writes.get(), 0);
    }

    #[test]
    fn the_notice_names_what_was_lost() {
        let lost = first_settings(true);
        let loaded = Some(NoticeCode::SettingsNotLoaded);
        assert_eq!(loss_notice(false, &lost), loaded);
        assert_eq!(loss_notice(true, &lost), Some(NoticeCode::SettingsNotKept));
        // Text is still saved then.
        let mut recordings = first_settings(false);
        recordings.lose_recording_retention();
        assert_eq!(
            loss_notice(false, &recordings),
            Some(NoticeCode::RecordingLimitLost)
        );
        // Both limits were chosen again, so nothing is left to do.
        assert_eq!(loss_notice(false, &first_settings(false)), None);
    }

    #[test]
    fn lost_settings_save_nothing_and_erase_nothing() {
        let settings = first_settings(true);
        assert!(!settings.history_retention.saves_dictations());
        assert!(!settings.recording_retention.saves_dictations());
        assert_eq!(settings.history_cleanup(), HistoryRetention::Forever);
        assert_eq!(settings.recording_cleanup(), HistoryRetention::Forever);
        let settings = first_settings(false);
        assert_eq!(settings.history_cleanup(), settings.history_retention);
    }
}
