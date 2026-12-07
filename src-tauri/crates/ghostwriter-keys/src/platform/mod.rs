//! Operating-system backends and the code they share.

#[cfg(target_os = "linux")]
pub(crate) mod linux;
#[cfg(target_os = "macos")]
pub mod macos;
pub(crate) mod state;
#[cfg(target_os = "windows")]
pub(crate) mod windows;
