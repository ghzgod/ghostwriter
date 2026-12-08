//! Keys and mouse buttons usable in hotkeys.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;
use std::str::FromStr;
use std::sync::OnceLock;

use crate::error::{Error, Result};

/// A keyboard key or mouse button.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[non_exhaustive]
pub enum Key {
    A,
    B,
    Backslash,
    C,
    CapsLock,
    Comma,
    ContextMenu,
    D,
    Delete,
    /// Voice/dictation key (macOS keycode 0xB0, also the Globe key when set to
    /// start dictation). Hardware events carry the Fn flag, so Fn is implied:
    /// `Hotkey::new` drops it and `Hotkey::matches` ignores it.
    Dictation,
    DownArrow,
    E,
    End,
    Equal,
    Escape,
    F,
    F1,
    F10,
    F11,
    F12,
    F13,
    F14,
    F15,
    F16,
    F17,
    F18,
    F19,
    F2,
    F20,
    /// F21 to F24 exist on Windows and Linux only; macOS stops at F20.
    F21,
    F22,
    F23,
    F24,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    ForwardDelete,
    G,
    Grave,
    H,
    Home,
    I,
    Insert,
    J,
    JisEisu,
    JisKana,
    JisUnderscore,
    JisYen,
    K,
    Keypad0,
    Keypad1,
    Keypad2,
    Keypad3,
    Keypad4,
    Keypad5,
    Keypad6,
    Keypad7,
    Keypad8,
    Keypad9,
    KeypadClear,
    KeypadComma,
    KeypadDecimal,
    KeypadDivide,
    KeypadEnter,
    KeypadEquals,
    KeypadMinus,
    KeypadMultiply,
    KeypadPlus,
    L,
    LeftArrow,
    LeftBracket,
    M,
    Minus,
    MouseLeft,
    MouseMiddle,
    MouseRight,
    /// Side "back" button.
    MouseX1,
    /// Side "forward" button.
    MouseX2,
    N,
    NextTrack,
    Num0,
    Num1,
    Num2,
    Num3,
    Num4,
    Num5,
    Num6,
    Num7,
    Num8,
    Num9,
    NumLock,
    O,
    P,
    PageDown,
    PageUp,
    /// Pause/Break. Windows reports press and release back to back, so use it
    /// as a tap there; Ctrl+Pause arrives as VK_CANCEL and maps here too. Linux
    /// reports a normal hold. macOS has no keycode for it (PC keyboards send F15).
    Pause,
    Period,
    PlayPause,
    PrevTrack,
    PrintScreen,
    Q,
    Quote,
    R,
    Return,
    RightArrow,
    RightBracket,
    S,
    ScrollLock,
    Section,
    Semicolon,
    Slash,
    Space,
    Stop,
    T,
    Tab,
    U,
    UpArrow,
    V,
    W,
    X,
    Y,
    Z,
}

