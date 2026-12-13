//! The menu bar popover: a small borderless window under the tray icon that
//! shows the same summary the onboarding "All set" screen draws (status,
//! languages, speech model, shortcut, start at login) and a few menu rows.
//!
//! One hidden window is created at startup and reused. A left click on the tray
//! icon toggles it, centered under the icon and clamped to the screen's work
//! area. It hides when it loses focus, on Escape (the page asks for it), and
//! when the icon is clicked again. A right click keeps showing the native menu,
//! which the tray still carries.
//!
//! Only macOS opens it for now; elsewhere the tray keeps its native menu.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use log::{error, warn};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconEvent};
use tauri::{
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, WindowEvent,
};

pub const LABEL: &str = "tray_popover";

/// Width of the panel itself, in logical points (`--tp-width` in the page).
const PANEL_WIDTH: f64 = 310.0;
/// Transparent room on each side of the panel, so its shadow isn't cut off.
const SIDE_PAD: f64 = 16.0;
const WINDOW_WIDTH: f64 = PANEL_WIDTH + 2.0 * SIDE_PAD;
const START_HEIGHT: f64 = 340.0;
/// The tallest the window may grow, whatever the page reports.
const MAX_HEIGHT: f64 = 640.0;
/// Space between the menu bar and the panel.
const GAP_BELOW_BAR: f64 = 2.0;
/// The panel never comes closer than this to a screen edge.
const SCREEN_EDGE: f64 = 6.0;
/// A click on the icon that follows a blur this closely is the same click: the
/// press took focus away and hid the popover, so the release must not reopen it.
const REOPEN_GUARD_MS: u64 = 350;

/// When the popover last hid (ms since the epoch); 0 for never.
static LAST_HIDDEN_MS: AtomicU64 = AtomicU64::new(0);

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Left edge of the panel (logical) so it is centered on the icon, kept inside
/// `[area_left, area_right]` with a margin.
fn panel_left(icon_center: f64, area_left: f64, area_right: f64) -> f64 {
    let ideal = icon_center - PANEL_WIDTH / 2.0;
    let min = area_left + SCREEN_EDGE;
    let max = area_right - PANEL_WIDTH - SCREEN_EDGE;
    if max < min {
        min
    } else {
        ideal.clamp(min, max)
    }
}

/// Where the window goes (logical, top-left) for an icon rect on `monitor`.
fn window_origin(monitor: &tauri::Monitor, rect: &tauri::Rect) -> (f64, f64) {
    let scale = monitor.scale_factor();
    let pos = rect.position.to_physical::<f64>(scale);
    let size = rect.size.to_physical::<f64>(scale);
    let icon_center = (pos.x + size.width / 2.0) / scale;
    let icon_bottom = (pos.y + size.height) / scale;

    let work = monitor.work_area();
    let area_left = work.position.x as f64 / scale;
    let area_right = area_left + work.size.width as f64 / scale;
    let area_top = work.position.y as f64 / scale;
    let monitor_top = monitor.position().y as f64 / scale;

    // The work area starts below the menu bar; with an auto-hidden bar it
    // doesn't, so the icon's own bottom edge is the fallback.
    let bar_bottom = if area_top > monitor_top {
        area_top
    } else {
        icon_bottom
    };
    (
        panel_left(icon_center, area_left, area_right) - SIDE_PAD,
        bar_bottom + GAP_BELOW_BAR,
    )
}

fn place(app: &AppHandle, window: &WebviewWindow, rect: &tauri::Rect) {
    let probe = rect.position.to_physical::<f64>(1.0);
    let monitor = app
        .monitor_from_point(probe.x, probe.y)
        .ok()
        .flatten()
        .or_else(|| window.primary_monitor().ok().flatten());
    let Some(monitor) = monitor else {
        warn!("No monitor found to place the tray popover");
        return;
    };
    let (x, y) = window_origin(&monitor, rect);
    if let Err(e) = window.set_position(LogicalPosition::new(x, y)) {
        error!("Failed to place the tray popover: {}", e);
    }
}

fn show(app: &AppHandle, window: &WebviewWindow, rect: &tauri::Rect) {
    place(app, window, rect);
    if let Err(e) = window.show() {
        error!("Failed to show the tray popover: {}", e);
        return;
    }
    if let Err(e) = window.set_focus() {
        warn!("Failed to focus the tray popover: {}", e);
    }
    let _ = app.emit(
        "tray-popover-shown",
        crate::tray::dictation_status_name(app),
    );
}

