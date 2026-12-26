//! Shared shortcut event handling logic
//!
//! This module contains the common logic for handling shortcut events,
//! used by both the Tauri and native-keys implementations.

use log::warn;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

use crate::actions::ACTION_MAP;
use crate::last_dictation::LAST;
use crate::managers::audio::AudioRecordingManager;
use crate::settings::{double_tap_keys, get_settings, PASTE_LAST_ID};
use crate::transcription_coordinator::is_transcribe_binding;
use crate::TranscriptionCoordinator;

/// Handle a shortcut event from either implementation.
///
/// This function contains the shared logic for:
/// - Looking up the action in ACTION_MAP
/// - Handling the cancel binding (only fires when recording)
/// - Routing transcribe bindings to the coordinator, which applies the
///   configured activation mode (toggle / push-to-talk / hold-or-toggle)
///
/// # Arguments
/// * `app` - The Tauri app handle
/// * `binding_id` - The ID of the binding (e.g., "transcribe", "cancel")
/// * `hotkey_string` - The string representation of the hotkey
/// * `is_pressed` - Whether this is a key press (true) or release (false)
pub fn handle_shortcut_event(
    app: &AppHandle,
    binding_id: &str,
    hotkey_string: &str,
    is_pressed: bool,
) {
    let settings = get_settings(app);

    // Paste Last as a double tap of the dictation keys: the second tap is
    // Paste Last's, so the coordinator never sees it.
    if is_transcribe_binding(binding_id) {
        let paste_last = settings.bindings.get(PASTE_LAST_ID);
        if paste_last
            .is_some_and(|b| super::rides_on_dictation(&settings.bindings, &b.current_binding))
            && dictation_double_tap(app, is_pressed)
        {
            return;
        }
    }

    // Transcribe bindings are handled by the coordinator.
    if is_transcribe_binding(binding_id) {
        if let Some(coordinator) = app.try_state::<TranscriptionCoordinator>() {
            coordinator.send_input(
                binding_id,
                hotkey_string,
                is_pressed,
                settings.shortcut_activation,
                std::time::Duration::from_millis(settings.hold_threshold_ms),
            );
        } else {
            warn!("TranscriptionCoordinator is not initialized");
        }
        return;
    }

    // Ghost Bar arrows: held only while the live text overlay is up. A press
    // hands the caret to the Ghost Bar; releases are ignored.
    if let Some(key) = super::ghost_bar_key(binding_id) {
        let audio_manager = app.state::<Arc<AudioRecordingManager>>();
        if is_pressed && audio_manager.is_recording() {
            crate::overlay::edit_with_key(app, key);
        }
        return;
    }

    if binding_id == PASTE_LAST_ID {
        let double = settings
            .bindings
            .get(PASTE_LAST_ID)
            .is_some_and(|b| double_tap_keys(&b.current_binding).is_some());
        paste_last_key(app, is_pressed, double);
        return;
    }

    let Some(action) = ACTION_MAP.get(binding_id) else {
        warn!(
            "No action defined in ACTION_MAP for shortcut ID '{}'. Shortcut: '{}', Pressed: {}",
            binding_id, hotkey_string, is_pressed
        );
        return;
    };

    // Cancel binding: only fires when recording and key is pressed
    if binding_id == "cancel" {
        let audio_manager = app.state::<Arc<AudioRecordingManager>>();
        if audio_manager.is_recording() && is_pressed {
            action.start(app, binding_id, hotkey_string);
        }
        return;
    }

    // Remaining bindings (e.g. "test") use simple start/stop on press/release.
    if is_pressed {
        action.start(app, binding_id, hotkey_string);
    } else {
        action.stop(app, binding_id, hotkey_string);
    }
}

/// Two presses this close together are a double tap.
const DOUBLE_TAP_WINDOW: Duration = Duration::from_millis(400);

/// Where a double tap stands. Presses and releases arrive one at a time from
/// the keyboard backend, so one lock covers both shortcuts.
struct Taps {
    /// Paste Last's first tap, while a second can still follow.
    first_tap: Option<Instant>,
    /// Paste Last's keys are down for a paste: it happens when they come up,
    /// so the keys held for the shortcut don't change the paste.
    armed: bool,
    /// A press of the dictation keys that started a dictation.
    dictation_tap: Option<Instant>,
    /// The dictations spoken before that press.
    before_tap: u64,
    /// The dictation keys' second tap went to Paste Last: its release pastes.
    dictation_armed: bool,
}

static TAPS: Mutex<Taps> = Mutex::new(Taps {
    first_tap: None,
    armed: false,
    dictation_tap: None,
    before_tap: 0,
    dictation_armed: false,
});

/// Whether `now` is a second tap after `first`.
fn is_second_tap(first: Option<Instant>, now: Instant) -> bool {
    first.is_some_and(|first| now.saturating_duration_since(first) < DOUBLE_TAP_WINDOW)
}

/// Paste Last on its own keys: once, or on the second of two quick presses.
fn paste_last_key(app: &AppHandle, is_pressed: bool, double: bool) {
    let mut taps = TAPS.lock().unwrap_or_else(PoisonError::into_inner);
    if is_pressed {
        let now = Instant::now();
        if !double || is_second_tap(taps.first_tap, now) {
            taps.first_tap = None;
            taps.armed = true;
        } else {
            taps.first_tap = Some(now);
        }
        return;
    }
    if std::mem::take(&mut taps.armed) {
        drop(taps);
        paste_last_unless_dictating(app);
    }
}

/// Paste Last on a double tap of the dictation keys. The first tap starts a
/// dictation as usual; a second within the window cancels it and pastes the
/// last dictation instead. Returns whether this input was Paste Last's.
fn dictation_double_tap(app: &AppHandle, is_pressed: bool) -> bool {
    let mut taps = TAPS.lock().unwrap_or_else(PoisonError::into_inner);
    if !is_pressed {
        if std::mem::take(&mut taps.dictation_armed) {
            drop(taps);
            crate::tray::paste_last_transcript(app);
            return true;
        }
        return false;
    }
    let now = Instant::now();
    if is_second_tap(taps.dictation_tap, now) {
        taps.dictation_tap = None;
        taps.dictation_armed = true;
        let before_tap = taps.before_tap;
        drop(taps);
        crate::utils::cancel_current_operation(app);
        LAST.withdraw_after(before_tap);
        return true;
    }
    let idle = !app.state::<Arc<AudioRecordingManager>>().is_recording();
    taps.dictation_tap = idle.then_some(now);
    taps.before_tap = LAST.mark();
    false
}

/// Pastes the last dictation, unless one is being spoken: that text belongs to
/// the dictation in progress.
fn paste_last_unless_dictating(app: &AppHandle) {
    if app.state::<Arc<AudioRecordingManager>>().is_recording() {
        return;
    }
    crate::tray::paste_last_transcript(app);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_tap_counts_only_inside_the_window() {
        let first = Instant::now();
        assert!(is_second_tap(
            Some(first),
            first + Duration::from_millis(250)
        ));
        assert!(!is_second_tap(Some(first), first + DOUBLE_TAP_WINDOW));
        assert!(!is_second_tap(None, first));
    }
}
