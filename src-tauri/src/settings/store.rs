//! Reading and writing the settings store.

use super::migrations::read_stored;
use super::retention::HistoryRetention;
use super::schema::AppSettings;
use super::shortcuts::ShortcutBinding;
use log::debug;
use std::collections::HashMap;
use tauri::AppHandle;
use tauri_plugin_store::StoreExt;

pub const SETTINGS_STORE_PATH: &str = "settings_store.json";

const SETTINGS_KEY: &str = "settings";

fn open_store(app: &AppHandle) -> std::sync::Arc<tauri_plugin_store::Store<tauri::Wry>> {
    app.store(crate::portable::store_path(SETTINGS_STORE_PATH))
        .expect("Failed to initialize store")
}

fn to_stored(settings: &AppSettings) -> serde_json::Value {
    serde_json::to_value(settings).expect("settings serialize")
}

/// Settings for a fresh install.
pub fn get_default_settings() -> AppSettings {
    AppSettings::fresh()
}

/// Startup entry point: the same load-or-create as [`get_settings`], plus one
/// debug dump of what was loaded.
pub fn load_or_create_app_settings(app: &AppHandle) -> AppSettings {
    let settings = get_settings(app);
    debug!("Loaded settings: {:?}", settings);
    settings
}

/// Loads the settings, creating the store entry on first run. Upgrades are
/// idempotent, so reading an older store writes the upgraded form back once
/// and later reads find nothing left to do.
pub fn get_settings(app: &AppHandle) -> AppSettings {
    let store = open_store(app);

    let Some(stored) = store.get(SETTINGS_KEY) else {
        let fresh = get_default_settings();
        store.set(SETTINGS_KEY, to_stored(&fresh));
        return fresh;
    };

    let (settings, rewrite) = read_stored(&stored);
    if rewrite {
        store.set(SETTINGS_KEY, to_stored(&settings));
    }
    settings
}

pub fn write_settings(app: &AppHandle, settings: AppSettings) {
    let handle = open_store(app);
    handle.set(SETTINGS_KEY, to_stored(&settings));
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

pub fn get_history_retention(app: &AppHandle) -> HistoryRetention {
    get_settings(app).history_retention
}