/// Hides the popover and notes when, so the icon click that caused a blur
/// doesn't bring it straight back.
pub fn hide(app: &AppHandle) {
    let Some(window) = app.get_webview_window(LABEL) else {
        return;
    };
    if !window.is_visible().unwrap_or(false) {
        return;
    }
    LAST_HIDDEN_MS.store(now_ms(), Ordering::SeqCst);
    if let Err(e) = window.hide() {
        error!("Failed to hide the tray popover: {}", e);
    }
}

/// Handles a tray icon event: a left click toggles the popover. Anything else,
/// including the right click that opens the native menu, is left alone.
pub fn on_tray_event(app: &AppHandle, event: &TrayIconEvent) {
    let TrayIconEvent::Click {
        button: MouseButton::Left,
        button_state: MouseButtonState::Up,
        rect,
        ..
    } = event
    else {
        return;
    };
    let Some(window) = app.get_webview_window(LABEL) else {
        return;
    };
    if window.is_visible().unwrap_or(false) {
        hide(app);
    } else if now_ms().saturating_sub(LAST_HIDDEN_MS.load(Ordering::SeqCst)) >= REOPEN_GUARD_MS {
        show(app, &window, rect);
    }
}

/// Creates the popover hidden. It is created once and reused.
pub fn create_tray_popover(app: &AppHandle) {
    let mut builder =
        WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("src/popover/index.html".into()))
            .title("Ghostwriter")
            .inner_size(WINDOW_WIDTH, START_HEIGHT)
            .resizable(false)
            .maximizable(false)
            .minimizable(false)
            .closable(false)
            .decorations(false)
            .transparent(true)
            .shadow(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .visible_on_all_workspaces(true)
            .focused(false)
            .visible(false);

    if let Some(data_dir) = crate::portable::data_dir() {
        builder = builder.data_directory(data_dir.join("webview"));
    }

    match builder.build() {
        Ok(window) => {
            let handle = app.clone();
            window.on_window_event(move |event| {
                if let WindowEvent::Focused(false) = event {
                    hide(&handle);
                }
            });
        }
        Err(e) => error!("Failed to create the tray popover: {}", e),
    }
}

/// Called by the page after layout with the panel's height (shadow room
/// included) in logical points, so the window is exactly as tall as its content.
#[tauri::command]
#[specta::specta]
pub fn set_tray_popover_height(app: AppHandle, height: f64) {
    if !height.is_finite() || height <= 0.0 {
        return;
    }
    let Some(window) = app.get_webview_window(LABEL) else {
        return;
    };
    let height = height.ceil().min(MAX_HEIGHT);
    if let Err(e) = window.set_size(LogicalSize::new(WINDOW_WIDTH, height)) {
        warn!("Failed to size the tray popover: {}", e);
    }
}

/// Hides the popover (Escape).
#[tauri::command]
#[specta::specta]
pub fn hide_tray_popover(app: AppHandle) {
    hide(&app);
}

/// Opens the main window, on `section` when one is named, and hides the popover.
#[tauri::command]
#[specta::specta]
pub fn popover_open_main(app: AppHandle, section: Option<String>) {
    hide(&app);
    crate::show_main_window(&app);
    if let Some(section) = section.filter(|s| matches!(s.as_str(), "general" | "models")) {
        let _ = app.emit("navigate-section", section);
    }
}

/// Copies the last dictation, the same action as the tray menu's item.
#[tauri::command]
#[specta::specta]
pub fn popover_copy_last(app: AppHandle) {
    hide(&app);
    crate::tray::copy_last_transcript(&app);
}

/// Quits, the same as the tray menu's Quit.
#[tauri::command]
#[specta::specta]
pub fn popover_quit(app: AppHandle) {
    app.exit(0);
}

#[cfg(test)]
mod tests {
    use super::{panel_left, PANEL_WIDTH, SCREEN_EDGE};

    #[test]
    fn centres_under_the_icon() {
        let left = panel_left(800.0, 0.0, 1600.0);
        assert_eq!(left, 800.0 - PANEL_WIDTH / 2.0);
    }

    #[test]
    fn stays_inside_the_right_edge() {
        let left = panel_left(1590.0, 0.0, 1600.0);
        assert_eq!(left, 1600.0 - PANEL_WIDTH - SCREEN_EDGE);
    }

    #[test]
    fn stays_inside_the_left_edge() {
        let left = panel_left(5.0, 100.0, 1700.0);
        assert_eq!(left, 100.0 + SCREEN_EDGE);
    }

    #[test]
    fn a_screen_narrower_than_the_panel_pins_to_the_left() {
        assert_eq!(panel_left(100.0, 0.0, 200.0), SCREEN_EDGE);
    }
}
