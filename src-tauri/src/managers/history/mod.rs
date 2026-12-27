//! Transcription history: the SQLite file, its recordings and the events
//! the frontend listens to. Persistence details live in the submodules.

mod entries;
mod files;
mod model;
mod retention;
mod schema;
mod usage;
mod words;

#[cfg(test)]
pub(crate) use words::revert;
pub(crate) use words::{occurrence_at, offset, place};

pub use model::{
    CleanupReport, HistoryEntry, HistoryOutcome, HistoryUpdatePayload, PaginatedHistory,
    RecentWordChange, RetentionImpact, RetentionKind, UsageTotals, WordCount,
};

use crate::audio_toolkit::WordChange;
use crate::language_detection::LanguageDecision;
use crate::notices::{Notice, NoticeCode, NoticeSource};
use crate::recordings::{self, StoredAudio};
use crate::settings::{BlockedSwap, HistoryRetention, WordAlias};
use anyhow::{anyhow, Result};
use chrono::Utc;
use log::{debug, error, info};
use rusqlite::Connection;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tauri::AppHandle;
use tauri_specta::Event;

const RECENT_CHANGES_LIMIT: usize = 50;
const CLEANUP_EVERY: Duration = Duration::from_secs(60 * 60);

pub struct HistoryManager {
    // Keep stars and other cleanups stable from the final check through removal.
    retention_lock: std::sync::Mutex<()>,
    text_lock: std::sync::Mutex<()>,
    app_handle: AppHandle,
    recordings_dir: PathBuf,
    db_path: PathBuf,
}

/// Every connection zeroes freed pages, so deleted text and cleared keys do
/// not linger in the file.
const DATABASE: &str = "history.db";

fn open(db_path: &Path) -> Result<Connection> {
    let conn = Connection::open(db_path)?;
    conn.pragma_update(None, "secure_delete", "ON")?;
    Ok(conn)
}

