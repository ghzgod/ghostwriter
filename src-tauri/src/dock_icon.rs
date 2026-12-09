//! The app icon color, as the macOS Dock shows it.
//!
//! The bundle icon is graphite gray, and Finder keeps it: recoloring a signed
//! `.app` on disk would break its code signature and macOS permissions. A
//! custom `app_icon_color` instead recolors the Dock icon while Ghostwriter
//! runs. The webview renders the PNG and sends it to `set_app_icon`, which
//! applies it and caches it as `app-icon.png` in the app data dir so the next
//! launch can show it before the webview loads. Other platforms do nothing.

use tauri::AppHandle;

/// Applies a rendered icon PNG to the Dock, or restores the bundle icon on
/// `None`. A no-op off macOS.
#[tauri::command]
#[specta::specta]
pub fn set_app_icon(app: AppHandle, png: Option<Vec<u8>>) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        macos::set(&app, png)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, png);
        Ok(())
    }
}

/// Shows the cached custom icon at startup, when one is chosen. Call once,
/// after setup.
pub fn init(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    macos::init(app);
    #[cfg(not(target_os = "macos"))]
    let _ = app;
}

#[cfg(target_os = "macos")]
mod macos {
    use std::path::PathBuf;

    use objc2::AnyThread;
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::NSData;
    use tauri::AppHandle;

    use crate::settings::{get_settings, DEFAULT_APP_ICON_COLOR};

    const CACHE_FILE: &str = "app-icon.png";
    const MAX_PNG_BYTES: usize = 2 * 1024 * 1024;
    const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

    fn cache_path(app: &AppHandle) -> Result<PathBuf, String> {
        crate::portable::app_data_dir(app)
            .map(|dir| dir.join(CACHE_FILE))
            .map_err(|e| format!("No app data dir: {e}"))
    }

    /// Checks the PNG signature and size, and that macOS can decode it.
    fn validate(bytes: &[u8]) -> Result<(), String> {
        if bytes.len() > MAX_PNG_BYTES {
            return Err("App icon is larger than 2 MB".to_string());
        }
        if !bytes.starts_with(&PNG_SIGNATURE) {
            return Err("App icon is not a PNG".to_string());
        }
        let data = NSData::with_bytes(bytes);
        match NSImage::initWithData(NSImage::alloc(), &data) {
            Some(_) => Ok(()),
            None => Err("App icon could not be decoded".to_string()),
        }
    }

    /// Sets the Dock icon, or restores the bundle icon on `None`. Main thread only.
    fn apply(mtm: MainThreadMarker, png: Option<&[u8]>) {
        let image = match png {
            Some(bytes) => {
                let data = NSData::with_bytes(bytes);
                match NSImage::initWithData(NSImage::alloc(), &data) {
                    Some(image) => Some(image),
                    None => {
                        log::warn!("Dock icon: could not decode the PNG");
                        return;
                    }
                }
            }
            None => None,
        };
        // SAFETY: called on the main thread (proved by `mtm`) with a valid
        // image, or None to restore the bundle icon.
        unsafe { NSApplication::sharedApplication(mtm).setApplicationIconImage(image.as_deref()) };
    }

    fn apply_on_main(app: &AppHandle, png: Option<Vec<u8>>) {
        let result = app.run_on_main_thread(move || match MainThreadMarker::new() {
            Some(mtm) => apply(mtm, png.as_deref()),
            None => log::warn!("Dock icon: not on the main thread, skipped"),
        });
        if let Err(e) = result {
            log::warn!("Dock icon: could not reach the main thread: {e}");
        }
    }

    pub fn set(app: &AppHandle, png: Option<Vec<u8>>) -> Result<(), String> {
        let path = cache_path(app)?;
        match png {
            None => {
                apply_on_main(app, None);
                match std::fs::remove_file(&path) {
                    Ok(()) => Ok(()),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                    Err(e) => Err(format!("Could not remove the cached app icon: {e}")),
                }
            }
            Some(bytes) => {
                validate(&bytes)?;
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir)
                        .map_err(|e| format!("Could not create the app data dir: {e}"))?;
                }
                std::fs::write(&path, &bytes)
                    .map_err(|e| format!("Could not cache the app icon: {e}"))?;
                apply_on_main(app, Some(bytes));
                Ok(())
            }
        }
    }

    pub fn init(app: &AppHandle) {
        if get_settings(app).app_icon_color == DEFAULT_APP_ICON_COLOR {
            return;
        }
        let Ok(path) = cache_path(app) else { return };
        let Ok(bytes) = std::fs::read(&path) else {
            return;
        };
        if let Err(e) = validate(&bytes) {
            log::warn!("Dock icon: ignoring the cached icon: {e}");
            return;
        }
        apply_on_main(app, Some(bytes));
    }
}
