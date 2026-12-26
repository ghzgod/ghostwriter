//! Transcription history: the SQLite file, its recordings and the events
//! the frontend listens to. Persistence details live in the submodules.

mod entries;
mod files;
mod model;
mod retention;
mod schema;
mod usage;
mod words;

pub use model::{
    CleanupReport, HistoryEntry, HistoryOutcome, HistoryUpdatePayload, PaginatedHistory,
    RecentWordChange, RetentionImpact, RetentionKind, UsageTotals, WordCount,
};

use crate::audio_toolkit::WordChange;
use crate::language_detection::LanguageDecision;
use crate::recordings::{self, StoredAudio};
use crate::settings::{BlockedSwap, HistoryRetention, WordAlias};
use anyhow::{anyhow, Result};
use chrono::Utc;
use log::{debug, error, info};
use rusqlite::Connection;
use std::fs;
use std::path::{Path, PathBuf};
use tauri::AppHandle;
use tauri_specta::Event;

const RECENT_CHANGES_LIMIT: usize = 50;

pub struct HistoryManager {
    // Keep stars and other cleanups stable from the final check through removal.
    retention_lock: std::sync::Mutex<()>,
    app_handle: AppHandle,
    recordings_dir: PathBuf,
    db_path: PathBuf,
}

/// Every connection zeroes freed pages, so deleted text and cleared keys do
/// not linger in the file.
fn open(db_path: &Path) -> Result<Connection> {
    let conn = Connection::open(db_path)?;
    conn.pragma_update(None, "secure_delete", "ON")?;
    Ok(conn)
}

fn not_found(id: i64) -> anyhow::Error {
    anyhow!("History entry {} not found", id)
}

impl HistoryManager {
    pub fn new(app_handle: &AppHandle) -> Result<Self> {
        let base = crate::portable::app_data_dir(app_handle)?;
        let manager = Self {
            retention_lock: std::sync::Mutex::new(()),
            app_handle: app_handle.clone(),
            recordings_dir: base.join("recordings"),
            db_path: base.join("history.db"),
        };
        if !manager.recordings_dir.exists() {
            fs::create_dir_all(&manager.recordings_dir)?;
            debug!("Created recordings directory: {:?}", manager.recordings_dir);
        }

        info!("Initializing database at {:?}", manager.db_path);
        let mut conn = manager.connect()?;
        schema::prepare(&mut conn, &manager.recordings_dir)?;
        manager.encrypt_plain_imports();
        Ok(manager)
    }

    /// Also the connection for the learned-pairs tables (Ask When Unsure).
    pub(crate) fn connect(&self) -> Result<Connection> {
        open(&self.db_path)
    }

    /// In the background: long imports take a while to encrypt.
    fn encrypt_plain_imports(&self) {
        let (db_path, dir) = (self.db_path.clone(), self.recordings_dir.clone());
        std::thread::spawn(move || {
            let done = open(&db_path).and_then(|conn| files::encrypt_plain_imports(&conn, &dir));
            if let Err(e) = done {
                error!("Failed to encrypt earlier imports: {}", e);
            }
        });
    }

    fn announce(&self, payload: HistoryUpdatePayload) {
        if let Err(e) = payload.emit(&self.app_handle) {
            error!("Failed to emit history-updated event: {}", e);
        }
    }

    fn timed(&self, mut entry: HistoryEntry) -> HistoryEntry {
        if entry.duration_ms.is_none() && !entry.file_name.is_empty() {
            let path = self.recordings_dir.join(&entry.file_name);
            entry.duration_ms = files::wav_length_ms(&path).or_else(|| {
                // Files are listed with their length, encrypted or not.
                (entry.source_name.is_some())
                    .then(|| recordings::encrypted_length_ms(&path))
                    .flatten()
            });
        }
        entry
    }

    pub fn recordings_dir(&self) -> &Path {
        &self.recordings_dir
    }

    /// Erases a recording whose entry could not be saved.
    pub fn discard_recording(&self, file_name: &str) {
        files::shred(&self.recordings_dir, file_name);
    }

    pub fn get_usage_totals(&self) -> Result<UsageTotals> {
        usage::read(&self.connect()?)
    }

    fn count_dictation(&self, entry: &HistoryEntry) {
        let Some((words, speech_ms)) = usage::contribution(entry) else {
            return;
        };
        let outcome = self
            .connect()
            .and_then(|conn| usage::add(&conn, words, speech_ms));
        if let Err(e) = outcome {
            error!("Failed to update usage totals: {}", e);
        }
    }

