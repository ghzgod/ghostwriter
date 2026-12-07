//! macOS listener: a CGEventTap serviced by its own run-loop thread.
//!
//! The tap callback is deliberately thin. It decodes the CGEvent into an
//! [`Incoming`] value, hands it to [`react`] (plain Rust over tracked state),
//! and turns the resulting [`Reaction`] into "send this event" and "swallow or
//! pass the original".

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};

use objc2_core_foundation::{CFMachPort, CFRetained, CFRunLoop, CFRunLoopSource};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventMask, CGEventSource, CGEventSourceStateID,
    CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement, CGEventTapProxy, CGEventType,
};

use super::keycode::{flags_have_alpha_shift, flags_have_fn, keycode_to_key, keycode_to_modifier};
use super::permissions::check_accessibility;
use crate::error::{Error, Result};
use crate::platform::state::{BlockingHotkeys, ListenerState};
use crate::types::{Key, KeyEvent, Modifiers};

#[cfg(test)]
mod tests;

/// Handle on the tap thread's run loop, kept so the listener can stop it.
/// CFRunLoop is documented as thread safe; objc2 just does not say so.
pub(crate) struct TapRunLoop(CFRetained<CFRunLoop>);

unsafe impl Send for TapRunLoop {}

impl TapRunLoop {
    /// Ask the run loop to stop; callable from any thread.
    ///
    /// CFRunLoopStop alone is lost when it lands before the loop is entered
    /// (its flag is cleared on entry), which would leave the tap thread parked
    /// for good. A block queued on the loop survives until the loop runs, so
    /// the stop is queued as a block and the loop is woken.
    pub(crate) fn stop(&self) {
        let stopper = block2::StackBlock::new(|| {
            if let Some(current) = CFRunLoop::current() {
                current.stop();
            }
        });
        unsafe {
            self.0.perform_block(
                objc2_core_foundation::kCFRunLoopCommonModes.map(|m| m.as_ref()),
                Some(&stopper),
            );
        }
        self.0.wake_up();
    }
}

/// What `spawn` returns once the tap is live.
pub(crate) struct MacOSListenerState {
    pub run_loop: TapRunLoop,
    pub running: Arc<AtomicBool>,
    pub thread_handle: Option<JoinHandle<()>>,
    pub blocking_hotkeys: Option<BlockingHotkeys>,
    pub event_receiver: Receiver<KeyEvent>,
}

type TapReady = std::result::Result<TapRunLoop, String>;

/// Start the tap thread and wait until the tap exists (or failed to).
pub(crate) fn spawn(blocking_hotkeys: Option<BlockingHotkeys>) -> Result<MacOSListenerState> {
    if !check_accessibility() {
        return Err(Error::AccessibilityNotGranted);
    }

    let (events_tx, events_rx) = mpsc::channel();
    let (ready_tx, ready_rx) = mpsc::channel::<TapReady>();
    let running = Arc::new(AtomicBool::new(true));

    let tracked = ListenerState::new(events_tx, blocking_hotkeys.clone());
    let thread_handle = {
        let running = Arc::clone(&running);
        thread::spawn(move || tap_thread(tracked, &running, ready_tx))
    };

    let run_loop = match ready_rx.recv() {
        Ok(Ok(run_loop)) => run_loop,
        Ok(Err(why)) => return Err(Error::EventTapCreationFailed(why)),
        Err(_) => {
            return Err(Error::EventTapCreationFailed(
                "Event tap thread terminated unexpectedly".to_string(),
            ))
        }
    };

    Ok(MacOSListenerState {
        event_receiver: events_rx,
        thread_handle: Some(thread_handle),
        running,
        blocking_hotkeys,
        run_loop,
    })
}

/// (OS flag, the left and right bit of that family)
const FAMILY_FLAGS: [(CGEventFlags, Modifiers, Modifiers); 4] = [
    (
        CGEventFlags::MaskControl,
        Modifiers::CTRL_LEFT,
        Modifiers::CTRL_RIGHT,
    ),
    (
        CGEventFlags::MaskShift,
        Modifiers::SHIFT_LEFT,
        Modifiers::SHIFT_RIGHT,
    ),
    (
        CGEventFlags::MaskCommand,
        Modifiers::CMD_LEFT,
        Modifiers::CMD_RIGHT,
    ),
    (
        CGEventFlags::MaskAlternate,
        Modifiers::OPT_LEFT,
        Modifiers::OPT_RIGHT,
    ),
];

