//! Dictionary queries for the Dictionary page.

use crate::settings;
use tauri::AppHandle;

/// The "misheard as" phrases in the dictionary made only of everyday words.
/// Each one also rewrites ordinary speech, so the Dictionary page flags it.
#[tauri::command]
#[specta::specta]
pub fn get_everyday_aliases(app: AppHandle) -> Vec<String> {
    settings::get_settings(&app)
        .word_aliases
        .iter()
        .flat_map(|alias| alias.heard.iter())
        .filter(|heard| crate::audio_toolkit::is_everyday_phrase(heard))
        .cloned()
        .collect()
}