    /// Stores a row for `entry`, then announces and returns it with its id,
    /// title and audio length filled in.
    fn store(&self, mut entry: HistoryEntry, key: Option<&str>) -> Result<HistoryEntry> {
        let conn = self.connect()?;
        entry.id = entries::insert(&conn, &entry, key)?;
        let entry = self.timed(entry);
        debug!("Saved history entry with id {}", entry.id);
        self.announce(HistoryUpdatePayload::Added {
            entry: entry.clone(),
        });
        Ok(entry)
    }

    /// Saves a finished dictation. Its audio is already in the recordings
    /// directory; `duration_ms` counts toward the totals even when no
    /// recording was kept.
    #[allow(clippy::too_many_arguments)]
    pub fn save_entry(
        &self,
        audio: StoredAudio,
        duration_ms: Option<i64>,
        transcription_text: String,
        post_process_requested: bool,
        post_processed_text: Option<String>,
        post_process_prompt: Option<String>,
        language: Option<LanguageDecision>,
        word_changes: Vec<WordChange>,
        outcome: Option<HistoryOutcome>,
    ) -> Result<HistoryEntry> {
        let (language, language_source) = entries::language_columns(language);
        let draft = HistoryEntry {
            transcription_text,
            post_processed_text,
            post_process_prompt,
            post_process_requested,
            language,
            language_source,
            word_changes,
            outcome,
            duration_ms,
            ..HistoryEntry::draft(audio.file_name)
        };
        let saved = self.store(draft, audio.key.as_deref())?;
        self.count_dictation(&saved);
        self.cleanup_old_entries()?;
        Ok(saved)
    }

    /// Saves the entry of a transcribed file, with or without a stored copy of
    /// its audio. Retention leaves it alone; only deleting it removes it.
    pub fn save_file_entry(&self, audio: StoredAudio, source_name: String) -> Result<HistoryEntry> {
        let draft = HistoryEntry {
            source_name: Some(source_name),
            ..HistoryEntry::draft(audio.file_name)
        };
        self.store(draft, audio.key.as_deref())
    }

    /// Replaces the text of an entry with a new transcription (retry).
    pub fn update_transcription(
        &self,
        id: i64,
        transcription_text: String,
        post_processed_text: Option<String>,
        post_process_prompt: Option<String>,
        language: Option<LanguageDecision>,
        word_changes: Vec<WordChange>,
    ) -> Result<HistoryEntry> {
        let conn = self.connect()?;
        let touched = entries::overwrite_transcription(
            &conn,
            id,
            entries::Retranscription {
                text: transcription_text,
                cleaned: post_processed_text,
                prompt: post_process_prompt,
                language,
                changes: word_changes,
            },
        )?;
        if touched == 0 {
            return Err(not_found(id));
        }
        let entry = self.timed(entries::get(&conn, id)?);
        debug!("Updated transcription for history entry {}", id);
        self.announce(HistoryUpdatePayload::Updated {
            entry: entry.clone(),
        });
        Ok(entry)
    }

    /// Latest dictionary rewrites since `since_ms`, newest first, capped.
    pub fn get_recent_word_changes(&self, since_ms: i64) -> Result<Vec<RecentWordChange>> {
        let conn = self.connect()?;
        let rows = entries::with_rewrites(&conn, since_ms.div_euclid(1000))?;
        let settings = crate::settings::get_settings(&self.app_handle);
        let dictionary: std::collections::HashSet<String> = settings
            .custom_words
            .iter()
            .chain(settings.word_aliases.iter().map(|alias| &alias.word))
            .map(|word| crate::audio_toolkit::build_match_key(word))
            .collect();
        Ok(rows
            .into_iter()
            .flat_map(|(entry_id, secs, raw)| {
                words::decode(raw)
                    .into_iter()
                    .map(|c| RecentWordChange {
                        entry_id,
                        timestamp: secs.saturating_mul(1000),
                        kind: words::reason(&c, &dictionary),
                        from: c.from,
                        to: c.to,
                    })
                    .collect::<Vec<_>>()
            })
            .take(RECENT_CHANGES_LIMIT)
            .collect())
    }