/// Pull the tracked modifiers back in line with the OS flags.
///
/// A family the OS reports as up loses both bits (a missed release); one it
/// reports as down with no tracked bit gets the left bit (a missed press, side
/// unknown). Only valid for events whose flags are not mid-change, that is
/// anything but FlagsChanged.
fn reconcile_modifiers(tracked: &mut Modifiers, os: CGEventFlags) {
    for (flag, left, right) in FAMILY_FLAGS {
        let family = left | right;
        if !os.contains(flag) {
            tracked.remove(family);
        } else if !tracked.intersects(family) {
            tracked.insert(left);
        }
    }
}

/// Tracked modifiers with the Fn bit taken from the OS flags.
fn with_os_fn(tracked: Modifiers, os: CGEventFlags) -> Modifiers {
    tracked.difference(Modifiers::FN)
        | if flags_have_fn(os) {
            Modifiers::FN
        } else {
            Modifiers::empty()
        }
}

/// Which part of a key press a keyboard event is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PressPhase {
    Down,
    Repeat,
    Up,
}

/// Remembers, per keycode, how the key-down of the press in progress was
/// treated, so the press is never split between us and the focused app.
///
/// - A blocked press stays blocked through repeats and key-up, whatever the
///   modifiers become meanwhile.
/// - A passed press has its key-up passed. Its repeats are still judged on
///   their own modifiers: Space pressed just before Opt and held fires
///   Opt+Space from the repeats, which must not also type.
/// - A press never seen (listener started mid-hold, tap was off) is judged
///   event by event on its own modifiers.
#[derive(Debug, Default)]
struct PressBlocking {
    blocked: HashSet<u16>,
    passed: HashSet<u16>,
}

impl PressBlocking {
    /// Whether to block this event; `hit` says whether it matches a blocking
    /// hotkey judged on its own modifiers.
    fn decide(&mut self, code: u16, phase: PressPhase, hit: bool) -> bool {
        match phase {
            PressPhase::Down => {
                // A fresh press overrides anything a lost key-up left behind.
                self.blocked.remove(&code);
                self.passed.remove(&code);
                if hit {
                    self.blocked.insert(code);
                } else {
                    self.passed.insert(code);
                }
                hit
            }
            PressPhase::Repeat => hit || self.blocked.contains(&code),
            PressPhase::Up => {
                let was_blocked = self.blocked.remove(&code);
                let was_passed = self.passed.remove(&code);
                if was_blocked || was_passed {
                    was_blocked
                } else {
                    hit
                }
            }
        }
    }

    /// Drop every remembered press (events may have been missed).
    fn forget_all(&mut self) {
        self.blocked.clear();
        self.passed.clear();
    }

    #[cfg(test)]
    fn is_empty(&self) -> bool {
        self.blocked.is_empty() && self.passed.is_empty()
    }
}

/// A CGEvent reduced to what the tracking logic cares about.
#[derive(Clone, Copy, Debug)]
enum Incoming {
    Keyboard {
        code: u16,
        phase: PressPhase,
    },
    /// A FlagsChanged event: modifier, Fn or lock key.
    Flags {
        code: u16,
    },
    Mouse {
        key: Key,
        down: bool,
        /// Left and right clicks are only worth reporting under a modifier.
        needs_modifier: bool,
    },
    /// Anything we do not report, but which still refreshes modifier tracking.
    Other,
}

/// The outcome for one event: at most one event to publish, and whether the
/// original is swallowed.
#[derive(Clone, Copy, Debug)]
struct Reaction {
    event: Option<KeyEvent>,
    block: bool,
}

impl Reaction {
    const PASS: Reaction = Reaction {
        event: None,
        block: false,
    };
}

