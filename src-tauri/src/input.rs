use enigo::{Direction, Enigo, Key, Keyboard, Mouse, Settings};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

use crate::settings::{AutoSubmitKey, PasteMethod};

#[cfg(target_os = "macos")]
mod macos {
    use super::Key;
    use log::{debug, warn};
    use std::ffi::c_void;

    type TisInputSourceRef = *const c_void;
    type CfDataRef = *const c_void;
    type CfStringRef = *const c_void;

    // kVK_ANSI_V. This is the behavior Ghostwriter used before layout-aware
    // resolution and remains the safest fallback if macOS cannot expose the
    // active layout.
    const ANSI_V_KEYCODE: u16 = 9;
    const KEYCODE_COUNT: u16 = 128;
    const UC_KEY_ACTION_DISPLAY: u16 = 3;
    const UC_KEY_TRANSLATE_NO_DEAD_KEYS_MASK: u32 = 1;
    // Carbon's cmdKey is bit 8. UCKeyTranslate expects Carbon modifiers shifted
    // right by 8, so Command is represented by bit 0 here.
    const COMMAND_MODIFIER_STATE: u32 = 1;

    #[link(name = "Carbon", kind = "framework")]
    unsafe extern "C" {
        fn TISCopyCurrentKeyboardLayoutInputSource() -> TisInputSourceRef;
        fn TISGetInputSourceProperty(
            input_source: TisInputSourceRef,
            property_key: CfStringRef,
        ) -> CfDataRef;
        static kTISPropertyUnicodeKeyLayoutData: CfStringRef;
        fn UCKeyTranslate(
            key_layout: *const u8,
            virtual_key_code: u16,
            key_action: u16,
            modifier_key_state: u32,
            keyboard_type: u32,
            key_translate_options: u32,
            dead_key_state: *mut u32,
            max_string_length: usize,
            actual_string_length: *mut usize,
            unicode_string: *mut u16,
        ) -> i32;
        fn LMGetKbdType() -> u8;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFDataGetBytePtr(data: CfDataRef) -> *const u8;
        fn CFRelease(value: *const c_void);
    }

    struct InputSource(TisInputSourceRef);

    impl Drop for InputSource {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: TISCopyCurrentKeyboardLayoutInputSource returned this
                // retained reference, so this balances that ownership.
                unsafe { CFRelease(self.0) };
            }
        }
    }

    fn find_keycode(mut matches: impl FnMut(u16) -> bool) -> Option<u16> {
        (0..KEYCODE_COUNT).find(|&keycode| matches(keycode))
    }

    /// Resolves the physical key that macOS interprets as `v` while Command is
    /// held. Including Command is important: non-Latin layouts commonly map
    /// Cmd shortcuts to their ANSI equivalents, while standard Dvorak does not.
    ///
    /// TIS APIs must run on the main thread; paste reaches this via
    /// `clipboard::with_enigo`, which hops there.
    fn resolve_command_v_keycode() -> Result<u16, String> {
        // SAFETY: This function is called on the macOS main thread. The returned
        // source follows the Create Rule and is released by InputSource::drop.
        let source = InputSource(unsafe { TISCopyCurrentKeyboardLayoutInputSource() });
        if source.0.is_null() {
            return Err("macOS returned no current keyboard layout input source".into());
        }

        // SAFETY: The source remains retained for the duration of the scan and
        // the property constant is provided by Carbon.
        let layout_data =
            unsafe { TISGetInputSourceProperty(source.0, kTISPropertyUnicodeKeyLayoutData) };
        if layout_data.is_null() {
            return Err("current macOS keyboard layout has no Unicode layout data".into());
        }

        // SAFETY: layout_data is a CFData owned by the retained input source and
        // remains valid until source is dropped after the scan.
        let layout = unsafe { CFDataGetBytePtr(layout_data) };
        if layout.is_null() {
            return Err("current macOS keyboard layout data is empty".into());
        }

        // SAFETY: LMGetKbdType has no arguments and returns the current physical
        // keyboard type used by UCKeyTranslate.
        let keyboard_type = unsafe { LMGetKbdType() } as u32;
        let keycode = find_keycode(|keycode| {
            let mut dead_key_state = 0;
            let mut chars = [0_u16; 4];
            let mut length = 0_usize;

            // SAFETY: layout points to valid UCKeyboardLayout bytes while source
            // is retained. All output pointers reference initialized local
            // storage of the declared sizes.
            let status = unsafe {
                UCKeyTranslate(
                    layout,
                    keycode,
                    UC_KEY_ACTION_DISPLAY,
                    COMMAND_MODIFIER_STATE,
                    keyboard_type,
                    UC_KEY_TRANSLATE_NO_DEAD_KEYS_MASK,
                    &mut dead_key_state,
                    chars.len(),
                    &mut length,
                    chars.as_mut_ptr(),
                )
            };

            status == 0 && length == 1 && chars[0] == u16::from(b'v')
        })
        .ok_or_else(|| "could not map Cmd+V in the current macOS keyboard layout".to_string())?;

        Ok(keycode)
    }

    pub(super) fn command_v_key() -> Key {
        match resolve_command_v_keycode() {
            Ok(keycode) => {
                debug!("Resolved Cmd+V for the active macOS layout to keycode {keycode}");
                Key::Other(u32::from(keycode))
            }
            Err(error) => {
                warn!(
                    "Could not resolve Cmd+V for the active macOS layout ({error}); using ANSI V keycode {ANSI_V_KEYCODE}"
                );
                Key::Other(u32::from(ANSI_V_KEYCODE))
            }
        }
    }
}

