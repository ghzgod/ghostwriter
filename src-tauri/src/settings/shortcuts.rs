//! Global shortcut settings: the bindings table and how a press is read.

use serde::{Deserialize, Serialize};
use specta::Type;
use std::collections::HashMap;

/// One rebindable action.
#[derive(Clone, Debug, Type, Serialize, Deserialize)]
pub struct ShortcutBinding {
    pub id: String,
    pub current_binding: String,
    pub default_binding: String,
    pub name: String,
    pub description: String,
}

impl ShortcutBinding {
    fn fixed(id: &str, name: &str, description: &str, chord: &str) -> Self {
        Self {
            id: id.to_owned(),
            name: name.to_owned(),
            description: description.to_owned(),
            default_binding: chord.to_owned(),
            current_binding: chord.to_owned(),
        }
    }
}

/// The key that starts dictation on a fresh install, per platform.
fn transcribe_chord() -> &'static str {
    if cfg!(target_os = "windows") {
        "ctrl+space"
    } else if cfg!(target_os = "macos") {
        "option_left"
    } else if cfg!(target_os = "linux") {
        "ctrl+alt+space"
    } else {
        "alt+space"
    }
}

/// The bindings a fresh install starts with, keyed by id.
pub(super) fn factory_bindings() -> HashMap<String, ShortcutBinding> {
    [
        ShortcutBinding::fixed(
            "transcribe",
            "Transcribe",
            "Converts your speech into text.",
            transcribe_chord(),
        ),
        ShortcutBinding::fixed(
            "cancel",
            "Cancel",
            "Cancels the current recording.",
            "escape",
        ),
        // Unset until the person picks keys.
        ShortcutBinding::fixed(
            PASTE_LAST_ID,
            "Paste Last",
            "Pastes your last dictation again.",
            "",
        ),
    ]
    .into_iter()
    .map(|binding| (binding.id.clone(), binding))
    .collect()
}

/// Id of the shortcut that pastes the last dictation again.
pub const PASTE_LAST_ID: &str = "paste_last";

/// Starts a binding that fires on two quick presses: "double:option_right".
pub const DOUBLE_TAP_PREFIX: &str = "double:";

/// The keys of a double-tap binding, or None for any other binding.
pub fn double_tap_keys(binding: &str) -> Option<&str> {
    binding
        .trim()
        .strip_prefix(DOUBLE_TAP_PREFIX)
        .filter(|keys| !keys.is_empty())
}

/// The keys a binding presses, whether once or twice.
pub fn binding_keys(binding: &str) -> &str {
    double_tap_keys(binding).unwrap_or(binding.trim())
}

/// Whether a binding may be left without keys: its factory default has none.
pub fn may_be_unset(id: &str) -> bool {
    factory_bindings()
        .get(id)
        .is_some_and(|binding| binding.default_binding.is_empty())
}

/// Id of the retired post-processing shortcut.
pub(super) const RETIRED_BINDING_ID: &str = "transcribe_with_post_process";

/// How key events on the transcribe shortcut turn into a recording.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Type, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShortcutActivation {
    /// One press starts, the next press stops.
    Toggle,
    /// Records while the key is down.
    PushToTalk,
    /// A long press behaves as push-to-talk and a short tap locks recording
    /// on until the next press. The cut-off is `hold_threshold_ms`.
    #[default]
    HoldOrToggle,
}

/// Which backend listens for global shortcuts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Type, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyboardImplementation {
    Tauri,
    NativeKeys,
    /// No shortcuts of its own; drive the app with CLI flags or signals, for
    /// instance from a Wayland compositor keybinding.
    None,
}

impl Default for KeyboardImplementation {
    fn default() -> Self {
        if cfg!(target_os = "linux") {
            Self::Tauri
        } else {
            Self::NativeKeys
        }
    }
}
