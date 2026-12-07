//! Pinned keycode tables for the macOS backend.

use super::keycode::{keycode_to_key, keycode_to_modifier};
use crate::types::{Key, Modifiers};

const KEY_CODES: &[(u16, Key)] = &[
    (0x00, Key::A),
    (0x0B, Key::B),
    (0x08, Key::C),
    (0x02, Key::D),
    (0x0E, Key::E),
    (0x03, Key::F),
    (0x05, Key::G),
    (0x04, Key::H),
    (0x22, Key::I),
    (0x26, Key::J),
    (0x28, Key::K),
    (0x25, Key::L),
    (0x2E, Key::M),
    (0x2D, Key::N),
    (0x1F, Key::O),
    (0x23, Key::P),
    (0x0C, Key::Q),
    (0x0F, Key::R),
    (0x01, Key::S),
    (0x11, Key::T),
    (0x20, Key::U),
    (0x09, Key::V),
    (0x0D, Key::W),
    (0x07, Key::X),
    (0x10, Key::Y),
    (0x06, Key::Z),
    (0x1D, Key::Num0),
    (0x12, Key::Num1),
    (0x13, Key::Num2),
    (0x14, Key::Num3),
    (0x15, Key::Num4),
    (0x17, Key::Num5),
    (0x16, Key::Num6),
    (0x1A, Key::Num7),
    (0x1C, Key::Num8),
    (0x19, Key::Num9),
    (0x7A, Key::F1),
    (0x78, Key::F2),
    (0x63, Key::F3),
    (0x76, Key::F4),
    (0x60, Key::F5),
    (0x61, Key::F6),
    (0x62, Key::F7),
    (0x64, Key::F8),
    (0x65, Key::F9),
    (0x6D, Key::F10),
    (0x67, Key::F11),
    (0x6F, Key::F12),
    (0x69, Key::F13),
    (0x6B, Key::F14),
    (0x71, Key::F15),
    (0x6A, Key::F16),
    (0x40, Key::F17),
    (0x4F, Key::F18),
    (0x50, Key::F19),
    (0x5A, Key::F20),
    (0x6E, Key::ContextMenu),
    (0x31, Key::Space),
    (0x24, Key::Return),
    (0x30, Key::Tab),
    (0x35, Key::Escape),
    (0x33, Key::Delete),
    (0x75, Key::ForwardDelete),
    (0x72, Key::Insert),
    (0x73, Key::Home),
    (0x77, Key::End),
    (0x74, Key::PageUp),
    (0x79, Key::PageDown),
    (0x7B, Key::LeftArrow),
    (0x7C, Key::RightArrow),
    (0x7E, Key::UpArrow),
    (0x7D, Key::DownArrow),
    (0x1B, Key::Minus),
    (0x18, Key::Equal),
    (0x21, Key::LeftBracket),
    (0x1E, Key::RightBracket),
    (0x2A, Key::Backslash),
    (0x29, Key::Semicolon),
    (0x27, Key::Quote),
    (0x2B, Key::Comma),
    (0x2F, Key::Period),
    (0x2C, Key::Slash),
    (0x32, Key::Grave),
    (0x0A, Key::Section),
    (0x52, Key::Keypad0),
    (0x53, Key::Keypad1),
    (0x54, Key::Keypad2),
    (0x55, Key::Keypad3),
    (0x56, Key::Keypad4),
    (0x57, Key::Keypad5),
    (0x58, Key::Keypad6),
    (0x59, Key::Keypad7),
    (0x5B, Key::Keypad8),
    (0x5C, Key::Keypad9),
    (0x41, Key::KeypadDecimal),
    (0x43, Key::KeypadMultiply),
    (0x45, Key::KeypadPlus),
    (0x47, Key::KeypadClear),
    (0x4B, Key::KeypadDivide),
    (0x4C, Key::KeypadEnter),
    (0x4E, Key::KeypadMinus),
    (0x51, Key::KeypadEquals),
    (0x5D, Key::JisYen),
    (0x5E, Key::JisUnderscore),
    (0x5F, Key::KeypadComma),
    (0x66, Key::JisEisu),
    (0x68, Key::JisKana),
    (0x39, Key::CapsLock),
    (0xB0, Key::Dictation),
];

const MODIFIER_CODES: &[(u16, Modifiers)] = &[
    (0x37, Modifiers::CMD_LEFT),
    (0x36, Modifiers::CMD_RIGHT),
    (0x38, Modifiers::SHIFT_LEFT),
    (0x3C, Modifiers::SHIFT_RIGHT),
    (0x3B, Modifiers::CTRL_LEFT),
    (0x3E, Modifiers::CTRL_RIGHT),
    (0x3A, Modifiers::OPT_LEFT),
    (0x3D, Modifiers::OPT_RIGHT),
    (0x3F, Modifiers::FN),
];

#[test]
fn every_mapped_keycode_resolves() {
    assert_eq!(KEY_CODES.len(), 109);
    for (code, key) in KEY_CODES {
        assert_eq!(keycode_to_key(*code), Some(*key), "keycode {code:#x}");
    }
}

#[test]
fn every_modifier_keycode_resolves() {
    assert_eq!(MODIFIER_CODES.len(), 9);
    for (code, modifier) in MODIFIER_CODES {
        assert_eq!(
            keycode_to_modifier(*code),
            Some(*modifier),
            "keycode {code:#x}"
        );
    }
}

#[test]
fn everything_else_is_unmapped() {
    let keys: std::collections::HashSet<u16> = KEY_CODES.iter().map(|(c, _)| *c).collect();
    let mods: std::collections::HashSet<u16> = MODIFIER_CODES.iter().map(|(c, _)| *c).collect();
    for code in 0..=0x1FFu16 {
        if !keys.contains(&code) {
            assert_eq!(keycode_to_key(code), None, "keycode {code:#x}");
        }
        if !mods.contains(&code) {
            assert_eq!(keycode_to_modifier(code), None, "keycode {code:#x}");
        }
    }
}

#[test]
fn keys_and_modifiers_do_not_share_codes() {
    for (code, _) in MODIFIER_CODES {
        assert_eq!(keycode_to_key(*code), None);
    }
}

#[test]
fn flag_helpers_read_their_bits() {
    use objc2_core_graphics::CGEventFlags as F;
    assert!(super::keycode::flags_have_fn(F::MaskSecondaryFn));
    assert!(!super::keycode::flags_have_fn(F::MaskCommand));
    assert!(super::keycode::flags_have_alpha_shift(
        F::MaskAlphaShift | F::MaskShift
    ));
    assert!(!super::keycode::flags_have_alpha_shift(F::MaskShift));
}