/// Wrapper for Enigo to store in Tauri's managed state.
/// Enigo is wrapped in a Mutex since it requires mutable access.
pub struct EnigoState(pub Mutex<Enigo>);

impl EnigoState {
    pub fn new() -> Result<Self, String> {
        let settings = Settings {
            windows_dw_extra_info: Some(ghostwriter_keys::OWN_INPUT_MARK),
            ..Settings::default()
        };
        let enigo =
            Enigo::new(&settings).map_err(|e| format!("Failed to initialize Enigo: {}", e))?;
        Ok(Self(Mutex::new(enigo)))
    }
}

/// Get the current mouse cursor position using the managed Enigo instance.
/// Returns None if the state is not available or if getting the location fails.
pub fn get_cursor_position(app_handle: &AppHandle) -> Option<(i32, i32)> {
    let enigo_state = app_handle.try_state::<EnigoState>()?;
    let enigo = enigo_state.0.lock().ok()?;
    enigo.location().ok()
}

/// How long after sent keys go up a shortcut on them can still be reported.
const CHORD_ECHO: Duration = Duration::from_millis(150);

/// Keys Ghostwriter presses itself.
#[derive(Clone, Copy)]
pub(crate) enum OwnKeys {
    Paste(PasteMethod),
    Send(AutoSubmitKey),
    /// Text typed key by key, with Shift for its capitals.
    Typing,
}

/// Keys lately sent, and when that ended.
struct Chord {
    keys: OwnKeys,
    ended: Option<Instant>,
}

/// The paste keys can still be coming back while the Send keys go out.
static CHORDS: Mutex<Vec<Chord>> = Mutex::new(Vec::new());

/// Held while the keys are being sent.
pub(crate) struct SendingChord;

pub(crate) fn sending_chord(keys: OwnKeys) -> SendingChord {
    let now = Instant::now();
    let mut chords = CHORDS.lock().unwrap_or_else(PoisonError::into_inner);
    chords.retain(|chord| chord.recent(now));
    chords.push(Chord { keys, ended: None });
    SendingChord
}

