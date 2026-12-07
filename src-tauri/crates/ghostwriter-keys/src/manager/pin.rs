//! Pinned behaviour of hotkey matching and registration.

use super::*;
use crate::types::{Key, Modifiers};
use std::sync::atomic::AtomicBool;

fn hk(s: &str) -> Hotkey {
    s.parse().unwrap()
}

fn key_ev(mods: Modifiers, key: Key, down: bool) -> KeyEvent {
    KeyEvent {
        modifiers: mods,
        key: Some(key),
        is_key_down: down,
        changed_modifier: None,
    }
}

fn mod_ev(mods: Modifiers, down: bool, changed: Modifiers) -> KeyEvent {
    KeyEvent {
        modifiers: mods,
        key: None,
        is_key_down: down,
        changed_modifier: Some(changed),
    }
}

/// Feed `events` to a matcher holding `hotkeys` (ids 0..), returning per-event outputs.
fn run(hotkeys: &[Hotkey], events: &[KeyEvent]) -> Vec<Vec<(u32, HotkeyState)>> {
    let mut st = Registry::default();
    for h in hotkeys {
        st.add(*h);
    }
    events
        .iter()
        .map(|e| {
            let mut out: Vec<_> = st
                .feed(e)
                .into_iter()
                .map(|r| (r.id.as_u32(), r.state))
                .collect();
            out.sort_by_key(|(id, _)| *id);
            out
        })
        .collect()
}

use HotkeyState::{Pressed as P, Released as R};

#[test]
fn keyed_press_repeat_release() {
    let k = Modifiers::CMD_LEFT;
    let out = run(
        &[hk("cmd+k")],
        &[
            key_ev(k, Key::K, true),
            key_ev(k, Key::K, true),
            key_ev(k, Key::K, false),
        ],
    );
    assert_eq!(out, vec![vec![(0, P)], vec![], vec![(0, R)]]);
}

#[test]
fn release_by_modifier_event_when_match_breaks() {
    let out = run(
        &[hk("cmd+k")],
        &[
            key_ev(Modifiers::CMD_LEFT, Key::K, true),
            mod_ev(Modifiers::empty(), false, Modifiers::CMD_LEFT),
        ],
    );
    assert_eq!(out, vec![vec![(0, P)], vec![(0, R)]]);
}

#[test]
fn wrong_or_extra_modifiers_never_fire() {
    let out = run(
        &[hk("cmd+k"), hk("f1")],
        &[
            key_ev(Modifiers::SHIFT_LEFT, Key::K, true),
            key_ev(Modifiers::CMD_LEFT | Modifiers::SHIFT_LEFT, Key::K, true),
            key_ev(Modifiers::CMD_LEFT, Key::F1, true),
            key_ev(Modifiers::empty(), Key::F1, true),
        ],
    );
    assert_eq!(out, vec![vec![], vec![], vec![], vec![(1, P)]]);
}

#[test]
fn modifier_only_lifecycle() {
    let out = run(
        &[hk("cmd+shift")],
        &[
            mod_ev(Modifiers::CMD_LEFT, true, Modifiers::CMD_LEFT),
            mod_ev(
                Modifiers::CMD_LEFT | Modifiers::SHIFT_LEFT,
                true,
                Modifiers::SHIFT_LEFT,
            ),
            mod_ev(Modifiers::SHIFT_LEFT, false, Modifiers::CMD_LEFT),
        ],
    );
    assert_eq!(out, vec![vec![], vec![(0, P)], vec![(0, R)]]);
}

#[test]
fn unrelated_modifier_traffic_keeps_modifier_only_hotkey_held() {
    let out = run(
        &[hk("cmd")],
        &[
            mod_ev(Modifiers::CMD_LEFT, true, Modifiers::CMD_LEFT),
            mod_ev(
                Modifiers::CMD_LEFT | Modifiers::SHIFT_LEFT,
                true,
                Modifiers::SHIFT_LEFT,
            ),
            mod_ev(Modifiers::CMD_LEFT, false, Modifiers::SHIFT_LEFT),
            mod_ev(Modifiers::empty(), false, Modifiers::CMD_LEFT),
        ],
    );
    assert_eq!(out, vec![vec![(0, P)], vec![], vec![], vec![(0, R)]]);
}

#[test]
fn unrelated_key_release_does_not_release() {
    let out = run(
        &[hk("cmd+k")],
        &[
            key_ev(Modifiers::CMD_LEFT, Key::K, true),
            key_ev(Modifiers::CMD_LEFT, Key::J, false),
        ],
    );
    assert_eq!(out, vec![vec![(0, P)], vec![]]);
}

#[test]
fn key_release_ignores_modifier_state() {
    let out = run(
        &[hk("cmd+k")],
        &[
            key_ev(Modifiers::CMD_LEFT, Key::K, true),
            key_ev(Modifiers::empty(), Key::K, false),
        ],
    );
    assert_eq!(out, vec![vec![(0, P)], vec![(0, R)]]);
}

#[test]
fn key_release_of_never_pressed_hotkey_is_silent() {
    let out = run(
        &[hk("cmd+k")],
        &[key_ev(Modifiers::CMD_LEFT, Key::K, false)],
    );
    assert_eq!(out, vec![vec![]]);
}

#[test]
fn side_specific_and_compound_sides() {
    let out = run(
        &[hk("rctrl+space")],
        &[
            key_ev(Modifiers::CTRL_LEFT, Key::Space, true),
            key_ev(Modifiers::CTRL_RIGHT, Key::Space, true),
        ],
    );
    assert_eq!(out, vec![vec![], vec![(0, P)]]);
    let out = run(
        &[hk("cmd+k")],
        &[
            key_ev(Modifiers::CMD_RIGHT, Key::K, true),
            key_ev(Modifiers::CMD_RIGHT, Key::K, false),
            key_ev(Modifiers::CMD_LEFT, Key::K, true),
        ],
    );
    assert_eq!(out, vec![vec![(0, P)], vec![(0, R)], vec![(0, P)]]);
}

