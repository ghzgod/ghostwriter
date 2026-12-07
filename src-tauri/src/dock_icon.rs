//! macOS Dock icon that follows the system appearance.
//!
//! The bundle icon is the light (blue) one. While Ghostwriter runs, the Dock
//! shows `resources/dock/light.png` or `dark.png` to match the *system*
//! appearance, even when the main window is hidden. The app's own appearance
//! setting is ignored on purpose: `NSApp.appearance` may be overridden by it,
//! so the system choice is read from the global `AppleInterfaceStyle` default.
//!
//! A distributed notification (`AppleInterfaceThemeChangedNotification`) fires
//! on every system switch, with no window needed. The default can lag the
//! notification by a moment, so the check runs again shortly after.

use std::ptr::NonNull;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

use block2::RcBlock;
use objc2::AnyThread;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSImage};
use objc2_foundation::{
    ns_string, NSData, NSDistributedNotificationCenter, NSNotification, NSOperationQueue,
    NSUserDefaults,
};
use tauri::AppHandle;

static LIGHT_PNG: &[u8] = include_bytes!("../resources/dock/light.png");
static DARK_PNG: &[u8] = include_bytes!("../resources/dock/dark.png");

const NONE: u8 = 0;
const LIGHT: u8 = 1;
const DARK: u8 = 2;

/// Which icon the Dock currently shows, so a repeat check is a no-op.
static APPLIED: AtomicU8 = AtomicU8::new(NONE);

/// How long after a theme notification to check again (the default can lag).
const RECHECK_DELAY: Duration = Duration::from_millis(400);

fn system_is_dark() -> bool {
    NSUserDefaults::standardUserDefaults()
        .stringForKey(ns_string!("AppleInterfaceStyle"))
        .is_some_and(|style| style.isEqualToString(ns_string!("Dark")))
}

/// Sets the Dock icon for the current system appearance. Main thread only.
fn apply(mtm: MainThreadMarker) {
    let (want, bytes) = if system_is_dark() {
        (DARK, DARK_PNG)
    } else {
        (LIGHT, LIGHT_PNG)
    };
    if APPLIED.load(Ordering::Relaxed) == want {
        return;
    }
    let data = NSData::with_bytes(bytes);
    let Some(image) = NSImage::initWithData(NSImage::alloc(), &data) else {
        log::warn!("Dock icon: could not decode the embedded PNG");
        return;
    };
    // SAFETY: called on the main thread (proved by `mtm`) with a valid image.
    unsafe { NSApplication::sharedApplication(mtm).setApplicationIconImage(Some(&image)) };
    APPLIED.store(want, Ordering::Relaxed);
}

/// Re-checks the system appearance and swaps the Dock icon if it changed.
/// Safe to call from any thread.
pub fn refresh(app: &AppHandle) {
    let result = app.run_on_main_thread(|| match MainThreadMarker::new() {
        Some(mtm) => apply(mtm),
        None => log::warn!("Dock icon: not on the main thread, skipped"),
    });
    if let Err(e) = result {
        log::warn!("Dock icon: could not reach the main thread: {e}");
    }
}

/// Sets the initial Dock icon and starts following system appearance changes.
/// Call once, after setup.
pub fn init(app: &AppHandle) {
    let app = app.clone();
    let on_main = app.clone();
    let result = on_main.run_on_main_thread(move || {
        let Some(mtm) = MainThreadMarker::new() else {
            log::warn!("Dock icon: not on the main thread, skipped");
            return;
        };
        apply(mtm);

        let handle = app.clone();
        let block = RcBlock::new(move |_note: NonNull<NSNotification>| {
            refresh(&handle);
            let later = handle.clone();
            std::thread::spawn(move || {
                std::thread::sleep(RECHECK_DELAY);
                refresh(&later);
            });
        });
        let center = NSDistributedNotificationCenter::defaultCenter();
        // SAFETY: the block only touches a cloned `AppHandle` (Send + Sync) and
        // runs on the main queue.
        let token = unsafe {
            center.addObserverForName_object_queue_usingBlock(
                Some(ns_string!("AppleInterfaceThemeChangedNotification")),
                None,
                Some(&NSOperationQueue::mainQueue()),
                &block,
            )
        };
        // The observer lives as long as the app: never removed.
        std::mem::forget(token);
    });
    if let Err(e) = result {
        log::warn!("Dock icon: could not reach the main thread: {e}");
    }
}
