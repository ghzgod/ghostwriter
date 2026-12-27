//! Notices: how Ghostwriter reports a failure that happens in the background.
//! [`raise`] is the one way to do it; see "Error notices" in `AGENTS.md` for
//! how to add one.
//!
//! A dictation notice replaces the overlay, so a failure site calls [`raise`]
//! instead of hiding it. If another session owns the overlay by then, call
//! [`raise_without_overlay`].

use crate::overlay;
use crate::tray;
use crate::tray_i18n::TrayStrings;
use log::warn;
use serde::{Deserialize, Serialize};
use specta::Type;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use tauri::{AppHandle, Manager, State};
use tauri_specta::Event;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum NoticeLevel {
    /// Nothing came out, or Ghostwriter can't do its job.
    Error,
    /// The user got a result, but not the one they set up.
    Warning,
}

/// Each source has one slot in the store. Only dictation notices use the
/// overlay: a file job finishes while the user is doing something else, and
/// `Model` is a switch the user made in Settings or the tray.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum NoticeSource {
    Dictation,
    File,
    Model,
    /// The microphone setup: too quiet, or distorting.
    Microphone,
    /// Recordings that should be gone and are not.
    Storage,
    /// Imported recordings an earlier version stored without encryption.
    Encryption,
    /// A dictation or its recording that could not be stored.
    History,
    Settings,
}

/// The frontend maps each code to its text in `src/lib/notices.ts`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum NoticeCode {
    TranscriptionFailed,
    PasteFailed,
    PasteBlockedElevated,
    NoMicrophone,
    MicrophoneSilent,
    RecordingCutShort,
    MicPermissionDenied,
    RecordingFailed,
    ModelLoadFailed,
    NoModelSelected,
    PostProcessFailed,
    FileTranscriptionFailed,
    FileAudioNotKept,
    FilePostProcessFailed,
    CleanupEngineFailed,
    CleanupFailedNothingTyped,
    CleanupSkippedDownloading,
    MicTooQuiet,
    MicClipping,
    /// The chosen microphone can't be opened, so the one before it is used.
    MicrophoneNotSwitched,
    TextNotSent,
    /// Like `TextNotSent`, about the paste before the one just made.
    EarlierTextNotSent,
    PasteUnconfirmed,
    /// Like `PasteUnconfirmed`, about the paste before the one just made.
    EarlierPasteUnconfirmed,
    ClipboardCopyFailed,
    ClipboardNotRestored,
    PasteBlockedElevatedNotSaved,
    LastDictationUnavailable,
    LastDictationPending,
    TextDiscarded,
    RecordingNotRemoved,
    /// An imported recording from an earlier version is still a plain file.
    RecordingNotEncrypted,
    /// The settings file could not be read, so this run began with defaults.
    SettingsNotLoaded,
    /// Only the limit for recordings was lost: text is saved as before.
    RecordingLimitLost,
    /// The settings file could not be opened, so nothing can be saved to it.
    SettingsNotKept,
    /// The latest changes to the settings could not be written.
    SettingsNotSaved,
    /// The dictation went through, but it or its recording is not in History.
    HistoryNotSaved,
}

impl NoticeCode {
    fn level(self) -> NoticeLevel {
        match self {
            Self::TranscriptionFailed
            | Self::PasteFailed
            | Self::PasteBlockedElevated
            | Self::NoMicrophone
            | Self::MicrophoneSilent
            | Self::MicPermissionDenied
            | Self::RecordingFailed
            | Self::ModelLoadFailed
            | Self::NoModelSelected
            | Self::FileTranscriptionFailed
            | Self::FileAudioNotKept
            | Self::CleanupFailedNothingTyped
            | Self::PasteBlockedElevatedNotSaved
            | Self::LastDictationUnavailable
            | Self::LastDictationPending => NoticeLevel::Error,
            Self::PostProcessFailed
            | Self::FilePostProcessFailed
            | Self::CleanupEngineFailed
            | Self::CleanupSkippedDownloading
            | Self::RecordingCutShort
            | Self::MicTooQuiet
            | Self::MicClipping
            | Self::MicrophoneNotSwitched
            | Self::TextNotSent
            | Self::EarlierTextNotSent
            | Self::PasteUnconfirmed
            | Self::EarlierPasteUnconfirmed
            | Self::SettingsNotLoaded
            | Self::RecordingLimitLost
            | Self::SettingsNotKept
            | Self::SettingsNotSaved
            | Self::HistoryNotSaved
            | Self::ClipboardCopyFailed
            | Self::ClipboardNotRestored
            | Self::TextDiscarded
            | Self::RecordingNotRemoved
            | Self::RecordingNotEncrypted => NoticeLevel::Warning,
        }
    }

