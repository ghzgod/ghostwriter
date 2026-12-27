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
    if is_pressed && crate::input::is_own_chord(hotkey_string) {
        return;
    }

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
        let on_the_way = paste_last
            .is_some_and(|b| super::passes_dictation(&settings.bindings, &b.current_binding));
        note_dictation_keys(app, is_pressed, on_the_way);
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
        let keys = settings
            .bindings
            .get(PASTE_LAST_ID)
            .map_or("", |b| b.current_binding.as_str());
        if is_pressed && super::passes_dictation(&settings.bindings, keys) {
            let ended_one = TAPS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .over_recording;
            if ended_one {
                // On the way here the dictation keys ended a dictation, and
                // its text is still to come: the last one is not what is meant.
                return;
            }
            withdraw_dictation(app);
        }
        paste_last_key(app, is_pressed, double_tap_keys(keys).is_some());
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
    /// The dictation keys, still down, started a dictation: when, and the
    /// dictations spoken before it.
    dictation_down: Option<(Instant, u64)>,
    /// The dictation keys, still down, were pressed during a recording.
    over_recording: bool,
    /// That dictation was taken back for Paste Last, so nothing is being
    /// spoken even if the microphone hasn't closed yet.
    withdrawn: bool,
}

static TAPS: Mutex<Taps> = Mutex::new(Taps {
    first_tap: None,
    armed: false,
    dictation_tap: None,
    before_tap: 0,
    dictation_armed: false,
    dictation_down: None,
    over_recording: false,
    withdrawn: false,
});

impl Taps {
    /// The dictation keys went down (`idle`: with nothing being recorded) or
    /// came up. `on_the_way`: Paste Last's keys hold them and more.
    fn note_dictation(
        &mut self,
        is_pressed: bool,
        idle: bool,
        on_the_way: bool,
        began: (Instant, u64),
    ) {
        self.over_recording = is_pressed && !idle;
        self.dictation_down = (is_pressed && idle).then_some(began);
        if is_pressed {
            self.armed = false;
            // Paste Last's keys were only the way to these, unless these are
            // on the way to its second tap.
            self.first_tap = self.first_tap.filter(|_| on_the_way);
        }
    }
}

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
    let withdrawn = std::mem::take(&mut taps.withdrawn);
    if std::mem::take(&mut taps.armed) {
        drop(taps);
        if withdrawn {
            crate::tray::paste_last_transcript(app);
        } else {
            paste_last_unless_dictating(app);
        }
    }
}

/// Follows the dictation keys, for a Paste Last that shares them.
fn note_dictation_keys(app: &AppHandle, is_pressed: bool, on_the_way: bool) {
    let mut taps = TAPS.lock().unwrap_or_else(PoisonError::into_inner);
    let idle = !app.state::<Arc<AudioRecordingManager>>().is_recording();
    taps.note_dictation(is_pressed, idle, on_the_way, (Instant::now(), LAST.mark()));
}

/// Whether a dictation begun `held` ago can only have been the way to Paste
/// Last. One that has heard someone is theirs, however it began.
fn only_on_the_way(held: Duration, spoken: bool) -> bool {
    held < DOUBLE_TAP_WINDOW || !spoken
}

/// Paste Last's keys hold the dictation keys, and pressing those first started
/// a dictation: takes it back.
fn withdraw_dictation(app: &AppHandle) {
    let mut taps = TAPS.lock().unwrap_or_else(PoisonError::into_inner);
    let Some((began, before)) = taps.dictation_down.take() else {
        return;
    };
    let audio = app.state::<Arc<AudioRecordingManager>>();
    let spoken = audio.is_recording() && audio.heard_speech();
    if !only_on_the_way(began.elapsed(), spoken) {
        return;
    }
    taps.withdrawn = true;
    drop(taps);
    take_back(app, began, before);
}

/// Cancels the dictation started by a press since `since`, and forgets it.
fn take_back(app: &AppHandle, since: Instant, before: u64) {
    if let Some(coordinator) = app.try_state::<TranscriptionCoordinator>() {
        coordinator.withdraw_press(since, move || LAST.withdraw_after(before));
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
    if let Some(first) = taps
        .dictation_tap
        .filter(|_| is_second_tap(taps.dictation_tap, now))
    {
        taps.dictation_tap = None;
        taps.dictation_armed = true;
        let before_tap = taps.before_tap;
        drop(taps);
        take_back(app, first, before_tap);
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

    #[test]
    fn a_press_during_a_recording_is_remembered_until_the_keys_come_up() {
        let began = (Instant::now(), 3);
        let mut taps = Taps {
            first_tap: None,
            armed: true,
            dictation_tap: None,
            before_tap: 0,
            dictation_armed: false,
            dictation_down: None,
            over_recording: false,
            withdrawn: false,
        };
        taps.note_dictation(true, false, true, began);
        assert!(taps.over_recording && taps.dictation_down.is_none() && !taps.armed);
        taps.note_dictation(false, true, true, began);
        assert!(!taps.over_recording);
        taps.note_dictation(true, true, true, began);
        assert!(!taps.over_recording && taps.dictation_down == Some(began));

        // Paste Last's first tap waits for the second one when the dictation
        // keys are part of it, and is dropped when it is part of theirs.
        taps.first_tap = Some(began.0);
        taps.note_dictation(false, true, true, began);
        taps.note_dictation(true, true, true, began);
        assert_eq!(taps.first_tap, Some(began.0));
        taps.note_dictation(true, true, false, began);
        assert_eq!(taps.first_tap, None);
    }

    #[test]
    fn paste_last_takes_back_only_a_dictation_nobody_spoke_in() {
        let long = DOUBLE_TAP_WINDOW * 5;
        assert!(only_on_the_way(Duration::from_millis(100), true));
        assert!(only_on_the_way(long, false));
        assert!(!only_on_the_way(long, true));
    }
}
