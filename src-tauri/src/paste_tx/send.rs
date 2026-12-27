//! Whether Send may press Return after a paste, and where the paste went.
//! Return in the wrong place can submit something the user never meant to, so
//! every doubt means no. The one exception is a Linux desktop that never says
//! which window is active: see [`same_target`].

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::settings::AutoSubmitKey;

/// What names the focused window or element inside the target app.
#[cfg(target_os = "macos")]
pub(crate) type Focus = mac::Focus;
#[cfg(not(target_os = "macos"))]
pub(crate) type Focus = isize;

/// Where keystrokes go: the app (macOS) or window (elsewhere), and the focus
/// inside it where the system gives one.
#[derive(Debug, PartialEq)]
pub(crate) struct Target<F = Focus> {
    pub app: String,
    pub focus: Option<F>,
}

/// Whether keystrokes still reach the target the paste went to. A target known
/// at one end only never matches.
pub(crate) fn same_target<F: PartialEq>(
    before: Option<&Target<F>>,
    now: Option<&Target<F>>,
) -> bool {
    matches(before, now, never_told())
}

fn matches<F: PartialEq>(
    before: Option<&Target<F>>,
    now: Option<&Target<F>>,
    never_told: bool,
) -> bool {
    let linux = cfg!(target_os = "linux");
    match (before, now) {
        // Linux tools identify the window itself. Elsewhere the app or window
        // alone is not enough: the focus inside it can have moved.
        (Some(before), Some(now)) => before == now && (linux || before.focus.is_some()),
        // Many Linux desktops, such as GNOME on Wayland, never say which window
        // is active. Treating that as a change would turn Send off there for
        // good. Where a tool can say it, no answer is a doubt like any other.
        (None, None) => never_told,
        _ => false,
    }
}

/// Nothing here can name the active window, so its silence means nothing.
#[cfg(target_os = "linux")]
fn never_told() -> bool {
    let wayland = crate::utils::is_wayland();
    unnameable(
        wayland,
        window_tool()
            .filter(|_| wayland)
            .map(crate::primary_selection::which),
    )
}

/// X11 itself can always be asked. A Wayland desktop only through its own
/// tool, if it has one and it is installed.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn unnameable(wayland: bool, tool_installed: Option<bool>) -> bool {
    wayland && !tool_installed.unwrap_or(false)
}

#[cfg(not(target_os = "linux"))]
fn never_told() -> bool {
    false
}

/// The program that names the active window on this desktop, if there is one.
#[cfg(target_os = "linux")]
fn window_tool() -> Option<&'static str> {
    if !crate::utils::is_wayland() {
        Some("xdotool")
    } else if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
        Some("hyprctl")
    } else if std::env::var_os("SWAYSOCK").is_some() {
        Some("swaymsg")
    } else if crate::utils::is_kde_wayland() {
        Some("kdotool")
    } else {
        None
    }
}

/// What is known when Return is about to be pressed.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SendFacts {
    /// The paste was read. Paths that can't observe a read pass `true`.
    pub read: bool,
    pub ownership_lost: bool,
    /// A newer dictation or paste has begun.
    pub newer: bool,
    pub cancelled: bool,
    /// Settled early because another paste was starting.
    pub settled_early: bool,
    pub same_target: bool,
}

pub(crate) fn may_send(facts: SendFacts) -> bool {
    facts.read
        && !facts.ownership_lost
        && !facts.newer
        && !facts.cancelled
        && !facts.settled_early
        && facts.same_target
}

/// Presses through `press` if every rule allows it. Returns whether Return
/// went out.
pub(crate) fn send_if_allowed(
    facts: SendFacts,
    press: impl FnOnce() -> Result<(), String>,
) -> bool {
    if !may_send(facts) {
        log::info!("Send skipped: {facts:?}");
        return false;
    }
    press().map_err(|e| log::warn!("Send failed: {e}")).is_ok()
}

/// One dictation's request to press Return after its paste.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SendPlan {
    pub key: AutoSubmitKey,
    pub session: u64,
    pub cancel_generation: u64,
    /// The paste this belongs to, from [`begin_paste`].
    pub paste: u64,
}

impl SendPlan {
    pub fn newer(&self) -> bool {
        !crate::utils::owns_session(self.session) || PASTES.load(Ordering::SeqCst) != self.paste
    }

    pub fn cancelled(&self, app: &tauri::AppHandle) -> bool {
        use tauri::Manager;
        app.try_state::<std::sync::Arc<crate::managers::audio::AudioRecordingManager>>()
            .is_none_or(|rm| rm.was_cancelled_since(self.cancel_generation))
    }
}

static PASTES: AtomicU64 = AtomicU64::new(0);

/// A paste starts: any earlier one may no longer press Return.
pub(crate) fn begin_paste() -> u64 {
    PASTES.fetch_add(1, Ordering::SeqCst) + 1
}

/// A Send that an early settle gave up on. The next paste reports it, since a
/// notice raised before that paste succeeds would be cleared by it.
static OWED: AtomicBool = AtomicBool::new(false);