    /// Reverts one rewrite in an entry and blocks that swap from happening
    /// again.
    pub fn undo_word_change(&self, entry_id: i64, from: &str, to: &str) -> Result<HistoryEntry> {
        let conn = self.connect()?;
        let before = entries::find(&conn, entry_id)?.ok_or_else(|| not_found(entry_id))?;

        let restore = |text: &str| words::revert(text, from, to);
        let text = restore(&before.transcription_text)
            .unwrap_or_else(|| before.transcription_text.clone());
        let cleaned = before
            .post_processed_text
            .as_deref()
            .map(|t| restore(t).unwrap_or_else(|| t.to_string()));
        let mut remaining = before.word_changes;
        if let Some(at) = remaining.iter().position(|c| c.from == from && c.to == to) {
            remaining.remove(at);
        }
        entries::overwrite_after_undo(&conn, entry_id, &text, cleaned.as_deref(), &remaining)?;

        self.block_swap(from, to);
        crate::unsure::note_undo(&conn, from, to);

        let entry = self.timed(entries::get(&conn, entry_id)?);
        self.announce(HistoryUpdatePayload::Updated {
            entry: entry.clone(),
        });
        Ok(entry)
    }

    fn block_swap(&self, heard: &str, word: &str) {
        let mut settings = crate::settings::get_settings(&self.app_handle);
        let same = |b: &BlockedSwap| {
            b.heard.to_lowercase() == heard.to_lowercase()
                && b.word.to_lowercase() == word.to_lowercase()
        };
        if settings.blocked_swaps.iter().any(same) {
            return;
        }
        settings.blocked_swaps.push(BlockedSwap {
            heard: heard.to_string(),
            word: word.to_string(),
        });
        crate::settings::write_settings(&self.app_handle, settings);
    }

