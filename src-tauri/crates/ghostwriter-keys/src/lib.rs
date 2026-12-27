//! Global keyboard shortcuts for macOS, Windows and Linux.
//!
//! What it offers:
//!
//! - system-wide hotkeys that fire while another application has focus
//! - blocking, so a registered hotkey never reaches the focused application
//! - modifier-only hotkeys such as `Cmd+Shift`
//! - hotkeys parsed from text (`"Ctrl+Alt+Space"`) and serializable with serde
//! - a raw [`KeyboardListener`] for "press the keys you want" recording UIs
//!
//! # Registering hotkeys
//!
//! ```no_run
//! use ghostwriter_keys::{HotkeyManager, Hotkey, Modifiers, Key};
//!
//! fn main() -> ghostwriter_keys::Result<()> {
//!     let manager = HotkeyManager::new()?;
//!
//!     let typed = Hotkey::new(Modifiers::CMD | Modifiers::SHIFT, Key::K)?;
//!     let first = manager.register(typed)?;
//!
//!     let from_text: Hotkey = "Ctrl+Alt+Space".parse()?;
//!     let second = manager.register(from_text)?;
//!     println!("registered {:?} and {:?}", first, second);
//!
//!     while let Ok(event) = manager.recv() {
//!         println!("hotkey {:?} is now {:?}", event.id, event.state);
//!     }
//!     Ok(())
//! }
//! ```
//!
//! # Recording a hotkey
//!
//! ```no_run
//! use ghostwriter_keys::KeyboardListener;
//!
//! let listener = KeyboardListener::new()?;
//! while let Ok(event) = listener.recv() {
//!     if event.is_key_down {
//!         if let Ok(hotkey) = event.as_hotkey() {
//!             println!("captured {}", hotkey);
//!             break;
//!         }
//!     }
//! }
//! # Ok::<(), ghostwriter_keys::Error>(())
//! ```
//!
//! # Platform notes
//!
//! ## macOS
//!
//! The process needs accessibility access; constructors fail with
//! [`Error::AccessibilityNotGranted`] without it.
//!
//! ## Windows
//!
//! Built on low-level keyboard hooks; no permissions are needed.
//!
//! ## Linux
//!
//! Events come straight from evdev (`/dev/input/event*`), so Wayland, X11 and
//! the console behave alike. The process needs read access to those nodes
//! (the `input` group, or the udev rule below). Blocking grabs keyboards
//! exclusively and re-injects everything that is not blocked through uinput,
//! so it also needs write access to `/dev/uinput`; without it the blocking
//! constructors fail with a descriptive error and the non-blocking listener
//! keeps working.
//!
//! ### Packaging for Linux
//!
//! Prefer a udev `uaccess` rule to asking users to join the `input` group:
//! systemd-logind then grants the active seat user access through device
//! ACLs, immediately and without leaking to SSH sessions. One file covers
//! listening and blocking:
//!
//! ```text
//! # /usr/lib/udev/rules.d/70-yourapp-input.rules
//! # (uaccess rules must sort before 73-seat-late.rules: keep the number < 73)
//! KERNEL=="uinput", TAG+="uaccess"
//! SUBSYSTEM=="input", KERNEL=="event*", TAG+="uaccess"
//! ```
//!
//! deb and rpm packages install it and run
//! `udevadm control --reload && udevadm trigger` after install. Formats
//! without an installer (AppImage) can write it on first run, for example
//! through `pkexec`, then retry at once. Fall back gracefully where blocking
//! is unavailable:
//!
//! ```no_run
//! use ghostwriter_keys::HotkeyManager;
//!
//! let manager = HotkeyManager::new_with_blocking()
//!     .or_else(|_| HotkeyManager::new()); // detect only, no blocking
//! // if both fail, ask the user to grant access and try again
//! # drop(manager);
//! ```
//!
//! Reading `/dev/input` is by nature a keyboard-read capability; the kernel
//! has nothing narrower. Sandboxes that hide it (Flatpak) cannot use this
//! backend.

mod error;
mod listener;
mod manager;
mod platform;
mod types;

#[cfg(test)]
mod contract_tests;

pub use crate::error::Error;
pub use crate::error::Result;
pub use crate::listener::BlockingHotkeys;
pub use crate::listener::KeyboardListener;
pub use crate::manager::HotkeyManager;
pub use crate::types::{Hotkey, HotkeyEvent, HotkeyId, HotkeyState, KeyEvent};
pub use crate::types::{Key, Modifiers};

/// Stamped by the app on the keys it sends itself, so the Windows hook can
/// tell them from the user's (macOS names the sending process instead).
pub const OWN_INPUT_MARK: usize = 0x4757_4B59;
