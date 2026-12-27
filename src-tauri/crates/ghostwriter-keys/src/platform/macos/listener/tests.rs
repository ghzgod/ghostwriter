//! Behaviour of the macOS tap logic. The callback is driven with synthetic
//! CGEvents that are never posted, so no accessibility access is needed
//! except where a real tap is created (those tests skip without it).

use std::time::{Duration, Instant};

use super::*;
use objc2_core_foundation::CFRunLoopTimer;
use objc2_core_graphics::CGEventTapCallBack;
use PressPhase::{Down, Repeat, Up};

const SPACE: u16 = 0x31;
const A: u16 = 0x00;
const RIGHT_CTRL: u16 = 0x3E;
const CAPS: u16 = 0x39;
const FN_KEY: u16 = 0x3F;

fn hyper() -> CGEventFlags {
    [
        CGEventFlags::MaskCommand,
        CGEventFlags::MaskShift,
        CGEventFlags::MaskAlternate,
        CGEventFlags::MaskControl,
    ]
    .into_iter()
    .fold(CGEventFlags::empty(), |all, f| all | f)
}

fn tap_blocking(hotkeys: &[&str]) -> (Tap, Receiver<KeyEvent>, BlockingHotkeys) {
    let (tx, rx) = mpsc::channel();
    let set: BlockingHotkeys = Arc::new(Mutex::new(
        hotkeys.iter().map(|h| h.parse().unwrap()).collect(),
    ));
    (
        Tap::new(ListenerState::new(tx, Some(Arc::clone(&set)))),
        rx,
        set,
    )
}

fn tap_plain() -> (Tap, Receiver<KeyEvent>) {
    let (tx, rx) = mpsc::channel();
    (Tap::new(ListenerState::new(tx, None)), rx)
}

/// Push one event through the real callback; returns whether it was swallowed.
fn feed(tap: &Tap, kind: CGEventType, event: &CGEvent) -> *mut CGEvent {
    unsafe {
        event_tap_callback(
            std::ptr::null_mut(),
            kind,
            NonNull::from(event),
            tap as *const Tap as *mut c_void,
        )
    }
}

fn key_event(tap: &Tap, code: u16, phase: PressPhase, flags: CGEventFlags) -> bool {
    let event = CGEvent::new_keyboard_event(None, code, phase != Up).unwrap();
    let auto = i64::from(phase == Repeat);
    CGEvent::set_integer_value_field(Some(&event), CGEventField::KeyboardEventAutorepeat, auto);
    // An event made here carries this process, which only our own keys may.
    CGEvent::set_integer_value_field(Some(&event), CGEventField::EventSourceUnixProcessID, 0);
    CGEvent::set_flags(Some(&event), flags);
    let kind = if phase == Up {
        CGEventType::KeyUp
    } else {
        CGEventType::KeyDown
    };
    feed(tap, kind, &event).is_null()
}

/// Like [`key_event`], from the process `pid`.
fn raw_event(tap: &Tap, kind: CGEventType, code: u16, flags: u64, pid: i64) -> bool {
    let event = CGEvent::new_keyboard_event(None, code, true).unwrap();
    CGEvent::set_type(Some(&event), kind);
    CGEvent::set_flags(Some(&event), CGEventFlags(flags));
    CGEvent::set_integer_value_field(Some(&event), CGEventField::EventSourceUnixProcessID, pid);
    feed(tap, kind, &event).is_null()
}

fn drain(rx: &Receiver<KeyEvent>) -> Vec<KeyEvent> {
    rx.try_iter().collect()
}

// ---- pure pieces ----

#[test]
fn press_decisions_follow_the_rules() {
    // (keycode, phase, own-modifier match, expected block)
    let script: [(u16, PressPhase, bool, bool); 22] = [
        (1, Down, true, true),
        (1, Repeat, false, true),
        (1, Up, false, true),
        (1, Down, false, false),
        (1, Repeat, false, false),
        (1, Repeat, true, true),
        (1, Up, true, false),
        (2, Repeat, true, true),
        (2, Repeat, false, false),
        (2, Up, true, true),
        (2, Up, false, false),
        (3, Down, true, true),
        (3, Up, false, true),
        (3, Up, false, false),
        (4, Down, true, true),
        (5, Down, false, false),
        (4, Repeat, false, true),
        (5, Repeat, false, false),
        (4, Up, true, true),
        (5, Up, true, false),
        (6, Down, false, false),
        (6, Up, false, false),
    ];
    let mut book = PressBlocking::default();
    for (i, (code, phase, hit, want)) in script.into_iter().enumerate() {
        assert_eq!(book.decide(code, phase, hit), want, "step {i}");
    }
    book.decide(7, Down, true);
    book.decide(8, Down, false);
    book.forget_all();
    assert!(book.is_empty());
}