/// (key, display text, lowercase spellings accepted when parsing)
type Spelling = (Key, &'static str, &'static [&'static str]);

static SPELLINGS: [Spelling; 126] = [
    (Key::A, "A", &["a"]),
    (Key::B, "B", &["b"]),
    (Key::Backslash, "\\", &["\\", "backslash"]),
    (Key::C, "C", &["c"]),
    (Key::CapsLock, "CapsLock", &["capslock", "caps"]),
    (Key::Comma, ",", &[",", "comma"]),
    (
        Key::ContextMenu,
        "ContextMenu",
        &["contextmenu", "menu", "apps", "application"],
    ),
    (Key::D, "D", &["d"]),
    (Key::Delete, "Delete", &["delete", "backspace"]),
    (
        Key::Dictation,
        "Dictation",
        &["dictation", "voice", "globe"],
    ),
    (Key::DownArrow, "Down", &["down", "downarrow"]),
    (Key::E, "E", &["e"]),
    (Key::End, "End", &["end"]),
    (Key::Equal, "=", &["=", "equal", "equals"]),
    (Key::Escape, "Escape", &["escape", "esc"]),
    (Key::F, "F", &["f"]),
    (Key::F1, "F1", &["f1"]),
    (Key::F10, "F10", &["f10"]),
    (Key::F11, "F11", &["f11"]),
    (Key::F12, "F12", &["f12"]),
    (Key::F13, "F13", &["f13"]),
    (Key::F14, "F14", &["f14"]),
    (Key::F15, "F15", &["f15"]),
    (Key::F16, "F16", &["f16"]),
    (Key::F17, "F17", &["f17"]),
    (Key::F18, "F18", &["f18"]),
    (Key::F19, "F19", &["f19"]),
    (Key::F2, "F2", &["f2"]),
    (Key::F20, "F20", &["f20"]),
    (Key::F21, "F21", &["f21"]),
    (Key::F22, "F22", &["f22"]),
    (Key::F23, "F23", &["f23"]),
    (Key::F24, "F24", &["f24"]),
    (Key::F3, "F3", &["f3"]),
    (Key::F4, "F4", &["f4"]),
    (Key::F5, "F5", &["f5"]),
    (Key::F6, "F6", &["f6"]),
    (Key::F7, "F7", &["f7"]),
    (Key::F8, "F8", &["f8"]),
    (Key::F9, "F9", &["f9"]),
    (
        Key::ForwardDelete,
        "ForwardDelete",
        &["forwarddelete", "del"],
    ),
    (Key::G, "G", &["g"]),
    (Key::Grave, "`", &["`", "grave", "backtick"]),
    (Key::H, "H", &["h"]),
    (Key::Home, "Home", &["home"]),
    (Key::I, "I", &["i"]),
    (Key::Insert, "Insert", &["insert", "ins"]),
    (Key::J, "J", &["j"]),
    (Key::JisEisu, "Eisu", &["eisu", "jiseisu", "英数"]),
    (Key::JisKana, "Kana", &["kana", "jiskana", "かな"]),
    (Key::JisUnderscore, "JisUnderscore", &["jisunderscore"]),
    (Key::JisYen, "¥", &["¥", "jisyen", "yen"]),
    (Key::K, "K", &["k"]),
    (Key::Keypad0, "Keypad0", &["keypad0"]),
    (Key::Keypad1, "Keypad1", &["keypad1"]),
    (Key::Keypad2, "Keypad2", &["keypad2"]),
    (Key::Keypad3, "Keypad3", &["keypad3"]),
    (Key::Keypad4, "Keypad4", &["keypad4"]),
    (Key::Keypad5, "Keypad5", &["keypad5"]),
    (Key::Keypad6, "Keypad6", &["keypad6"]),
    (Key::Keypad7, "Keypad7", &["keypad7"]),
    (Key::Keypad8, "Keypad8", &["keypad8"]),
    (Key::Keypad9, "Keypad9", &["keypad9"]),
    (Key::KeypadClear, "KeypadClear", &["keypadclear"]),
    (Key::KeypadComma, "KeypadComma", &["keypad,", "keypadcomma"]),
    (
        Key::KeypadDecimal,
        "KeypadDecimal",
        &["keypad.", "keypaddecimal"],
    ),
    (
        Key::KeypadDivide,
        "KeypadDivide",
        &["keypad/", "keypaddivide"],
    ),
    (Key::KeypadEnter, "KeypadEnter", &["keypadenter"]),
    (
        Key::KeypadEquals,
        "KeypadEquals",
        &["keypad=", "keypadequals"],
    ),
    (Key::KeypadMinus, "KeypadMinus", &["keypad-", "keypadminus"]),
    (
        Key::KeypadMultiply,
        "KeypadMultiply",
        &["keypad*", "keypadmultiply"],
    ),
    (Key::KeypadPlus, "KeypadPlus", &["keypad+", "keypadplus"]),
    (Key::L, "L", &["l"]),
    (Key::LeftArrow, "Left", &["left", "leftarrow"]),
    (Key::LeftBracket, "[", &["[", "leftbracket"]),
    (Key::M, "M", &["m"]),
    (Key::Minus, "-", &["-", "minus"]),
    (
        Key::MouseLeft,
        "MouseLeft",
        &["mouseleft", "leftclick", "lmb", "mouse1"],
    ),
    (
        Key::MouseMiddle,
        "MouseMiddle",
        &["mousemiddle", "middleclick", "mmb", "mouse3"],
    ),
    (
        Key::MouseRight,
        "MouseRight",
        &["mouseright", "rightclick", "rmb", "mouse2"],
    ),
    (
        Key::MouseX1,
        "MouseX1",
        &["mousex1", "mouse4", "back", "xbutton1"],
    ),
    (
        Key::MouseX2,
        "MouseX2",
        &["mousex2", "mouse5", "forward", "xbutton2"],
    ),
    (Key::N, "N", &["n"]),
    (Key::NextTrack, "NextTrack", &["nexttrack"]),
    (Key::Num0, "0", &["0", "num0"]),
    (Key::Num1, "1", &["1", "num1"]),
    (Key::Num2, "2", &["2", "num2"]),
    (Key::Num3, "3", &["3", "num3"]),
    (Key::Num4, "4", &["4", "num4"]),
    (Key::Num5, "5", &["5", "num5"]),
    (Key::Num6, "6", &["6", "num6"]),
    (Key::Num7, "7", &["7", "num7"]),
    (Key::Num8, "8", &["8", "num8"]),
    (Key::Num9, "9", &["9", "num9"]),
    (Key::NumLock, "NumLock", &["numlock"]),
    (Key::O, "O", &["o"]),
    (Key::P, "P", &["p"]),
    (Key::PageDown, "PageDown", &["pagedown"]),
    (Key::PageUp, "PageUp", &["pageup"]),
    (Key::Pause, "Pause", &["pause", "break"]),
    (Key::Period, ".", &[".", "period"]),
    (Key::PlayPause, "PlayPause", &["playpause"]),
    (Key::PrevTrack, "PrevTrack", &["prevtrack"]),
    (
        Key::PrintScreen,
        "PrintScreen",
        &["printscreen", "prtsc", "sysrq"],
    ),
    (Key::Q, "Q", &["q"]),
    (Key::Quote, "'", &["'", "quote"]),
    (Key::R, "R", &["r"]),
    (Key::Return, "Return", &["return", "enter"]),
    (Key::RightArrow, "Right", &["right", "rightarrow"]),
    (Key::RightBracket, "]", &["]", "rightbracket"]),
    (Key::S, "S", &["s"]),
    (Key::ScrollLock, "ScrollLock", &["scrolllock", "scroll"]),
    (Key::Section, "§", &["§", "section"]),
    (Key::Semicolon, ";", &[";", "semicolon"]),
    (Key::Slash, "/", &["/", "slash"]),
    (Key::Space, "Space", &["space", " "]),
    (Key::Stop, "Stop", &["stop"]),
    (Key::T, "T", &["t"]),
    (Key::Tab, "Tab", &["tab"]),
    (Key::U, "U", &["u"]),
    (Key::UpArrow, "Up", &["up", "uparrow"]),
    (Key::V, "V", &["v"]),
    (Key::W, "W", &["w"]),
    (Key::X, "X", &["x"]),
    (Key::Y, "Y", &["y"]),
    (Key::Z, "Z", &["z"]),
];

fn alias_index() -> &'static HashMap<&'static str, Key> {
    static INDEX: OnceLock<HashMap<&'static str, Key>> = OnceLock::new();
    INDEX.get_or_init(|| {
        SPELLINGS
            .iter()
            .flat_map(|(key, _, names)| names.iter().map(move |n| (*n, *key)))
            .collect()
    })
}

impl Key {
    /// Whether macOS stamps this key's events with the Fn flag whether or not
    /// Fn is held: the dictation key, and the arrows and navigation block
    /// (Apple counts them as function keys). Fn tells nothing about these, so
    /// `Hotkey::matches` ignores it.
    pub fn carries_os_fn(&self) -> bool {
        matches!(
            self,
            Key::Dictation
                | Key::LeftArrow
                | Key::RightArrow
                | Key::UpArrow
                | Key::DownArrow
                | Key::Home
                | Key::End
                | Key::PageUp
                | Key::PageDown
                | Key::ForwardDelete
        )
    }

    /// Whether this is a mouse button rather than a keyboard key.
    pub fn is_mouse(&self) -> bool {
        matches!(
            self,
            Key::MouseLeft | Key::MouseMiddle | Key::MouseRight | Key::MouseX1 | Key::MouseX2
        )
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = SPELLINGS
            .iter()
            .find_map(|(key, text, _)| (key == self).then_some(*text))
            .unwrap_or("?");
        f.write_str(text)
    }
}

impl FromStr for Key {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self> {
        let trimmed = s.trim();
        alias_index()
            .get(trimmed.to_lowercase().as_str())
            .copied()
            .ok_or_else(|| Error::UnknownKey(trimmed.to_string()))
    }
}
