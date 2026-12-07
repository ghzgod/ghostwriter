//! The one place a Tauri window handle becomes an `NSWindow` reference.

/// Runs `f` on the `NSWindow` behind `window`, or returns `None` when Tauri
/// cannot reach it. Call it on the main thread.
pub(crate) fn with_ns_window<R>(
    window: &tauri::WebviewWindow,
    f: impl FnOnce(&objc2_app_kit::NSWindow) -> R,
) -> Option<R> {
    let ptr = window.ns_window().ok()?;
    // SAFETY: `ns_window` is the live NSWindow (here a panel) behind `window`,
    // and every caller runs on the main thread, so the reference is valid for
    // the duration of `f`.
    let ns_window = unsafe { &*(ptr as *const objc2_app_kit::NSWindow) };
    Some(f(ns_window))
}