#[test]
fn reconcile_clears_released_and_fills_missed() {
    let mut m = Modifiers::CTRL_RIGHT | Modifiers::SHIFT_LEFT | Modifiers::FN;
    reconcile_modifiers(
        &mut m,
        CGEventFlags::MaskControl | CGEventFlags::MaskCommand,
    );
    assert_eq!(
        m,
        Modifiers::CTRL_RIGHT | Modifiers::CMD_LEFT | Modifiers::FN
    );
    let mut all = Modifiers::empty();
    reconcile_modifiers(&mut all, hyper());
    assert_eq!(
        all,
        Modifiers::CTRL_LEFT | Modifiers::OPT_LEFT | Modifiers::SHIFT_LEFT | Modifiers::CMD_LEFT
    );
    reconcile_modifiers(&mut all, CGEventFlags::empty());
    assert_eq!(all, Modifiers::empty());
}

#[test]
fn react_reports_lock_keys_and_modifier_toggles() {
    let (tx, _rx) = mpsc::channel();
    let mut st = ListenerState::new(tx, None);
    let mut pr = PressBlocking::default();
    let never = || false;

    let caps = react(
        &mut st,
        &mut pr,
        Incoming::Flags { code: CAPS },
        CGEventFlags::MaskAlphaShift,
        never,
    );
    let ev = caps.event.unwrap();
    assert_eq!(
        (ev.key, ev.is_key_down, ev.changed_modifier),
        (Some(Key::CapsLock), true, None)
    );
    assert!(st.current_modifiers.is_empty());

    let down = react(
        &mut st,
        &mut pr,
        Incoming::Flags { code: RIGHT_CTRL },
        CGEventFlags::MaskControl,
        never,
    );
    let ev = down.event.unwrap();
    assert!(ev.is_key_down);
    assert_eq!(ev.changed_modifier, Some(Modifiers::CTRL_RIGHT));
    assert_eq!(ev.modifiers, Modifiers::CTRL_RIGHT);

    let up = react(
        &mut st,
        &mut pr,
        Incoming::Flags { code: RIGHT_CTRL },
        CGEventFlags::empty(),
        never,
    );
    assert!(!up.event.unwrap().is_key_down);
    assert!(st.current_modifiers.is_empty());

    let fn_down = react(
        &mut st,
        &mut pr,
        Incoming::Flags { code: FN_KEY },
        CGEventFlags::MaskSecondaryFn,
        never,
    );
    let ev = fn_down.event.unwrap();
    assert_eq!(ev.changed_modifier, Some(Modifiers::FN));
    assert_eq!(ev.modifiers, Modifiers::FN);

    let unknown = react(
        &mut st,
        &mut pr,
        Incoming::Flags { code: 0x7F },
        CGEventFlags::empty(),
        never,
    );
    assert!(unknown.event.is_none() && !unknown.block);
}

#[test]
fn react_mouse_clicks_need_a_modifier_unless_extra_buttons() {
    let (tx, _rx) = mpsc::channel();
    let mut st = ListenerState::new(tx, None);
    let mut pr = PressBlocking::default();
    let click = |needs| Incoming::Mouse {
        key: Key::MouseLeft,
        down: true,
        needs_modifier: needs,
    };
    let none = react(&mut st, &mut pr, click(true), CGEventFlags::empty(), || {
        false
    });
    assert!(none.event.is_none());
    let held = react(
        &mut st,
        &mut pr,
        click(true),
        CGEventFlags::MaskShift,
        || false,
    );
    let ev = held.event.unwrap();
    assert_eq!(
        (ev.key, ev.modifiers),
        (Some(Key::MouseLeft), Modifiers::SHIFT_LEFT)
    );
    assert!(!held.block);
    let extra = react(
        &mut st,
        &mut pr,
        click(false),
        CGEventFlags::empty(),
        || false,
    );
    assert!(extra.event.is_some());
}

// ---- through the real callback ----

