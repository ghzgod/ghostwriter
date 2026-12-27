use crate::audio_feedback::{play_feedback_sound, play_feedback_sound_blocking, SoundType};
use crate::audio_toolkit::strip_fragment_period;
use crate::audio_toolkit::VadPolicy;
use crate::cleanup::{self, CleanupManager};
use crate::managers::audio::{recording_notice_code, AudioRecordingManager};
use crate::managers::history::place;
use crate::managers::history::{HistoryManager, HistoryOutcome};
use crate::managers::model::ModelManager;
use crate::managers::transcription::policy::{live_decode, LiveDecode, ModelTraits};
use crate::managers::transcription::StreamWorkKind;
use crate::managers::transcription::{Transcription, TranscriptionManager};
use crate::notices::{self, Notice, NoticeCode, NoticeSource};
use crate::settings::{get_settings, AppSettings, CleanupFallback, OverlayStyle};
use crate::shortcut;
use crate::tray::{last_transcript_text, set_tray_state, TrayIconState};
use crate::utils::{
    self, show_processing_overlay, show_recording_overlay, show_transcribing_overlay,
};
use crate::TranscriptionCoordinator;
use log::{debug, error, info, warn};
use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};
use specta::Type;
use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::task::Poll;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};
use tauri_specta::Event;

/// How a dictation ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum TranscriptionOutcome {
    /// The text was typed.
    Typed,
    /// Nothing was heard, so nothing was typed.
    Empty,
    /// The microphone sent only digital silence (e.g. muted).
    Silent,
    /// Transcribing or pasting failed.
    Failed,
    /// Nothing was entered; the text was copied to the clipboard.
    Copied,
    /// Nothing was entered or copied; the text is in History only.
    Saved,
    /// The text went nowhere.
    Discarded,
    /// A paste chord went out. Delivery is still unconfirmed.
    Dispatched,
}

/// Emitted when a dictation finishes (not on cancel); onboarding uses it to measure speed.
#[derive(Clone, Debug, Serialize, Deserialize, Type, tauri_specta::Event)]
pub struct TranscriptionCompleteEvent {
    pub outcome: TranscriptionOutcome,
    pub audio_seconds: f64,
    pub wait_seconds: f64,
}

fn emit_transcription_complete(
    app: &AppHandle,
    outcome: TranscriptionOutcome,
    sample_count: usize,
    stop_time: Instant,
) {
    let event = TranscriptionCompleteEvent {
        outcome,
        audio_seconds: sample_count as f64
            / crate::audio_toolkit::constants::WHISPER_SAMPLE_RATE as f64,
        wait_seconds: stop_time.elapsed().as_secs_f64(),
    };
    if let Err(e) = event.emit(app) {
        warn!("Failed to emit transcription complete: {e}");
    }
}

/// Nothing to type: `Silent` if the microphone sent only zeros, else `Empty`.
fn empty_outcome(input_silent: bool) -> TranscriptionOutcome {
    if input_silent {
        TranscriptionOutcome::Silent
    } else {
        TranscriptionOutcome::Empty
    }
}

fn cut_short_notice() -> Notice {
    Notice::new(NoticeCode::RecordingCutShort, NoticeSource::Dictation)
}

/// A dictation with sound but never speech is dropped like a cancel, when the
/// setting asks for that. Digital silence is left to the normal stop, which
/// says so.
fn discard_as_nothing_heard(enabled: bool, binding_id: &str, only_noise: bool) -> bool {
    enabled && only_noise && crate::transcription_coordinator::is_transcribe_binding(binding_id)
}

/// Ends such a dictation. Not through the shared cancel: that would also clear
/// a key press waiting for this dictation to finish.
fn end_nothing_heard(app: &AppHandle, tm: &TranscriptionManager, session: u64) {
    log::info!("Cancelling the dictation: stopped before any speech was heard");
    tm.cancel_stream();
    crate::decision_trace::abandon(app, "no speech heard");
    if utils::owns_session(session) {
        crate::overlay::show_cancelling_overlay(app);
        set_tray_state(app, TrayIconState::Idle);
    }
    tm.maybe_unload_immediately("cancellation");
    crate::transcription_coordinator::emit_recording_phase(
        app,
        crate::transcription_coordinator::RecordingPhase::Cancelled,
    );
}

/// Ends a dictation that has nothing to type. A microphone that sent only
/// digital silence (muted, or the wrong default device) gets a notice, so it
/// doesn't look like the model missed the speech.
fn finish_without_text(
    app: &AppHandle,
    session: u64,
    input_silent: bool,
    cut_short: bool,
    sample_count: usize,
    stop_time: Instant,
) {
    if cut_short {
        raise_dictation_failure(app, session, cut_short_notice());
    } else if input_silent {
        warn!("The microphone sent only digital silence; nothing was transcribed");
        raise_dictation_failure(
            app,
            session,
            Notice::new(NoticeCode::MicrophoneSilent, NoticeSource::Dictation),
        );
    } else {
        utils::hide_recording_overlay_for(app, session, "nothing to type");
    }
    if utils::owns_session(session) {
        set_tray_state(app, TrayIconState::Idle);
    }
    emit_transcription_complete(app, empty_outcome(input_silent), sample_count, stop_time);
}

const CANCELLATION_POLL_INTERVAL: Duration = Duration::from_millis(25);

/// Ends the overlay and tray of the dictation `session`, unless a newer one has
/// taken them over: the tail of a cancelled or late dictation must never hide
/// the overlay of the recording that replaced it.
fn end_dictation_ui(app: &AppHandle, session: u64, reason: &'static str) {
    if utils::hide_recording_overlay_for(app, session, reason) {
        set_tray_state(app, TrayIconState::Idle);
    }
}

/// Ends a dictation that was cancelled: its trace is written with the reason,
/// then the overlay is hidden.
fn end_cancelled_dictation(app: &AppHandle, session: u64, reason: &'static str) {
    crate::decision_trace::abandon(app, reason);
    end_dictation_ui(app, session, reason);
}

/// Reports a failure of the dictation `session`: on the overlay while it owns
/// it, otherwise only in the tray and footer.
fn raise_dictation_failure(app: &AppHandle, session: u64, notice: Notice) {
    let notice = notice.for_session(session);
    if utils::owns_session(session) {
        notices::raise(app, notice);
    } else {
        notices::raise_without_overlay(app, notice);
    }
}

/// Raises the failure notice of dictation `session`, keeps its recording as a
/// history entry through `save` (when history keeps one), frees the tray and
/// tells the page the dictation failed.
async fn finish_failed_dictation(
    app: &AppHandle,
    session: u64,
    notice: Notice,
    audio_check: impl Future<Output = Option<crate::recordings::StoredAudio>>,
    save: impl FnOnce(crate::recordings::StoredAudio),
    sample_count: usize,
    stop_time: Instant,
) {
    raise_dictation_failure(app, session, notice);
    if let Some(audio) = audio_check.await {
        save(audio);
    }
    set_tray_state(app, TrayIconState::Idle);
    emit_transcription_complete(app, TranscriptionOutcome::Failed, sample_count, stop_time);
}

/// What the paste thread needs to type one dictation and close it out.
struct PasteJob {
    final_text: String,
    /// Shown after a successful paste (cleanup failed or was skipped).
    cleanup_notice: Option<Notice>,
    trace: LatencyTrace,
    session: u64,
    cancel_generation: u64,
    /// History confirms the row exists before we offer recovery from it.
    saved: Option<std::sync::mpsc::Receiver<()>>,
    /// The live overlay has shown the words.
    shown_live: bool,
    /// The recording ended early, so the send key is never pressed.
    cut_short: bool,
    sample_count: usize,
    stop_time: Instant,
}

/// The latest session whose live words the overlay reported as on screen.
static PREVIEWED_SESSION: AtomicU64 = AtomicU64::new(0);

/// The overlay shows live words of `session`. Text it was only sent does not
/// count: it can arrive before the overlay is up or after it has folded away.
#[tauri::command]
#[specta::specta]
pub fn live_words_shown(session: u64) {
    PREVIEWED_SESSION.fetch_max(session, Ordering::Relaxed);
}

/// What became of the History entry of a dictation whose text relies on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HistoryKept {
    /// History is off, or the outcome does not depend on it.
    NotAsked,
    Saved,
    Failed,
}

/// What a paste that returned `outcome` reports, and the notice it raises
/// beyond the cleanup one. The flag says whether an earlier dictation notice
/// may be cleared.
fn paste_report(
    outcome: utils::PasteOutcome,
    history: HistoryKept,
    shown_live: bool,
) -> (TranscriptionOutcome, Option<NoticeCode>, bool) {
    use utils::{ClipboardCopy, PasteOutcome};
    let keeps_text = history == HistoryKept::Saved;
    match outcome {
        PasteOutcome::Entered {
            copy_failed,
            clipboard_lost,
            not_sent,
            previous_unsent,
            previous_unconfirmed,
        } => {
            // A failed copy leads: it warns against pasting a second time.
            let code = if copy_failed {
                Some(NoticeCode::ClipboardCopyFailed)
            } else if clipboard_lost {
                Some(NoticeCode::ClipboardNotRestored)
            } else if previous_unconfirmed {
                Some(NoticeCode::EarlierPasteUnconfirmed)
            } else if not_sent {
                Some(NoticeCode::TextNotSent)
            } else {
                previous_unsent.then_some(NoticeCode::EarlierTextNotSent)
            };
            (TranscriptionOutcome::Typed, code, true)
        }
        PasteOutcome::Dispatched {
            previous_unsent,
            previous_unconfirmed,
        } => {
            let code = if previous_unconfirmed {
                Some(NoticeCode::EarlierPasteUnconfirmed)
            } else {
                previous_unsent.then_some(NoticeCode::EarlierTextNotSent)
            };
            (TranscriptionOutcome::Dispatched, code, true)
        }
        // The caller ends a cancelled dictation without a report.
        PasteOutcome::Cancelled => (TranscriptionOutcome::Failed, None, false),
        PasteOutcome::Blocked => {
            let code = if keeps_text {
                NoticeCode::PasteBlockedElevated
            } else {
                NoticeCode::PasteBlockedElevatedNotSaved
            };
            (TranscriptionOutcome::Failed, Some(code), false)
        }
        PasteOutcome::KeyFailed => (
            TranscriptionOutcome::Failed,
            Some(NoticeCode::PasteFailed),
            false,
        ),
        PasteOutcome::NothingEntered(ClipboardCopy::Done) => {
            (TranscriptionOutcome::Copied, None, true)
        }
        PasteOutcome::NothingEntered(copy) => {
            let failed = (copy == ClipboardCopy::Failed).then_some(NoticeCode::ClipboardCopyFailed);
            if keeps_text {
                (TranscriptionOutcome::Saved, failed, failed.is_none())
            } else if shown_live && history != HistoryKept::Failed {
                (TranscriptionOutcome::Discarded, failed, failed.is_none())
            } else {
                (
                    TranscriptionOutcome::Discarded,
                    Some(NoticeCode::TextDiscarded),
                    false,
                )
            }
        }
    }
}