impl Drop for SendingChord {
    fn drop(&mut self) {
        let mut chords = CHORDS.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(chord) = chords.iter_mut().rfind(|chord| chord.ended.is_none()) {
            chord.ended = Some(Instant::now());
        }
    }
}

impl Chord {
    fn recent(&self, now: Instant) -> bool {
        self.ended
            .is_none_or(|ended| now.saturating_duration_since(ended) < CHORD_ECHO)
    }

    /// Whether these keys set off a shortcut on `keys`: the whole chord, or the
    /// modifiers of it that go down first.
    fn echoes(&self, keys: &str, now: Instant) -> bool {
        let mac = cfg!(target_os = "macos");
        let sent = match self.keys {
            OwnKeys::Paste(PasteMethod::CtrlV) if mac => "command+v",
            OwnKeys::Paste(PasteMethod::CtrlV) => "ctrl+v",
            OwnKeys::Paste(PasteMethod::CtrlShiftV) if mac => "command+shift+v",
            OwnKeys::Paste(PasteMethod::CtrlShiftV) => "ctrl+shift+v",
            OwnKeys::Paste(PasteMethod::ShiftInsert) => "shift+insert",
            OwnKeys::Paste(_) => return false,
            OwnKeys::Send(AutoSubmitKey::Enter) => "enter",
            OwnKeys::Send(AutoSubmitKey::CtrlEnter) => "ctrl+enter",
            OwnKeys::Send(AutoSubmitKey::CmdEnter) => "command+enter",
            OwnKeys::Typing => return self.recent(now) && is_typed(keys),
        };
        self.recent(now)
            && (crate::shortcut::fires_within(keys, sent) || crate::shortcut::same_keys(keys, sent))
    }
}

/// Whether typing a text can press `keys`: a character, Shift, or both.
fn is_typed(keys: &str) -> bool {
    keys.split('+')
        .map(|key| key.trim().to_lowercase())
        .all(|key| {
            // Tauri's shortcuts name a key by its place: "KeyA", "Digit1".
            let placed = ["key", "digit"]
                .iter()
                .find_map(|place| key.strip_prefix(place))
                .is_some_and(|rest| rest.chars().count() == 1);
            placed
                || key.chars().count() == 1
                || key.starts_with("shift")
                || key.ends_with("shift")
                || matches!(
                    key.as_str(),
                    "space"
                        | "enter"
                        | "return"
                        | "tab"
                        | "apostrophe"
                        | "backquote"
                        | "backslash"
                        | "backtick"
                        | "bracketleft"
                        | "bracketright"
                        | "comma"
                        | "dot"
                        | "equal"
                        | "equals"
                        | "grave"
                        | "intlbackslash"
                        | "leftbracket"
                        | "minus"
                        | "period"
                        | "quote"
                        | "rightbracket"
                        | "section"
                        | "semicolon"
                        | "slash"
                )
        })
}

/// Whether a press of `keys` is Ghostwriter's own keys coming back: the system
/// reports a shortcut for keys an app sends as well, and answering a paste with
/// a paste would never end.
pub(crate) fn is_own_chord(keys: &str) -> bool {
    let now = Instant::now();
    CHORDS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .any(|chord| chord.echoes(keys, now))
}

/// Something that takes key events.
pub(crate) trait KeySink {
    fn send(&mut self, key: Key, direction: Direction) -> Result<(), String>;
}

impl KeySink for Enigo {
    fn send(&mut self, key: Key, direction: Direction) -> Result<(), String> {
        self.key(key, direction)
            .map_err(|e| format!("Failed to send {key:?} {direction:?}: {e}"))
    }
}