fn react(
    state: &mut ListenerState,
    presses: &mut PressBlocking,
    input: Incoming,
    os_flags: CGEventFlags,
    posted_by_us: impl FnOnce() -> bool,
) -> Reaction {
    let mut live = state.current_modifiers;
    if !matches!(input, Incoming::Flags { .. }) {
        reconcile_modifiers(&mut live, os_flags);
        // Events we post ourselves (typing, pasting) carry synthetic flags
        // that say nothing about what the user holds; storing them would
        // flip the FlagsChanged toggle. They are still reported as they are.
        if !posted_by_us() {
            state.current_modifiers = live;
        }
    }
    let modifiers = with_os_fn(live, os_flags);

    match input {
        Incoming::Keyboard { code, phase } => {
            let Some(key) = keycode_to_key(code) else {
                // Keys we cannot name (Mission Control's 0xA0, a reconfigured
                // Globe key) carry nothing usable.
                return Reaction::PASS;
            };
            let hit = state.should_block(modifiers, Some(key));
            Reaction {
                event: Some(KeyEvent {
                    modifiers,
                    key: Some(key),
                    is_key_down: phase != PressPhase::Up,
                    changed_modifier: None,
                }),
                block: presses.decide(code, phase, hit),
            }
        }
        Incoming::Flags { code } => {
            if let Some(key) = keycode_to_key(code) {
                // Caps Lock arrives as a flags change; the lock bit is its state.
                Reaction {
                    event: Some(KeyEvent {
                        modifiers,
                        key: Some(key),
                        is_key_down: flags_have_alpha_shift(os_flags),
                        changed_modifier: None,
                    }),
                    block: state.should_block(modifiers, Some(key)),
                }
            } else if let Some(bit) = keycode_to_modifier(code) {
                let down = !state.current_modifiers.contains(bit);
                state.current_modifiers.set(bit, down);
                let after = with_os_fn(state.current_modifiers, os_flags);
                Reaction {
                    event: Some(KeyEvent {
                        modifiers: after,
                        key: None,
                        is_key_down: down,
                        changed_modifier: Some(bit),
                    }),
                    block: down && state.should_block(after, None),
                }
            } else {
                Reaction::PASS
            }
        }
        Incoming::Mouse {
            key,
            down,
            needs_modifier,
        } => {
            if needs_modifier && modifiers.is_empty() {
                return Reaction::PASS;
            }
            Reaction {
                event: Some(KeyEvent {
                    modifiers,
                    key: Some(key),
                    is_key_down: down,
                    changed_modifier: None,
                }),
                block: false,
            }
        }
        Incoming::Other => Reaction::PASS,
    }
}

fn int_field(event: &CGEvent, field: CGEventField) -> i64 {
    CGEvent::integer_value_field(Some(event), field)
}

fn decode(kind: CGEventType, event: &CGEvent) -> Incoming {
    let keycode = || int_field(event, CGEventField::KeyboardEventKeycode) as u16;
    let click = |key, down| Incoming::Mouse {
        key,
        down,
        needs_modifier: true,
    };
    match kind {
        CGEventType::KeyDown => Incoming::Keyboard {
            code: keycode(),
            phase: if int_field(event, CGEventField::KeyboardEventAutorepeat) != 0 {
                PressPhase::Repeat
            } else {
                PressPhase::Down
            },
        },
        CGEventType::KeyUp => Incoming::Keyboard {
            code: keycode(),
            phase: PressPhase::Up,
        },
        CGEventType::FlagsChanged => Incoming::Flags { code: keycode() },
        CGEventType::LeftMouseDown => click(Key::MouseLeft, true),
        CGEventType::LeftMouseUp => click(Key::MouseLeft, false),
        CGEventType::RightMouseDown => click(Key::MouseRight, true),
        CGEventType::RightMouseUp => click(Key::MouseRight, false),
        CGEventType::OtherMouseDown | CGEventType::OtherMouseUp => {
            let key = match int_field(event, CGEventField::MouseEventButtonNumber) {
                2 => Key::MouseMiddle,
                3 => Key::MouseX1,
                4 => Key::MouseX2,
                _ => return Incoming::Other,
            };
            Incoming::Mouse {
                key,
                down: kind == CGEventType::OtherMouseDown,
                needs_modifier: false,
            }
        }
        _ => Incoming::Other,
    }
}

/// Whether this process posted the event (typed or pasted text, say).
fn posted_by_this_process(event: &CGEvent) -> bool {
    int_field(event, CGEventField::EventSourceUnixProcessID) == i64::from(std::process::id())
}

/// Everything the tap callback reaches through its refcon pointer.
///
/// The callback and the thread that built this both run on the tap thread's
/// run loop, which is why plain `Cell`/`RefCell` fields are sound.
struct Tap {
    shared: Mutex<ListenerState>,
    presses: RefCell<PressBlocking>,
    /// Set right after the port is created, read by the callback to re-enable it.
    port: Cell<Option<NonNull<CFMachPort>>>,
}

impl Tap {
    fn new(state: ListenerState) -> Self {
        Self {
            shared: Mutex::new(state),
            presses: RefCell::new(PressBlocking::default()),
            port: Cell::new(None),
        }
    }

    /// The OS switched the tap off (timeout, or user input on a secure field).
    ///
    /// Re-enable first and from here: that is the documented recovery, and
    /// polling the port instead leaks kernel IPC vouchers until the machine
    /// panics. It must not depend on the state mutex being healthy. Events
    /// were missed meanwhile, so forget per-press decisions and re-sync
    /// modifiers with the OS.
    fn recover(&self) {
        if let Some(port) = self.port.get() {
            CGEvent::tap_enable(unsafe { port.as_ref() }, true);
        }
        self.presses.borrow_mut().forget_all();
        if let Ok(mut state) = self.shared.lock() {
            let os = CGEventSource::flags_state(CGEventSourceStateID::CombinedSessionState);
            reconcile_modifiers(&mut state.current_modifiers, os);
        }
    }
}

