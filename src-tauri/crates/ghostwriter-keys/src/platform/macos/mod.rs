//! macOS backend: CGEventTap listener, keycode tables, accessibility checks.

pub(crate) mod keycode;
pub(crate) mod listener;
mod permissions;

#[cfg(test)]
mod keycode_pin;