/// Types `job.final_text` from a thread of its own. Off the main thread:
/// paste sleeps between steps, and a paste into Ghostwriter's own windows
/// needs the main thread free.
fn paste_on_thread(ah: &AppHandle, rm: &Arc<AudioRecordingManager>, job: PasteJob) {
    let PasteJob {
        final_text,
        cleanup_notice,
        mut trace,
        session,
        cancel_generation,
        saved,
        shown_live,
        cut_short,
        sample_count,
        stop_time,
    } = job;
    let ah_clone = ah.clone();
    let paste_time = Instant::now();
    let rm_for_paste = Arc::clone(rm);
    let working = crate::restart_hold::work();
    std::thread::Builder::new()
        .name("paste".into())
        .spawn(move || {
            let _working = working;
            let operation = notices::begin_operation();
            crate::helpers::priority::raise_current_thread();
            if rm_for_paste.was_cancelled_since(cancel_generation) {
                debug!("Transcription operation cancelled before paste");
                end_dictation_ui(&ah_clone, session, "cancelled before paste thread");
                return;
            }

            // A new session may have taken over the UI while this paste ran.
            let owns_ui = || utils::owns_session(session);
            // The keyboard goes back to the app being typed into before Cmd+V
            // is sent (a click on the live text made the overlay key).
            crate::unsure::restore_front_before_paste();
            utils::release_keyboard(&ah_clone);
            let dictation = utils::DictationPaste {
                session,
                operation,
                cancel_generation,
                allow_send: !cut_short,
            };
            let (outcome, notice) = match utils::paste(
                final_text,
                ah_clone.clone(),
                utils::PasteFor::Dictation(dictation),
            ) {
                Ok(utils::PasteOutcome::Cancelled) => {
                    end_cancelled_dictation(&ah_clone, session, "cancelled during paste");
                    return;
                }
                Ok(pasted) => {
                    // Never delay typing for storage. Only a blocked paste or a
                    // history-only result depends on the concurrent save.
                    let needs_history = matches!(
                        pasted,
                        utils::PasteOutcome::Blocked
                            | utils::PasteOutcome::NothingEntered(
                                utils::ClipboardCopy::Failed | utils::ClipboardCopy::NotAsked
                            )
                    );
                    let history = match saved.filter(|_| needs_history) {
                        None => HistoryKept::NotAsked,
                        Some(done) if done.recv().is_ok() => HistoryKept::Saved,
                        // A cancel also ends the wait, with nothing saved.
                        Some(_) if rm_for_paste.was_cancelled_since(cancel_generation) => {
                            end_cancelled_dictation(&ah_clone, session, "cancelled after paste");
                            return;
                        }
                        Some(_) => HistoryKept::Failed,
                    };
                    let (outcome, code, succeeded) = paste_report(pasted, history, shown_live);
                    if matches!(
                        outcome,
                        TranscriptionOutcome::Typed | TranscriptionOutcome::Dispatched
                    ) {
                        trace.mark_pasted(Instant::now());
                        log::info!("{}", trace.line(Instant::now()));
                        debug!("Text output {outcome:?} in {:?}", paste_time.elapsed());
                    }
                    // Leave the notice of anything newer alone, and one this
                    // paste already raised: it says more than the one below.
                    let told = succeeded
                        && owns_ui()
                        && !notices::clear_before(&ah_clone, NoticeSource::Dictation, operation);
                    let notice = code
                        .map(|code| Notice::new(code, NoticeSource::Dictation))
                        .or(cleanup_notice.filter(|_| succeeded && !told));
                    (outcome, notice)
                }
                Err(e) => {
                    error!("Failed to paste transcription: {}", e);
                    (
                        TranscriptionOutcome::Failed,
                        Some(Notice::new(
                            NoticeCode::PasteFailed,
                            NoticeSource::Dictation,
                        )),
                    )
                }
            };
            let notice =
                notice.map(|notice| notice.for_session(session).for_operation(Some(operation)));
            match (owns_ui(), notice) {
                (true, Some(notice)) => {
                    // With no notice to take the overlay, it still has to go.
                    if !notices::raise(&ah_clone, notice) {
                        utils::hide_recording_overlay_for(
                            &ah_clone,
                            session,
                            "a later notice stays",
                        );
                    }
                }
                (true, None) => {
                    utils::hide_recording_overlay_for(&ah_clone, session, "paste finished");
                }
                (false, Some(notice)) => notices::raise_without_overlay(&ah_clone, notice),
                (false, None) => {}
            }
            if owns_ui() {
                set_tray_state(&ah_clone, TrayIconState::Idle);
            }
            emit_transcription_complete(&ah_clone, outcome, sample_count, stop_time);
        })
        .map(|_| ())
        .unwrap_or_else(|e| {
            error!("Failed to start the paste thread: {:?}", e);
            end_dictation_ui(ah, session, "paste thread failed to start");
            emit_transcription_complete(ah, TranscriptionOutcome::Failed, sample_count, stop_time);
        });
}

/// How often the silence watcher looks at the recording.
const SILENCE_TICK: Duration = Duration::from_millis(250);

/// Whether a dictation that has heard nothing for `elapsed` is dismissed:
/// only while it is still the recording in progress.
fn should_dismiss(
    elapsed: Duration,
    timeout: Duration,
    heard_speech: bool,
    same_session_recording: bool,
) -> bool {
    same_session_recording && !heard_speech && elapsed >= timeout
}

/// Cancels the dictation of `session` if `timeout` passes with no speech. Ends
/// quietly once speech is heard, or the recording stops, is cancelled, or is
/// replaced (`generation` is the recording's readiness ticket, bumped by all
/// three).
fn watch_for_silence(
    app: AppHandle,
    rm: Arc<AudioRecordingManager>,
    session: u64,
    generation: u64,
    timeout: Duration,
) {
    std::thread::spawn(move || {
        let started = Instant::now();
        loop {
            std::thread::sleep(SILENCE_TICK);
            let same_session_recording =
                rm.is_recording_readiness_current(generation) && utils::owns_session(session);
            if !same_session_recording || rm.heard_speech() {
                return;
            }
            if should_dismiss(started.elapsed(), timeout, false, same_session_recording) {
                break;
            }
        }
        // Another recording only starts on the coordinator, so this one can't
        // be replaced between the check and the cancel there.
        let handle = app.clone();
        app.state::<TranscriptionCoordinator>().run(move || {
            let app = handle;
            let still_silent = rm.is_recording_readiness_current(generation)
                && utils::owns_session(session)
                && !rm.heard_speech();
            let why = format!("no speech for {}s", timeout.as_secs());
            if still_silent && utils::cancel_nothing_heard(&app, &why) {
                // The microphone failed, so there may have been speech.
                raise_dictation_failure(&app, session, cut_short_notice());
            }
        });
    });
}

/// Backstop: releases the Esc cancel shortcut when a dictation's pipeline ends
/// (pasted, failed, empty or cancelled), unless a newer dictation owns it by
/// then. `stop` already released it as recording ended.
struct CancelShortcutGuard(AppHandle, u64);
impl Drop for CancelShortcutGuard {
    fn drop(&mut self) {
        shortcut::unregister_cancel_shortcut_for(&self.0, self.1);
        shortcut::release_ghost_bar_arrows_for(&self.0, self.1);
    }
}

/// Drop guard that finishes the transcription pipeline, including immediate
/// model unloading on early exits.
struct FinishGuard(AppHandle, Arc<TranscriptionManager>);
impl Drop for FinishGuard {
    fn drop(&mut self) {
        self.1.maybe_unload_immediately("transcription session");
        if let Some(c) = self.0.try_state::<TranscriptionCoordinator>() {
            c.notify_processing_finished();
        }
        // The pipeline just freed its large transient buffers (captured PCM,
        // WAV copy, engine scratch); hand the cached pages back to the OS so
        // they don't sit in malloc arenas until they get swapped out.
        crate::memory::trim_freed_memory();
    }
}

// Shortcut Action Trait
pub trait ShortcutAction: Send + Sync {
    fn start(&self, app: &AppHandle, binding_id: &str, shortcut_str: &str);
    fn stop(&self, app: &AppHandle, binding_id: &str, shortcut_str: &str);
}

// Transcribe Action
struct TranscribeAction;

impl TranscribeAction {
    /// Whether this dictation is cleaned. Read when recording stops, so the
    /// setting can change mid-take.
    fn cleans(&self, settings: &AppSettings) -> bool {
        settings.post_process_enabled
    }
}

/// Returns `true` when a transcription has no meaningful content to
/// post-process (empty or whitespace-only). Used to skip the post-processing
/// Ghost Edit call when nothing was actually transcribed, which would otherwise make
/// the model reply with an error message such as "you need to provide the
/// transcription".
fn is_blank_transcription(transcription: &str) -> bool {
    transcription.trim().is_empty()
}

/// One word ("continue", "yes") gives Proofreading nothing to fix, so it is
/// pasted as heard. Chinese, Japanese and Thai write a whole sentence without
/// spaces, so a run in one of them is still proofread.
fn is_single_word(transcription: &str) -> bool {
    let mut words = transcription.split_whitespace();
    words.next().is_some()
        && words.next().is_none()
        && !transcription
            .chars()
            .any(crate::audio_toolkit::chunking::is_unspaced)
}

/// Whether finished text goes on to Proofreading: `asked` for when it was
/// dictated (never for a file), `enabled` still, and more than one word.
pub(crate) fn proofreads_again(asked: bool, enabled: bool, text: &str) -> bool {
    asked && enabled && !is_single_word(text)
}

/// Whether a dictation is too short to proofread: one word, or a few when it
/// started in a low power `tier`.
pub(crate) fn skips_proofreading(text: &str, tier: crate::helpers::saver::Tier) -> bool {
    is_single_word(text) || crate::helpers::saver::skip_ai_cleanup(tier, text)
}

fn non_blank_post_processed_text(text: String) -> Option<String> {
    if is_blank_transcription(&text) {
        warn!(
            "Post-processing returned an empty response. Falling back to original transcription."
        );
        None
    } else {
        Some(text)
    }
}

/// Runs `operation` until it is done or `is_cancelled`. That is asked every time
/// the operation is about to go on, not only at intervals: whatever it was
/// waiting for can lead it to send the text once more.
pub(crate) async fn complete_unless_cancelled<F, C>(
    operation: F,
    is_cancelled: C,
) -> Option<F::Output>
where
    F: Future,
    C: Fn() -> bool,
{
    tokio::pin!(operation);
    let mut wake = tokio::time::interval(CANCELLATION_POLL_INTERVAL);
    std::future::poll_fn(|cx| {
        if is_cancelled() {
            return Poll::Ready(None);
        }
        if let Poll::Ready(result) = operation.as_mut().poll(cx) {
            return Poll::Ready(Some(result));
        }
        // Past the ticks already due, so the next one wakes this again.
        while wake.poll_tick(cx).is_ready() {}
        Poll::Pending
    })
    .await
}

