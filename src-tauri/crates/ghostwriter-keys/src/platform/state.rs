//! Pieces every backend shares: the blocking set, per-listener tracking, and
//! the helpers that recover from missed modifier events.

use std::collections::HashSet;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::types::Key;
use crate::types::{Hotkey, KeyEvent, Modifiers};

/// What the macOS and Linux callbacks carry between events. (Windows keeps
/// the equivalent in its hook context.)
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub struct ListenerState {
    pub blocking_hotkeys: Option<BlockingHotkeys>,
    /// Modifiers we believe are held right now.
    pub current_modifiers: Modifiers,
    pub event_sender: Sender<KeyEvent>,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl ListenerState {
    pub fn new(event_sender: Sender<KeyEvent>, blocking_hotkeys: Option<BlockingHotkeys>) -> Self {
        let current_modifiers = Modifiers::empty();
        Self {
            blocking_hotkeys,
            current_modifiers,
            event_sender,
        }
    }

    /// Whether this combination is in the blocking set. A missing or
    /// poisoned set blocks nothing.
    pub fn should_block(&self, modifiers: Modifiers, key: Option<Key>) -> bool {
        let Some(shared) = &self.blocking_hotkeys else {
            return false;
        };
        match shared.lock() {
            Ok(set) => {
                for hotkey in set.iter() {
                    if hotkey.matches(modifiers, key) {
                        return true;
                    }
                }
                false
            }
            Err(_) => false,
        }
    }
}

/// Hotkeys whose events must not reach other applications.
pub type BlockingHotkeys = Arc<Mutex<HashSet<Hotkey>>>;

/// Left/right pairs in the order stuck modifiers are released during
/// reconciliation, so Windows and Linux emit the same sequence.
#[cfg(any(target_os = "windows", target_os = "linux", test))]
const RELEASE_PAIRS: [(Modifiers, Modifiers); 4] = [
    (Modifiers::CMD_LEFT, Modifiers::CMD_RIGHT),
    (Modifiers::SHIFT_LEFT, Modifiers::SHIFT_RIGHT),
    (Modifiers::CTRL_LEFT, Modifiers::CTRL_RIGHT),
    (Modifiers::OPT_LEFT, Modifiers::OPT_RIGHT),
];

/// Modifier bits reconciliation may touch: everything but Fn, which Windows
/// and evdev never report (laptops handle it in firmware).
#[cfg(any(target_os = "windows", target_os = "linux", test))]
pub const RECONCILABLE: Modifiers = Modifiers::all().difference(Modifiers::FN);

/// Tracked modifiers that are no longer physically held.
#[cfg(any(target_os = "windows", target_os = "linux", test))]
pub fn stale_modifiers(tracked: Modifiers, physical: Modifiers) -> Modifiers {
    tracked.intersection(RECONCILABLE).difference(physical)
}

/// Synthetic key-up events that clear `stale` from `tracked`, one key at a
/// time in release order. Each event shows the modifier set after its key
/// went up.
#[cfg(any(target_os = "windows", target_os = "linux", test))]
pub fn release_events(tracked: Modifiers, stale: Modifiers) -> Vec<KeyEvent> {
    let mut remaining = tracked;
    let mut out = Vec::with_capacity(stale.bits().count_ones() as usize);
    for (left, right) in RELEASE_PAIRS {
        for side in [left, right] {
            if !stale.contains(side) {
                continue;
            }
            remaining -= side;
            out.push(KeyEvent {
                changed_modifier: Some(side),
                is_key_down: false,
                key: None,
                modifiers: remaining,
            });
        }
    }
    out
}

/// Decide whether a modifier event is hidden from other applications.
///
/// The verdict is fixed at the press: a press that completes a blocked
/// modifier-only hotkey is swallowed, and its auto-repeats and release are
/// swallowed with it, and nothing else is. Other applications therefore see a
/// key's whole down/repeat/up sequence or none of it, never a press without
/// its release (a modifier stuck down system-wide).
///
/// `completes_hotkey` must be false for auto-repeats, which inherit the
/// press's verdict.
#[cfg(any(target_os = "windows", test))]
pub fn swallow_modifier_event(
    held: &mut Modifiers,
    which: Modifiers,
    pressed: bool,
    completes: bool,
) -> bool {
    match (pressed, completes) {
        (false, _) => {
            let verdict = held.contains(which);
            held.remove(which);
            verdict
        }
        (true, true) => {
            held.insert(which);
            true
        }
        (true, false) => held.contains(which),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHIFT: Modifiers = Modifiers::SHIFT_LEFT;
    const ALT: Modifiers = Modifiers::OPT_LEFT;

    #[test]
    fn stale_is_tracked_minus_physical_within_reconcilable() {
        let both = Modifiers::CMD_LEFT | Modifiers::CTRL_LEFT;
        let cases = [
            (both, Modifiers::CTRL_LEFT, Modifiers::CMD_LEFT),
            (both, both, Modifiers::empty()),
            (Modifiers::empty(), Modifiers::CTRL_LEFT, Modifiers::empty()),
            (
                Modifiers::FN | Modifiers::CMD_LEFT,
                Modifiers::empty(),
                Modifiers::CMD_LEFT,
            ),
        ];
        for (tracked, physical, expected) in cases {
            assert_eq!(stale_modifiers(tracked, physical), expected);
        }
    }

    #[test]
    fn release_events_follow_fixed_order_and_shrink() {
        let tracked = Modifiers::CTRL_LEFT | Modifiers::CMD_LEFT | Modifiers::FN;
        let evs = release_events(tracked, Modifiers::CMD_LEFT | Modifiers::CTRL_LEFT);
        let steps: Vec<_> = evs
            .iter()
            .map(|e| (e.changed_modifier, e.modifiers))
            .collect();
        assert_eq!(
            steps,
            [
                (
                    Some(Modifiers::CMD_LEFT),
                    Modifiers::CTRL_LEFT | Modifiers::FN
                ),
                (Some(Modifiers::CTRL_LEFT), Modifiers::FN),
            ]
        );
        assert!(evs.iter().all(|e| !e.is_key_down && e.key.is_none()));
        assert!(release_events(Modifiers::CMD_LEFT, Modifiers::empty()).is_empty());
    }

    #[test]
    fn full_release_walks_all_eight_sides() {
        let evs = release_events(RECONCILABLE, RECONCILABLE);
        let order: Vec<_> = evs.iter().filter_map(|e| e.changed_modifier).collect();
        assert_eq!(order.len(), 8);
        assert_eq!(order.first(), Some(&Modifiers::CMD_LEFT));
        assert_eq!(order.last(), Some(&Modifiers::OPT_RIGHT));
        assert_eq!(evs.last().map(|e| e.modifiers), Some(Modifiers::empty()));
    }

    #[test]
    fn swallow_verdicts_follow_the_press() {
        // (modifier, pressed, completes, expected verdict)
        let script = [
            (ALT, true, true, true),
            (ALT, true, false, true),
            (ALT, false, false, true),
            (ALT, true, false, false),
            (SHIFT, true, false, false),
            (SHIFT, false, false, false),
            (SHIFT, true, false, false),
            (ALT, true, true, true),
            (SHIFT, false, false, false),
            (ALT, false, false, true),
        ];
        let mut held = Modifiers::empty();
        for (i, (which, pressed, completes, want)) in script.into_iter().enumerate() {
            assert_eq!(
                swallow_modifier_event(&mut held, which, pressed, completes),
                want,
                "step {i}"
            );
        }
        assert!(!held.contains(ALT));
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn should_block_uses_hotkey_matching() {
        let dictation = Hotkey {
            modifiers: Modifiers::empty(),
            key: Some(Key::Dictation),
        };
        let set: BlockingHotkeys = Arc::new(Mutex::new([dictation].into_iter().collect()));
        let (tx, _rx) = std::sync::mpsc::channel();
        let st = ListenerState::new(tx.clone(), Some(set));
        let probes = [
            (Modifiers::FN, Key::Dictation, true),
            (Modifiers::empty(), Key::Dictation, true),
            (Modifiers::FN, Key::F5, false),
            (Modifiers::CMD_LEFT, Key::Dictation, false),
        ];
        for (mods, key, want) in probes {
            assert_eq!(st.should_block(mods, Some(key)), want);
        }
        let open = ListenerState::new(tx, None);
        assert!(!open.should_block(Modifiers::FN, Some(Key::Dictation)));
    }
}