/// Tap callback. Returning null swallows the event; returning the event passes it.
unsafe extern "C-unwind" fn event_tap_callback(
    _proxy: CGEventTapProxy,
    kind: CGEventType,
    event: NonNull<CGEvent>,
    user_info: *mut c_void,
) -> *mut CGEvent {
    let tap = &*(user_info as *const Tap);
    let original = event.as_ptr();

    if matches!(
        kind,
        CGEventType::TapDisabledByTimeout | CGEventType::TapDisabledByUserInput
    ) {
        tap.recover();
        return original;
    }

    let cg = event.as_ref();
    let flags = CGEvent::flags(Some(cg));
    let input = decode(kind, cg);

    let Ok(mut state) = tap.shared.lock() else {
        return original;
    };
    let reaction = react(
        &mut state,
        &mut tap.presses.borrow_mut(),
        input,
        flags,
        || posted_by_this_process(cg),
    );
    if let Some(published) = reaction.event {
        let _ = state.event_sender.send(published);
    }
    if reaction.block {
        std::ptr::null_mut()
    } else {
        original
    }
}

/// The event types the tap subscribes to.
fn tap_mask() -> CGEventMask {
    [
        CGEventType::KeyDown,
        CGEventType::KeyUp,
        CGEventType::FlagsChanged,
        CGEventType::LeftMouseDown,
        CGEventType::LeftMouseUp,
        CGEventType::RightMouseDown,
        CGEventType::RightMouseUp,
        CGEventType::OtherMouseDown,
        CGEventType::OtherMouseUp,
    ]
    .iter()
    .fold(0, |mask, kind| mask | (1 << kind.0))
}

/// Create the tap and attach it to the current thread's run loop.
fn install(
    tap: &Tap,
) -> std::result::Result<
    (
        CFRetained<CFMachPort>,
        CFRetained<CFRunLoopSource>,
        CFRetained<CFRunLoop>,
    ),
    String,
> {
    // Default (not listen-only) so matching events can be swallowed.
    let port = unsafe {
        CGEvent::tap_create(
            CGEventTapLocation::SessionEventTap,
            CGEventTapPlacement::HeadInsertEventTap,
            CGEventTapOptions::Default,
            tap_mask(),
            Some(event_tap_callback),
            tap as *const Tap as *mut c_void,
        )
    }
    .ok_or_else(|| {
        "Failed to create event tap. Your terminal app may need accessibility permission in System Settings > Privacy & Security > Accessibility".to_string()
    })?;

    // The run loop has not started, so no callback can race this store.
    tap.port.set(Some(NonNull::from(&*port)));

    let attach = || {
        let source = CFMachPort::new_run_loop_source(None, Some(&port), 0)
            .ok_or("Failed to create run loop source")?;
        let run_loop = CFRunLoop::current().ok_or("Failed to get current run loop")?;
        Ok::<_, &str>((source, run_loop))
    };
    let (source, run_loop) = match attach() {
        Ok(pair) => pair,
        Err(why) => {
            CFMachPort::invalidate(&port);
            return Err(why.to_string());
        }
    };

    run_loop.add_source(Some(&source), unsafe {
        objc2_core_foundation::kCFRunLoopCommonModes
    });
    CGEvent::tap_enable(&port, true);
    Ok((port, source, run_loop))
}

/// Body of the tap thread: install, report, park in the run loop, tear down.
fn tap_thread(state: ListenerState, running: &AtomicBool, ready: Sender<TapReady>) {
    let tap = Box::new(Tap::new(state));
    let (port, source, run_loop) = match install(&tap) {
        Ok(parts) => parts,
        Err(why) => {
            let _ = ready.send(Err(why));
            return;
        }
    };
    let _ = ready.send(Ok(TapRunLoop(run_loop.clone())));

    // No periodic wakeups and no watchdog: cycling the run loop or polling
    // the port's enabled state costs mach messages and leaked IPC vouchers.
    // Recovery is driven by the callback, shutdown by `TapRunLoop::stop`.
    // The flag is rechecked in case the loop returns without a stop request,
    // and a dead port (accessibility revoked) ends the thread instead of
    // spinning on it.
    while running.load(Ordering::SeqCst) {
        CFRunLoop::run();
        if !CFMachPort::is_valid(&port) {
            break;
        }
    }

    run_loop.remove_source(Some(&source), unsafe {
        objc2_core_foundation::kCFRunLoopCommonModes
    });
    CGEvent::tap_enable(&port, false);
    CFMachPort::invalidate(&port);
    // `tap` (the callback context) drops last, after the port is dead.
}
