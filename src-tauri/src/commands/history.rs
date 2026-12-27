use crate::managers::{
    history::{
        CleanupReport, HistoryEntry, HistoryManager, PaginatedHistory, RecentWordChange,
        RetentionImpact, RetentionKind, UsageTotals, WordCount,
    },
    transcription_jobs::{FileImportFailure, TranscriptionJobManager},
};
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{AppHandle, State};

/// A page of dictations, newest first, optionally only those whose text
/// contains `query`. Transcribed files are listed by `get_file_transcriptions`.
#[tauri::command]
#[specta::specta]
pub async fn get_history_entries(
    _app: AppHandle,
    history_manager: State<'_, Arc<HistoryManager>>,
    cursor: Option<i64>,
    limit: Option<usize>,
    query: Option<String>,
) -> Result<PaginatedHistory, String> {
    history_manager
        .get_history_entries(cursor, limit, query.as_deref())
        .await
        .map_err(|e| e.to_string())
}

/// A page of transcribed files, newest first.
#[tauri::command]
#[specta::specta]
pub async fn get_file_transcriptions(
    _app: AppHandle,
    history_manager: State<'_, Arc<HistoryManager>>,
    cursor: Option<i64>,
    limit: Option<usize>,
) -> Result<PaginatedHistory, String> {
    history_manager
        .get_file_entries(cursor, limit)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub async fn set_history_entry_saved(
    _app: AppHandle,
    history_manager: State<'_, Arc<HistoryManager>>,
    id: i64,
    saved: bool,
) -> Result<(), String> {
    history_manager
        .set_saved(id, saved)
        .await
        .map_err(|e| e.to_string())
}

/// The WAV bytes of an entry's recording, decrypted in memory and sent as
/// raw bytes (an `ArrayBuffer` in the frontend). The frontend plays them from
/// a Blob; nothing is written to disk. Not in `bindings.ts`: specta cannot
/// type a raw response, so the one caller invokes it directly.
#[tauri::command]
pub async fn get_recording_audio(
    history_manager: State<'_, Arc<HistoryManager>>,
    id: i64,
) -> Result<tauri::ipc::Response, String> {
    let history_manager = Arc::clone(&history_manager);
    tauri::async_runtime::spawn_blocking(move || {
        history_manager
            .recording_wav(id)
            .map(|wav| tauri::ipc::Response::new(wav.to_vec()))
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Deletes an entry. `false` when its recording could not be erased yet.
#[tauri::command]
#[specta::specta]
pub async fn delete_history_entry(
    _app: AppHandle,
    history_manager: State<'_, Arc<HistoryManager>>,
    jobs: State<'_, Arc<TranscriptionJobManager>>,
    id: i64,
) -> Result<bool, String> {
    jobs.cancel(id);
    jobs.forget(id);
    history_manager
        .delete_entry(id)
        .await
        .map_err(|e| e.to_string())
}

/// Queues the entry to be transcribed again with the current model. Its
/// progress and outcome arrive as `TranscriptionJob` events. `false`, with
/// nothing queued, while an update is about to restart the app.
#[tauri::command]
#[specta::specta]
pub fn retry_history_entry_transcription(
    jobs: State<'_, Arc<TranscriptionJobManager>>,
    id: i64,
) -> bool {
    jobs.retry(id)
}

/// Stops the entry's background transcription: a queued one is dropped, a
/// running one stops after the chunk it is on. The entry keeps the text it
/// had before.
#[tauri::command]
#[specta::specta]
pub fn cancel_history_entry_transcription(jobs: State<'_, Arc<TranscriptionJobManager>>, id: i64) {
    jobs.cancel(id);
}

/// Adds an audio or video file to History and queues its transcription.
/// Fails without adding anything, saying whether the file could not be read,
/// is too long, or could not be saved.
#[tauri::command]
#[specta::specta]
pub async fn transcribe_file(
    jobs: State<'_, Arc<TranscriptionJobManager>>,
    path: String,
) -> Result<HistoryEntry, FileImportFailure> {
    let jobs = Arc::clone(&jobs);
    tauri::async_runtime::spawn_blocking(move || jobs.transcribe_file(PathBuf::from(path)))
        .await
        .map_err(|e| {
            log::error!("Adding a file stopped: {e}");
            FileImportFailure::NotAdded
        })?
}

/// Database errors can name local paths, so the frontend only gets a code.
fn retention_error(code: &str) -> impl FnOnce(anyhow::Error) -> String + '_ {
    move |e| {
        log::error!("{code}: {e}");
        code.to_string()
    }
}

/// How long dictations are kept. Applies at once to what is already saved.
/// The setting is saved even when some files could not be erased; those are
/// counted in `failed`.
#[tauri::command]
#[specta::specta]
pub async fn update_history_retention(
    history_manager: State<'_, Arc<HistoryManager>>,
    retention: crate::settings::HistoryRetention,
    selection: Option<String>,
) -> Result<CleanupReport, String> {
    history_manager
        .change_retention(RetentionKind::History, retention, selection)
        .map_err(retention_error("cleanup_failed"))
}

/// How long the audio of dictations is kept. Applies at once to what is
/// already saved: older recordings are erased and their text stays. Files that
/// could not be erased are counted in `failed`.
#[tauri::command]
#[specta::specta]
pub async fn update_recording_retention(
    history_manager: State<'_, Arc<HistoryManager>>,
    retention: crate::settings::HistoryRetention,
    selection: Option<String>,
) -> Result<CleanupReport, String> {
    history_manager
        .change_retention(RetentionKind::Recording, retention, selection)
        .map_err(retention_error("cleanup_failed"))
}

/// What choosing `retention` would remove now, without removing anything.
#[tauri::command]
#[specta::specta]
pub async fn preview_retention(
    history_manager: State<'_, Arc<HistoryManager>>,
    kind: RetentionKind,
    retention: crate::settings::HistoryRetention,
) -> Result<RetentionImpact, String> {
    history_manager
        .preview_retention(kind, retention)
        .map_err(retention_error("preview_failed"))
}

/// The dictionary's latest rewrites since `since_ms` (unix milliseconds),
/// newest first, at most 50. `timestamp` is in milliseconds too.
#[tauri::command]
#[specta::specta]
pub async fn get_recent_word_changes(
    history_manager: State<'_, Arc<HistoryManager>>,
    since_ms: i64,
) -> Result<Vec<RecentWordChange>, String> {
    history_manager
        .get_recent_word_changes(since_ms)
        .map_err(|e| e.to_string())
}

/// Puts `from` back where the dictionary wrote `to` in one entry, and stops
/// `from` from ever being turned into `to` again. `false` when the words in
/// the entry could not be told apart and stay as they are.
#[tauri::command]
#[specta::specta]
pub async fn undo_word_change(
    history_manager: State<'_, Arc<HistoryManager>>,
    entry_id: i64,
    from: String,
    to: String,
    at: Option<u32>,
) -> Result<bool, String> {
    history_manager
        .undo_word_change(entry_id, &from, &to, at)
        .map_err(|e| e.to_string())
}

/// For every custom word and alias word, how often it was written by a
/// rewrite (`replaced`) and in how many history entries it appears (`seen`).
#[tauri::command]
#[specta::specta]
pub async fn get_dictionary_counts(
    app: AppHandle,
    history_manager: State<'_, Arc<HistoryManager>>,
) -> Result<Vec<WordCount>, String> {
    let settings = crate::settings::get_settings(&app);
    history_manager
        .get_dictionary_counts(&settings.custom_words, &settings.word_aliases)
        .map_err(|e| e.to_string())
}

/// Writes an entry's final text (cleaned-up text if there is one, else the
/// transcription) to `path` as UTF-8, or always the transcription with
/// `original`. The path must be absolute and end in
/// `.txt` or `.md`.
#[tauri::command]
#[specta::specta]
pub async fn export_history_text(
    history_manager: State<'_, Arc<HistoryManager>>,
    entry_id: i64,
    path: String,
    original: bool,
) -> Result<(), String> {
    history_manager
        .export_entry_text(entry_id, &path, original)
        .map_err(|e| e.to_string())
}

/// Words written and speech time across every dictation ever completed.
/// Transcribed files are not counted.
#[tauri::command]
#[specta::specta]
pub async fn get_usage_totals(
    history_manager: State<'_, Arc<HistoryManager>>,
) -> Result<UsageTotals, String> {
    history_manager
        .get_usage_totals()
        .map_err(|e| e.to_string())
}