pub(crate) fn owe_unsent() {
    OWED.store(true, Ordering::SeqCst);
}

pub(crate) fn take_unsent() -> bool {
    OWED.swap(false, Ordering::SeqCst)
}

/// An unread paste that an early settle retired, reported like [`OWED`].
static UNCONFIRMED: AtomicBool = AtomicBool::new(false);

pub(crate) fn owe_unconfirmed() {
    UNCONFIRMED.store(true, Ordering::SeqCst);
}

pub(crate) fn take_unconfirmed() -> bool {
    UNCONFIRMED.swap(false, Ordering::SeqCst)
}

/// The target keystrokes would reach now. On macOS call on the main thread.
#[cfg(target_os = "macos")]
pub(crate) fn capture() -> Option<Target> {
    mac::capture()
}

#[cfg(target_os = "windows")]
pub(crate) fn capture() -> Option<Target> {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, GUITHREADINFO,
    };

    // SAFETY: the window handle is checked, and `info` is sized as required.
    unsafe {
        let window = GetForegroundWindow();
        if window.is_invalid() {
            return None;
        }
        let thread = GetWindowThreadProcessId(window, None);
        if thread == 0 {
            return None;
        }
        let mut info = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        GetGUIThreadInfo(thread, &mut info).ok()?;
        Some(Target {
            app: (window.0 as isize).to_string(),
            focus: (!info.hwndFocus.is_invalid()).then_some(info.hwndFocus.0 as isize),
        })
    }
}

/// X11 and the Wayland compositors that say which window is active. Elsewhere,
/// such as GNOME on Wayland, it is always `None`.
#[cfg(target_os = "linux")]
pub(crate) fn capture() -> Option<Target> {
    use crate::primary_selection::{read_child, PrimaryRead, READ_TIMEOUT};

    let ask = |program: &str, args: &[&str]| {
        let mut command = std::process::Command::new(program);
        command.args(args);
        match read_child(command, READ_TIMEOUT, 4 * 1024 * 1024) {
            PrimaryRead::Saved(out) => Some(out),
            _ => None,
        }
    };
    let window = match window_tool()? {
        "xdotool" if !crate::primary_selection::which("xdotool") => x11_active_window(),
        "hyprctl" => ask("hyprctl", &["activewindow", "-j"]).and_then(|json| {
            let value: serde_json::Value = serde_json::from_str(&json).ok()?;
            value.get("address")?.as_str().map(str::to_string)
        }),
        "swaymsg" => ask("swaymsg", &["-t", "get_tree"])
            .and_then(|json| focused_node(&serde_json::from_str(&json).ok()?)),
        // xdotool and kdotool take the same command.
        tool => ask(tool, &["getactivewindow"]).map(|id| id.trim().to_string()),
    };
    window
        .filter(|id| !matches!(id.trim(), "" | "0" | "0x0" | "null"))
        .map(|app| Target { app, focus: None })
}

/// The window manager's own record of the active window.
#[cfg(target_os = "linux")]
fn x11_active_window() -> Option<String> {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt};

    let (conn, screen) = x11rb::connect(None).ok()?;
    let root = conn.setup().roots.get(screen)?.root;
    let name = conn
        .intern_atom(false, b"_NET_ACTIVE_WINDOW")
        .ok()?
        .reply()
        .ok()?
        .atom;
    let reply = conn
        .get_property(false, root, name, AtomEnum::WINDOW, 0, 1)
        .ok()?
        .reply()
        .ok()?;
    let window = reply.value32()?.next();
    window.map(|id| id.to_string())
}

