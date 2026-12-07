//! Turns the raw key stream from a [`KeyboardListener`] into hotkey events.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::error::{Error, Result};
use crate::listener::{BlockingHotkeys, KeyboardListener};
use crate::types::{Hotkey, HotkeyEvent, HotkeyId, HotkeyState, KeyEvent};

/// How often the worker thread wakes to look at the stop flag.
const POLL: Duration = Duration::from_millis(100);

/// A registered hotkey and whether it is currently down.
struct Slot {
    id: HotkeyId,
    hotkey: Hotkey,
    held: bool,
}

/// The registered hotkeys, in registration order, with their held flags.
#[derive(Default)]
struct Registry {
    slots: Vec<Slot>,
    issued: u32,
}

impl Registry {
    fn find(&self, hotkey: &Hotkey) -> Option<HotkeyId> {
        self.slots
            .iter()
            .find(|s| s.hotkey == *hotkey)
            .map(|s| s.id)
    }

    fn add(&mut self, hotkey: Hotkey) -> HotkeyId {
        let id = HotkeyId(self.issued);
        self.issued += 1;
        self.slots.push(Slot {
            id,
            hotkey,
            held: false,
        });
        id
    }

    fn remove(&mut self, id: HotkeyId) -> Option<Hotkey> {
        let at = self.slots.iter().position(|s| s.id == id)?;
        Some(self.slots.remove(at).hotkey)
    }

    fn lookup(&self, id: HotkeyId) -> Option<Hotkey> {
        self.slots.iter().find(|s| s.id == id).map(|s| s.hotkey)
    }

    /// Advance held flags for one raw event and report the transitions.
    ///
    /// A key-down presses every idle hotkey it matches. A key-up of a keyed
    /// event releases held hotkeys on that key whatever the modifiers say; a
    /// modifier-only event releases a held hotkey only once its modifiers no
    /// longer match (so unrelated modifier traffic leaves it held).
    fn feed(&mut self, ev: &KeyEvent) -> Vec<HotkeyEvent> {
        let mut out = Vec::new();
        for slot in &mut self.slots {
            let next = if ev.is_key_down {
                (!slot.held && slot.hotkey.matches(ev.modifiers, ev.key))
                    .then_some(HotkeyState::Pressed)
            } else if !slot.held {
                None
            } else {
                let drops = match ev.key {
                    Some(_) => slot.hotkey.key == ev.key,
                    None => !slot.hotkey.modifiers.matches(ev.modifiers),
                };
                drops.then_some(HotkeyState::Released)
            };
            if let Some(state) = next {
                slot.held = state == HotkeyState::Pressed;
                out.push(HotkeyEvent { id: slot.id, state });
            }
        }
        out
    }
}

/// Registers hotkeys and reports when they are pressed and released.
///
/// With [`HotkeyManager::new_with_blocking`], registered hotkeys are also kept
/// from reaching other applications (on Linux this needs write access to
/// `/dev/uinput`, since other keystrokes are re-injected through it).
pub struct HotkeyManager {
    registry: Arc<Mutex<Registry>>,
    event_receiver: Receiver<HotkeyEvent>,
    _thread_handle: Option<JoinHandle<()>>,
    running: Arc<AtomicBool>,
    blocking_hotkeys: Option<BlockingHotkeys>,
}

impl HotkeyManager {
    /// Observe-only manager. On macOS this fails without accessibility access.
    pub fn new() -> Result<Self> {
        Ok(Self::start(KeyboardListener::new()?, None))
    }

    /// Manager that also blocks registered hotkeys from other applications.
    /// On macOS this fails without accessibility access; on Linux it fails
    /// with an actionable error when `/dev/uinput` is not writable.
    pub fn new_with_blocking() -> Result<Self> {
        let shared: BlockingHotkeys = Arc::new(Mutex::new(HashSet::new()));
        let listener = KeyboardListener::new_with_blocking(Arc::clone(&shared))?;
        Ok(Self::start(listener, Some(shared)))
    }

    fn start(listener: KeyboardListener, blocking_hotkeys: Option<BlockingHotkeys>) -> Self {
        let registry = Arc::new(Mutex::new(Registry::default()));
        let running = Arc::new(AtomicBool::new(true));
        let (tx, rx) = mpsc::channel();

        let worker = {
            let registry = Arc::clone(&registry);
            let running = Arc::clone(&running);
            thread::spawn(move || pump(listener, &registry, &tx, &running))
        };

        Self {
            registry,
            event_receiver: rx,
            _thread_handle: Some(worker),
            running,
            blocking_hotkeys,
        }
    }

    /// Register a hotkey and return its id; registering the same hotkey twice
    /// is an error.
    pub fn register(&self, hotkey: Hotkey) -> Result<HotkeyId> {
        let mut reg = self.registry.lock().map_err(|_| Error::MutexPoisoned)?;
        if let Some(existing) = reg.find(&hotkey) {
            return Err(Error::HotkeyAlreadyRegistered(format!(
                "{hotkey} (id: {existing:?})"
            )));
        }
        let id = reg.add(hotkey);
        self.with_blocking_set(|set| {
            set.insert(hotkey);
        });
        Ok(id)
    }

    /// Remove a registered hotkey by id.
    pub fn unregister(&self, id: HotkeyId) -> Result<()> {
        let mut reg = self.registry.lock().map_err(|_| Error::MutexPoisoned)?;
        let hotkey = reg.remove(id).ok_or(Error::HotkeyNotFound(id))?;
        self.with_blocking_set(|set| {
            set.remove(&hotkey);
        });
        Ok(())
    }

    /// The hotkey registered under `id`, if any.
    pub fn get_hotkey(&self, id: HotkeyId) -> Option<Hotkey> {
        self.registry.lock().ok()?.lookup(id)
    }

    /// Wait for the next hotkey event; errors once the worker has stopped.
    pub fn recv(&self) -> Result<HotkeyEvent> {
        self.event_receiver
            .recv()
            .map_err(|_| Error::EventLoopNotRunning)
    }

    /// The next hotkey event if one is already queued.
    pub fn try_recv(&self) -> Option<HotkeyEvent> {
        self.event_receiver.try_recv().ok()
    }

    /// How many hotkeys are registered (0 if the state lock is poisoned).
    pub fn hotkey_count(&self) -> usize {
        self.registry.lock().map_or(0, |reg| reg.slots.len())
    }

    fn with_blocking_set(&self, edit: impl FnOnce(&mut HashSet<Hotkey>)) {
        if let Some(set) = &self.blocking_hotkeys {
            if let Ok(mut guard) = set.lock() {
                edit(&mut guard);
            }
        }
    }
}

impl Drop for HotkeyManager {
    fn drop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        if let Some(worker) = self._thread_handle.take() {
            let _ = worker.join();
        }
    }
}

/// Worker body: forward listener events through the registry until told to
/// stop, the listener dies, or nobody is receiving.
fn pump(
    listener: KeyboardListener,
    registry: &Mutex<Registry>,
    out: &Sender<HotkeyEvent>,
    running: &AtomicBool,
) {
    while running.load(Ordering::SeqCst) {
        let raw = match listener.recv_timeout(POLL) {
            Ok(raw) => raw,
            Err(Error::Timeout) => continue,
            Err(_) => return,
        };
        let Ok(mut reg) = registry.lock() else {
            continue;
        };
        for event in reg.feed(&raw) {
            if out.send(event).is_err() {
                return;
            }
        }
    }
}

#[cfg(test)]
mod pin;