fn should_use_streaming_overlay(style: OverlayStyle, is_streaming: bool) -> bool {
    style == OverlayStyle::Live && is_streaming
}

/// What became of a transcription's post-processing.
#[derive(Debug, PartialEq, Eq)]
enum PostProcessOutcome {
    /// There was no speech to process.
    Skipped,
    Done(String),
    /// The user asked for it, but it couldn't run or produced nothing.
    Failed,
    /// The built-in cleanup has no engine or model downloaded (a download is
    /// running, or cleanup was forced on), so it never ran.
    NotInstalled,
}

async fn post_process_transcription(
    settings: &AppSettings,
    builtin: Option<&Arc<CleanupManager>>,
    transcription: &str,
) -> PostProcessOutcome {
    if is_blank_transcription(transcription) {
        debug!("Cleanup skipped because the transcription is empty");
        return PostProcessOutcome::Skipped;
    }
    if is_single_word(transcription) {
        debug!("Cleanup skipped for a one-word transcription");
        return PostProcessOutcome::Skipped;
    }
    if settings.cleanup_runs_on == crate::settings::CleanupRunsOn::BuiltIn
        && builtin.is_some_and(|manager| manager.builtin_not_installed(settings))
    {
        warn!("Cleanup skipped: the cleanup engine or model is not downloaded");
        return PostProcessOutcome::NotInstalled;
    }
    match cleanup::run_cleanup(settings, builtin, transcription).await {
        // A reply that's blank once cleaned is no better than none.
        Ok(text) => non_blank_post_processed_text(text)
            .map_or(PostProcessOutcome::Failed, PostProcessOutcome::Done),
        Err(e) => {
            error!(
                "Cleanup failed: {}",
                crate::llm_client::without_server_reply(&e)
            );
            PostProcessOutcome::Failed
        }
    }
}

/// The texts a history entry stores. A text the user edited in the overlay
/// replaces the one the entry shows: the cleaned text when there is one, the
/// transcript otherwise. That one loses the period a fragment is typed
/// without, so a copy is what was typed.
fn history_texts(
    transcription: String,
    post_processed: Option<String>,
    edited: Option<String>,
) -> (String, Option<String>) {
    match (edited, post_processed) {
        (Some(edited), Some(_)) => (transcription, Some(edited)),
        // Every word deleted: what was said stays as the original.
        (Some(edited), None) if edited.is_empty() => (transcription, Some(edited)),
        (Some(edited), None) => (edited, None),
        (None, Some(cleaned)) => (transcription, Some(strip_fragment_period(&cleaned))),
        (None, None) => (strip_fragment_period(&transcription), None),
    }
}

pub(crate) struct ProcessedTranscription {
    pub final_text: String,
    pub post_processed_text: Option<String>,
    pub post_process_prompt: Option<String>,
    /// Cleanup failed and `final_text` is the bare transcript.
    pub post_process_failed: bool,
    /// Cleanup failed and the user chose to type nothing; `final_text` is empty.
    pub nothing_typed: bool,
    /// Cleanup was skipped because its model is still downloading: the percent done.
    pub skipped_while_downloading: Option<u32>,
}

/// Runs cleanup within `limit` (engine load time counts) and applies the
/// user's fallback when it fails or runs out of time.
pub(crate) async fn resolve_cleanup(
    settings: &AppSettings,
    builtin: Option<&Arc<CleanupManager>>,
    transcription: &str,
    post_process: bool,
    limit: Duration,
) -> ProcessedTranscription {
    let mut processed = ProcessedTranscription {
        final_text: transcription.to_string(),
        post_processed_text: None,
        post_process_prompt: None,
        post_process_failed: false,
        nothing_typed: false,
        skipped_while_downloading: None,
    };
    if !post_process {
        return processed;
    }
    let outcome = match tokio::time::timeout(
        limit,
        post_process_transcription(settings, builtin, transcription),
    )
    .await
    {
        Ok(outcome) => outcome,
        Err(_) => {
            warn!("Cleanup ran out of time after {limit:?} (effective limit)");
            cleanup::ran_out_of_time(settings, builtin);
            PostProcessOutcome::Failed
        }
    };
    match outcome {
        PostProcessOutcome::Skipped => {}
        PostProcessOutcome::Done(text) => {
            processed.post_processed_text = Some(text.clone());
            processed.final_text = text;
            match settings.cleanup_runs_on {
                crate::settings::CleanupRunsOn::OwnServer => {
                    processed.post_process_prompt =
                        Some(settings.effective_cleanup_prompt().to_string());
                }
                crate::settings::CleanupRunsOn::Provider => {
                    processed.post_process_prompt = settings
                        .selected_post_process_prompt()
                        .map(|p| p.prompt.clone());
                }
                crate::settings::CleanupRunsOn::BuiltIn => {}
            }
        }
        // Nothing was tried, so the fallback for a failed run doesn't apply:
        // the text is typed as heard. A download that is running is said so.
        PostProcessOutcome::NotInstalled => {
            processed.skipped_while_downloading = builtin.and_then(|m| m.download_percent());
        }
        PostProcessOutcome::Failed => match settings.cleanup_fallback {
            CleanupFallback::TypeUncleaned => processed.post_process_failed = true,
            CleanupFallback::TypeNothing => {
                processed.final_text = String::new();
                processed.nothing_typed = true;
            }
        },
    }
    processed
}

/// The notice for a dictation or file whose cleanup didn't happen.
pub(crate) fn cleanup_notice_code(
    processed: &ProcessedTranscription,
    file: bool,
) -> Option<NoticeCode> {
    // Typing nothing is about dictations: a file keeps its transcript as heard.
    if processed.post_process_failed || (file && processed.nothing_typed) {
        Some(if file {
            NoticeCode::FilePostProcessFailed
        } else {
            NoticeCode::PostProcessFailed
        })
    } else {
        None
    }
}

/// The notice for cleanup that was skipped while its model downloads. It is a
/// warning: the text was kept as heard. Not a cleanup failure.
pub(crate) fn cleanup_skipped_notice(
    processed: &ProcessedTranscription,
    source: NoticeSource,
) -> Option<Notice> {
    processed.skipped_while_downloading.map(|percent| {
        Notice::new(NoticeCode::CleanupSkippedDownloading, source).with_detail(percent.to_string())
    })
}

/// The notice for a file or a retry whose cleanup didn't happen.
pub(crate) fn file_cleanup_notice(processed: &ProcessedTranscription) -> Option<Notice> {
    cleanup_notice_code(processed, true)
        .map(|code| Notice::new(code, NoticeSource::File))
        .or_else(|| cleanup_skipped_notice(processed, NoticeSource::File))
}

/// Proofreads `transcription` when `post_process` asks for it and Proofreading
/// is still on. Switched off since, even while a request is under way, the text
/// goes nowhere.
pub(crate) async fn process_transcription_output(
    app: &AppHandle,
    transcription: &str,
    post_process: bool,
) -> ProcessedTranscription {
    let settings = get_settings(app);
    let post_process = proofreads_again(post_process, settings.post_process_enabled, transcription);
    let builtin = app
        .try_state::<Arc<CleanupManager>>()
        .map(|state| Arc::clone(state.inner()));
    let limit = settings.effective_cleanup_time_limit();
    let clean = |wanted| resolve_cleanup(&settings, builtin.as_ref(), transcription, wanted, limit);
    let switched_off = || post_process && !get_settings(app).post_process_enabled;
    match complete_unless_cancelled(clean(post_process), switched_off).await {
        Some(processed) => processed,
        None => clean(false).await,
    }
}

/// Records the Proofreading pass in the decision trace.
fn trace_proofreading(
    ran: bool,
    before: &str,
    processed: &ProcessedTranscription,
    started: Instant,
) {
    let (reason, changes) = if !ran {
        (
            Some("skipped for this dictation (off, one word, or power tier)".to_string()),
            Vec::new(),
        )
    } else if processed.post_process_failed {
        (
            Some("failed; typed the bare transcript".to_string()),
            Vec::new(),
        )
    } else if let Some(percent) = processed.skipped_while_downloading {
        (
            Some(format!("skipped, model downloading ({percent}%)")),
            Vec::new(),
        )
    } else {
        let after = processed.post_processed_text.as_deref().unwrap_or(before);
        (None, crate::decision_trace::StepChange::diff(before, after))
    };
    let ran =
        ran && !processed.post_process_failed && processed.skipped_while_downloading.is_none();
    crate::decision_trace::record_step(
        "proofreading",
        ran,
        reason,
        ran.then_some(started),
        changes,
    );
}

