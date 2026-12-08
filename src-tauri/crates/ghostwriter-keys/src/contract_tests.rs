//! Pinned behaviour of the public key, modifier and hotkey types.

use crate::{Error, Hotkey, Key, KeyEvent, Modifiers};

type KeyRow = (Key, &'static str, &'static [&'static str]);

const KEY_ROWS: &[KeyRow] = &[
    (Key::A, "A", &["a"]),
    (Key::B, "B", &["b"]),
    (Key::C, "C", &["c"]),
    (Key::D, "D", &["d"]),
    (Key::E, "E", &["e"]),
    (Key::F, "F", &["f"]),
    (Key::G, "G", &["g"]),
    (Key::H, "H", &["h"]),
    (Key::I, "I", &["i"]),
    (Key::J, "J", &["j"]),
    (Key::K, "K", &["k"]),
    (Key::L, "L", &["l"]),
    (Key::M, "M", &["m"]),
    (Key::N, "N", &["n"]),
    (Key::O, "O", &["o"]),
    (Key::P, "P", &["p"]),
    (Key::Q, "Q", &["q"]),
    (Key::R, "R", &["r"]),
    (Key::S, "S", &["s"]),
    (Key::T, "T", &["t"]),
    (Key::U, "U", &["u"]),
    (Key::V, "V", &["v"]),
    (Key::W, "W", &["w"]),
    (Key::X, "X", &["x"]),
    (Key::Y, "Y", &["y"]),
    (Key::Z, "Z", &["z"]),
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
    (Key::PlayPause, "PlayPause", &["playpause"]),
    (Key::Stop, "Stop", &["stop"]),
    (Key::PrevTrack, "PrevTrack", &["prevtrack"]),
    (Key::NextTrack, "NextTrack", &["nexttrack"]),
    (Key::F1, "F1", &["f1"]),
    (Key::F2, "F2", &["f2"]),
    (Key::F3, "F3", &["f3"]),
    (Key::F4, "F4", &["f4"]),
    (Key::F5, "F5", &["f5"]),
    (Key::F6, "F6", &["f6"]),
    (Key::F7, "F7", &["f7"]),
    (Key::F8, "F8", &["f8"]),
    (Key::F9, "F9", &["f9"]),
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
    (Key::F20, "F20", &["f20"]),
    (Key::F21, "F21", &["f21"]),
    (Key::F22, "F22", &["f22"]),
    (Key::F23, "F23", &["f23"]),
    (Key::F24, "F24", &["f24"]),
    (Key::Space, "Space", &["space", " "]),
    (Key::Return, "Return", &["return", "enter"]),
    (Key::Tab, "Tab", &["tab"]),
    (Key::Escape, "Escape", &["escape", "esc"]),
    (Key::Delete, "Delete", &["delete", "backspace"]),
    (
        Key::ForwardDelete,
        "ForwardDelete",
        &["forwarddelete", "del"],
    ),
    (Key::Insert, "Insert", &["insert", "ins"]),
    (Key::Pause, "Pause", &["pause", "break"]),
    (Key::Home, "Home", &["home"]),
    (Key::End, "End", &["end"]),
    (Key::PageUp, "PageUp", &["pageup"]),
    (Key::PageDown, "PageDown", &["pagedown"]),
    (Key::LeftArrow, "Left", &["left", "leftarrow"]),
    (Key::RightArrow, "Right", &["right", "rightarrow"]),
    (Key::UpArrow, "Up", &["up", "uparrow"]),
    (Key::DownArrow, "Down", &["down", "downarrow"]),
    (Key::Minus, "-", &["-", "minus"]),
    (Key::Equal, "=", &["=", "equal", "equals"]),
    (Key::LeftBracket, "[", &["[", "leftbracket"]),
    (Key::RightBracket, "]", &["]", "rightbracket"]),
    (Key::Backslash, "\\", &["\\", "backslash"]),
    (Key::Semicolon, ";", &[";", "semicolon"]),
    (Key::Quote, "'", &["'", "quote"]),
    (Key::Comma, ",", &[",", "comma"]),
    (Key::Period, ".", &[".", "period"]),
    (Key::Slash, "/", &["/", "slash"]),
    (Key::Grave, "`", &["`", "grave", "backtick"]),
    (Key::Section, "§", &["§", "section"]),
    (Key::JisYen, "¥", &["¥", "jisyen", "yen"]),
    (Key::JisUnderscore, "JisUnderscore", &["jisunderscore"]),
    (Key::JisEisu, "Eisu", &["eisu", "jiseisu", "英数"]),
    (Key::JisKana, "Kana", &["kana", "jiskana", "かな"]),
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
    (
        Key::KeypadDecimal,
        "KeypadDecimal",
        &["keypad.", "keypaddecimal"],
    ),
    (
        Key::KeypadMultiply,
        "KeypadMultiply",
        &["keypad*", "keypadmultiply"],
    ),
    (Key::KeypadPlus, "KeypadPlus", &["keypad+", "keypadplus"]),
    (Key::KeypadClear, "KeypadClear", &["keypadclear"]),
    (
        Key::KeypadDivide,
        "KeypadDivide",
        &["keypad/", "keypaddivide"],
    ),
    (Key::KeypadEnter, "KeypadEnter", &["keypadenter"]),
    (Key::KeypadMinus, "KeypadMinus", &["keypad-", "keypadminus"]),
    (
        Key::KeypadEquals,
        "KeypadEquals",
        &["keypad=", "keypadequals"],
    ),
    (Key::KeypadComma, "KeypadComma", &["keypad,", "keypadcomma"]),
    (Key::CapsLock, "CapsLock", &["capslock", "caps"]),
    (Key::ScrollLock, "ScrollLock", &["scrolllock", "scroll"]),
    (Key::NumLock, "NumLock", &["numlock"]),
    (
        Key::PrintScreen,
        "PrintScreen",
        &["printscreen", "prtsc", "sysrq"],
    ),
    (
        Key::ContextMenu,
        "ContextMenu",
        &["contextmenu", "menu", "apps", "application"],
    ),
    (
        Key::MouseLeft,
        "MouseLeft",
        &["mouseleft", "leftclick", "lmb", "mouse1"],
    ),
    (
        Key::MouseRight,
        "MouseRight",
        &["mouseright", "rightclick", "rmb", "mouse2"],
    ),
    (
        Key::MouseMiddle,
        "MouseMiddle",
        &["mousemiddle", "middleclick", "mmb", "mouse3"],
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
    (
        Key::Dictation,
        "Dictation",
        &["dictation", "voice", "globe"],
    ),
];

const MOD_ALIASES: &[(&str, Modifiers)] = &[
    ("cmd", Modifiers::CMD),
    ("command", Modifiers::CMD),
    ("meta", Modifiers::CMD),
    ("super", Modifiers::CMD),
    ("win", Modifiers::CMD),
    ("windows", Modifiers::CMD),
    ("shift", Modifiers::SHIFT),
    ("ctrl", Modifiers::CTRL),
    ("control", Modifiers::CTRL),
    ("opt", Modifiers::OPT),
    ("option", Modifiers::OPT),
    ("alt", Modifiers::OPT),
    ("fn", Modifiers::FN),
    ("function", Modifiers::FN),
    ("cmdleft", Modifiers::CMD_LEFT),
    ("cmd_left", Modifiers::CMD_LEFT),
    ("lcmd", Modifiers::CMD_LEFT),
    ("commandleft", Modifiers::CMD_LEFT),
    ("command_left", Modifiers::CMD_LEFT),
    ("lcommand", Modifiers::CMD_LEFT),
    ("superleft", Modifiers::CMD_LEFT),
    ("super_left", Modifiers::CMD_LEFT),
    ("winleft", Modifiers::CMD_LEFT),
    ("win_left", Modifiers::CMD_LEFT),
    ("windowsleft", Modifiers::CMD_LEFT),
    ("windows_left", Modifiers::CMD_LEFT),
    ("metaleft", Modifiers::CMD_LEFT),
    ("meta_left", Modifiers::CMD_LEFT),
    ("shiftleft", Modifiers::SHIFT_LEFT),
    ("shift_left", Modifiers::SHIFT_LEFT),
    ("lshift", Modifiers::SHIFT_LEFT),
    ("ctrlleft", Modifiers::CTRL_LEFT),
    ("ctrl_left", Modifiers::CTRL_LEFT),
    ("lctrl", Modifiers::CTRL_LEFT),
    ("controlleft", Modifiers::CTRL_LEFT),
    ("control_left", Modifiers::CTRL_LEFT),
    ("lcontrol", Modifiers::CTRL_LEFT),
    ("optleft", Modifiers::OPT_LEFT),
    ("opt_left", Modifiers::OPT_LEFT),
    ("lopt", Modifiers::OPT_LEFT),
    ("optionleft", Modifiers::OPT_LEFT),
    ("option_left", Modifiers::OPT_LEFT),
    ("loption", Modifiers::OPT_LEFT),
    ("altleft", Modifiers::OPT_LEFT),
    ("alt_left", Modifiers::OPT_LEFT),
    ("lalt", Modifiers::OPT_LEFT),
    ("cmdright", Modifiers::CMD_RIGHT),
    ("cmd_right", Modifiers::CMD_RIGHT),
    ("rcmd", Modifiers::CMD_RIGHT),
    ("commandright", Modifiers::CMD_RIGHT),
    ("command_right", Modifiers::CMD_RIGHT),
    ("rcommand", Modifiers::CMD_RIGHT),
    ("superright", Modifiers::CMD_RIGHT),
    ("super_right", Modifiers::CMD_RIGHT),
    ("winright", Modifiers::CMD_RIGHT),
    ("win_right", Modifiers::CMD_RIGHT),
    ("windowsright", Modifiers::CMD_RIGHT),
    ("windows_right", Modifiers::CMD_RIGHT),
    ("metaright", Modifiers::CMD_RIGHT),
    ("meta_right", Modifiers::CMD_RIGHT),
    ("shiftright", Modifiers::SHIFT_RIGHT),
    ("shift_right", Modifiers::SHIFT_RIGHT),
    ("rshift", Modifiers::SHIFT_RIGHT),
    ("ctrlright", Modifiers::CTRL_RIGHT),
    ("ctrl_right", Modifiers::CTRL_RIGHT),
    ("rctrl", Modifiers::CTRL_RIGHT),
    ("controlright", Modifiers::CTRL_RIGHT),
    ("control_right", Modifiers::CTRL_RIGHT),
    ("rcontrol", Modifiers::CTRL_RIGHT),
    ("optright", Modifiers::OPT_RIGHT),
    ("opt_right", Modifiers::OPT_RIGHT),
    ("ropt", Modifiers::OPT_RIGHT),
    ("optionright", Modifiers::OPT_RIGHT),
    ("option_right", Modifiers::OPT_RIGHT),
    ("roption", Modifiers::OPT_RIGHT),
    ("altright", Modifiers::OPT_RIGHT),
    ("alt_right", Modifiers::OPT_RIGHT),
    ("ralt", Modifiers::OPT_RIGHT),
    ("altgr", Modifiers::OPT_RIGHT),
];

use serde::de::value::StrDeserializer;
use serde::de::IntoDeserializer;
use serde::Deserialize;

fn de<'a, T: Deserialize<'a>>(s: &'a str) -> T {
    let d: StrDeserializer<'a, serde::de::value::Error> = s.into_deserializer();
    T::deserialize(d).expect("deserialize")
}

#[test]
fn key_table_display_and_aliases() {
    assert_eq!(KEY_ROWS.len(), 126);
    for (key, shown, aliases) in KEY_ROWS {
        assert_eq!(key.to_string(), *shown, "display of {key:?}");
        for alias in aliases.iter().filter(|a| !a.trim().is_empty()) {
            assert_eq!(alias.parse::<Key>().unwrap(), *key, "alias {alias}");
            assert_eq!(alias.to_uppercase().parse::<Key>().unwrap(), *key);
            assert_eq!(format!("  {alias} ").parse::<Key>().unwrap(), *key);
        }
        let via_display = shown.parse::<Key>();
        if aliases.contains(&shown.to_lowercase().as_str()) {
            assert_eq!(via_display.unwrap(), *key);
        } else {
            assert!(via_display.is_err(), "display {shown} should not parse");
        }
    }
}

#[test]
fn key_alias_sets_never_overlap() {
    let mut seen = std::collections::HashMap::new();
    for (key, _, aliases) in KEY_ROWS {
        for a in *aliases {
            assert!(seen.insert(*a, *key).is_none(), "duplicate alias {a}");
        }
    }
}

#[test]
fn unknown_key_reports_trimmed_original_text() {
    match "nope".parse::<Key>() {
        Err(Error::UnknownKey(s)) => assert_eq!(s, "nope"),
        other => panic!("{other:?}"),
    }
    match "  Nope ".parse::<Key>() {
        Err(Error::UnknownKey(s)) => assert_eq!(s, "Nope"),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        "Nope".parse::<Key>().unwrap_err().to_string(),
        "Unknown key: Nope"
    );
    assert!("".parse::<Key>().is_err());
    assert!(" ".parse::<Key>().is_err());
}

#[test]
fn key_deserializes_from_variant_name() {
    assert_eq!(de::<Key>("K"), Key::K);
    assert_eq!(de::<Key>("LeftArrow"), Key::LeftArrow);
    assert_eq!(de::<Key>("MouseX2"), Key::MouseX2);
}

#[test]
fn modifier_alias_table() {
    assert_eq!(MOD_ALIASES.len(), 79);
    for (name, expected) in MOD_ALIASES {
        assert_eq!(name.parse::<Modifiers>().unwrap(), *expected, "{name}");
        assert_eq!(name.to_uppercase().parse::<Modifiers>().unwrap(), *expected);
    }
}

#[test]
fn modifier_parsing_edges() {
    assert_eq!("".parse::<Modifiers>().unwrap(), Modifiers::empty());
    assert_eq!("   ".parse::<Modifiers>().unwrap(), Modifiers::empty());
    assert_eq!(
        "cmd++ shift ".parse::<Modifiers>().unwrap(),
        Modifiers::CMD | Modifiers::SHIFT
    );
    assert_eq!("+".parse::<Modifiers>().unwrap(), Modifiers::empty());
    match "cmd+k".parse::<Modifiers>() {
        Err(Error::UnknownModifier(s)) => assert_eq!(s, "k"),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        "bogus".parse::<Modifiers>().unwrap_err().to_string(),
        "Unknown modifier: bogus"
    );
}

#[test]
fn modifier_bit_layout() {
    assert_eq!(Modifiers::CMD_LEFT.bits(), 1);
    assert_eq!(Modifiers::SHIFT_LEFT.bits(), 2);
    assert_eq!(Modifiers::CTRL_LEFT.bits(), 4);
    assert_eq!(Modifiers::OPT_LEFT.bits(), 8);
    assert_eq!(Modifiers::FN.bits(), 16);
    assert_eq!(Modifiers::CMD_RIGHT.bits(), 32);
    assert_eq!(Modifiers::SHIFT_RIGHT.bits(), 64);
    assert_eq!(Modifiers::CTRL_RIGHT.bits(), 128);
    assert_eq!(Modifiers::OPT_RIGHT.bits(), 256);
    assert_eq!(Modifiers::CMD.bits(), 33);
    assert_eq!(Modifiers::OPT.bits(), 264);
}

#[test]
fn modifier_display_order_and_sides() {
    let m = Modifiers::empty();
    assert_eq!(m.to_string(), "");
    assert_eq!(Modifiers::CMD.to_string(), "Cmd");
    assert_eq!(
        (Modifiers::CMD | Modifiers::SHIFT | Modifiers::CTRL | Modifiers::OPT | Modifiers::FN)
            .to_string(),
        "Ctrl+Opt+Shift+Cmd+Fn"
    );
    assert_eq!(Modifiers::CMD_LEFT.to_string(), "CmdLeft");
    assert_eq!(Modifiers::CMD_RIGHT.to_string(), "CmdRight");
    assert_eq!(Modifiers::SHIFT_LEFT.to_string(), "ShiftLeft");
    assert_eq!(Modifiers::SHIFT_RIGHT.to_string(), "ShiftRight");
    assert_eq!(Modifiers::CTRL_LEFT.to_string(), "CtrlLeft");
    assert_eq!(Modifiers::CTRL_RIGHT.to_string(), "CtrlRight");
    assert_eq!(Modifiers::OPT_LEFT.to_string(), "OptLeft");
    assert_eq!(Modifiers::OPT_RIGHT.to_string(), "OptRight");
    assert_eq!(
        (Modifiers::CTRL_RIGHT | Modifiers::CMD_LEFT).to_string(),
        "CtrlRight+CmdLeft"
    );
}

#[test]
fn modifier_matching_table() {
    use Modifiers as M;
    let cases: &[(M, M, bool)] = &[
        (M::CMD, M::CMD_LEFT, true),
        (M::CMD, M::CMD_RIGHT, true),
        (M::CMD, M::CMD, true),
        (M::CMD, M::empty(), false),
        (M::CMD, M::CMD_LEFT | M::SHIFT_LEFT, false),
        (M::CMD_LEFT, M::CMD_LEFT, true),
        (M::CMD_LEFT, M::CMD_RIGHT, false),
        (M::CMD_LEFT, M::CMD, true),
        (M::CMD_RIGHT, M::CMD_LEFT, false),
        (M::empty(), M::empty(), true),
        (M::empty(), M::SHIFT_RIGHT, false),
        (M::empty(), M::FN, false),
        (M::FN, M::FN, true),
        (M::FN, M::empty(), false),
        (M::CMD | M::SHIFT, M::CMD_LEFT | M::SHIFT_RIGHT, true),
        (M::CMD | M::SHIFT, M::CMD_LEFT, false),
        (M::CTRL | M::OPT, M::CTRL_RIGHT | M::OPT_LEFT, true),
        (M::OPT_RIGHT | M::FN, M::OPT_RIGHT | M::FN, true),
        (M::OPT_RIGHT | M::FN, M::OPT_RIGHT, false),
    ];
    for (pattern, event, want) in cases {
        assert_eq!(pattern.matches(*event), *want, "{pattern:?} vs {event:?}");
    }
}

#[test]
fn modifiers_deserialize_flag_names() {
    assert_eq!(
        de::<Modifiers>("CMD_LEFT | FN"),
        Modifiers::CMD_LEFT | Modifiers::FN
    );
}

#[test]
fn hotkey_construction_rules() {
    assert!(matches!(
        Hotkey::new(Modifiers::empty(), None),
        Err(Error::EmptyHotkey)
    ));
    assert_eq!(
        Error::EmptyHotkey.to_string(),
        "Hotkey cannot be empty (must have at least a key or modifiers)"
    );
    let h = Hotkey::new(Modifiers::CMD, Key::K).unwrap();
    assert_eq!((h.modifiers, h.key), (Modifiers::CMD, Some(Key::K)));
    let bare = Hotkey::new(Modifiers::FN, Key::Dictation).unwrap();
    assert_eq!(bare.modifiers, Modifiers::empty());
    assert_eq!(
        bare,
        Hotkey::new(Modifiers::empty(), Key::Dictation).unwrap()
    );
    let kept = Hotkey::new(Modifiers::FN | Modifiers::CMD, Key::Dictation).unwrap();
    assert_eq!(kept.modifiers, Modifiers::CMD);
    let fn_only = Hotkey::new(Modifiers::FN, None).unwrap();
    assert_eq!(fn_only.modifiers, Modifiers::FN);
}

#[test]
fn hotkey_display_forms() {
    let show = |s: &str| s.parse::<Hotkey>().unwrap().to_string();
    assert_eq!(show("cmd+shift+k"), "Shift+Cmd+K");
    assert_eq!(show("f1"), "F1");
    assert_eq!(show("ctrl+alt+delete"), "Ctrl+Opt+Delete");
    assert_eq!(show("cmd+shift"), "Shift+Cmd");
    assert_eq!(show("rcmd+space"), "CmdRight+Space");
    assert_eq!(show("fn"), "Fn");
    let raw = Hotkey {
        modifiers: Modifiers::empty(),
        key: None,
    };
    assert_eq!(raw.to_string(), "(none)");
    assert_eq!(
        "Cmd+Shift+K"
            .parse::<Hotkey>()
            .unwrap()
            .to_lowercase_string(),
        "shift+cmd+k"
    );
}

#[test]
fn hotkey_native_strings() {
    let native = |s: &str| s.parse::<Hotkey>().unwrap().to_native_string();
    assert_eq!(native("f5"), "f5");
    assert_eq!(native("space"), "space");
    assert_eq!(native("dictation"), "dictation");
    assert_eq!(native("fn+dictation"), "dictation");
    assert_eq!(native("lctrl+left"), "ctrl_left+left");
    assert_eq!(native("rshift+k"), "shift_right+k");
    #[cfg(target_os = "macos")]
    {
        assert_eq!(native("cmd+shift+k"), "shift+command+k");
        assert_eq!(
            native("ctrl+alt+shift+cmd+a"),
            "ctrl+option+shift+command+a"
        );
        assert_eq!(native("ropt+lcmd"), "option_right+command_left");
        assert_eq!(native("fn+f5"), "fn+f5");
        assert_eq!(native("fn"), "fn");
        assert_eq!(native("cmd+shift"), "shift+command");
    }
    #[cfg(not(target_os = "macos"))]
    {
        assert_eq!(native("cmd+shift+k"), "shift+super+k");
        assert_eq!(native("ctrl+alt+shift+cmd+a"), "ctrl+alt+shift+super+a");
        assert_eq!(native("fn+f5"), "f5");
    }
}

#[test]
fn hotkey_parse_errors_and_edges() {
    assert!(matches!("".parse::<Hotkey>(), Err(Error::EmptyHotkey)));
    assert!(matches!("   ".parse::<Hotkey>(), Err(Error::EmptyHotkey)));
    assert!(matches!("+".parse::<Hotkey>(), Err(Error::EmptyHotkey)));
    match "cmd+k+j".parse::<Hotkey>() {
        Err(Error::InvalidHotkeyFormat(s)) => {
            assert_eq!(s, "Multiple keys specified: already have a key, found 'j'")
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!("cmd+bogus".parse::<Hotkey>(), Err(Error::UnknownKey(s)) if s == "bogus"));
    assert_eq!(
        "Cmd + Shift + K".parse::<Hotkey>().unwrap(),
        "shift+cmd+k".parse::<Hotkey>().unwrap()
    );
    assert_eq!(
        "cmd++k".parse::<Hotkey>().unwrap(),
        Hotkey::new(Modifiers::CMD, Key::K).unwrap()
    );
    let kp: Hotkey = "KeypadPlus".parse().unwrap();
    assert_eq!(kp.key, Some(Key::KeypadPlus));
}

#[test]
fn hotkey_matching_rules() {
    let h = Hotkey::new(Modifiers::CMD, Key::K).unwrap();
    assert!(h.matches(Modifiers::CMD_LEFT, Some(Key::K)));
    assert!(!h.matches(Modifiers::CMD_LEFT, Some(Key::J)));
    assert!(!h.matches(Modifiers::CMD_LEFT, None));
    let only = Hotkey::new(Modifiers::CMD, None).unwrap();
    assert!(only.matches(Modifiers::CMD_RIGHT, None));
    assert!(!only.matches(Modifiers::CMD_RIGHT, Some(Key::K)));
    let dict = Hotkey::new(Modifiers::empty(), Key::Dictation).unwrap();
    assert!(dict.matches(Modifiers::FN, Some(Key::Dictation)));
    assert!(dict.matches(Modifiers::empty(), Some(Key::Dictation)));
    assert!(!dict.matches(Modifiers::SHIFT_LEFT, Some(Key::Dictation)));
    // macOS flags every arrow press with Fn, held or not.
    let left = Hotkey::new(Modifiers::empty(), Key::LeftArrow).unwrap();
    assert!(left.matches(Modifiers::FN, Some(Key::LeftArrow)));
    assert!(left.matches(Modifiers::empty(), Some(Key::LeftArrow)));
    assert!(!left.matches(Modifiers::FN | Modifiers::SHIFT_LEFT, Some(Key::LeftArrow)));
}

#[test]
fn key_event_to_hotkey() {
    let ev = KeyEvent {
        modifiers: Modifiers::CMD_LEFT,
        key: Some(Key::K),
        is_key_down: true,
        changed_modifier: None,
    };
    assert_eq!(
        ev.as_hotkey().unwrap(),
        "cmd_left+k".parse::<Hotkey>().unwrap()
    );
    let empty = KeyEvent {
        modifiers: Modifiers::empty(),
        key: None,
        is_key_down: false,
        changed_modifier: Some(Modifiers::CMD_LEFT),
    };
    assert!(matches!(empty.as_hotkey(), Err(Error::EmptyHotkey)));
    let dict = KeyEvent {
        modifiers: Modifiers::FN,
        key: Some(Key::Dictation),
        is_key_down: true,
        changed_modifier: None,
    };
    assert_eq!(dict.as_hotkey().unwrap().modifiers, Modifiers::empty());
}

#[test]
fn hotkey_id_exposes_number() {
    let id = crate::HotkeyId(9);
    assert_eq!(id.as_u32(), 9);
    assert_eq!(crate::HotkeyId(4), crate::HotkeyId(4));
    assert_ne!(crate::HotkeyId(4), crate::HotkeyId(5));
    assert_eq!(format!("{:?}", crate::HotkeyId(4)), "HotkeyId(4)");
    let d: serde::de::value::U32Deserializer<serde::de::value::Error> = 12u32.into_deserializer();
    assert_eq!(crate::HotkeyId::deserialize(d).unwrap().as_u32(), 12);
}

#[test]
fn error_messages_are_stable() {
    let id = crate::HotkeyId(3);
    let cases: Vec<(Error, &str)> = vec![
        (Error::AccessibilityNotGranted, "Accessibility permission not granted. Please enable it in System Settings > Privacy & Security > Accessibility"),
        (Error::EventTapCreationFailed("x".into()), "Failed to create event tap: x"),
        (Error::HotkeyNotFound(id), "Hotkey with id HotkeyId(3) not found"),
        (Error::HotkeyAlreadyRegistered("a".into()), "Hotkey already registered: a"),
        (Error::EventLoopNotRunning, "Event loop not running"),
        (Error::Timeout, "Operation timed out"),
        (Error::Platform("p".into()), "Platform error: p"),
        (Error::EmptyHotkey, "Hotkey cannot be empty (must have at least a key or modifiers)"),
        (Error::InvalidHotkeyFormat("f".into()), "Invalid hotkey format: f"),
        (Error::UnknownKey("k".into()), "Unknown key: k"),
        (Error::UnknownModifier("m".into()), "Unknown modifier: m"),
        (Error::MutexPoisoned, "Internal error: Mutex poisoned"),
    ];
    for (err, text) in cases {
        assert_eq!(err.to_string(), text);
    }
    let io: Error = std::io::Error::new(std::io::ErrorKind::Other, "boom").into();
    assert_eq!(io.to_string(), "IO error: boom");
    assert!(matches!(io, Error::Io(_)));
}

#[test]
fn modifier_native_words_are_pinned() {
    let (opt, cmd) = if cfg!(target_os = "macos") {
        ("option", "command")
    } else {
        ("alt", "super")
    };
    let families = [
        (Modifiers::CTRL, "ctrl"),
        (Modifiers::OPT, opt),
        (Modifiers::SHIFT, "shift"),
        (Modifiers::CMD, cmd),
        (Modifiers::FN, "fn"),
    ];
    for bits in 0u32..32 {
        let mut mods = Modifiers::empty();
        let mut expected: Vec<&str> = Vec::new();
        for (i, (m, word)) in families.iter().enumerate() {
            if bits & (1 << i) != 0 {
                mods |= *m;
                expected.push(word);
            }
        }
        assert_eq!(mods.native_words(), expected, "bits {bits:#07b}");
    }
    assert!(Modifiers::CTRL_LEFT.native_words().is_empty());
    assert_eq!(
        (Modifiers::CTRL_LEFT | Modifiers::FN).native_words(),
        vec!["fn"]
    );
}

#[test]
fn only_mouse_buttons_are_mouse() {
    for key in [
        Key::MouseLeft,
        Key::MouseMiddle,
        Key::MouseRight,
        Key::MouseX1,
        Key::MouseX2,
    ] {
        assert!(key.is_mouse(), "{key}");
    }
    for key in [Key::A, Key::Space, Key::F1, Key::Dictation, Key::KeypadPlus] {
        assert!(!key.is_mouse(), "{key}");
    }
}
