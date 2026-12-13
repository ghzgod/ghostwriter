//! Dictionary queries and suggestion answers for the Dictionary page.

use crate::settings::{self, BlockedSwap, WordOrigin};
use tauri::{AppHandle, Emitter};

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

/// Adds a suggested fix to the Dictionary as a "misheard as" phrase. With
/// `take_over`, the phrase first leaves any other entry that catches it, for
/// when the person picked this word over the one the Dictionary had.
/// Returns false when it couldn't go in (another entry still catches the
/// phrase); the suggestion is gone either way.
#[tauri::command]
#[specta::specta]
pub fn accept_suggested_swap(app: AppHandle, heard: String, word: String, take_over: bool) -> bool {
    let mut settings = settings::get_settings(&app);
    crate::unsure::take_suggestion(&mut settings, &heard, &word);
    if take_over {
        let same = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();
        for alias in settings
            .word_aliases
            .iter_mut()
            .filter(|a| !same(&a.word, &word))
        {
            alias.heard.retain(|h| !same(h, &heard));
        }
    }
    let added =
        crate::unsure::add_dictionary_alias(&mut settings, &heard, &word, WordOrigin::Edits);
    settings::write_settings(&app, settings);
    let _ = app.emit(
        "settings-changed",
        serde_json::json!({ "setting": "word_aliases" }),
    );
    added
}

/// Drops a suggested Ghost Bar fix and blocks it, so the same edits never
/// suggest it again.
#[tauri::command]
#[specta::specta]
pub fn dismiss_suggested_swap(app: AppHandle, heard: String, word: String) {
    let mut settings = settings::get_settings(&app);
    crate::unsure::take_suggestion(&mut settings, &heard, &word);
    let blocked = settings.blocked_swaps.iter().any(|b| {
        b.heard.eq_ignore_ascii_case(heard.trim()) && b.word.eq_ignore_ascii_case(word.trim())
    });
    if !blocked {
        settings.blocked_swaps.push(BlockedSwap {
            heard: heard.trim().to_string(),
            word: word.trim().to_string(),
        });
    }
    settings::write_settings(&app, settings);
    let _ = app.emit(
        "settings-changed",
        serde_json::json!({ "setting": "suggested_swaps" }),
    );
}