#[test]
fn blocked_modifier_released_first_does_not_leak_key_up() {
    let (tap, _rx, _set) = tap_blocking(&["Cmd+Space"]);
    assert!(key_event(&tap, SPACE, Down, CGEventFlags::MaskCommand));
    assert!(key_event(&tap, SPACE, Up, CGEventFlags::empty()));
}

#[test]
fn modifiers_vanishing_mid_hold_keep_the_press_blocked() {
    let (tap, _rx, _set) = tap_blocking(&["Ctrl+Opt+Shift+Cmd+Space"]);
    assert!(key_event(&tap, SPACE, Down, hyper()));
    assert!(key_event(&tap, SPACE, Repeat, hyper()));
    assert!(key_event(&tap, SPACE, Repeat, CGEventFlags::empty()));
    assert!(key_event(&tap, SPACE, Repeat, CGEventFlags::empty()));
    assert!(key_event(&tap, SPACE, Up, CGEventFlags::empty()));
}

#[test]
fn key_before_modifier_blocks_matching_repeats_only() {
    let (tap, _rx, _set) = tap_blocking(&["Opt+Space"]);
    let opt = CGEventFlags::MaskAlternate;
    assert!(!key_event(&tap, SPACE, Down, CGEventFlags::empty()));
    assert!(!key_event(&tap, SPACE, Repeat, CGEventFlags::empty()));
    assert!(key_event(&tap, SPACE, Repeat, opt));
    assert!(key_event(&tap, SPACE, Repeat, opt));
    assert!(!key_event(&tap, SPACE, Up, opt));
}

#[test]
fn ordinary_hotkey_blocks_only_itself() {
    let (tap, _rx, _set) = tap_blocking(&["Cmd+Space"]);
    let cmd = CGEventFlags::MaskCommand;
    assert!(key_event(&tap, SPACE, Down, cmd));
    assert!(key_event(&tap, SPACE, Repeat, cmd));
    assert!(key_event(&tap, SPACE, Up, cmd));
    assert!(!key_event(&tap, A, Down, cmd));
    assert!(!key_event(&tap, A, Up, cmd));
    assert!(!key_event(&tap, SPACE, Down, CGEventFlags::empty()));
    assert!(!key_event(&tap, SPACE, Up, CGEventFlags::empty()));
}

#[test]
fn bare_arrow_hotkey_blocks_arrows_macos_flags_with_fn() {
    // macOS stamps every arrow press with Fn and NumericPad, Fn held or not.
    const LEFT: u16 = 0x7B;
    let (tap, rx, _set) = tap_blocking(&["left"]);
    let arrow = CGEventFlags::MaskSecondaryFn | CGEventFlags::MaskNumericPad;
    assert!(key_event(&tap, LEFT, Down, arrow));
    assert!(key_event(&tap, LEFT, Repeat, arrow));
    assert!(key_event(&tap, LEFT, Up, arrow));
    let shifted = arrow | CGEventFlags::MaskShift;
    assert!(!key_event(&tap, LEFT, Down, shifted));
    assert!(!key_event(&tap, LEFT, Up, shifted));
    assert_eq!(drain(&rx).len(), 5);
}

#[test]
fn unseen_press_is_judged_per_event() {
    let (tap, _rx, _set) = tap_blocking(&["Cmd+Space"]);
    assert!(key_event(&tap, SPACE, Repeat, CGEventFlags::MaskCommand));
    assert!(!key_event(&tap, SPACE, Repeat, CGEventFlags::empty()));
    assert!(!key_event(&tap, SPACE, Up, CGEventFlags::empty()));
}

#[test]
fn fresh_key_down_overrides_a_lost_key_up() {
    let (tap, _rx, _set) = tap_blocking(&["Cmd+Space"]);
    assert!(key_event(&tap, SPACE, Down, CGEventFlags::MaskCommand));
    assert!(!key_event(&tap, SPACE, Down, CGEventFlags::empty()));
    assert!(!key_event(&tap, SPACE, Repeat, CGEventFlags::empty()));
    assert!(!key_event(&tap, SPACE, Up, CGEventFlags::empty()));
}