/// Runs `body` with `keys` held down, pressed in order. Every key that did go
/// down is released again, whatever failed: a stuck modifier turns the next
/// thing typed into shortcuts.
pub(crate) fn with_held<K: KeySink>(
    sink: &mut K,
    keys: &[Key],
    body: impl FnOnce(&mut K) -> Result<(), String>,
) -> Result<(), String> {
    let mut held = 0;
    let mut result = Ok(());
    for key in keys {
        result = sink.send(*key, Direction::Press);
        if result.is_err() {
            break;
        }
        held += 1;
    }
    if result.is_ok() {
        result = body(sink);
    }
    for key in keys[..held].iter().rev() {
        let released = sink.send(*key, Direction::Release);
        result = result.and(released);
    }
    result
}

/// Sends a Ctrl+V or Cmd+V paste command using platform-specific virtual key codes.
/// This ensures the paste works regardless of keyboard layout (e.g., Russian, AZERTY, DVORAK).
/// Note: On Wayland, this may not work - callers should check for Wayland and use alternative methods.
///
/// `hold_ms` is how long the modifier stays held after the V click before being
/// released. Most applications read the modifier from the V event's flags and
/// need no hold at all, but applications that poll global keyboard state when
/// handling the key need the modifier to still be down, the hold insures
/// against those. Callers that can detect a failed chord (e.g. the
/// receipt-sequenced paste path) may use a much shorter hold.
pub fn send_paste_ctrl_v(enigo: &mut Enigo, hold_ms: u64) -> Result<(), String> {
    // Platform-specific key definitions
    #[cfg(target_os = "macos")]
    let (modifier_key, v_key_code) = (Key::Meta, macos::command_v_key());
    #[cfg(target_os = "windows")]
    let (modifier_key, v_key_code) = (Key::Control, Key::Other(0x56)); // VK_V
    #[cfg(target_os = "linux")]
    let (modifier_key, v_key_code) = (Key::Control, Key::Unicode('v'));

    // Press modifier + V
    with_held(enigo, &[modifier_key], |enigo| {
        enigo.send(v_key_code, Direction::Click)?;
        std::thread::sleep(Duration::from_millis(hold_ms));
        Ok(())
    })
}

/// Sends a Ctrl+Shift+V paste command.
/// This is commonly used in terminal applications on Linux to paste without formatting.
/// Note: On Wayland, this may not work - callers should check for Wayland and use alternative methods.
pub fn send_paste_ctrl_shift_v(enigo: &mut Enigo, hold_ms: u64) -> Result<(), String> {
    // Platform-specific key definitions
    #[cfg(target_os = "macos")]
    let (modifier_key, v_key_code) = (Key::Meta, macos::command_v_key());
    #[cfg(target_os = "windows")]
    let (modifier_key, v_key_code) = (Key::Control, Key::Other(0x56)); // VK_V
    #[cfg(target_os = "linux")]
    let (modifier_key, v_key_code) = (Key::Control, Key::Unicode('v'));

    // Press Ctrl/Cmd + Shift + V
    with_held(enigo, &[modifier_key, Key::Shift], |enigo| {
        enigo.send(v_key_code, Direction::Click)?;
        std::thread::sleep(Duration::from_millis(hold_ms));
        Ok(())
    })
}

/// Sends a Shift+Insert paste command (Windows and Linux only).
/// This is more universal for terminal applications and legacy software.
/// Note: On Wayland, this may not work - callers should check for Wayland and use alternative methods.
pub fn send_paste_shift_insert(enigo: &mut Enigo, hold_ms: u64) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    let insert_key_code = Key::Other(0x2D); // VK_INSERT
                                            // On Linux `Key::Other` is a keysym, and 0x76 is XK_v: that pressed Shift+V
                                            // and typed "V" instead of pasting. `Key::Insert` maps to XK_Insert.
    #[cfg(target_os = "linux")]
    let insert_key_code = Key::Insert;
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    let insert_key_code = Key::Other(0x76); // Shift+Insert isn't offered here

    // Press Shift + Insert
    with_held(enigo, &[Key::Shift], |enigo| {
        enigo.send(insert_key_code, Direction::Click)?;
        std::thread::sleep(Duration::from_millis(hold_ms));
        Ok(())
    })
}