impl ShortcutAction for TranscribeAction {
    fn start(&self, app: &AppHandle, binding_id: &str, _shortcut_str: &str) {
        // Kept until the tray shows the recording.
        let Some(_starting) = crate::restart_hold::start() else {
            info!("Not starting recording: an update is restarting the app");
            return;
        };
        // Cleanup with nothing downloaded is switched off before this
        // dictation runs, without a notice.
        if let Some(cleanup) = app.try_state::<Arc<CleanupManager>>() {
            cleanup.switch_off_if_missing();
        }
        let start_time = Instant::now();
        debug!("TranscribeAction::start called for binding: {}", binding_id);
        // Decided once per dictation from the cached power state; everything
        // that saves power reads it, so a plug or unplug applies to the next one.
        let power_tier = crate::helpers::saver::begin_dictation(get_settings(app).power_saving);
        debug!("Power saving tier: {}", power_tier.as_str());

        // Load model in the background
        let tm = app.state::<Arc<TranscriptionManager>>();
        let rm = app.state::<Arc<AudioRecordingManager>>();

        // Load ASR model and VAD model in parallel
        let kickoff_started = Instant::now();
        // An empty selection has nothing to load; the check below says so.
        let selected_model = get_settings(app).selected_model;
        let load_started = !selected_model.is_empty() && tm.initiate_model_load(true);
        let rm_clone = Arc::clone(&rm);
        std::thread::spawn(move || {
            if let Err(e) = rm_clone.preload_vad() {
                debug!("VAD pre-load failed: {}", e);
            }
        });
        let kickoff_elapsed = kickoff_started.elapsed();
        // Load the cleanup engine while the user talks; this never blocks.
        // The low power tier leaves it unloaded: a load that is not needed
        // yet costs more than the wait it saves.
        // A dictation that skips Ghost Edit for its power source leaves it cold.
        let settings_now = get_settings(app);
        crate::decision_trace::begin(app);
        let power_skip = crate::helpers::saver::begin_cleanup_power(
            settings_now.cleanup_power,
            settings_now.cleanup_runs_on,
        );
        if power_tier != crate::helpers::saver::Tier::Low && !power_skip {
            if let Some(cleanup) = app.try_state::<Arc<CleanupManager>>() {
                cleanup.prewarm();
            }
        }

        // Don't open the mic if nothing can transcribe the recording. A load
        // started above reports its own failure; one already running doesn't.
        if !tm.is_model_loaded() {
            if selected_model.is_empty() {
                warn!("Not starting recording: no model is selected");
                tm.raise_no_model_selected();
                return;
            }
            if let Err(e) = app
                .state::<Arc<ModelManager>>()
                .get_model_path(&selected_model)
            {
                warn!("Not starting recording: no model can transcribe it ({})", e);
                if !load_started {
                    tm.raise_model_load_failed(&selected_model, &e);
                }
                return;
            }
        }

        let binding_id = binding_id.to_string();
        let session = utils::begin_session();
        // Ends any open question and notes the app the person is typing into.
        crate::unsure::begin_dictation(app);
        let tray_started = Instant::now();
        set_tray_state(app, TrayIconState::Recording);
        let tray_elapsed = tray_started.elapsed();

        // Get the microphone mode to determine audio feedback timing
        let plan_started = Instant::now();
        let settings = get_settings(app);
        let is_always_on = settings.always_on_microphone;

        let selected_model_info = app
            .state::<Arc<ModelManager>>()
            .get_model_info(&settings.selected_model);

        // Use the app-facing model capability as the single pre-recording source
        // for live streaming decisions. Unknown support is represented as false
        // until the model registry is updated by discovery or runtime load.
        let model_supports_streaming = selected_model_info
            .as_ref()
            .map(|m| m.supports_streaming)
            .unwrap_or(false);
        let vad_policy = if !settings.vad_enabled {
            VadPolicy::Disabled
        } else if model_supports_streaming {
            VadPolicy::Streaming
        } else {
            VadPolicy::Offline
        };
        // Before the model loads, whether it keeps its accuracy on long audio
        // is unknown. Live chunking does not depend on it, so the guess only
        // matters for streaming; the worker decides again with the loaded
        // model, and a wrong guess costs only an idle worker.
        let expected_model = ModelTraits {
            streaming: model_supports_streaming,
            long_form: false,
        };
        let live = live_decode(expected_model, settings.long_form_chunking);
        let plan_elapsed = plan_started.elapsed();

        // Sizing the overlay follows the same live decode plan: a model that
        // streams, or one decoded in chunks, shows live text (the chunked
        // path previews the open chunk). With no live decode (or a capability
        // not known yet) it gets the compact pill instead of an oversized
        // transparent live window.
        let overlay_started = Instant::now();
        let live_text_overlay =
            settings.overlay_style == OverlayStyle::Live && live != LiveDecode::None;
        match settings.overlay_style {
            OverlayStyle::Live if live != LiveDecode::None => utils::show_streaming_overlay(app),
            OverlayStyle::Live | OverlayStyle::Minimal => show_recording_overlay(app),
            OverlayStyle::None => {} // show_overlay_state no-ops on None anyway
        }
        // After the show, so the first words can only follow it.
        if live != LiveDecode::None {
            tm.start_stream(session);
        } else {
            tm.forget_early_words();
        }
        // Everything above runs before capture can begin, so each span here is
        // added keypress->capture latency.
        debug!(
            "start-path pre-recording steps: model_kickoff={:?} tray={:?} settings+stream_plan={:?} overlay={:?}",
            kickoff_elapsed,
            tray_elapsed,
            plan_elapsed,
            overlay_started.elapsed()
        );
        debug!("Microphone mode - always_on: {}", is_always_on);

        let mut recording_error: Option<anyhow::Error> = None;
        let recording_start_time = Instant::now();
        match rm.try_start_recording(&binding_id, vad_policy) {
            Ok(readiness) => {
                debug!(
                    "Recording request accepted in {:?}; waiting for first microphone samples",
                    recording_start_time.elapsed()
                );
                let generation = readiness.generation();
                if settings.silence_timeout_enabled {
                    watch_for_silence(
                        app.clone(),
                        Arc::clone(&rm),
                        session,
                        generation,
                        Duration::from_secs(u64::from(settings.silence_timeout_secs)),
                    );
                }
                let app_clone = app.clone();
                let rm_clone = Arc::clone(&rm);
                std::thread::spawn(move || {
                    if !readiness.wait() {
                        debug!("Microphone readiness wait ended without receiving samples");
                        return;
                    }

                    // Development-only preview hook for evaluating the brief
                    // arming animation on hardware that normally starts too fast
                    // to make it visible.
                    #[cfg(debug_assertions)]
                    if let Ok(delay_ms) = std::env::var("GHOSTWRITER_DEBUG_MIC_READY_DELAY_MS")
                        .unwrap_or_default()
                        .parse::<u64>()
                    {
                        let delay_ms = delay_ms.min(10_000);
                        if delay_ms > 0 {
                            debug!("Delaying microphone-ready cue by {delay_ms}ms for UI preview");
                            std::thread::sleep(Duration::from_millis(delay_ms));
                        }
                    }

                    if !rm_clone.is_recording_readiness_current(generation) {
                        debug!("Microphone became ready for an inactive recording");
                        return;
                    }

                    debug!("Microphone is receiving samples; recording is ready");
                    utils::emit_recording_ready(&app_clone);

                    // The start chime is a readiness cue, so it must follow the
                    // first real input callback rather than Stream::play() or a
                    // fixed delay. The helper returns immediately when feedback
                    // is disabled; mute still follows the same readiness point.
                    // Pause media first so the start chime plays over silence. The
                    // pause itself runs on its own thread.
                    rm_clone.pause_media(generation);
                    if rm_clone.is_recording_readiness_current(generation) {
                        play_feedback_sound_blocking(&app_clone, SoundType::Start);
                    }
                    rm_clone.apply_mute(generation);
                });
            }
            Err(e) => {
                debug!("Failed to start recording: {}", e);
                recording_error = Some(e);
            }
        }

        if recording_error.is_none() {
            // Dynamically register the cancel shortcut in a separate task to avoid deadlock
            shortcut::register_cancel_shortcut(app);
            if live_text_overlay {
                shortcut::request_ghost_bar_arrows(app);
            }
        } else {
            // Starting failed (for example due to blocked microphone permissions).
            // Revert UI state so we don't stay stuck in the recording overlay.
            tm.cancel_stream();
            utils::end_recording();
            crate::helpers::priority::end_dictation();
            set_tray_state(app, TrayIconState::Idle);
            if let Some(err) = recording_error {
                notices::raise(
                    app,
                    Notice::new(recording_notice_code(&err), NoticeSource::Dictation)
                        .with_detail(format!("{err:#}")),
                );
            }
        }

        debug!(
            "TranscribeAction::start completed in {:?}",
            start_time.elapsed()
        );
    }