#[test]
fn hotkey_removed_mid_press_still_blocks_its_key_up() {
    let (tap, _rx, set) = tap_blocking(&["Cmd+Space"]);
    assert!(key_event(&tap, SPACE, Down, CGEventFlags::MaskCommand));
    set.lock().unwrap().clear();
    assert!(key_event(&tap, SPACE, Up, CGEventFlags::MaskCommand));
    assert!(!key_event(&tap, SPACE, Down, CGEventFlags::MaskCommand));
}

#[test]
fn published_events_ignore_blocking() {
    let (tap, rx, _set) = tap_blocking(&["Cmd+Space"]);
    key_event(&tap, SPACE, Down, CGEventFlags::MaskCommand);
    key_event(&tap, SPACE, Repeat, CGEventFlags::empty());
    key_event(&tap, SPACE, Up, CGEventFlags::empty());
    let seen = drain(&rx);
    assert_eq!(seen.len(), 3);
    assert!(seen.iter().all(|e| e.key == Some(Key::Space)));
    let downs: Vec<bool> = seen.iter().map(|e| e.is_key_down).collect();
    assert_eq!(downs, [true, true, false]);
    assert_eq!(seen[0].modifiers, Modifiers::CMD_LEFT);
    assert!(seen[1..].iter().all(|e| e.modifiers.is_empty()));
}

#[test]
fn unmapped_keycodes_are_ignored() {
    let (tap, rx) = tap_plain();
    assert!(!key_event(&tap, 0xA0, Down, CGEventFlags::empty()));
    assert!(drain(&rx).is_empty());
}

#[test]
fn own_posted_events_do_not_disturb_held_modifiers() {
    let (tap, rx) = tap_plain();
    let me = i64::from(std::process::id());
    raw_event(
        &tap,
        CGEventType::FlagsChanged,
        RIGHT_CTRL,
        CGEventFlags::MaskControl.0,
        0,
    );
    assert!(drain(&rx)[0].is_key_down);

    raw_event(&tap, CGEventType::KeyDown, A, 0, me);
    assert_eq!(
        tap.shared.lock().unwrap().current_modifiers,
        Modifiers::CTRL_RIGHT
    );

    raw_event(&tap, CGEventType::FlagsChanged, RIGHT_CTRL, 0, 0);
    let up = drain(&rx);
    let release = up.last().unwrap();
    assert!(!release.is_key_down);
    assert_eq!(release.modifiers, Modifiers::empty());
}

#[test]
fn own_posted_events_reach_the_app_and_set_nothing_off() {
    const V: u16 = 0x09;
    const LEFT_CMD: u16 = 0x37;
    let cmd = CGEventFlags::MaskCommand.0;
    let me = i64::from(std::process::id());
    let (tap, rx, _set) = tap_blocking(&["Cmd+V"]);
    for (kind, code, flags) in [
        (CGEventType::FlagsChanged, LEFT_CMD, cmd),
        (CGEventType::KeyDown, V, cmd),
        (CGEventType::KeyUp, V, cmd),
        (CGEventType::FlagsChanged, LEFT_CMD, 0),
    ] {
        assert!(!raw_event(&tap, kind, code, flags, me));
    }
    assert!(drain(&rx).is_empty());
    assert!(tap.shared.lock().unwrap().current_modifiers.is_empty());
    // The same keys from the user are the shortcut.
    assert!(raw_event(&tap, CGEventType::KeyDown, V, cmd, 0));
    assert_eq!(drain(&rx).len(), 1);
}

#[test]
fn foreign_events_reconcile_tracked_modifiers() {
    let (tap, rx) = tap_plain();
    let other = i64::from(std::process::id()) + 1;
    tap.shared.lock().unwrap().current_modifiers = Modifiers::SHIFT_LEFT;
    raw_event(
        &tap,
        CGEventType::KeyDown,
        A,
        CGEventFlags::MaskControl.0,
        other,
    );
    drain(&rx);
    assert_eq!(
        tap.shared.lock().unwrap().current_modifiers,
        Modifiers::CTRL_LEFT
    );
}

// ---- run loop and real taps ----

unsafe extern "C-unwind" fn idle_timer(_t: *mut CFRunLoopTimer, _i: *mut c_void) {}

