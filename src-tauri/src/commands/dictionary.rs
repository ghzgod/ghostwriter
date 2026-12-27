//! Dictionary queries and suggestion answers for the Dictionary page.

use crate::settings;
use tauri::{AppHandle, Emitter};

/// The "misheard as" phrases made only of everyday words, of the dictionary's
/// and the `typed` ones, which an open editor holds. Each one also rewrites
/// ordinary speech, so the Dictionary page flags it.
#[tauri::command]
#[specta::specta]
pub fn get_everyday_aliases(app: AppHandle, typed: Vec<String>) -> Vec<String> {
    settings::get_settings(&app)
        .word_aliases
        .iter()
        .flat_map(|alias| alias.heard.iter())
        .chain(&typed)
        .filter(|heard| crate::audio_toolkit::is_everyday_phrase(heard))
        .cloned()
        .collect()
}

/// Adds a suggested fix to the Dictionary as a "misheard as" phrase. With
/// `take_over`, the phrase first leaves any other entry that catches it, for
/// when the person picked this word over the one the Dictionary had.
/// Returns false when it couldn't go in (another entry still catches the
/// phrase), and then the entries stay as they were; the suggestion is gone
/// either way. An error means nothing changed, because it could not be saved.
#[tauri::command]
#[specta::specta]
pub fn accept_suggested_swap(
    app: AppHandle,
    heard: String,
    word: String,
    instead_of: Vec<String>,
) -> Result<bool, String> {
    let added = settings::try_update_settings_saved(&app, |settings| {
        Ok(crate::unsure::accept_suggestion(
            settings,
            &heard,
            &word,
            &instead_of,
        ))
    })?;
    let _ = app.emit(
        "settings-changed",
        serde_json::json!({ "setting": "word_aliases" }),
    );
    Ok(added)
}

/// Drops a suggested Ghost Bar fix and blocks it, so the same edits never
/// suggest it again.
#[tauri::command]
#[specta::specta]
pub fn dismiss_suggested_swap(app: AppHandle, heard: String, word: String) {
    settings::update_settings(&app, |settings| {
        crate::unsure::take_suggestion(settings, &heard, &word);
        crate::unsure::block_swap(settings, &heard, &word);
    });
    let _ = app.emit(
        "settings-changed",
        serde_json::json!({ "setting": "suggested_swaps" }),
    );
}