#[test]
fn several_hotkeys_can_match_one_event() {
    let a = Hotkey {
        modifiers: Modifiers::CMD,
        key: Some(Key::K),
    };
    let b = Hotkey {
        modifiers: Modifiers::CMD_LEFT,
        key: Some(Key::K),
    };
    let out = run(&[a, b], &[key_ev(Modifiers::CMD_LEFT, Key::K, true)]);
    assert_eq!(out, vec![vec![(0, P), (1, P)]]);
}

#[test]
fn dictation_matches_with_and_without_fn() {
    let out = run(
        &[hk("dictation")],
        &[
            key_ev(Modifiers::FN, Key::Dictation, true),
            key_ev(Modifiers::FN, Key::Dictation, false),
            key_ev(Modifiers::empty(), Key::Dictation, true),
        ],
    );
    assert_eq!(out, vec![vec![(0, P)], vec![(0, R)], vec![(0, P)]]);
}

#[test]
fn held_flag_is_visible_in_state() {
    let mut st = Registry::default();
    st.add(hk("cmd+k"));
    st.feed(&key_ev(Modifiers::CMD_LEFT, Key::K, true));
    assert!(st.slots[0].held);
}

// ---- registration, through a manager with no listener thread ----

fn bare(
    blocking: bool,
) -> (
    HotkeyManager,
    mpsc::Sender<HotkeyEvent>,
    Option<BlockingHotkeys>,
) {
    let (tx, rx) = mpsc::channel();
    let set: Option<BlockingHotkeys> = blocking.then(|| Arc::new(Mutex::new(HashSet::new())));
    let m = HotkeyManager {
        registry: Arc::new(Mutex::new(Registry::default())),
        event_receiver: rx,
        _thread_handle: None,
        running: Arc::new(AtomicBool::new(true)),
        blocking_hotkeys: set.clone(),
    };
    (m, tx, set)
}

#[test]
fn register_hands_out_sequential_ids_and_rejects_duplicates() {
    let (m, _tx, _) = bare(false);
    assert_eq!(m.hotkey_count(), 0);
    let a = m.register(hk("cmd+k")).unwrap();
    let b = m.register(hk("cmd+j")).unwrap();
    assert_eq!((a.as_u32(), b.as_u32()), (0, 1));
    assert_eq!(m.hotkey_count(), 2);
    match m.register(hk("cmd+k")) {
        Err(Error::HotkeyAlreadyRegistered(s)) => {
            assert_eq!(s, "Shift+Cmd+K (id: HotkeyId(0))".replace("Shift+", ""))
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(m.hotkey_count(), 2);
    assert_eq!(m.get_hotkey(a), Some(hk("cmd+k")));
    assert_eq!(m.get_hotkey(HotkeyId(77)), None);
}

#[test]
fn unregister_removes_and_never_reuses_ids() {
    let (m, _tx, _) = bare(false);
    let a = m.register(hk("f1")).unwrap();
    m.unregister(a).unwrap();
    assert_eq!(m.hotkey_count(), 0);
    match m.unregister(a) {
        Err(Error::HotkeyNotFound(id)) => assert_eq!(id, a),
        other => panic!("{other:?}"),
    }
    let b = m.register(hk("f1")).unwrap();
    assert_eq!(b.as_u32(), 1);
}

#[test]
fn blocking_set_mirrors_registrations() {
    let (m, _tx, set) = bare(true);
    let set = set.unwrap();
    let a = m.register(hk("cmd+k")).unwrap();
    m.register(hk("f2")).unwrap();
    assert_eq!(set.lock().unwrap().len(), 2);
    assert!(set.lock().unwrap().contains(&hk("cmd+k")));
    m.unregister(a).unwrap();
    assert!(!set.lock().unwrap().contains(&hk("cmd+k")));
    assert_eq!(set.lock().unwrap().len(), 1);
    let (plain, _tx2, none) = bare(false);
    plain.register(hk("f3")).unwrap();
    assert!(none.is_none());
}

#[test]
fn receiving_events_and_disconnect() {
    let (m, tx, _) = bare(false);
    assert!(m.try_recv().is_none());
    tx.send(HotkeyEvent {
        id: HotkeyId(5),
        state: P,
    })
    .unwrap();
    let ev = m.recv().unwrap();
    assert_eq!((ev.id.as_u32(), ev.state), (5, P));
    tx.send(HotkeyEvent {
        id: HotkeyId(6),
        state: R,
    })
    .unwrap();
    assert_eq!(m.try_recv().unwrap().state, R);
    drop(tx);
    assert!(m.try_recv().is_none());
    assert!(matches!(m.recv(), Err(Error::EventLoopNotRunning)));
}

#[test]
fn poisoned_state_is_reported() {
    let (m, _tx, _) = bare(false);
    let st = Arc::clone(&m.registry);
    let _ = std::thread::spawn(move || {
        let _g = st.lock().unwrap();
        panic!("poison");
    })
    .join();
    assert!(matches!(m.register(hk("f1")), Err(Error::MutexPoisoned)));
    assert!(matches!(
        m.unregister(HotkeyId(0)),
        Err(Error::MutexPoisoned)
    ));
    assert_eq!(m.get_hotkey(HotkeyId(0)), None);
    assert_eq!(m.hotkey_count(), 0);
}