/// The id of the focused window in sway's tree.
#[cfg(target_os = "linux")]
fn focused_node(node: &serde_json::Value) -> Option<String> {
    if node.get("focused").and_then(serde_json::Value::as_bool) == Some(true) {
        return node.get("id").map(ToString::to_string);
    }
    ["nodes", "floating_nodes"]
        .iter()
        .filter_map(|key| node.get(*key)?.as_array())
        .flatten()
        .find_map(focused_node)
}

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::c_void;
    use std::ptr::NonNull;

    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::NSString;

    type CfType = *const c_void;

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXUIElementCreateApplication(pid: i32) -> CfType;
        fn AXUIElementCopyAttributeValue(
            element: CfType,
            attribute: CfType,
            value: *mut CfType,
        ) -> i32;
        fn AXUIElementSetMessagingTimeout(element: CfType, seconds: f32) -> i32;
        fn CFEqual(a: CfType, b: CfType) -> u8;
        fn CFRelease(value: CfType);
    }

    /// An owned Core Foundation reference.
    #[derive(Debug)]
    pub struct Element(NonNull<c_void>);

    // SAFETY: the reference is only compared and released, both thread-safe.
    unsafe impl Send for Element {}

    impl PartialEq for Element {
        fn eq(&self, other: &Self) -> bool {
            // SAFETY: both references are alive.
            unsafe { CFEqual(self.0.as_ptr(), other.0.as_ptr()) != 0 }
        }
    }

    impl Drop for Element {
        fn drop(&mut self) {
            // SAFETY: the reference was returned owned (Create or Copy).
            unsafe { CFRelease(self.0.as_ptr()) }
        }
    }

    #[derive(Debug, PartialEq)]
    pub struct Focus {
        window: Option<Element>,
        element: Option<Element>,
    }

    fn attribute(of: &Element, name: &str) -> Option<Element> {
        let name = NSString::from_str(name);
        let mut value: CfType = std::ptr::null();
        // SAFETY: NSString is toll-free bridged to CFString, and `value` is
        // only used on success.
        let error = unsafe {
            AXUIElementCopyAttributeValue(
                of.0.as_ptr(),
                &*name as *const NSString as CfType,
                &mut value,
            )
        };
        if error != 0 {
            return None;
        }
        NonNull::new(value.cast_mut()).map(Element)
    }

    fn focus_of(pid: i32) -> Option<Focus> {
        // Asking about our own process from its main thread would wait on itself.
        if pid == std::process::id() as i32 {
            return None;
        }
        // SAFETY: Create returns an owned reference or null.
        let app = NonNull::new(unsafe { AXUIElementCreateApplication(pid) }.cast_mut())?;
        let app = Element(app);
        // A hung app must not hang the paste.
        // SAFETY: `app` is alive.
        unsafe { AXUIElementSetMessagingTimeout(app.0.as_ptr(), 0.25) };
        let window = attribute(&app, "AXFocusedWindow");
        // Some apps name only their window. That still tells a switch to
        // another window or app from staying put.
        let element = attribute(&app, "AXFocusedUIElement");
        (window.is_some() || element.is_some()).then_some(Focus { window, element })
    }

    pub fn capture() -> Option<super::Target> {
        let app = NSWorkspace::sharedWorkspace().frontmostApplication()?;
        let pid = app.processIdentifier();
        (pid > 0).then(|| super::Target {
            app: pid.to_string(),
            focus: focus_of(pid),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_CLEAR: SendFacts = SendFacts {
        read: true,
        ownership_lost: false,
        newer: false,
        cancelled: false,
        settled_early: false,
        same_target: true,
    };

    /// How many Returns `facts` lets through.
    fn returns(facts: SendFacts) -> usize {
        let mut pressed = 0;
        send_if_allowed(facts, || {
            pressed += 1;
            Ok(())
        });
        pressed
    }

    #[test]
    fn one_return_when_everything_is_certain() {
        assert_eq!(returns(ALL_CLEAR), 1);
    }

    #[test]
    fn any_doubt_presses_nothing() {
        for facts in [
            SendFacts {
                read: false,
                ..ALL_CLEAR
            },
            SendFacts {
                ownership_lost: true,
                ..ALL_CLEAR
            },
            SendFacts {
                newer: true,
                ..ALL_CLEAR
            },
            SendFacts {
                cancelled: true,
                ..ALL_CLEAR
            },
            SendFacts {
                settled_early: true,
                ..ALL_CLEAR
            },
            SendFacts {
                same_target: false,
                ..ALL_CLEAR
            },
        ] {
            assert_eq!(returns(facts), 0, "{facts:?}");
        }
    }

    #[test]
    fn a_failed_key_is_not_reported_as_sent() {
        assert!(!send_if_allowed(ALL_CLEAR, || Err("no".into())));
    }

    #[test]
    fn targets_match_only_when_known_and_equal() {
        let target = |app: &str, focus: Option<u8>| Target {
            app: app.to_string(),
            focus,
        };
        let a = target("10", Some(1));
        let same = |now: Option<Target<u8>>| same_target(Some(&a), now.as_ref());
        assert!(same(Some(target("10", Some(1)))));
        assert!(!same(Some(target("11", Some(1)))));
        assert!(!same(Some(target("10", Some(2)))));
        assert!(!same(Some(target("10", None))));
        assert!(!same(None));
        assert!(!same_target(None, Some(&a)));
        let unfocused = target("10", None);
        assert_eq!(
            same_target(Some(&unfocused), Some(&unfocused)),
            cfg!(target_os = "linux")
        );
    }

    #[test]
    fn x11_silence_is_always_a_doubt() {
        assert!(!unnameable(false, None));
        assert!(!unnameable(false, Some(false)));
        assert!(unnameable(true, None));
        assert!(unnameable(true, Some(false)));
        assert!(!unnameable(true, Some(true)));
    }

    #[test]
    fn an_owed_warning_is_taken_once() {
        owe_unconfirmed();
        assert!(take_unconfirmed());
        assert!(!take_unconfirmed());
    }

    #[test]
    fn only_a_desktop_that_never_names_its_window_may_stay_silent() {
        assert!(matches::<u8>(None, None, true));
        assert!(!matches::<u8>(None, None, false));
        let a = Target {
            app: "10".to_string(),
            focus: Some(1u8),
        };
        assert!(!matches(None, Some(&a), true));
        assert!(!matches(Some(&a), None, true));
    }
}