    fn stop(&self, app: &AppHandle, binding_id: &str, _shortcut_str: &str) {
        app.state::<Arc<TranscriptionManager>>().stop_previews();
        // Prevent a slow microphone from emitting a ready event or start chime
        // after the user has already requested stop.
        app.state::<Arc<AudioRecordingManager>>()
            .invalidate_recording_readiness();

        // The cancel shortcut only works while recording (its handler ignores
        // Esc afterwards), and a held Esc never reaches the Ask When Unsure
        // card. So it is released here, as recording ends, not at the end of
        // the pipeline.
        let stop_time = Instant::now();
        debug!("TranscribeAction::stop called for binding: {}", binding_id);

        let ah = app.clone();
        let rm = Arc::clone(&app.state::<Arc<AudioRecordingManager>>());
        let tm = Arc::clone(&app.state::<Arc<TranscriptionManager>>());
        let hm = Arc::clone(&app.state::<Arc<HistoryManager>>());

        // Recording is over: a failure may now take the overlay. Everything the
        // pipeline below does to the shared overlay and tray is for this
        // dictation only, so it remembers whose it is.
        utils::end_recording();
        let session = utils::current_session();
        shortcut::unregister_cancel_shortcut_for(app, session);
        shortcut::release_ghost_bar_arrows_for(app, session);

        set_tray_state(app, TrayIconState::Transcribing);
        // Stop should give immediate visual feedback. Live streaming can keep
        // the larger panel, but it still switches from listening to a working
        // spinner while the stream finalizes. Non-streaming paths use the
        // compact transcribing pill (None no-ops in show_*).
        let style = get_settings(app).overlay_style;
        // Capture this before finalizing the stream so every later working state
        // targets the same overlay that was shown for this transcription.
        let use_streaming_overlay = should_use_streaming_overlay(style, tm.is_streaming());
        if use_streaming_overlay {
            // The live text is about to collapse; end any edit's key window first.
            utils::release_keyboard(app);
            tm.emit_stream_working(StreamWorkKind::Transcribing);
        } else {
            show_transcribing_overlay(app);
        }

        // Unmute before playing audio feedback so the stop sound is audible
        rm.remove_mute();

        // Play audio feedback for recording stop
        play_feedback_sound(app, SoundType::Stop);

        // Media resumes right after the stop sound is queued; the call returns at once.
        rm.resume_media();

        let binding_id = binding_id.to_string(); // Clone binding_id for the async task
                                                 // The power source was judged when this dictation started.
        let post_process =
            self.cleans(&get_settings(app)) && !crate::helpers::saver::cleanup_power_skipped();
        // This dictation's tier, read now: a new key-down may replace it while
        // the text is still being processed.
        let power_tier = crate::helpers::saver::current();
        let cancel_generation = rm.cancel_generation();
        // Taken now, so Paste Last waits for this dictation from here on.
        let rm_for_latest = Arc::clone(&rm);
        let latest = crate::last_dictation::LAST
            .begin(move || rm_for_latest.was_cancelled_since(cancel_generation));

        // Until the text is out and saved, which outlasts the busy tray icon.
        let working = crate::restart_hold::work();
        tauri::async_runtime::spawn(async move {
            let _working = working;
            let _guard = FinishGuard(ah.clone(), Arc::clone(&tm));
            let _cancel_shortcut = CancelShortcutGuard(ah.clone(), session);
            debug!(
                "Starting async transcription task for binding: {}",
                binding_id
            );

            let stop_recording_time = Instant::now();
            let mut trace = LatencyTrace::new(stop_time);
            trace.power = power_tier;
            // Read while the recorder is still open: on-demand mode closes it.
            let input_device = rm.current_input_device();
            if let Some(recorded) = rm.stop_recording(&binding_id, cancel_generation) {
                let cut_short = recorded.cut_short;
                if discard_as_nothing_heard(
                    get_settings(&ah).cancel_when_nothing_heard,
                    &binding_id,
                    // A microphone that failed is reported, not taken for silence.
                    recorded.only_noise && !cut_short,
                ) {
                    latest.withdraw();
                    end_nothing_heard(&ah, &tm, session);
                    return;
                }
                let samples = recorded.samples;
                trace.mark_recording_stopped(Instant::now());
                // Read now: by the time transcribing ends, another take may
                // have replaced it.
                let input_silent = rm.last_input_silent();
                debug!(
                    "Recording stopped and samples retrieved in {:?}, sample count: {}",
                    stop_recording_time.elapsed(),
                    samples.len()
                );

                if rm.was_cancelled_since(cancel_generation) {
                    debug!("Transcription operation cancelled after recording stop");
                    tm.cancel_stream();
                    end_cancelled_dictation(&ah, session, "cancelled after recording stop");
                    return;
                }

                if samples.is_empty() {
                    debug!("Recording produced no audio samples; skipping persistence");
                    // Tear down any streaming worker so its channel doesn't leak.
                    tm.cancel_stream();
                    // What was typed in the live text outlives the audio.
                    let draft = match utils::take_session_draft(session) {
                        Some(draft) => {
                            let keeps = get_settings(&ah).history_retention.saves_dictations();
                            let entry = finish_audio(&ah, None, keeps).await;
                            entry.map(|no_audio| (no_audio, draft))
                        }
                        None => None,
                    };
                    if let Some((no_audio, draft)) = draft {
                        save_failed_entry(&ah, &hm, &latest, no_audio, None, draft, post_process);
                    } else if !input_silent {
                        // A muted microphone lost words the user spoke, so
                        // Paste Last must not offer older ones as the latest.
                        latest.withdraw();
                    }
                    finish_without_text(&ah, session, input_silent, cut_short, 0, stop_time);
                } else {
                    // Save the recording concurrently with transcription. It
                    // is written encrypted, and only when both history and
                    // recordings keep: otherwise the audio stays in memory
                    // and is dropped after transcription.
                    let sample_count = samples.len();
                    // What the recording measured, and (to replay a doubtful
                    // word) a copy kept in memory only while a question can be asked.
                    let mic_stats = crate::unsure::measure_recording(&samples);
                    let recording_for_unsure =
                        get_settings(&ah).ask_when_unsure.then(|| samples.clone());
                    let duration_ms = (sample_count as i64) * 1000
                        / crate::audio_toolkit::constants::WHISPER_SAMPLE_RATE as i64;
                    let retention = get_settings(&ah);
                    // With history off there is no entry either.
                    let save_entry = retention.history_retention.saves_dictations();
                    let audio_handle = crate::recordings::keep_audio(
                        retention.history_retention,
                        retention.recording_retention,
                    )
                    .then(|| {
                        let samples_for_wav = samples.clone();
                        let dir = hm.recordings_dir().to_path_buf();
                        tauri::async_runtime::spawn_blocking(move || {
                            crate::recordings::store_recording(
                                &dir,
                                "ghostwriter",
                                &samples_for_wav,
                            )
                        })
                    });

                    // Transcribe concurrently with WAV save: the live decode's
                    // result when it has one (all audio was already fed to it),
                    // otherwise a batch run of the samples. A cancel is surfaced
                    // as an error, so it never starts a batch run.
                    let transcription_time = Instant::now();
                    trace.mark_decode_started(transcription_time);
                    // Blocking: it waits on the decode, which can take
                    // seconds, so it runs on the blocking pool and leaves the
                    // async runtime free for commands and events.
                    let tm_for_decode = Arc::clone(&tm);
                    let transcription_result =
                        match tauri::async_runtime::spawn_blocking(move || {
                            tm_for_decode.transcribe_recording(samples, post_process)
                        })
                        .await
                        {
                            Ok(result) => result,
                            Err(e) => Err(anyhow::anyhow!("transcription task failed: {e}")),
                        };

                    // The recording save runs on in the background. It is
                    // awaited and verified only after the paste is on its way,
                    // since nothing before the paste needs its result.
                    let audio_check = finish_audio(&ah, audio_handle, save_entry);

                    if rm.was_cancelled_since(cancel_generation) {
                        debug!("Transcription operation cancelled before output handling");
                        end_cancelled_dictation(&ah, session, "cancelled before output handling");
                        return;
                    }

                    match transcription_result {
                        Ok(Transcription {
                            text: transcription,
                            language,
                            mut word_changes,
                            heard: heard_text,
                        }) => {
                            trace.mark_decode_finished(Instant::now());
                            debug!(
                                "Transcription completed in {:?}: '{}'",
                                transcription_time.elapsed(),
                                utils::redact_text(&transcription)
                            );

                            // A doubtful word may be asked about before anything
                            // is pasted; a fix learned earlier is made here too.
                            let heard = transcription.clone();
                            let Some(resolved) = complete_unless_cancelled(
                                crate::unsure::resolve(
                                    &ah,
                                    transcription,
                                    recording_for_unsure,
                                    mic_stats,
                                    input_device,
                                ),
                                || rm.was_cancelled_since(cancel_generation),
                            )
                            .await
                            else {
                                debug!("Transcription operation cancelled while asking");
                                end_cancelled_dictation(&ah, session, "cancelled while asking");
                                return;
                            };
                            let transcription = resolved.text;
                            word_changes.extend(resolved.word_changes);
                            place(&heard, &transcription, &mut word_changes);

                            // One word skips AI cleanup (checked here so the
                            // overlay never shows it working), and the low
                            // power tier skips it for short dictations;
                            // rule-based cleanup already ran.
                            let post_process = post_process
                                && get_settings(&ah).post_process_enabled
                                && !skips_proofreading(&transcription, power_tier);
                            if post_process {
                                if use_streaming_overlay {
                                    tm.emit_stream_working(StreamWorkKind::Polishing);
                                } else {
                                    show_processing_overlay(&ah);
                                }
                            }
                            let post_started = Instant::now();
                            let traced_before =
                                crate::decision_trace::enabled().then(|| transcription.clone());
                            let Some(processed) = complete_unless_cancelled(
                                process_transcription_output(&ah, &transcription, post_process),
                                || rm.was_cancelled_since(cancel_generation),
                            )
                            .await
                            else {
                                debug!("Transcription operation cancelled during output handling");
                                end_cancelled_dictation(
                                    &ah,
                                    session,
                                    "cancelled during output handling",
                                );
                                return;
                            };

                            if post_process {
                                trace.mark_post_process(post_started, Instant::now());
                            }
                            if let Some(before) = traced_before {
                                trace_proofreading(post_process, &before, &processed, post_started);
                            }

                            if rm.was_cancelled_since(cancel_generation) {
                                debug!("Transcription operation cancelled before paste");
                                end_cancelled_dictation(&ah, session, "cancelled before paste");
                                return;
                            }

                            if processed.nothing_typed {
                                // The user chose to type nothing when cleanup fails;
                                // the raw text still goes to history.
                                warn!("Cleanup failed; typing nothing as configured");
                                // So does what was typed in the live text.
                                let edited = utils::merge_session_edit(
                                    &ah,
                                    session,
                                    &transcription,
                                    heard_text.as_deref(),
                                )
                                .map(|merged| merged.text);
                                let heard = transcription.clone();
                                let (transcription, edited) =
                                    history_texts(transcription, None, edited);
                                place(&heard, &transcription, &mut word_changes);
                                finish_failed_dictation(
                                    &ah,
                                    session,
                                    Notice::new(
                                        NoticeCode::CleanupFailedNothingTyped,
                                        NoticeSource::Dictation,
                                    ),
                                    audio_check,
                                    |audio| match hm.save_entry(
                                        audio,
                                        Some(duration_ms),
                                        transcription,
                                        post_process,
                                        edited,
                                        None,
                                        language,
                                        word_changes,
                                        None,
                                    ) {
                                        // Nothing went out, but History has the text, and
                                        // Paste Last gives what History has.
                                        Ok(Some(entry)) => latest.saved(
                                            entry.id,
                                            last_transcript_text(&entry).to_string(),
                                        ),
                                        Ok(None) => latest.withdraw(),
                                        Err(err) => {
                                            error!("Failed to save history entry: {}", err);
                                            history_not_saved(&ah);
                                        }
                                    },
                                    sample_count,
                                    stop_time,
                                )
                                .await;
                                return;
                            }

                            // A cut recording leads: the text is incomplete.
                            let cleanup_notice = cut_short.then(cut_short_notice).or_else(|| {
                                cleanup_notice_code(&processed, false)
                                    .map(|code| Notice::new(code, NoticeSource::Dictation))
                                    .or_else(|| {
                                        cleanup_skipped_notice(&processed, NoticeSource::Dictation)
                                    })
                            });
                            // The user's hook only changes what gets pasted;
                            // history keeps the text as produced.
                            let Some(final_text) = complete_unless_cancelled(
                                crate::transcription_hook::apply(&ah, processed.final_text),
                                || rm.was_cancelled_since(cancel_generation),
                            )
                            .await
                            else {
                                debug!("Transcription operation cancelled during hook");
                                end_cancelled_dictation(&ah, session, "cancelled during hook");
                                return;
                            };

                            // A name or fragment is not a sentence: no closing
                            // period. After cleanup and the hook, which can add
                            // one back; before the trailing space is appended.
                            let final_text = strip_fragment_period(&final_text);

                            // The user's edit of the live text, plus whatever the
                            // final decode heard after it. History gets it too.
                            let merged = utils::merge_session_edit(
                                &ah,
                                session,
                                &final_text,
                                heard_text.as_deref(),
                            );
                            let (edited_text, edit_swaps, edit_base, quote_adds, quote_removes) =
                                match merged {
                                    Some(m) => (
                                        Some(m.text),
                                        m.swaps,
                                        m.base,
                                        m.quote_adds,
                                        m.quote_removes,
                                    ),
                                    None => {
                                        (None, Vec::new(), String::new(), Vec::new(), Vec::new())
                                    }
                                };
                            // What the person changed in the live text, for the trace.
                            let edit_changes = match &edited_text {
                                Some(edited) if crate::decision_trace::enabled() => {
                                    crate::decision_trace::StepChange::diff(&final_text, edited)
                                }
                                _ => Vec::new(),
                            };
                            let final_text = edited_text.clone().unwrap_or(final_text);
                            if crate::decision_trace::enabled() {
                                let learn_on = crate::settings::get_settings(&ah).learn_from_edits;
                                let note = if edited_text.is_none() {
                                    "no edit of the live text".to_string()
                                } else {
                                    format!(
                                        "{} swap(s), {} quote cue(s) added, {} removed; learn_from_edits {}",
                                        edit_swaps.len(),
                                        quote_adds.len(),
                                        quote_removes.len(),
                                        if learn_on { "on" } else { "off" }
                                    )
                                };
                                // The person's own changes, and what the learner was given.
                                crate::decision_trace::record_step(
                                    "live_edit",
                                    edited_text.is_some(),
                                    Some(note),
                                    None,
                                    edit_changes,
                                );
                            }
                            crate::decision_trace::finish(&ah, &final_text);

                            // Why the row will have no text, if it will not.
                            let outcome = match (final_text.is_empty(), input_silent) {
                                (false, _) => None,
                                (true, true) => Some(HistoryOutcome::NoAudio),
                                (true, false) => Some(HistoryOutcome::NothingHeard),
                            };

                            // History deliberately omits hook changes. A replay during this
                            // run must use the final outgoing text, including fragment edits.
                            let replay_text = save_entry.then(|| final_text.clone());
                            let (confirm, saved) = std::sync::mpsc::channel();
                            paste_then_save(
                                || {
                                    if final_text.is_empty() {
                                        finish_without_text(
                                            &ah,
                                            session,
                                            input_silent,
                                            cut_short,
                                            sample_count,
                                            stop_time,
                                        );
                                    } else {
                                        latest.dispatched();
                                        paste_on_thread(
                                            &ah,
                                            &rm,
                                            PasteJob {
                                                final_text,
                                                cleanup_notice,
                                                trace,
                                                session,
                                                cancel_generation,
                                                saved: save_entry.then_some(saved),
                                                shown_live: use_streaming_overlay
                                                    && PREVIEWED_SESSION.load(Ordering::Relaxed)
                                                        == session,
                                                cut_short,
                                                sample_count,
                                                stop_time,
                                            },
                                        );
                                    }
                                },
                                audio_check,
                                || rm.was_cancelled_since(cancel_generation),
                                |audio| {
                                    // Move the sender into this closure so cancellation or
                                    // a failed save wakes the waiting paste thread too.
                                    let confirm = confirm;
                                    let Some(audio) = audio else {
                                        return;
                                    };
                                    let heard = transcription.clone();
                                    let (transcription, post_processed_text) = history_texts(
                                        transcription,
                                        processed.post_processed_text.clone(),
                                        edited_text,
                                    );
                                    let mut word_changes = word_changes;
                                    place(&heard, &transcription, &mut word_changes);
                                    match hm.save_entry(
                                        audio,
                                        Some(duration_ms),
                                        transcription,
                                        post_process,
                                        post_processed_text,
                                        processed.post_process_prompt.clone(),
                                        language,
                                        word_changes,
                                        outcome,
                                    ) {
                                        Ok(Some(entry)) => {
                                            latest.saved(entry.id, replay_text.unwrap_or_default());
                                            let _ = confirm.send(());
                                        }
                                        Ok(None) => latest.withdraw(),
                                        Err(err) => {
                                            error!("Failed to save history entry: {}", err);
                                            history_not_saved(&ah);
                                        }
                                    }
                                },
                            )
                            .await;

                            // Word fixes typed in the pill teach the learner,
                            // after the paste has been dispatched.
                            let has_quotes = !quote_adds.is_empty() || !quote_removes.is_empty();
                            if (!edit_swaps.is_empty() || has_quotes)
                                && !rm.was_cancelled_since(cancel_generation)
                            {
                                let ah = ah.clone();
                                tauri::async_runtime::spawn_blocking(move || {
                                    crate::unsure::learn_from_edit(&ah, &edit_base, &edit_swaps);
                                    crate::unsure::learn_quotes_from_edit(
                                        &ah,
                                        &quote_adds,
                                        &quote_removes,
                                    );
                                });
                            }
                        }
                        Err(err) => {
                            if rm.was_cancelled_since(cancel_generation) {
                                debug!(
                                    "Transcription operation cancelled after transcription error"
                                );
                                end_cancelled_dictation(
                                    &ah,
                                    session,
                                    "cancelled after transcription error",
                                );
                                return;
                            }

                            error!("Transcription failed: {}", err);
                            // Saved so it can be tried again, with nothing but what
                            // was typed in the live text.
                            let draft = utils::take_session_draft(session).unwrap_or_default();
                            finish_failed_dictation(
                                &ah,
                                session,
                                Notice::new(
                                    NoticeCode::TranscriptionFailed,
                                    NoticeSource::Dictation,
                                )
                                .with_detail(err.to_string()),
                                audio_check,
                                |audio| {
                                    save_failed_entry(
                                        &ah,
                                        &hm,
                                        &latest,
                                        audio,
                                        Some(duration_ms),
                                        draft,
                                        post_process,
                                    )
                                },
                                sample_count,
                                stop_time,
                            )
                            .await;
                        }
                    }
                }
            } else {
                debug!("No samples retrieved from recording stop");
                // Tear down any streaming worker so its channel doesn't leak.
                tm.cancel_stream();
                latest.withdraw();
                end_dictation_ui(&ah, session, "no samples retrieved");
                if !rm.was_cancelled_since(cancel_generation) {
                    emit_transcription_complete(&ah, TranscriptionOutcome::Empty, 0, stop_time);
                }
            }
        });

        debug!(
            "TranscribeAction::stop completed in {:?}",
            stop_time.elapsed()
        );
    }
}

