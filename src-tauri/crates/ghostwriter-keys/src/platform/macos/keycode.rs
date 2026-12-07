//! Translation from macOS virtual keycodes (HIToolbox `kVK_*`) to this
//! crate's keys and modifiers, plus the CGEventFlags probes the tap needs.

use crate::types::{Key, Modifiers};
use objc2_core_graphics::CGEventFlags;

/// A macOS virtual keycode.
pub type CGKeyCode = u16;

/// Keycodes that produce a [`Key`], sorted by code.
///
/// Notes: 0x6E (context menu) has no kVK constant but is what SDL, GLFW and
/// Chromium all see for the PC Application key; 0x72 ("Help") is the Insert
/// key on external keyboards; 0xB0 is the dictation/mic key and the Globe key
/// when configured for dictation, delivered as an ordinary key pair with the
/// secondary-Fn flag set.
static KEYS: [(CGKeyCode, Key); 109] = [
    (0x00, Key::A),
    (0x01, Key::S),
    (0x02, Key::D),
    (0x03, Key::F),
    (0x04, Key::H),
    (0x05, Key::G),
    (0x06, Key::Z),
    (0x07, Key::X),
    (0x08, Key::C),
    (0x09, Key::V),
    (0x0A, Key::Section),
    (0x0B, Key::B),
    (0x0C, Key::Q),
    (0x0D, Key::W),
    (0x0E, Key::E),
    (0x0F, Key::R),
    (0x10, Key::Y),
    (0x11, Key::T),
    (0x12, Key::Num1),
    (0x13, Key::Num2),
    (0x14, Key::Num3),
    (0x15, Key::Num4),
    (0x16, Key::Num6),
    (0x17, Key::Num5),
    (0x18, Key::Equal),
    (0x19, Key::Num9),
    (0x1A, Key::Num7),
    (0x1B, Key::Minus),
    (0x1C, Key::Num8),
    (0x1D, Key::Num0),
    (0x1E, Key::RightBracket),
    (0x1F, Key::O),
    (0x20, Key::U),
    (0x21, Key::LeftBracket),
    (0x22, Key::I),
    (0x23, Key::P),
    (0x24, Key::Return),
    (0x25, Key::L),
    (0x26, Key::J),
    (0x27, Key::Quote),
    (0x28, Key::K),
    (0x29, Key::Semicolon),
    (0x2A, Key::Backslash),
    (0x2B, Key::Comma),
    (0x2C, Key::Slash),
    (0x2D, Key::N),
    (0x2E, Key::M),
    (0x2F, Key::Period),
    (0x30, Key::Tab),
    (0x31, Key::Space),
    (0x32, Key::Grave),
    (0x33, Key::Delete),
    (0x35, Key::Escape),
    (0x39, Key::CapsLock),
    (0x40, Key::F17),
    (0x41, Key::KeypadDecimal),
    (0x43, Key::KeypadMultiply),
    (0x45, Key::KeypadPlus),
    (0x47, Key::KeypadClear),
    (0x4B, Key::KeypadDivide),
    (0x4C, Key::KeypadEnter),
    (0x4E, Key::KeypadMinus),
    (0x4F, Key::F18),
    (0x50, Key::F19),
    (0x51, Key::KeypadEquals),
    (0x52, Key::Keypad0),
    (0x53, Key::Keypad1),
    (0x54, Key::Keypad2),
    (0x55, Key::Keypad3),
    (0x56, Key::Keypad4),
    (0x57, Key::Keypad5),
    (0x58, Key::Keypad6),
    (0x59, Key::Keypad7),
    (0x5A, Key::F20),
    (0x5B, Key::Keypad8),
    (0x5C, Key::Keypad9),
    (0x5D, Key::JisYen),
    (0x5E, Key::JisUnderscore),
    (0x5F, Key::KeypadComma),
    (0x60, Key::F5),
    (0x61, Key::F6),
    (0x62, Key::F7),
    (0x63, Key::F3),
    (0x64, Key::F8),
    (0x65, Key::F9),
    (0x66, Key::JisEisu),
    (0x67, Key::F11),
    (0x68, Key::JisKana),
    (0x69, Key::F13),
    (0x6A, Key::F16),
    (0x6B, Key::F14),
    (0x6D, Key::F10),
    (0x6E, Key::ContextMenu),
    (0x6F, Key::F12),
    (0x71, Key::F15),
    (0x72, Key::Insert),
    (0x73, Key::Home),
    (0x74, Key::PageUp),
    (0x75, Key::ForwardDelete),
    (0x76, Key::F4),
    (0x77, Key::End),
    (0x78, Key::F2),
    (0x79, Key::PageDown),
    (0x7A, Key::F1),
    (0x7B, Key::LeftArrow),
    (0x7C, Key::RightArrow),
    (0x7D, Key::DownArrow),
    (0x7E, Key::UpArrow),
    (0xB0, Key::Dictation),
];

/// Modifier keycodes (left and right pairs, plus Fn), sorted by code.
static MODIFIER_KEYS: [(CGKeyCode, Modifiers); 9] = [
    (0x36, Modifiers::CMD_RIGHT),
    (0x37, Modifiers::CMD_LEFT),
    (0x38, Modifiers::SHIFT_LEFT),
    (0x3A, Modifiers::OPT_LEFT),
    (0x3B, Modifiers::CTRL_LEFT),
    (0x3C, Modifiers::SHIFT_RIGHT),
    (0x3D, Modifiers::OPT_RIGHT),
    (0x3E, Modifiers::CTRL_RIGHT),
    (0x3F, Modifiers::FN),
];

fn lookup<T: Copy>(table: &[(CGKeyCode, T)], code: CGKeyCode) -> Option<T> {
    table
        .binary_search_by_key(&code, |(c, _)| *c)
        .ok()
        .map(|i| table[i].1)
}

/// The key a virtual keycode stands for, if this crate models it.
pub fn keycode_to_key(keycode: CGKeyCode) -> Option<Key> {
    lookup(&KEYS, keycode)
}

/// The side-specific modifier flag a modifier keycode toggles.
pub fn keycode_to_modifier(keycode: CGKeyCode) -> Option<Modifiers> {
    lookup(&MODIFIER_KEYS, keycode)
}

/// Whether the flags carry the Fn bit. Cmd, Shift, Ctrl and Opt appear in
/// flags without a side, so only Fn is read from here; the sides come from
/// tracked keycodes.
pub fn flags_have_fn(flags: CGEventFlags) -> bool {
    flags.contains(CGEventFlags::MaskSecondaryFn)
}

/// Whether the flags show Caps Lock engaged.
pub fn flags_have_alpha_shift(flags: CGEventFlags) -> bool {
    flags.contains(CGEventFlags::MaskAlphaShift)
}