/// Pastes text directly using the enigo text method.
/// This tries to use system input methods if possible, otherwise simulates keystrokes one by one.
pub fn paste_text_direct(enigo: &mut Enigo, text: &str) -> Result<(), String> {
    enigo
        .text(text)
        .map_err(|e| format!("Failed to send text directly: {}", e))?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Records what was sent, failing the event at index `fail_at`.
    struct Fake {
        sent: Vec<(Key, Direction)>,
        fail_at: usize,
    }

    impl KeySink for Fake {
        fn send(&mut self, key: Key, direction: Direction) -> Result<(), String> {
            self.sent.push((key, direction));
            if self.sent.len() - 1 == self.fail_at {
                return Err("refused".into());
            }
            Ok(())
        }
    }

    #[test]
    fn only_the_paste_keys_just_sent_come_back() {
        let now = Instant::now();
        let keys = if cfg!(target_os = "macos") {
            "command+v"
        } else {
            "ctrl+v"
        };
        let chord = |ended| Chord {
            keys: OwnKeys::Paste(PasteMethod::CtrlV),
            ended,
        };
        assert!(chord(None).echoes(keys, now));
        assert!(chord(Some(now)).echoes(keys, now + Duration::from_millis(20)));
        assert!(!chord(Some(now)).echoes(keys, now + CHORD_ECHO));
        assert!(!chord(None).echoes("f9", now));
        // Its modifier goes down first, and can be a shortcut by itself.
        let (alone, other) = if cfg!(target_os = "macos") {
            ("command", "ctrl")
        } else {
            ("ctrl", "command")
        };
        assert!(chord(None).echoes(alone, now));
        assert!(!chord(None).echoes(other, now));
        assert!(!chord(None).echoes(&format!("{alone}+shift"), now));

        let typed = Chord {
            keys: OwnKeys::Typing,
            ended: None,
        };
        assert!(!typed.echoes(keys, now));
        assert!(typed.echoes("shift_left", now));
        assert!(typed.echoes("a", now) && typed.echoes("Shift+A", now));
        for other in ["escape", "f9", "alt", "ctrl+a", "option_right"] {
            assert!(!typed.echoes(other, now), "{other}");
        }

        // As the other key listener names them.
        use tauri_plugin_global_shortcut::Shortcut;
        for (keys, own) in [
            ("a", true),
            ("shift+a", true),
            ("1", true),
            ("comma", true),
            ("[", true),
            ("ctrl+a", false),
            ("f9", false),
            ("escape", false),
        ] {
            let name = keys.parse::<Shortcut>().unwrap().into_string();
            assert_eq!(typed.echoes(&name, now), own, "{name}");
        }

        let send = Chord {
            keys: OwnKeys::Send(AutoSubmitKey::CtrlEnter),
            ended: None,
        };
        assert!(send.echoes("ctrl", now));
        assert!(!send.echoes("shift", now));
    }

    fn releases(fail_at: usize) -> (bool, Vec<Key>) {
        let mut fake = Fake {
            sent: Vec::new(),
            fail_at,
        };
        let result = with_held(&mut fake, &[Key::Control, Key::Shift], |sink| {
            sink.send(Key::Return, Direction::Click)
        });
        let released = fake
            .sent
            .iter()
            .filter(|(_, direction)| *direction == Direction::Release)
            .map(|(key, _)| *key)
            .collect();
        (result.is_ok(), released)
    }

    #[test]
    fn every_pressed_modifier_is_released_on_every_path() {
        let both = vec![Key::Shift, Key::Control];
        assert_eq!(releases(usize::MAX), (true, both.clone()));
        assert_eq!(releases(0), (false, vec![]));
        assert_eq!(releases(1), (false, vec![Key::Control]));
        // The click, then the first release, fail.
        assert_eq!(releases(2), (false, both.clone()));
        assert_eq!(releases(3), (false, both));
    }
}