// Cancel Action
struct CancelAction;

impl ShortcutAction for CancelAction {
    fn start(&self, app: &AppHandle, _binding_id: &str, _shortcut_str: &str) {
        utils::cancel_current_operation(app);
    }

    fn stop(&self, _app: &AppHandle, _binding_id: &str, _shortcut_str: &str) {
        // Nothing to do on stop for cancel
    }
}

// Test Action
struct TestAction;

impl ShortcutAction for TestAction {
    fn start(&self, app: &AppHandle, binding_id: &str, shortcut_str: &str) {
        log::info!(
            "Shortcut ID '{}': Started - {} (App: {})", // Changed "Pressed" to "Started" for consistency
            binding_id,
            shortcut_str,
            app.package_info().name
        );
    }

    fn stop(&self, app: &AppHandle, binding_id: &str, shortcut_str: &str) {
        log::info!(
            "Shortcut ID '{}': Stopped - {} (App: {})", // Changed "Released" to "Stopped" for consistency
            binding_id,
            shortcut_str,
            app.package_info().name
        );
    }
}

// Static Action Map
pub static ACTION_MAP: Lazy<HashMap<String, Arc<dyn ShortcutAction>>> = Lazy::new(|| {
    let mut map = HashMap::new();
    map.insert(
        "transcribe".to_string(),
        Arc::new(TranscribeAction) as Arc<dyn ShortcutAction>,
    );
    map.insert(
        "cancel".to_string(),
        Arc::new(CancelAction) as Arc<dyn ShortcutAction>,
    );
    map.insert(
        "test".to_string(),
        Arc::new(TestAction) as Arc<dyn ShortcutAction>,
    );
    map
});

/// The text arrived, but History is missing the dictation or its recording.
fn history_not_saved(app: &AppHandle) {
    notices::raise(
        app,
        Notice::new(NoticeCode::HistoryNotSaved, NoticeSource::History),
    );
}

/// Stores a dictation that couldn't be transcribed, with what was typed in the
/// live text (`draft`) as its text.
fn save_failed_entry(
    app: &AppHandle,
    history: &HistoryManager,
    latest: &crate::last_dictation::Ticket<'_>,
    audio: crate::recordings::StoredAudio,
    duration_ms: Option<i64>,
    draft: String,
    post_process: bool,
) {
    match history.save_entry(
        audio,
        duration_ms,
        draft,
        post_process,
        None,
        None,
        None,
        Vec::new(),
        Some(HistoryOutcome::Failed),
    ) {
        Ok(Some(entry)) => latest.saved(entry.id, last_transcript_text(&entry).to_string()),
        Ok(None) => latest.withdraw(),
        Err(err) => {
            error!("Failed to save failed history entry: {}", err);
            history_not_saved(app);
        }
    }
}

/// Awaits the background recording save. `None` means no history entry is
/// written (history is off). Otherwise the entry points at the recording, or at
/// no audio when none was kept or the save failed: the text is worth keeping
/// either way.
async fn finish_audio(
    app: &AppHandle,
    handle: Option<
        tauri::async_runtime::JoinHandle<Result<crate::recordings::StoredAudio, anyhow::Error>>,
    >,
    save_entry: bool,
) -> Option<crate::recordings::StoredAudio> {
    // Before the entry is stored, which raises its own failure.
    if save_entry {
        notices::clear(app, NoticeSource::History);
    }
    let stored = match handle {
        None => crate::recordings::StoredAudio::none(),
        Some(handle) => handle
            .await
            .map_err(anyhow::Error::from)
            .and_then(|saved| saved)
            .unwrap_or_else(|e| {
                error!("Failed to save the recording: {}", e);
                history_not_saved(app);
                crate::recordings::StoredAudio::none()
            }),
    };
    // Audio is only written while history saves, so a recording never has
    // to be dropped here.
    save_entry.then_some(stored)
}

/// Dispatches the paste first, then does the bookkeeping that nothing on the
/// paste's path depends on: the recording check and the history write. A
/// session cancelled in the meantime saves nothing.
async fn paste_then_save<T>(
    dispatch_paste: impl FnOnce(),
    audio: impl std::future::Future<Output = T>,
    cancelled: impl Fn() -> bool,
    save: impl FnOnce(T),
) {
    dispatch_paste();
    let audio = audio.await;
    if !cancelled() {
        save(audio);
    }
}

/// Per-dictation timing, measured from the key-up that ended the recording.
/// Emitted as one `latency:` log line once the text has been pasted.
struct LatencyTrace {
    key_up: Instant,
    stopped: Option<Instant>,
    decode_started: Option<Instant>,
    decode_finished: Option<Instant>,
    post_process: Option<(Instant, Instant)>,
    pasted: Option<Instant>,
    /// How much this dictation saved power.
    power: crate::helpers::saver::Tier,
}

impl LatencyTrace {
    fn new(key_up: Instant) -> Self {
        Self {
            power: crate::helpers::saver::Tier::Full,
            key_up,
            stopped: None,
            decode_started: None,
            decode_finished: None,
            post_process: None,
            pasted: None,
        }
    }

    fn mark_recording_stopped(&mut self, at: Instant) {
        self.stopped = Some(at);
    }

    fn mark_decode_started(&mut self, at: Instant) {
        self.decode_started = Some(at);
    }

    fn mark_decode_finished(&mut self, at: Instant) {
        self.decode_finished = Some(at);
    }

    fn mark_post_process(&mut self, start: Instant, end: Instant) {
        self.post_process = Some((start, end));
    }

    fn mark_pasted(&mut self, at: Instant) {
        self.pasted = Some(at);
    }

    /// Whole milliseconds between two instants, or `n/a` when either is unset.
    fn span(from: Option<Instant>, to: Option<Instant>) -> String {
        match (from, to) {
            (Some(a), Some(b)) => format!("{}ms", b.saturating_duration_since(a).as_millis()),
            _ => "n/a".to_string(),
        }
    }