/// Whether the History in the folder of `file` has entries. One that can't be
/// read counts as having some. Nothing is created.
pub(crate) fn has_entries_beside(file: &Path) -> bool {
    let db = file.with_file_name(DATABASE);
    if !db.exists() {
        return false;
    }
    Connection::open_with_flags(&db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .and_then(|conn| {
            let tables = "SELECT COUNT(*) FROM sqlite_master WHERE name = 'transcription_history'";
            if conn.query_row(tables, [], |row| row.get::<_, i64>(0))? == 0 {
                return Ok(false);
            }
            let any = "SELECT EXISTS(SELECT 1 FROM transcription_history)";
            conn.query_row(any, [], |row| row.get(0))
        })
        .unwrap_or(true)
}

fn not_found(id: i64) -> anyhow::Error {
    anyhow!("History entry {} not found", id)
}

/// The audio an entry may point at under the limits as they are now, and the
/// file that has to go because it may not be kept.
fn kept_audio(
    audio: StoredAudio,
    history: HistoryRetention,
    recording: HistoryRetention,
) -> (StoredAudio, Option<String>) {
    if recordings::keep_audio(history, recording) || audio.file_name.is_empty() {
        return (audio, None);
    }
    (StoredAudio::none(), Some(audio.file_name))
}

impl HistoryManager {
    pub fn new(app_handle: &AppHandle) -> Result<Self> {
        let base = crate::portable::app_data_dir(app_handle)?;
        let manager = Self {
            retention_lock: std::sync::Mutex::new(()),
            text_lock: std::sync::Mutex::new(()),
            app_handle: app_handle.clone(),
            recordings_dir: base.join("recordings"),
            db_path: base.join(DATABASE),
        };
        if !manager.recordings_dir.exists() {
            fs::create_dir_all(&manager.recordings_dir)?;
            debug!("Created recordings directory: {:?}", manager.recordings_dir);
        }

        info!("Initializing database at {:?}", manager.db_path);
        let mut conn = manager.connect()?;
        schema::prepare(&mut conn, &manager.recordings_dir)?;
        Ok(manager)
    }

    /// Also the connection for the learned-pairs tables (Ask When Unsure).
    pub(crate) fn connect(&self) -> Result<Connection> {
        open(&self.db_path)
    }

    /// On its own thread, so startup does not wait: cleanup now and then
    /// hourly, and the plain copies earlier imports left get encrypted.
    pub fn start_upkeep(self: &std::sync::Arc<Self>) {
        let manager = std::sync::Arc::clone(self);
        std::thread::spawn(move || {
            manager.run_scheduled_cleanup();
            let mut encrypted = manager.finish_import_migration(true);
            loop {
                std::thread::sleep(CLEANUP_EVERY);
                manager.run_scheduled_cleanup();
                encrypted = encrypted || manager.finish_import_migration(false);
            }
        });
    }

    /// An age limit runs out on its own. A count limit is applied as dictations
    /// are saved, and here for a star taken off or a cleanup that was cut short.
    fn run_scheduled_cleanup(&self) {
        let cleaned = self.lock_retention().and_then(|_guard| {
            let policy = crate::settings::get_settings(&self.app_handle).history_cleanup();
            self.clean_up(Some(policy))
        });
        self.report_cleanup("Scheduled", cleaned);
    }

    /// For cleanups nobody is waiting on. Their failure never counts against
    /// the dictation that set them off.
    fn report_cleanup(&self, which: &str, cleaned: Result<CleanupReport>) {
        match cleaned {
            Ok(report) if report.failed > 0 => {
                crate::notices::raise(
                    &self.app_handle,
                    Notice::new(NoticeCode::RecordingNotRemoved, NoticeSource::Storage),
                );
            }
            Ok(_) => {}
            Err(e) => log::warn!("{which} history cleanup failed: {e}"),
        }
    }

    /// Long imports take a while to encrypt. Whether every one is, so a
    /// failure is tried again; only the first try reports it, so a notice that
    /// was dismissed stays away.
    fn finish_import_migration(&self, first: bool) -> bool {
        let done = self.connect().and_then(|conn| {
            let failed = files::encrypt_plain_imports(&conn, &self.recordings_dir)?;
            Ok((failed, files::has_leftovers(&conn)?))
        });
        let encrypted = match done {
            Ok((failed, leftovers)) => {
                if leftovers {
                    crate::notices::raise(
                        &self.app_handle,
                        Notice::new(NoticeCode::RecordingNotRemoved, NoticeSource::Storage),
                    );
                }
                failed == 0
            }
            Err(e) => {
                error!("Failed to encrypt earlier imports: {}", e);
                false
            }
        };
        if encrypted {
            crate::notices::clear(&self.app_handle, NoticeSource::Encryption);
        } else if first {
            crate::notices::raise(
                &self.app_handle,
                Notice::new(NoticeCode::RecordingNotEncrypted, NoticeSource::Encryption),
            );
        }
        encrypted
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
    /// recording was kept. `None` when saving was turned off since the
    /// recording ended: neither the text nor the audio is kept then.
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
    ) -> Result<Option<HistoryEntry>> {
        // Held until the entry is stored, so a change of the limits comes
        // wholly before or after it.
        let limits = self.lock_retention()?;
        let settings = crate::settings::get_settings(&self.app_handle);
        let (audio, refused) = kept_audio(
            audio,
            settings.history_retention,
            settings.recording_retention,
        );
        if let Some(file) = refused {
            self.erase_refused("Dictation", &file)?;
        }
        if !settings.history_retention.saves_dictations() {
            debug!("Saving was turned off since the recording ended; nothing is kept");
            return Ok(None);
        }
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
        drop(limits);
        self.count_dictation(&saved);
        self.report_cleanup("Dictation", self.cleanup_old_entries());
        Ok(Some(saved))
    }

    /// Erases audio that a limit changed since it was written no longer allows.
    fn erase_refused(&self, what: &str, file: &str) -> Result<()> {
        let erased = files::shred_unreferenced(&self.connect()?, &self.recordings_dir, file);
        let failed = u32::from(!matches!(erased, Ok(true)));
        self.report_cleanup(
            what,
            Ok(CleanupReport {
                failed,
                ..CleanupReport::default()
            }),
        );
        Ok(())
    }

    /// Saves the entry of a transcribed file, with or without a stored copy of
    /// its audio. No limit removes the entry; only deleting it does. The copy
    /// goes with Keep Recordings unless it is starred, and is not kept when
    /// recordings were turned off since it was made: the entry then names no
    /// file.
    pub fn save_file_entry(&self, audio: StoredAudio, source_name: String) -> Result<HistoryEntry> {
        let _limits = self.lock_retention()?;
        let recording = crate::settings::get_recording_retention(&self.app_handle);
        let (audio, refused) = kept_audio(audio, recording, recording);
        if let Some(file) = refused {
            self.erase_refused("Import", &file)?;
        }
        let draft = HistoryEntry::imported(audio.file_name, source_name);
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
        let _one_at_a_time = self.lock_text();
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
        crate::last_dictation::LAST.correct(id, entry.final_text());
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
                        at: c.at,
                    })
                    .collect::<Vec<_>>()
            })
            .take(RECENT_CHANGES_LIMIT)
            .collect())
    }

    /// Reverts one rewrite in an entry and blocks that swap from happening
    /// again. `false` when the swap is blocked but the words could not be
    /// put back.
    pub fn undo_word_change(
        &self,
        entry_id: i64,
        from: &str,
        to: &str,
        at: Option<u32>,
    ) -> Result<bool> {
        let _one_at_a_time = self.lock_text();
        let mut conn = self.connect()?;
        let restored = entries::undo_change(&mut conn, entry_id, from, to, at)?;

        self.block_swap(from, to);
        crate::unsure::note_undo(&conn, from, to);

        let entry = self.timed(entries::get(&conn, entry_id)?);
        if restored {
            crate::last_dictation::LAST.correct(entry_id, entry.final_text());
        }
        self.announce(HistoryUpdatePayload::Updated { entry });
        Ok(restored)
    }

    fn block_swap(&self, heard: &str, word: &str) {
        crate::settings::update_settings(&self.app_handle, |settings| {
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
        });
    }

    /// Writes the entry's final text to an absolute `.txt` or `.md` path.
    pub fn export_entry_text(&self, entry_id: i64, path: &str, original: bool) -> Result<()> {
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
                .filter(|_| !original)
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
        let policy = crate::settings::get_settings(&self.app_handle).history_cleanup();
        self.clean_up(Some(policy))
    }

    /// Held from a change of an entry until everyone was told, so the last one
    /// told is the last one saved: a deleted entry never shows up again. Taken
    /// after the retention lock when both are needed.
    fn lock_text(&self) -> std::sync::MutexGuard<'_, ()> {
        self.text_lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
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
            crate::settings::get_settings(&self.app_handle).recording_cleanup(),
            Utc::now().timestamp(),
        )?;
        if plan.impact().selection != selection {
            return Err(anyhow!("Retention selection changed"));
        }
        let before = crate::settings::get_settings(&self.app_handle);
        let limit_was_lost = match kind {
            RetentionKind::History => before.history_retention_lost,
            RetentionKind::Recording => before.recording_retention_lost,
        };
        // On disk before anything is erased: a setting lost in a crash would
        // leave the old limit and the files already gone.
        crate::settings::update_settings_saved(&self.app_handle, |settings| match kind {
            RetentionKind::History => {
                settings.history_retention = retention;
                settings.history_retention_lost = false;
            }
            RetentionKind::Recording => {
                settings.recording_retention = retention;
                settings.recording_retention_lost = false;
            }
        })
        .map_err(anyhow::Error::msg)?;
        let settings = crate::settings::get_settings(&self.app_handle);
        if limit_was_lost {
            crate::settings::show_settings_notice(&self.app_handle);
        }
        if !settings.history_retention.saves_dictations() {
            crate::last_dictation::LAST.invalidate(None);
        }
        self.apply_plan(&conn, &plan)
    }

    fn clean_up(&self, history: Option<HistoryRetention>) -> Result<CleanupReport> {
        let recording = crate::settings::get_settings(&self.app_handle).recording_cleanup();
        let conn = self.connect()?;
        files::retry_leftovers(&conn, &self.recordings_dir)?;
        if !files::has_leftovers(&conn)? {
            crate::notices::clear(&self.app_handle, NoticeSource::Storage);
        }
        let plan = retention::plan(&conn, history, recording, Utc::now().timestamp())?;
        self.apply_plan(&conn, &plan)
    }

    fn apply_plan(&self, conn: &Connection, plan: &retention::Plan) -> Result<CleanupReport> {
        let _one_at_a_time = self.lock_text();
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
        let recording = crate::settings::get_settings(&self.app_handle).recording_cleanup();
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
            let none = "This entry has no recording";
            return Err(std::io::Error::new(std::io::ErrorKind::NotFound, none).into());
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

    pub async fn set_saved(&self, id: i64, saved: bool) -> Result<()> {
        let _guard = self.lock_retention()?;
        let _one_at_a_time = self.lock_text();
        entries::set_saved(&self.connect()?, id, saved)?;
        debug!("Set saved status for entry {}: {}", id, saved);
        self.announce(HistoryUpdatePayload::Toggled { id, saved });
        Ok(())
    }

    pub async fn get_entry_by_id(&self, id: i64) -> Result<Option<HistoryEntry>> {
        Ok(entries::find(&self.connect()?, id)?.map(|e| self.timed(e)))
    }

    /// `false` when the entry went but its recording could not be erased yet.
    pub async fn delete_entry(&self, id: i64) -> Result<bool> {
        let _guard = self.lock_retention()?;
        let _one_at_a_time = self.lock_text();
        let conn = self.connect()?;
        let file = entries::file_of(&conn, id)?.unwrap_or_default();
        let erased = retention::remove_entry(&conn, &self.recordings_dir, id, &file)?;
        retention::flush_wal(&conn)?;
        debug!("Deleted history entry with id: {}", id);
        crate::last_dictation::LAST.invalidate(Some(id));
        self.announce(HistoryUpdatePayload::Deleted { id });
        Ok(erased)
    }
}

#[cfg(test)]
mod contract_tests;
#[cfg(test)]
mod storage_tests;