#[test]
fn stop_issued_before_loop_entry_still_stops_it() {
    let (tx, rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let rl = CFRunLoop::current().unwrap();
        // A distant timer keeps the mode populated so the run blocks.
        let timer = unsafe {
            CFRunLoopTimer::new(
                None,
                objc2_core_foundation::CFAbsoluteTimeGetCurrent() + 3600.0,
                0.0,
                0,
                0,
                Some(idle_timer),
                std::ptr::null_mut(),
            )
        }
        .unwrap();
        rl.add_timer(Some(&timer), unsafe {
            objc2_core_foundation::kCFRunLoopDefaultMode
        });
        tx.send(TapRunLoop(rl.clone())).unwrap();
        thread::sleep(Duration::from_millis(200));
        let began = Instant::now();
        CFRunLoop::run_in_mode(
            unsafe { objc2_core_foundation::kCFRunLoopDefaultMode },
            5.0,
            false,
        );
        began.elapsed()
    });
    rx.recv().unwrap().stop();
    assert!(worker.join().unwrap() < Duration::from_secs(2));
}

unsafe extern "C-unwind" fn pass_through(
    _p: CGEventTapProxy,
    _k: CGEventType,
    event: NonNull<CGEvent>,
    _u: *mut c_void,
) -> *mut CGEvent {
    event.as_ptr()
}

/// A listen-only tap, or None when the runner lacks accessibility access.
fn real_port() -> Option<CFRetained<CFMachPort>> {
    if !check_accessibility() {
        eprintln!("SKIPPED: accessibility access not granted to the test runner");
        return None;
    }
    let callback: CGEventTapCallBack = Some(pass_through);
    unsafe {
        CGEvent::tap_create(
            CGEventTapLocation::SessionEventTap,
            CGEventTapPlacement::HeadInsertEventTap,
            CGEventTapOptions::ListenOnly,
            1 << CGEventType::KeyDown.0,
            callback,
            std::ptr::null_mut(),
        )
    }
}

fn disable_notice(tap: &Tap, kind: CGEventType) {
    let event = CGEvent::new(None).unwrap();
    assert_eq!(feed(tap, kind, &event), NonNull::from(&*event).as_ptr());
}

#[test]
fn tap_disabled_notices_reenable_the_port() {
    let Some(port) = real_port() else { return };
    for kind in [
        CGEventType::TapDisabledByTimeout,
        CGEventType::TapDisabledByUserInput,
    ] {
        let (tap, _rx) = tap_plain();
        tap.port.set(Some(NonNull::from(&*port)));
        CGEvent::tap_enable(&port, false);
        assert!(!CGEvent::tap_is_enabled(&port));
        disable_notice(&tap, kind);
        assert!(
            CGEvent::tap_is_enabled(&port),
            "not re-enabled after {kind:?}"
        );
    }
}

#[test]
fn reenable_survives_a_poisoned_state_lock() {
    let Some(port) = real_port() else { return };
    let (tap, _rx) = tap_plain();
    tap.port.set(Some(NonNull::from(&*port)));
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = tap.shared.lock().unwrap();
        panic!("poison");
    }));
    assert!(tap.shared.lock().is_err());
    CGEvent::tap_enable(&port, false);
    disable_notice(&tap, CGEventType::TapDisabledByTimeout);
    assert!(CGEvent::tap_is_enabled(&port));
}

#[test]
fn tap_disabled_resyncs_modifiers_and_forgets_presses() {
    let Some(port) = real_port() else { return };
    let (tap, _rx, _set) = tap_blocking(&["Cmd+Space"]);
    tap.port.set(Some(NonNull::from(&*port)));
    tap.shared.lock().unwrap().current_modifiers = Modifiers::CTRL_LEFT | Modifiers::SHIFT_RIGHT;
    assert!(key_event(&tap, SPACE, Down, CGEventFlags::MaskCommand));
    disable_notice(&tap, CGEventType::TapDisabledByTimeout);
    assert!(tap.presses.borrow().is_empty());
    assert_eq!(
        tap.shared.lock().unwrap().current_modifiers,
        Modifiers::empty()
    );
    assert!(!key_event(&tap, SPACE, Up, CGEventFlags::empty()));
}

#[test]
fn tap_disabled_without_a_port_still_forgets_presses() {
    let (tap, _rx, _set) = tap_blocking(&["Cmd+Space"]);
    assert!(key_event(&tap, SPACE, Down, CGEventFlags::MaskCommand));
    disable_notice(&tap, CGEventType::TapDisabledByUserInput);
    assert!(tap.presses.borrow().is_empty());
    assert!(!key_event(&tap, SPACE, Up, CGEventFlags::empty()));
}