    /// The log line. `now` closes the total.
    fn line(&self, now: Instant) -> String {
        let post = match self.post_process {
            Some((a, b)) => Self::span(Some(a), Some(b)),
            None => "off".to_string(),
        };
        format!(
            "latency: stop={} decode={} post={} paste={} total={} power={}",
            Self::span(Some(self.key_up), self.stopped),
            Self::span(self.decode_started, self.decode_finished),
            post,
            Self::span(Some(self.key_up), self.pasted),
            Self::span(Some(self.key_up), Some(now)),
            self.power.as_str(),
        )
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_live_text_with_every_word_deleted_keeps_the_original() {
        let said = || "vel zorp".to_string();
        assert_eq!(
            super::history_texts(said(), None, Some(String::new())),
            (said(), Some(String::new()))
        );
        assert_eq!(
            super::history_texts(said(), Some("Vel Zorp.".into()), Some(String::new())),
            (said(), Some(String::new()))
        );
        assert_eq!(
            super::history_texts(said(), None, Some("vel".into())),
            ("vel".to_string(), None)
        );
    }

    #[test]
    fn latency_line_reports_each_stage() {
        let t0 = Instant::now();
        let ms = |n: u64| t0 + Duration::from_millis(n);
        let mut trace = LatencyTrace::new(t0);
        trace.mark_recording_stopped(ms(12));
        trace.mark_decode_started(ms(15));
        trace.mark_decode_finished(ms(215));
        trace.mark_post_process(ms(216), ms(416));
        trace.mark_pasted(ms(450));
        assert_eq!(
            trace.line(ms(460)),
            "latency: stop=12ms decode=200ms post=200ms paste=450ms total=460ms power=full"
        );
    }

    #[test]
    fn latency_line_marks_post_processing_off_and_missing_stages() {
        let t0 = Instant::now();
        let ms = |n: u64| t0 + Duration::from_millis(n);
        let mut trace = LatencyTrace::new(t0);
        trace.mark_recording_stopped(ms(5));
        trace.mark_decode_started(ms(6));
        trace.mark_decode_finished(ms(106));
        trace.mark_pasted(ms(120));
        assert_eq!(
            trace.line(ms(125)),
            "latency: stop=5ms decode=100ms post=off paste=120ms total=125ms power=full"
        );
        let bare = LatencyTrace::new(t0);
        assert_eq!(
            bare.line(ms(1)),
            "latency: stop=n/a decode=n/a post=off paste=n/a total=1ms power=full"
        );
    }

    use super::{cleanup_notice_code, cleanup_skipped_notice, file_cleanup_notice};
    use super::{
        complete_unless_cancelled, is_blank_transcription, is_single_word,
        non_blank_post_processed_text, post_process_transcription, resolve_cleanup, should_dismiss,
        should_use_streaming_overlay, LatencyTrace, PostProcessOutcome, ProcessedTranscription,
        TranscribeAction,
    };
    use crate::cleanup::{strip_invisible_chars, strip_think_block};
    use crate::notices::NoticeCode;
    use crate::settings::{
        get_default_settings, AppSettings, CleanupFallback, CleanupRunsOn, OverlayStyle,
        ServerApiKey,
    };
    use std::future;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::thread;
    use std::time::{Duration, Instant};

    const LIMIT: Duration = Duration::from_secs(5);

    /// Settings that clean on the user's own server at `base_url`.
    fn own_server_settings(base_url: &str) -> AppSettings {
        let mut settings = get_default_settings();
        settings.post_process_enabled = true;
        settings.cleanup_runs_on = CleanupRunsOn::OwnServer;
        settings.cleanup_server_url = base_url.to_string();
        settings.cleanup_server_model = "model".to_string();
        settings.cleanup_server_api_key = ServerApiKey::new("test-key".to_string());
        settings
    }

    /// Answers one request with `body`, and returns its URL.
    fn serve_once(body: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 8192];
            let _ = stream.read(&mut request);
            let response = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(response.as_bytes()).unwrap();
        });
        format!("http://{address}")
    }

    /// Accepts a request and never answers, so only a time limit ends it.
    fn serve_never() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            thread::sleep(Duration::from_secs(30));
            drop(stream);
        });
        format!("http://{address}")
    }

    fn run_post_process(settings: &AppSettings, transcription: &str) -> PostProcessOutcome {
        tauri::async_runtime::block_on(post_process_transcription(settings, None, transcription))
    }

    fn run_resolve(
        settings: &AppSettings,
        post_process: bool,
        limit: Duration,
    ) -> ProcessedTranscription {
        tauri::async_runtime::block_on(resolve_cleanup(
            settings,
            None,
            "um so hello there",
            post_process,
            limit,
        ))
    }

    #[test]
    fn blank_speech_is_skipped_but_missing_setup_failed() {
        let settings = own_server_settings("http://127.0.0.1:1");
        assert_eq!(
            run_post_process(&settings, "  "),
            PostProcessOutcome::Skipped
        );

        let mut settings = own_server_settings("http://127.0.0.1:1");
        settings.cleanup_server_model.clear();
        assert_eq!(
            run_post_process(&settings, "hello there"),
            PostProcessOutcome::Failed
        );

        let mut settings = own_server_settings("");
        settings.cleanup_server_model = "m".to_string();
        assert_eq!(
            run_post_process(&settings, "hello there"),
            PostProcessOutcome::Failed
        );
    }

    #[test]
    fn a_post_processing_reply_is_done() {
        let url = serve_once(r#"{"choices":[{"message":{"content":"polished"}}]}"#);
        assert_eq!(
            run_post_process(&own_server_settings(&url), "hello there"),
            PostProcessOutcome::Done("polished".to_string())
        );
    }

    #[test]
    fn a_post_processing_reply_with_no_content_failed() {
        let url = serve_once(r#"{"choices":[]}"#);
        assert_eq!(
            run_post_process(&own_server_settings(&url), "hello there"),
            PostProcessOutcome::Failed
        );
    }

    #[test]
    fn the_built_in_engine_missing_fails_cleanly() {
        let mut settings = get_default_settings();
        settings.post_process_enabled = true;
        assert_eq!(
            run_post_process(&settings, "hello there"),
            PostProcessOutcome::Failed
        );
    }

    #[test]
    fn only_a_noise_only_dictation_is_dropped_and_only_when_asked() {
        assert!(super::discard_as_nothing_heard(true, "transcribe", true));
        assert!(!super::discard_as_nothing_heard(false, "transcribe", true));
        assert!(!super::discard_as_nothing_heard(true, "transcribe", false));
        assert!(!super::discard_as_nothing_heard(true, "other", true));
    }

    #[test]
    fn cleanup_notices_follow_failures_only() {
        let mut processed = run_resolve(&own_server_settings("http://127.0.0.1:1"), false, LIMIT);
        assert_eq!(cleanup_notice_code(&processed, false), None);
        processed.post_process_failed = true;
        assert_eq!(
            cleanup_notice_code(&processed, false),
            Some(NoticeCode::PostProcessFailed)
        );
        assert_eq!(
            cleanup_notice_code(&processed, true),
            Some(NoticeCode::FilePostProcessFailed)
        );
        processed.post_process_failed = false;
        assert_eq!(cleanup_notice_code(&processed, false), None);
        assert_eq!(cleanup_notice_code(&processed, true), None);
    }

    #[test]
    fn cleanup_skipped_while_downloading_is_a_warning_not_a_failure() {
        let mut processed = run_resolve(&own_server_settings("http://127.0.0.1:1"), false, LIMIT);
        // Nothing is downloading: no notice at all.
        let skipped = |processed: &_| {
            cleanup_skipped_notice(processed, crate::notices::NoticeSource::Dictation)
        };
        assert_eq!(skipped(&processed), None);
        assert_eq!(file_cleanup_notice(&processed), None);
        processed.skipped_while_downloading = Some(42);
        let file = file_cleanup_notice(&processed).expect("a notice");
        assert_eq!(file.code, NoticeCode::CleanupSkippedDownloading);
        assert_eq!(file.source, crate::notices::NoticeSource::File);
        let notice = skipped(&processed).expect("a notice");
        assert_eq!(notice.code, NoticeCode::CleanupSkippedDownloading);
        assert_eq!(notice.level, crate::notices::NoticeLevel::Warning);
        assert_eq!(notice.source, crate::notices::NoticeSource::Dictation);
        assert_eq!(notice.detail.as_deref(), Some("42"));
        // The failure notices stay quiet: the transcript was typed as heard.
        assert_eq!(cleanup_notice_code(&processed, false), None);
        assert!(!processed.post_process_failed && !processed.nothing_typed);
        assert_eq!(processed.final_text, "um so hello there");
    }

    #[test]
    fn cleanup_off_leaves_the_transcript_alone() {
        let processed = run_resolve(&own_server_settings("http://127.0.0.1:1"), false, LIMIT);
        assert_eq!(processed.final_text, "um so hello there");
        assert!(!processed.post_process_failed && !processed.nothing_typed);
    }

    #[test]
    fn a_cleaned_reply_replaces_the_transcript() {
        let url = serve_once(r#"{"choices":[{"message":{"content":"Hello there."}}]}"#);
        let processed = run_resolve(&own_server_settings(&url), true, LIMIT);
        assert_eq!(processed.final_text, "Hello there.");
        assert_eq!(
            processed.post_processed_text.as_deref(),
            Some("Hello there.")
        );
        assert!(processed.post_process_prompt.is_some());
        assert!(!processed.post_process_failed && !processed.nothing_typed);
    }

    #[test]
    fn failure_with_type_uncleaned_types_the_raw_text() {
        let url = serve_once(r#"{"choices":[]}"#);
        let mut settings = own_server_settings(&url);
        settings.cleanup_fallback = CleanupFallback::TypeUncleaned;
        let processed = run_resolve(&settings, true, LIMIT);
        assert_eq!(processed.final_text, "um so hello there");
        assert!(processed.post_process_failed);
        assert!(!processed.nothing_typed);
    }

    #[test]
    fn failure_with_type_nothing_types_nothing() {
        let url = serve_once(r#"{"choices":[]}"#);
        let mut settings = own_server_settings(&url);
        settings.cleanup_fallback = CleanupFallback::TypeNothing;
        let processed = run_resolve(&settings, true, LIMIT);
        assert_eq!(processed.final_text, "");
        assert!(processed.nothing_typed);
        assert!(!processed.post_process_failed);
    }

    #[test]
    fn a_server_that_never_answers_falls_back_at_the_time_limit() {
        let url = serve_never();
        let started = Instant::now();
        let processed = run_resolve(&own_server_settings(&url), true, Duration::from_millis(300));
        assert!(started.elapsed() < Duration::from_secs(5));
        assert_eq!(processed.final_text, "um so hello there");
        assert!(processed.post_process_failed);

        let mut settings = own_server_settings(&serve_never());
        settings.cleanup_fallback = CleanupFallback::TypeNothing;
        let processed = run_resolve(&settings, true, Duration::from_millis(300));
        assert!(processed.nothing_typed);
        assert_eq!(processed.final_text, "");
    }

    #[test]
    fn transcribe_cleans_only_when_enabled() {
        let transcribe = TranscribeAction;
        let mut settings = get_default_settings();
        settings.post_process_enabled = false;
        assert!(!transcribe.cleans(&settings));
        settings.post_process_enabled = true;
        assert!(transcribe.cleans(&settings));
    }

    #[test]
    fn one_word_skips_proofreading() {
        // A server that can't answer: anything that reaches it fails.
        let settings = own_server_settings("http://127.0.0.1:1");
        for word in ["continue", " Continue. ", "yes\n"] {
            assert!(is_single_word(word), "{word:?}");
            assert_eq!(
                run_post_process(&settings, word),
                PostProcessOutcome::Skipped
            );
        }
        for text in [
            "continue please",
            "",
            "  ",
            "今日はいい天気ですね",
            "สวัสดีครับ",
        ] {
            assert!(!is_single_word(text), "{text:?}");
        }
    }

    #[test]
    fn blank_transcription_is_detected() {
        assert!(is_blank_transcription(""));
        assert!(is_blank_transcription("   "));
        assert!(is_blank_transcription("\t\n  \r\n"));
    }

    #[test]
    fn non_blank_transcription_is_kept() {
        assert!(!is_blank_transcription("hello"));
        assert!(!is_blank_transcription("  hello  "));
    }

    #[test]
    fn blank_post_processed_text_is_rejected() {
        for text in ["", "   ", "\t\n\r\n", "\u{00A0}\u{2003}"] {
            assert_eq!(non_blank_post_processed_text(text.to_string()), None);
        }
    }

    #[test]
    fn cleaned_empty_post_processed_text_is_rejected() {
        for text in [
            "\u{200B}\u{200C}\u{200D}\u{FEFF}",
            "<think>reasoning only</think>",
            "<think>reasoning only</think>\n\u{200B} ",
        ] {
            let text = strip_invisible_chars(strip_think_block(text));
            assert_eq!(non_blank_post_processed_text(text), None);
        }
    }

    #[test]
    fn non_blank_post_processed_text_is_preserved() {
        for text in ["Cleaned text.", "  정리된 문장입니다.\n", "0"] {
            assert_eq!(
                non_blank_post_processed_text(text.to_string()),
                Some(text.to_string())
            );
        }
    }

    #[test]
    fn completed_operation_returns_its_output() {
        let result = tauri::async_runtime::block_on(complete_unless_cancelled(
            future::ready("done"),
            || false,
        ));

        assert_eq!(result, Some("done"));
    }

    #[test]
    fn pending_operation_stops_after_cancellation() {
        let cancelled = Arc::new(AtomicBool::new(false));
        let cancelled_for_thread = Arc::clone(&cancelled);
        let cancel_thread = thread::spawn(move || {
            thread::sleep(Duration::from_millis(10));
            cancelled_for_thread.store(true, Ordering::Release);
        });

        let result = tauri::async_runtime::block_on(complete_unless_cancelled(
            future::pending::<()>(),
            || cancelled.load(Ordering::Acquire),
        ));

        cancel_thread.join().unwrap();
        assert_eq!(result, None);
    }

    #[test]
    fn a_cancelled_operation_never_takes_its_next_step() {
        let cancelled = Arc::new(AtomicBool::new(false));
        let sent_again = Arc::new(AtomicBool::new(false));
        let (reply, first) = tokio::sync::oneshot::channel::<()>();
        let (stop, sent) = (Arc::clone(&cancelled), Arc::clone(&sent_again));
        let answer = thread::spawn(move || {
            thread::sleep(Duration::from_millis(5));
            // The cancel, and at once the answer that asks for a second try.
            stop.store(true, Ordering::Release);
            reply.send(()).unwrap();
        });

        let result = tauri::async_runtime::block_on(complete_unless_cancelled(
            async move {
                let _ = first.await;
                sent.store(true, Ordering::Release);
            },
            || cancelled.load(Ordering::Acquire),
        ));

        answer.join().unwrap();
        assert_eq!(result, None);
        assert!(!sent_again.load(Ordering::Acquire));
    }

    #[test]
    fn a_dictation_with_nothing_entered_is_never_typed() {
        use super::{paste_report, HistoryKept, TranscriptionOutcome as Outcome};
        use crate::utils::{ClipboardCopy, PasteOutcome};
        let nothing = |copy| PasteOutcome::NothingEntered(copy);

        assert_eq!(
            paste_report(nothing(ClipboardCopy::Done), HistoryKept::NotAsked, false),
            (Outcome::Copied, None, true)
        );
        assert_eq!(
            paste_report(nothing(ClipboardCopy::NotAsked), HistoryKept::Saved, false),
            (Outcome::Saved, None, true)
        );
        assert_eq!(
            paste_report(
                nothing(ClipboardCopy::NotAsked),
                HistoryKept::NotAsked,
                false
            ),
            (Outcome::Discarded, Some(NoticeCode::TextDiscarded), false)
        );
        assert_eq!(
            paste_report(
                nothing(ClipboardCopy::NotAsked),
                HistoryKept::NotAsked,
                true
            ),
            (Outcome::Discarded, None, true)
        );
        assert_eq!(
            paste_report(nothing(ClipboardCopy::Failed), HistoryKept::Saved, false),
            (Outcome::Saved, Some(NoticeCode::ClipboardCopyFailed), false)
        );
    }

    #[test]
    fn a_paste_reports_what_happened() {
        use super::{paste_report, HistoryKept, TranscriptionOutcome as Outcome};
        use crate::utils::PasteOutcome;
        let entered = |copy_failed, not_sent| PasteOutcome::Entered {
            copy_failed,
            clipboard_lost: false,
            not_sent,
            previous_unsent: false,
            previous_unconfirmed: false,
        };

        assert_eq!(
            paste_report(entered(true, true), HistoryKept::Saved, false),
            (Outcome::Typed, Some(NoticeCode::ClipboardCopyFailed), true)
        );
        assert_eq!(
            paste_report(entered(false, true), HistoryKept::Saved, false),
            (Outcome::Typed, Some(NoticeCode::TextNotSent), true)
        );
        assert_eq!(
            paste_report(
                PasteOutcome::Dispatched {
                    previous_unsent: false,
                    previous_unconfirmed: false,
                },
                HistoryKept::Saved,
                false
            ),
            (Outcome::Dispatched, None, true)
        );
        // An unsent paste before this one is named as that one.
        for outcome in [
            PasteOutcome::Entered {
                copy_failed: false,
                clipboard_lost: false,
                not_sent: false,
                previous_unsent: true,
                previous_unconfirmed: false,
            },
            PasteOutcome::Dispatched {
                previous_unsent: true,
                previous_unconfirmed: false,
            },
        ] {
            assert_eq!(
                paste_report(outcome, HistoryKept::Saved, false).1,
                Some(NoticeCode::EarlierTextNotSent)
            );
        }
        assert_eq!(
            paste_report(PasteOutcome::KeyFailed, HistoryKept::Saved, false),
            (Outcome::Failed, Some(NoticeCode::PasteFailed), false)
        );
        assert_eq!(
            paste_report(PasteOutcome::Blocked, HistoryKept::NotAsked, false).1,
            Some(NoticeCode::PasteBlockedElevatedNotSaved)
        );
        assert_eq!(
            paste_report(PasteOutcome::Blocked, HistoryKept::Saved, false).1,
            Some(NoticeCode::PasteBlockedElevated)
        );
    }

    #[test]
    fn paste_is_dispatched_before_the_wav_check_and_history_write() {
        use std::cell::RefCell;
        let log = RefCell::new(Vec::new());
        tauri::async_runtime::block_on(super::paste_then_save(
            || log.borrow_mut().push("paste"),
            async {
                log.borrow_mut().push("wav");
                true
            },
            || false,
            |wav_saved| {
                assert!(wav_saved);
                log.borrow_mut().push("history");
            },
        ));
        assert_eq!(*log.borrow(), ["paste", "wav", "history"]);
    }

    #[test]
    fn cancelled_session_saves_no_history() {
        use std::cell::Cell;
        let saved = Cell::new(false);
        tauri::async_runtime::block_on(super::paste_then_save(
            || {},
            async { true },
            || true,
            |_| saved.set(true),
        ));
        assert!(!saved.get());
    }

    #[test]
    fn leading_think_block_is_stripped() {
        assert_eq!(
            strip_think_block("<think>pondering...</think>Cleaned text."),
            "Cleaned text."
        );
        assert_eq!(
            strip_think_block("  \n<think>multi\nline</think>\n  Cleaned text."),
            "Cleaned text."
        );
    }

    #[test]
    fn content_without_think_block_is_unchanged() {
        assert_eq!(strip_think_block("Cleaned text."), "Cleaned text.");
        assert_eq!(
            strip_think_block("Mentions <think> mid-sentence."),
            "Mentions <think> mid-sentence."
        );
        // Unclosed block: leave untouched rather than guess
        assert_eq!(
            strip_think_block("<think>never closed"),
            "<think>never closed"
        );
    }

    #[test]
    fn live_overlay_uses_streaming_states_only_for_streaming_models() {
        assert!(should_use_streaming_overlay(OverlayStyle::Live, true));
        assert!(!should_use_streaming_overlay(OverlayStyle::Live, false));
        assert!(!should_use_streaming_overlay(OverlayStyle::Minimal, true));
        assert!(!should_use_streaming_overlay(OverlayStyle::None, true));
    }

    #[test]
    fn silence_dismisses_only_after_the_timeout_with_nothing_heard() {
        let timeout = Duration::from_secs(60);
        let secs = Duration::from_secs;
        assert!(!should_dismiss(secs(59), timeout, false, true));
        assert!(should_dismiss(secs(60), timeout, false, true));
        assert!(should_dismiss(secs(300), timeout, false, true));
    }

    #[test]
    fn heard_speech_or_a_finished_recording_is_never_dismissed() {
        let timeout = Duration::from_secs(10);
        let late = Duration::from_secs(500);
        assert!(!should_dismiss(late, timeout, true, true));
        assert!(!should_dismiss(late, timeout, false, false));
        assert!(!should_dismiss(late, timeout, true, false));
    }

    #[test]
    fn a_failed_history_save_is_neither_a_choice_nor_a_success() {
        use super::{paste_report, HistoryKept, TranscriptionOutcome as Outcome};
        use crate::utils::{ClipboardCopy, PasteOutcome};

        for copy in [ClipboardCopy::NotAsked, ClipboardCopy::Failed] {
            // Even words seen in the live preview are lost now.
            assert_eq!(
                paste_report(
                    PasteOutcome::NothingEntered(copy),
                    HistoryKept::Failed,
                    true
                ),
                (Outcome::Discarded, Some(NoticeCode::TextDiscarded), false)
            );
        }
    }

    #[test]
    fn an_earlier_unread_paste_is_reported_before_an_unsent_one() {
        use super::{paste_report, HistoryKept};
        use crate::utils::PasteOutcome;

        let outcome = PasteOutcome::Dispatched {
            previous_unsent: true,
            previous_unconfirmed: true,
        };
        assert_eq!(
            paste_report(outcome, HistoryKept::NotAsked, false).1,
            Some(NoticeCode::EarlierPasteUnconfirmed)
        );
    }
}
