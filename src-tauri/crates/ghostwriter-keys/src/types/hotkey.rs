//! Hotkeys, the events that trigger them, and raw key events.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use super::{key::Key, modifiers::Modifiers};
use crate::error::{Error, Result};

/// Whether a hotkey went down or came up.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub enum HotkeyState {
    Pressed,
    Released,
}

/// A hotkey transition reported by the manager.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub struct HotkeyEvent {
    pub state: HotkeyState,
    pub id: HotkeyId,
}

/// One raw keyboard or mouse-button event from a listener.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub struct KeyEvent {
    /// For modifier-only events, the modifier that changed; `None` otherwise.
    pub changed_modifier: Option<Modifiers>,
    pub is_key_down: bool,
    pub key: Option<Key>,
    pub modifiers: Modifiers,
}

impl KeyEvent {
    /// The hotkey this event would record.
    pub fn as_hotkey(&self) -> Result<Hotkey> {
        let Self { modifiers, key, .. } = *self;
        Hotkey::new(modifiers, key)
    }
}
/// A key combination: modifiers, a key, or both.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub struct Hotkey {
    pub modifiers: Modifiers,
    pub key: Option<Key>,
}

/// Handle for a registered hotkey, unique within one manager.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(transparent)]
pub struct HotkeyId(pub(crate) u32);

impl HotkeyId {
    /// The raw number behind the handle.
    pub fn as_u32(&self) -> u32 {
        self.0
    }
}

/// Modifier families in the order native strings list them, with the word
/// used on this OS (`option`/`command` on macOS, `alt`/`super` elsewhere).
const NATIVE_FAMILIES: [(Modifiers, Modifiers, &str); 4] = [
    (Modifiers::CTRL_LEFT, Modifiers::CTRL_RIGHT, "ctrl"),
    (
        Modifiers::OPT_LEFT,
        Modifiers::OPT_RIGHT,
        native_word("option", "alt"),
    ),
    (Modifiers::SHIFT_LEFT, Modifiers::SHIFT_RIGHT, "shift"),
    (
        Modifiers::CMD_LEFT,
        Modifiers::CMD_RIGHT,
        native_word("command", "super"),
    ),
];

const fn native_word(mac: &'static str, other: &'static str) -> &'static str {
    if cfg!(target_os = "macos") {
        mac
    } else {
        other
    }
}

impl Modifiers {
    /// Settings-vocabulary words for the families held on both sides, then
    /// `fn`, e.g. `["ctrl", "option", "fn"]` on macOS. A single side is not
    /// listed. Identical to what [`Hotkey::to_native_string`] uses for words.
    pub fn native_words(self) -> Vec<String> {
        let mut words: Vec<String> = NATIVE_FAMILIES
            .iter()
            .filter(|(left, right, _)| self.contains(*left | *right))
            .map(|(_, _, word)| word.to_string())
            .collect();
        if self.contains(Modifiers::FN) {
            words.push("fn".to_string());
        }
        words
    }
}

impl Hotkey {
    /// Build a hotkey; at least one of `modifiers` and `key` must be present.
    ///
    /// The dictation key always arrives with Fn set, so Fn is stripped for it:
    /// `fn+dictation` and `dictation` are the same hotkey.
    ///
    /// ```
    /// use ghostwriter_keys::{Hotkey, Modifiers, Key};
    ///
    /// let combo = Hotkey::new(Modifiers::CMD | Modifiers::SHIFT, Key::K).unwrap();
    /// let mods_only = Hotkey::new(Modifiers::CMD | Modifiers::SHIFT, None).unwrap();
    /// let bare = Hotkey::new(Modifiers::empty(), Key::F1).unwrap();
    /// assert!(Hotkey::new(Modifiers::empty(), None).is_err());
    /// ```
    pub fn new(modifiers: Modifiers, key: impl Into<Option<Key>>) -> Result<Self> {
        let key = key.into();
        let modifiers = match key {
            Some(Key::Dictation) => modifiers - Modifiers::FN,
            _ => modifiers,
        };
        if key.is_none() && modifiers.is_empty() {
            Err(Error::EmptyHotkey)
        } else {
            Ok(Hotkey { key, modifiers })
        }
    }

    /// Whether an event with these modifiers and key triggers this hotkey.
    /// Modifier rules are on [`Modifiers::matches`]; for the dictation key Fn
    /// is ignored on both sides.
    pub fn matches(&self, modifiers: Modifiers, key: Option<Key>) -> bool {
        if self.key != key {
            return false;
        }
        let ignore = if key.is_some_and(|k| k.carries_os_fn()) {
            Modifiers::FN
        } else {
            Modifiers::empty()
        };
        (self.modifiers - ignore).matches(modifiers - ignore)
    }

    /// The display form, lowercased (e.g. `shift+cmd+k`).
    pub fn to_lowercase_string(&self) -> String {
        format!("{self}").to_lowercase()
    }

    /// Lowercase string using the settings vocabulary: `command`/`option` on
    /// macOS, `super`/`alt` elsewhere, `_left`/`_right` for a single side, and
    /// a trailing `fn` on macOS.
    pub fn to_native_string(&self) -> String {
        let mut words: Vec<String> = Vec::new();
        for (left, right, word) in NATIVE_FAMILIES {
            let held = self.modifiers & (left | right);
            if held == left | right {
                words.push(word.to_string());
            } else if held == left {
                words.push(format!("{word}_left"));
            } else if held == right {
                words.push(format!("{word}_right"));
            }
        }
        if cfg!(target_os = "macos") && self.modifiers.contains(Modifiers::FN) {
            words.push("fn".to_string());
        }
        if let Some(key) = self.key {
            words.push(key.to_string().to_lowercase());
        }
        words.join("+")
    }
}

impl fmt::Display for Hotkey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.modifiers.is_empty(), self.key) {
            (true, None) => f.write_str("(none)"),
            (true, Some(key)) => write!(f, "{key}"),
            (false, None) => write!(f, "{}", self.modifiers),
            (false, Some(key)) => write!(f, "{}+{}", self.modifiers, key),
        }
    }
}

impl FromStr for Hotkey {
    type Err = Error;

    /// Parse `Cmd+Shift+K`, `F1`, `KeypadPlus` or `Cmd+Shift`.
    ///
    /// ```
    /// use ghostwriter_keys::Hotkey;
    ///
    /// let a: Hotkey = "Cmd+Shift+K".parse().unwrap();
    /// let b: Hotkey = "Ctrl+Alt+Delete".parse().unwrap();
    /// let c: Hotkey = "KeypadPlus".parse().unwrap();
    /// let d: Hotkey = "Cmd+Shift".parse().unwrap();
    /// ```
    fn from_str(s: &str) -> Result<Self> {
        if s.trim().is_empty() {
            return Err(Error::EmptyHotkey);
        }
        let mut modifiers = Modifiers::empty();
        let mut key = None;
        for word in s.split('+').map(str::trim).filter(|w| !w.is_empty()) {
            if let Some(m) = Modifiers::parse_single(word) {
                modifiers |= m;
                continue;
            }
            if key.is_some() {
                return Err(Error::InvalidHotkeyFormat(format!(
                    "Multiple keys specified: already have a key, found '{word}'"
                )));
            }
            key = Some(word.parse::<Key>()?);
        }
        Self::new(modifiers, key)
    }
}