    /// Writes the entry's final text to an absolute `.txt` or `.md` path.
    pub fn export_entry_text(&self, entry_id: i64, path: &str) -> Result<()> {
        let target = Path::new(path);
        let allowed = target
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| ["txt", "md"].iter().any(|x| e.eq_ignore_ascii_case(x)));
        if !(target.is_absolute() && allowed) {
            return Err(anyhow!("Choose an absolute path ending in .txt or .md"));
        }
        let entry =
            entries::find(&self.connect()?, entry_id)?.ok_or_else(|| not_found(entry_id))?;
        fs::write(
            target,
            entry
                .post_processed_text
                .unwrap_or(entry.transcription_text),
        )?;
        Ok(())
    }

    /// Rewrite and occurrence counts for every custom word and alias word.
    pub fn get_dictionary_counts(
        &self,
        custom_words: &[String],
        aliases: &[WordAlias],
    ) -> Result<Vec<WordCount>> {
        let mut all: Vec<String> = custom_words.to_vec();
        all.extend(aliases.iter().map(|a| a.word.clone()));
        let texts = entries::texts_with_rewrites(&self.connect()?)?;
        Ok(words::tally(&all, &texts))
    }

    /// Applies the history retention setting, then the recording retention.
    pub fn cleanup_old_entries(&self) -> Result<CleanupReport> {
        let _guard = self.lock_retention()?;
        let policy = crate::settings::get_history_retention(&self.app_handle);
        self.clean_up(Some(policy))
    }

    /// Drops recordings the recording retention no longer keeps; the text
    /// stays.
    pub fn cleanup_old_recordings(&self) -> Result<CleanupReport> {
        let _guard = self.lock_retention()?;
        self.clean_up(None)
    }

    fn lock_retention(&self) -> Result<std::sync::MutexGuard<'_, ()>> {
        self.retention_lock
            .lock()
            .map_err(|_| anyhow!("Retention lock poisoned"))
    }

    /// Recheck before saving the setting. Only the exact plan checked here
    /// may be applied, even if a dictation arrives during cleanup.
    pub fn change_retention(
        &self,
        kind: RetentionKind,
        retention: HistoryRetention,
        selection: Option<String>,
    ) -> Result<CleanupReport> {
        let _guard = self.lock_retention()?;
        let conn = self.connect()?;
        let plan = retention::change_plan(
            &conn,
            kind,
            retention,
            crate::settings::get_recording_retention(&self.app_handle),
            Utc::now().timestamp(),
        )?;
        if plan.impact().selection != selection {
            return Err(anyhow!("Retention selection changed"));
        }
        let mut settings = crate::settings::get_settings(&self.app_handle);
        match kind {
            RetentionKind::History => settings.history_retention = retention,
            RetentionKind::Recording => settings.recording_retention = retention,
        }
        if !settings.history_retention.saves_dictations() {
            crate::last_dictation::LAST.invalidate(None);
        }
        crate::settings::write_settings(&self.app_handle, settings);
        self.apply_plan(&conn, &plan)
    }

    fn clean_up(&self, history: Option<HistoryRetention>) -> Result<CleanupReport> {
        let recording = crate::settings::get_recording_retention(&self.app_handle);
        let conn = self.connect()?;
        let plan = retention::plan(&conn, history, recording, Utc::now().timestamp())?;
        self.apply_plan(&conn, &plan)
    }

    fn apply_plan(&self, conn: &Connection, plan: &retention::Plan) -> Result<CleanupReport> {
        let report = retention::apply(conn, &self.recordings_dir, plan, |id| {
            crate::last_dictation::LAST.invalidate(Some(id));
            self.announce(HistoryUpdatePayload::Deleted { id });
        })?;
        for entry in retention::survivors(conn, &plan.recordings)? {
            let entry = self.timed(entry);
            self.announce(HistoryUpdatePayload::Updated { entry });
        }
        if report != CleanupReport::default() {
            debug!("Retention cleanup: {report:?}");
        }
        Ok(report)
    }

    /// What applying `retention` now would remove.
    pub fn preview_retention(
        &self,
        kind: RetentionKind,
        retention: HistoryRetention,
    ) -> Result<RetentionImpact> {
        let recording = crate::settings::get_recording_retention(&self.app_handle);
        let plan = retention::change_plan(
            &self.connect()?,
            kind,
            retention,
            recording,
            Utc::now().timestamp(),
        )?;
        Ok(plan.impact())
    }

    /// Decrypted WAV bytes of an entry's recording, held in memory only.
    pub fn recording_wav(&self, id: i64) -> Result<zeroize::Zeroizing<Vec<u8>>> {
        let (file_name, key) =
            entries::recording_ref(&self.connect()?, id)?.ok_or_else(|| not_found(id))?;
        if file_name.is_empty() {
            return Err(anyhow!("This entry has no recording"));
        }
        recordings::read_recording(&self.recordings_dir.join(file_name), key.as_deref())
    }

    pub fn recording_samples(&self, id: i64) -> Result<Vec<f32>> {
        recordings::wav_samples(&self.recording_wav(id)?)
    }

    fn timed_page(
        &self,
        files: bool,
        cursor: Option<i64>,
        limit: Option<usize>,
        query: Option<&str>,
    ) -> Result<PaginatedHistory> {
        let page = entries::page(&self.connect()?, cursor, limit, files, query)?;
        Ok(page.with_durations(|e| self.timed(e)))
    }

    /// A page of dictations, newest first, optionally only those containing `query`.
    pub async fn get_history_entries(
        &self,
        cursor: Option<i64>,
        limit: Option<usize>,
        query: Option<&str>,
    ) -> Result<PaginatedHistory> {
        self.timed_page(false, cursor, limit, query)
    }

    /// A page of transcribed files, newest first.
    pub async fn get_file_entries(
        &self,
        cursor: Option<i64>,
        limit: Option<usize>,
    ) -> Result<PaginatedHistory> {
        self.timed_page(true, cursor, limit, None)
    }

    pub async fn toggle_saved_status(&self, id: i64) -> Result<()> {
        let _guard = self.lock_retention()?;
        let now_saved = entries::flip_saved(&self.connect()?, id)?;
        debug!("Toggled saved status for entry {}: {}", id, now_saved);
        self.announce(HistoryUpdatePayload::Toggled { id });
        Ok(())
    }

    pub async fn get_entry_by_id(&self, id: i64) -> Result<Option<HistoryEntry>> {
        Ok(entries::find(&self.connect()?, id)?.map(|e| self.timed(e)))
    }

    pub async fn delete_entry(&self, id: i64) -> Result<()> {
        let _guard = self.lock_retention()?;
        let conn = self.connect()?;
        let file = entries::file_of(&conn, id)?.unwrap_or_default();
        retention::remove_entry(&conn, &self.recordings_dir, id, &file)?;
        retention::flush_wal(&conn)?;
        debug!("Deleted history entry with id: {}", id);
        crate::last_dictation::LAST.invalidate(Some(id));
        self.announce(HistoryUpdatePayload::Deleted { id });
        Ok(())
    }
}

#[cfg(test)]
mod contract_tests;
#[cfg(test)]
mod storage_tests;