    /// The same `errors.*Title` string the frontend shows (see `build.rs`).
    pub fn tray_title(self, strings: &TrayStrings) -> &str {
        match self {
            Self::TranscriptionFailed => &strings.transcription_failed_title,
            Self::PasteFailed => &strings.paste_failed_title,
            Self::PasteBlockedElevated | Self::PasteBlockedElevatedNotSaved => {
                &strings.paste_blocked_elevated_title
            }
            Self::TextNotSent => &strings.text_not_sent_title,
            Self::MicrophoneNotSwitched => &strings.microphone_not_switched_title,
            Self::EarlierTextNotSent => &strings.earlier_text_not_sent_title,
            Self::PasteUnconfirmed => &strings.paste_unconfirmed_title,
            Self::EarlierPasteUnconfirmed => &strings.earlier_paste_unconfirmed_title,
            Self::SettingsNotLoaded | Self::RecordingLimitLost | Self::SettingsNotKept => {
                &strings.settings_not_loaded_title
            }
            Self::SettingsNotSaved => &strings.settings_not_saved_title,
            Self::HistoryNotSaved => &strings.history_not_saved_title,
            Self::ClipboardCopyFailed => &strings.clipboard_copy_failed_title,
            Self::ClipboardNotRestored => &strings.clipboard_not_restored_title,
            Self::LastDictationUnavailable => &strings.last_dictation_unavailable_title,
            Self::LastDictationPending => &strings.last_dictation_pending_title,
            Self::TextDiscarded => &strings.text_discarded_title,
            Self::NoMicrophone => &strings.no_input_device_title,
            Self::MicrophoneSilent => &strings.microphone_silent_title,
            Self::RecordingCutShort => &strings.recording_cut_short_title,
            Self::MicPermissionDenied => &strings.mic_permission_denied_title,
            Self::RecordingFailed => &strings.recording_failed_title,
            Self::ModelLoadFailed => &strings.model_load_failed_title,
            Self::NoModelSelected => &strings.no_model_selected_title,
            Self::PostProcessFailed => &strings.post_process_failed_title,
            Self::FileTranscriptionFailed | Self::FileAudioNotKept => {
                &strings.file_transcription_failed_title
            }
            Self::FilePostProcessFailed => &strings.file_post_process_failed_title,
            Self::CleanupEngineFailed => &strings.cleanup_engine_failed_title,
            Self::CleanupFailedNothingTyped => &strings.cleanup_failed_nothing_typed_title,
            Self::CleanupSkippedDownloading => &strings.cleanup_skipped_downloading_title,
            Self::MicTooQuiet => &strings.mic_too_quiet_title,
            Self::MicClipping => &strings.mic_clipping_title,
            Self::RecordingNotRemoved => &strings.recording_not_removed_title,
            Self::RecordingNotEncrypted => &strings.recording_not_encrypted_title,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct Notice {
    pub code: NoticeCode,
    pub level: NoticeLevel,
    pub source: NoticeSource,
    /// What only Rust knows, such as a model name or a raw error.
    pub detail: Option<String>,
    /// When it happened, in Unix seconds.
    pub at: i64,
    /// The dictation it is about, when it is about one.
    #[serde(skip)]
    pub session: Option<u64>,
    /// Where it stands among everything that can report: a paste's notice
    /// counts from when the paste began, any other from when it was raised.
    #[serde(skip)]
    pub operation: Option<u64>,
}

static OPERATIONS: AtomicU64 = AtomicU64::new(0);

/// Marks the start of something that may report or clear a notice much later,
/// without replacing one that came in between.
pub fn begin_operation() -> u64 {
    OPERATIONS.fetch_add(1, Ordering::SeqCst)
}

impl Notice {
    pub fn new(code: NoticeCode, source: NoticeSource) -> Self {
        Self {
            code,
            level: code.level(),
            source,
            detail: None,
            at: chrono::Utc::now().timestamp(),
            session: None,
            operation: None,
        }
    }

    pub fn for_operation(mut self, operation: Option<u64>) -> Self {
        self.operation = operation;
        self
    }

    pub fn for_session(mut self, session: impl Into<Option<u64>>) -> Self {
        self.session = session.into();
        self
    }

    pub fn with_detail(mut self, detail: impl Into<Option<String>>) -> Self {
        self.detail = detail.into();
        self
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Type, tauri_specta::Event)]
pub struct NoticesChanged {
    /// Every active notice, newest first.
    pub notices: Vec<Notice>,
    /// `None` when a notice was cleared.
    pub raised: Option<Notice>,
}

/// The active notices, newest first.
#[derive(Default)]
pub struct NoticeStore(Mutex<Vec<Notice>>);

impl NoticeStore {
    fn lock(&self) -> MutexGuard<'_, Vec<Notice>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn later<T: PartialOrd>(shown: Option<T>, other: Option<T>) -> bool {
    matches!((shown, other), (Some(shown), Some(other)) if shown > other)
}

/// Returns `false`, changing nothing, if the source already shows the notice of
/// a later dictation or operation.
fn insert(active: &mut Vec<Notice>, notice: Notice) -> bool {
    let stale = active.iter().any(|shown| {
        shown.source == notice.source
            && (later(shown.session, notice.session) || later(shown.operation, notice.operation))
    });
    if stale {
        return false;
    }
    remove(active, notice.source, None);
    active.insert(0, notice);
    true
}

/// Removes the source's notice, if it has `code` when one is given. Returns
/// whether one was removed.
fn remove(active: &mut Vec<Notice>, source: NoticeSource, code: Option<NoticeCode>) -> bool {
    let before = active.len();
    active.retain(|notice| notice.source != source || code.is_some_and(|code| notice.code != code));
    active.len() != before
}

/// The notice the tray shows: the newest at the highest level.
fn headline(active: &[Notice]) -> Option<&Notice> {
    active
        .iter()
        .find(|notice| notice.level == NoticeLevel::Error)
        .or(active.first())
}

/// Sent under the store's lock, so the last event always matches the store.
fn publish(app: &AppHandle, active: &[Notice], raised: Option<Notice>) {
    let event = NoticesChanged {
        notices: active.to_vec(),
        raised,
    };
    if let Err(e) = event.emit(app) {
        warn!("Failed to emit notices-changed: {e}");
    }
}

/// Replaces the source's previous notice. A dictation notice also replaces the
/// overlay. `false` when a later notice stays instead.
pub fn raise(app: &AppHandle, mut notice: Notice) -> bool {
    if notice.source == NoticeSource::Dictation {
        // Only the latest dictation takes the overlay.
        notice.session = notice.session.or_else(|| Some(overlay::current_session()));
    }
    let stored = store(app, &mut notice);
    if stored && notice.source == NoticeSource::Dictation {
        overlay::show_overlay_notice(app, &notice);
    }
    stored
}

/// [`raise`] for a failure that isn't the session on the overlay, such as a
/// late paste from an earlier one.
pub fn raise_without_overlay(app: &AppHandle, mut notice: Notice) {
    store(app, &mut notice);
}

/// `false` when a later notice stays instead.
fn store(app: &AppHandle, notice: &mut Notice) -> bool {
    crate::bug_report::note_raised(notice);
    {
        let store = app.state::<NoticeStore>();
        let mut active = store.lock();
        notice.operation.get_or_insert_with(begin_operation);
        if !insert(&mut active, notice.clone()) {
            return false;
        }
        publish(app, &active, Some(notice.clone()));
    }
    tray::refresh_tray_icon(app);
    true
}

/// Call when `source` next succeeds, before raising anything about that run.
pub fn clear(app: &AppHandle, source: NoticeSource) {
    clear_matching(app, source, None);
}

/// Clears the source's notice, but only if it has `code` when one is given.
pub fn clear_matching(app: &AppHandle, source: NoticeSource, code: Option<NoticeCode>) {
    clear_where(app, |active| remove(active, source, code));
}

/// [`clear`] for `operation`: a notice raised since it began stays, its own
/// too. Returns whether none stayed.
pub fn clear_before(app: &AppHandle, source: NoticeSource, operation: u64) -> bool {
    let mut stayed = false;
    clear_where(app, |active| {
        let removed = remove_before(active, source, operation);
        stayed = active.iter().any(|shown| shown.source == source);
        removed
    });
    !stayed
}

fn remove_before(active: &mut Vec<Notice>, source: NoticeSource, operation: u64) -> bool {
    let newer = active
        .iter()
        .any(|shown| shown.source == source && shown.operation >= Some(operation));
    !newer && remove(active, source, None)
}

fn clear_where(app: &AppHandle, clear: impl FnOnce(&mut Vec<Notice>) -> bool) {
    let cleared = {
        let store = app.state::<NoticeStore>();
        let mut active = store.lock();
        let cleared = clear(&mut active);
        if cleared {
            publish(app, &active, None);
        }
        cleared
    };
    if cleared {
        tray::refresh_tray_icon(app);
    }
}

pub fn tray_headline(app: &AppHandle) -> Option<Notice> {
    let store = app.state::<NoticeStore>();
    let active = store.lock();
    headline(&active).cloned()
}

#[tauri::command]
#[specta::specta]
pub fn get_active_notices(store: State<'_, NoticeStore>) -> Vec<Notice> {
    store.lock().clone()
}

/// The user is done with a notice. Matching the code leaves alone a newer
/// notice that replaced it after the user's view was drawn.
#[tauri::command]
#[specta::specta]
pub fn dismiss_notice(app: AppHandle, source: NoticeSource, code: NoticeCode) {
    clear_matching(&app, source, Some(code));
}

/// Hides the overlay notice; it stays active in the tray and footer.
#[tauri::command]
#[specta::specta]
pub fn dismiss_overlay_notice(app: AppHandle) {
    overlay::dismiss_overlay_notice(&app);
}

#[cfg(test)]
mod tests {
    use super::*;

    // One fixed time, so equal notices compare equal across a second's edge.
    fn notice(code: NoticeCode, source: NoticeSource) -> Notice {
        Notice {
            at: 0,
            ..Notice::new(code, source)
        }
    }

    fn dictation(code: NoticeCode) -> Notice {
        notice(code, NoticeSource::Dictation)
    }

    fn file(code: NoticeCode) -> Notice {
        notice(code, NoticeSource::File)
    }

    #[test]
    fn each_source_keeps_only_its_newest_notice_newest_first() {
        let mut active = Vec::new();
        insert(&mut active, dictation(NoticeCode::PasteFailed));
        insert(&mut active, file(NoticeCode::FileTranscriptionFailed));
        insert(&mut active, dictation(NoticeCode::PostProcessFailed));

        assert_eq!(
            active,
            vec![
                dictation(NoticeCode::PostProcessFailed),
                file(NoticeCode::FileTranscriptionFailed),
            ]
        );
    }

    #[test]
    fn an_older_dictation_never_replaces_a_newer_ones_notice() {
        let mut active = Vec::new();
        let newer = dictation(NoticeCode::TranscriptionFailed).for_session(2);
        assert!(insert(&mut active, newer.clone()));
        let older = dictation(NoticeCode::PasteUnconfirmed).for_session(1);
        assert!(!insert(&mut active, older));
        assert_eq!(active, vec![newer]);

        let same = dictation(NoticeCode::PasteFailed).for_session(2);
        assert!(insert(&mut active, same.clone()));
        assert_eq!(active, vec![same]);
        // One that is about no dictation is what just happened.
        assert!(insert(&mut active, dictation(NoticeCode::PasteFailed)));
    }

    #[test]
    fn a_replay_never_touches_what_happened_after_it_began() {
        let (replay, later) = (Some(4), Some(5));
        let newer = dictation(NoticeCode::NoModelSelected).for_operation(later);
        let mut active = vec![newer.clone()];
        let late = dictation(NoticeCode::PasteUnconfirmed).for_operation(replay);
        assert!(!insert(&mut active, late.clone()));
        assert!(!remove_before(&mut active, NoticeSource::Dictation, 4));
        assert_eq!(active, vec![newer]);

        let mut active = vec![dictation(NoticeCode::PasteFailed).for_operation(Some(3))];
        assert!(insert(&mut active, late));
        // What the paste itself raised while it ran is still true at its end.
        assert!(!remove_before(&mut active, NoticeSource::Dictation, 4));
        assert!(remove_before(&mut active, NoticeSource::Dictation, 6));
    }

    #[test]
    fn a_notice_carries_the_time_it_happened() {
        let before = chrono::Utc::now().timestamp();
        let at = Notice::new(NoticeCode::PostProcessFailed, NoticeSource::Dictation).at;
        assert!((before..=chrono::Utc::now().timestamp()).contains(&at));
    }

    #[test]
    fn no_model_selected_is_an_error() {
        assert_eq!(NoticeCode::NoModelSelected.level(), NoticeLevel::Error);
    }

    #[test]
    fn clearing_removes_only_that_source() {
        let mut active = vec![file(NoticeCode::FileTranscriptionFailed)];

        assert!(!remove(&mut active, NoticeSource::Dictation, None));
        assert!(remove(&mut active, NoticeSource::File, None));
        assert!(active.is_empty());
    }

    #[test]
    fn dismissing_spares_a_newer_notice_from_the_same_source() {
        let mut active = vec![dictation(NoticeCode::PasteFailed)];

        let stale = Some(NoticeCode::PostProcessFailed);
        assert!(!remove(&mut active, NoticeSource::Dictation, stale));
        assert_eq!(active, vec![dictation(NoticeCode::PasteFailed)]);

        let shown = Some(NoticeCode::PasteFailed);
        assert!(remove(&mut active, NoticeSource::Dictation, shown));
        assert!(active.is_empty());
    }

    #[test]
    fn headline_prefers_an_older_error_to_a_newer_warning() {
        let mut active = Vec::new();
        assert_eq!(headline(&active), None);

        insert(&mut active, file(NoticeCode::FileTranscriptionFailed));
        insert(&mut active, dictation(NoticeCode::PostProcessFailed));
        assert_eq!(
            headline(&active),
            Some(&file(NoticeCode::FileTranscriptionFailed))
        );
    }
}
