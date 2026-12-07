//! Streams raw keyboard and mouse-button events, optionally blocking some.
//!
//! Backends: CGEventTap on macOS (needs accessibility access), low-level
//! hooks on Windows, and direct evdev reads on Linux (read access to
//! `/dev/input`; blocking additionally grabs keyboards and re-injects the
//! rest through `/dev/uinput`, so it needs write access there).

use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::{thread::JoinHandle, time::Duration};

pub use crate::platform::state::BlockingHotkeys;
use crate::{
    error::{Error, Result},
    types::KeyEvent,
};

/// What a backend hands back once its listener thread is up.
struct Started {
    events: Receiver<KeyEvent>,
    thread: Option<JoinHandle<()>>,
    running: Arc<AtomicBool>,
    blocking: Option<BlockingHotkeys>,
    wake: Option<Box<dyn Fn() + Send>>,
}

#[cfg(target_os = "macos")]
impl From<crate::platform::macos::listener::MacOSListenerState> for Started {
    fn from(up: crate::platform::macos::listener::MacOSListenerState) -> Self {
        let run_loop = up.run_loop;
        Started {
            events: up.event_receiver,
            thread: up.thread_handle,
            running: up.running,
            blocking: up.blocking_hotkeys,
            // The macOS thread parks in a run loop with no timer, so it has
            // to be stopped explicitly.
            wake: Some(Box::new(move || run_loop.stop())),
        }
    }
}

#[cfg(target_os = "windows")]
impl From<crate::platform::windows::listener::WindowsListenerState> for Started {
    fn from(up: crate::platform::windows::listener::WindowsListenerState) -> Self {
        Started {
            events: up.event_receiver,
            thread: up.thread_handle,
            running: up.running,
            blocking: up.blocking_hotkeys,
            wake: None,
        }
    }
}

#[cfg(target_os = "linux")]
impl From<crate::platform::linux::listener::LinuxListenerState> for Started {
    fn from(up: crate::platform::linux::listener::LinuxListenerState) -> Self {
        Started {
            events: up.event_receiver,
            thread: up.thread_handle,
            running: up.running,
            blocking: up.blocking_hotkeys,
            wake: None,
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
compile_error!("ghostwriter-keys supports macOS, Windows and Linux");

fn start_backend(blocking: Option<BlockingHotkeys>) -> Result<Started> {
    #[cfg(target_os = "macos")]
    let up = crate::platform::macos::listener::spawn(blocking)?;
    #[cfg(target_os = "windows")]
    let up = crate::platform::windows::listener::spawn(blocking)?;
    #[cfg(target_os = "linux")]
    let up = crate::platform::linux::listener::spawn(blocking)?;
    Ok(up.into())
}

/// A live stream of keyboard events from the operating system.
///
/// Dropping it stops the backend thread and waits for it to exit.
pub struct KeyboardListener {
    wake: Option<Box<dyn Fn() + Send>>,
    alive: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    inbox: Receiver<KeyEvent>,
    shared_set: Option<BlockingHotkeys>,
}

impl KeyboardListener {
    /// Observe events without blocking any. Suited to "record a hotkey" UIs.
    /// On macOS this fails when accessibility access has not been granted.
    pub fn new() -> Result<Self> {
        Self::open(None)
    }

    /// Like [`KeyboardListener::new`], but events matching any hotkey in the
    /// shared set are kept from other applications. The set may be edited
    /// while the listener runs.
    ///
    /// On Linux this grabs keyboards exclusively and re-injects the other
    /// events through uinput, failing with an actionable error without write
    /// access to `/dev/uinput`.
    ///
    /// Mouse-button hotkeys are blocked on Windows only; macOS and Linux
    /// detect them but never block them.
    pub fn new_with_blocking(blocking_hotkeys: BlockingHotkeys) -> Result<Self> {
        Self::open(Some(blocking_hotkeys))
    }

    fn open(blocking: Option<BlockingHotkeys>) -> Result<Self> {
        let started = start_backend(blocking)?;
        Ok(Self {
            wake: started.wake,
            alive: started.running,
            worker: started.thread,
            inbox: started.events,
            shared_set: started.blocking,
        })
    }

    /// The shared blocking set, when this listener was built with one.
    pub fn blocking_hotkeys(&self) -> Option<&BlockingHotkeys> {
        self.shared_set.as_ref()
    }

    /// Wait for the next event; errors once the listener has stopped.
    pub fn recv(&self) -> Result<KeyEvent> {
        match self.inbox.recv() {
            Ok(event) => Ok(event),
            Err(_) => Err(Error::EventLoopNotRunning),
        }
    }

    /// Wait up to `timeout` for the next event.
    pub fn recv_timeout(&self, timeout: Duration) -> Result<KeyEvent> {
        match self.inbox.recv_timeout(timeout) {
            Ok(event) => Ok(event),
            Err(RecvTimeoutError::Timeout) => Err(Error::Timeout),
            Err(RecvTimeoutError::Disconnected) => Err(Error::EventLoopNotRunning),
        }
    }

    /// The next event if one is already queued.
    pub fn try_recv(&self) -> Option<KeyEvent> {
        self.inbox.try_recv().ok()
    }
}

impl Drop for KeyboardListener {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::SeqCst);
        if let Some(wake) = self.wake.take() {
            wake();
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
