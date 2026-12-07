use thiserror::Error;

use crate::types::HotkeyId;

/// Everything this crate can fail with.
#[derive(Debug, Error)]
pub enum Error {
    #[error("Hotkey cannot be empty (must have at least a key or modifiers)")]
    EmptyHotkey,

    #[error("Invalid hotkey format: {0}")]
    InvalidHotkeyFormat(String),

    #[error("Unknown modifier: {0}")]
    UnknownModifier(String),

    #[error("Unknown key: {0}")]
    UnknownKey(String),

    #[error("Hotkey already registered: {0}")]
    HotkeyAlreadyRegistered(String),

    #[error("Hotkey with id {0:?} not found")]
    HotkeyNotFound(HotkeyId),

    #[error("Internal error: Mutex poisoned")]
    MutexPoisoned,

    #[error("Operation timed out")]
    Timeout,

    #[error("Event loop not running")]
    EventLoopNotRunning,

    #[error("Accessibility permission not granted. Please enable it in System Settings > Privacy & Security > Accessibility")]
    AccessibilityNotGranted,

    #[error("Failed to create event tap: {0}")]
    EventTapCreationFailed(String),

    #[error("Platform error: {0}")]
    Platform(String),

    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
}

/// Crate-wide result alias.
pub type Result<T> = std::result::Result<T, Error>;
