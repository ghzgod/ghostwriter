use crate::input;
use crate::notices::Notice;
use crate::settings;
use crate::settings::{OverlayPosition, OverlayStyle};
use crate::unsure_window::{Pill, Rect};
#[cfg(target_os = "macos")]
use crate::utils::run_on_main_wait;
use crate::utils::OwnMoveGate;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize};

#[cfg(not(target_os = "macos"))]
use log::debug;

#[cfg(not(target_os = "macos"))]
use tauri::WebviewWindowBuilder;

#[cfg(target_os = "macos")]
use crate::macos_window::with_ns_window;
#[cfg(target_os = "macos")]
use tauri::WebviewUrl;

#[cfg(target_os = "macos")]
use tauri_nspanel::{tauri_panel, CollectionBehavior, PanelBuilder, PanelLevel, StyleMask};

#[cfg(target_os = "linux")]
use crate::utils;

#[cfg(target_os = "linux")]
use gtk_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

#[cfg(target_os = "macos")]
tauri_panel! {
    panel!(RecordingOverlayPanel {
        config: {
            // Never made key on show (see `show_without_key`); it becomes key
            // when the user clicks the live text to edit it, or presses an
            // arrow key while the Ghost Bar is up (`edit_with_key`), and
            // `release_keyboard` hands the keyboard back afterwards.
            can_become_key_window: true,
            is_floating_panel: true
        }
    })
}

// Native overlay window sizes (logical points). One window is reused for every
// state and resized in `show_overlay_state`; each size need only be at least as
// large as the card it hosts (the `--ov-*` vars in RecordingOverlay.css). The
// card is CSS-anchored flush to the screen edge, so window height doesn't move
// where the card sits, only the top and bottom offsets do. Keep
// these in sync with the CSS card geometry.
//
// On Windows these sizes are additionally multiplied by the accessibility text
// scale (see windows_text_scale_factor), which WebView2 applies as a zoom.
//
// Each size also holds --ov-pad (12) of room for the card's shadow on the sides
// the card does not touch.
//
// Compact overlay (Minimal / transcribing / processing): the 40h pill animates
// width from 172 (--ov-rest-w) to 216 (--ov-work-w) and expands from center. The
// widest state is a notice: a title of up to 215, 80 around it
// (NOTICE_PILL_CHROME) and the shadow room.
const OVERLAY_WIDTH: f64 = 320.0;
const OVERLAY_HEIGHT: f64 = 52.0;

// Fits a 392 panel with three 18px text lines (57 with their offset) over the
// 40 row, 12 of top padding, and the shadow room, with a little slack.
const OVERLAY_STREAM_WIDTH: f64 = 416.0;
const OVERLAY_STREAM_HEIGHT: f64 = 128.0;

const NOTICE_STATE: &str = "notice";
const LIVE_NOTICE_STATE: &str = "live_notice";

/// How long a notice holds before the overlay fades it.
const NOTICE_HOLD: Duration = Duration::from_secs(4);

fn is_live_state(state: &str) -> bool {
    state == "streaming" || state == LIVE_NOTICE_STATE
}

/// The notice form that matches the session it replaces, so the window never
/// changes size for one. A notice with no session gets the compact form.
fn notice_state(session_is_live: bool) -> &'static str {
    if session_is_live {
        LIVE_NOTICE_STATE
    } else {
        NOTICE_STATE
    }
}

/// Overlay window size (logical) for a given UI state.
fn overlay_dimensions(state: &str) -> (f64, f64) {
    if is_live_state(state) {
        (OVERLAY_STREAM_WIDTH, OVERLAY_STREAM_HEIGHT)
    } else {
        (OVERLAY_WIDTH, OVERLAY_HEIGHT)
    }
}

static LAST_MIC_LEVEL_EMIT: AtomicU64 = AtomicU64::new(0);
const EMIT_THROTTLE_MS: u64 = 33; // ~30 FPS

/// macOS: gap between the bottom of the menu bar and a Top overlay. The menu bar
/// height itself is read from the screen (it is taller on a notched Mac).
#[cfg(target_os = "macos")]
const OVERLAY_TOP_GAP: f64 = 22.0;
#[cfg(any(target_os = "windows", target_os = "linux"))]
const OVERLAY_TOP_OFFSET: f64 = 4.0;

#[cfg(target_os = "macos")]
const OVERLAY_BOTTOM_OFFSET: f64 = 15.0;

#[cfg(any(target_os = "windows", target_os = "linux"))]
const OVERLAY_BOTTOM_OFFSET: f64 = 40.0;

/// Configures the edge and offset of a GTK layer surface. gtk-layer-shell
/// commits anchor and margin changes itself, including while the surface is
/// mapped, so changing position does not require a manual hide/show cycle.
#[cfg(target_os = "linux")]
fn configure_layer_shell_position(gtk_window: &gtk::ApplicationWindow, position: OverlayPosition) {
    let (edge, opposite_edge, margin) = match position {
        OverlayPosition::Top | OverlayPosition::Notch => {
            (Edge::Top, Edge::Bottom, OVERLAY_TOP_OFFSET)
        }
        OverlayPosition::Bottom => (Edge::Bottom, Edge::Top, OVERLAY_BOTTOM_OFFSET),
    };

    gtk_window.set_anchor(edge, true);
    gtk_window.set_anchor(opposite_edge, false);
    gtk_window.set_layer_shell_margin(edge, margin.round() as i32);
    gtk_window.set_layer_shell_margin(opposite_edge, 0);
}

/// Configures a GTK layer surface before it is shown.
///
/// Tauri's normal `set_size` path calls `gtk_window_resize`, but layer surfaces
/// derive their dimensions from GTK's size request. gtk-layer-shell documents
/// the `set_size_request` + `resize(1, 1)` sequence for forcing a new size.
#[cfg(target_os = "linux")]
fn configure_layer_shell_surface(
    gtk_window: &gtk::ApplicationWindow,
    position: OverlayPosition,
    width: f64,
    height: f64,
) {
    use gtk::prelude::{GtkWindowExt, WidgetExt};

    configure_layer_shell_position(gtk_window, position);

    gtk_window.set_size_request(
        width.round().max(1.0) as i32,
        height.round().max(1.0) as i32,
    );
    gtk_window.resize(1, 1);
}

/// Initializes GTK layer shell for Linux overlay window
/// Returns true if layer shell was successfully initialized, false otherwise
#[cfg(target_os = "linux")]
fn init_gtk_layer_shell(overlay_window: &tauri::webview::WebviewWindow) -> bool {
    if utils::env_flag_enabled("GHOSTWRITER_NO_GTK_LAYER_SHELL") {
        debug!("Skipping GTK layer shell init (GHOSTWRITER_NO_GTK_LAYER_SHELL is enabled)");
        return false;
    }

    if !gtk_layer_shell::is_supported() {
        return false;
    }

    // Try to get the GTK window from the Tauri webview
    if let Ok(gtk_window) = overlay_window.gtk_window() {
        gtk_window.init_layer_shell();
        gtk_window.set_layer(Layer::Overlay);
        gtk_window.set_keyboard_mode(KeyboardMode::None);
        gtk_window.set_exclusive_zone(0);

        let overlay_position = settings::get_settings(overlay_window.app_handle()).overlay_position;
        configure_layer_shell_surface(&gtk_window, overlay_position, OVERLAY_WIDTH, OVERLAY_HEIGHT);

        let initialized = gtk_window.is_layer_window();
        LAYER_SHELL_ACTIVE.store(initialized, Ordering::SeqCst);
        return initialized;
    }
    false
}

/// Forces a window to be topmost using Win32 API (Windows only)
/// This is more reliable than Tauri's set_always_on_top which can be overridden
#[cfg(target_os = "windows")]
fn force_overlay_topmost(overlay_window: &tauri::webview::WebviewWindow) {
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW,
    };

    // Clone because run_on_main_thread takes 'static
    let overlay_clone = overlay_window.clone();

    // Make sure the Win32 call happens on the UI thread
    let _ = overlay_clone.clone().run_on_main_thread(move || {
        if let Ok(hwnd) = overlay_clone.hwnd() {
            unsafe {
                // Force Z-order: make this window topmost without changing size/pos or stealing focus
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
        }
    });
}

pub(crate) fn get_monitor_with_cursor(app_handle: &AppHandle) -> Option<tauri::Monitor> {
    if let Some(mouse_location) = input::get_cursor_position(app_handle) {
        if let Ok(monitors) = app_handle.available_monitors() {
            for monitor in monitors {
                // On Windows both the cursor (enigo -> GetCursorPos) and the
                // monitor bounds are physical pixels, so compare them directly.
                #[cfg(target_os = "windows")]
                if is_mouse_within_monitor(mouse_location, monitor.position(), monitor.size()) {
                    return Some(monitor);
                }

                // macOS/Linux: enigo returns logical coords, so scale the bounds down.
                #[cfg(not(target_os = "windows"))]
                {
                    let scale = monitor.scale_factor();
                    let pos = PhysicalPosition::new(
                        (monitor.position().x as f64 / scale) as i32,
                        (monitor.position().y as f64 / scale) as i32,
                    );
                    let size = PhysicalSize::new(
                        (monitor.size().width as f64 / scale) as u32,
                        (monitor.size().height as f64 / scale) as u32,
                    );
                    if is_mouse_within_monitor(mouse_location, &pos, &size) {
                        return Some(monitor);
                    }
                }
            }
        }
    }

    app_handle.primary_monitor().ok().flatten()
}

fn is_mouse_within_monitor(
    mouse_pos: (i32, i32),
    monitor_pos: &PhysicalPosition<i32>,
    monitor_size: &PhysicalSize<u32>,
) -> bool {
    let (mouse_x, mouse_y) = mouse_pos;
    let PhysicalPosition {
        x: monitor_x,
        y: monitor_y,
    } = *monitor_pos;
    let PhysicalSize {
        width: monitor_width,
        height: monitor_height,
    } = *monitor_size;

    mouse_x >= monitor_x
        && mouse_x < (monitor_x + monitor_width as i32)
        && mouse_y >= monitor_y
        && mouse_y < (monitor_y + monitor_height as i32)
}

/// A screen's left edge, top edge and width in logical points, y measured down
/// from the top of the primary screen.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ScreenRect {
    x: f64,
    y: f64,
    width: f64,
}

/// Origin for the Top and Notch placements. Notch hangs from the very top edge
/// of the notched screen, centered; with no notched screen (or any other
/// position) it is the plain Top placement on `monitor`, `top_offset` down.
fn top_anchored_origin(
    position: OverlayPosition,
    width: f64,
    monitor: ScreenRect,
    top_offset: f64,
    notch: Option<ScreenRect>,
) -> (f64, f64) {
    match (position, notch) {
        (OverlayPosition::Notch, Some(screen)) => {
            (screen.x + (screen.width - width) / 2.0, screen.y)
        }
        _ => (
            monitor.x + (monitor.width - width) / 2.0,
            monitor.y + top_offset,
        ),
    }
}

/// Distance from the top of `monitor` to the Top overlay: the real menu bar
/// height (work area inset) plus a fixed gap.
#[cfg(target_os = "macos")]
fn top_offset_for(monitor: &tauri::Monitor) -> f64 {
    let scale = monitor.scale_factor();
    let inset = (monitor.work_area().position.y - monitor.position().y) as f64 / scale;
    inset.max(0.0) + OVERLAY_TOP_GAP
}

#[cfg(not(target_os = "macos"))]
fn top_offset_for(_monitor: &tauri::Monitor) -> f64 {
    OVERLAY_TOP_OFFSET
}

/// Frames of every connected screen that has a notch (safe-area top inset above
/// zero), in the top-left logical space the overlay positions use. Needs the
/// main thread; off it, reports none so callers fall back to Top.
#[cfg(target_os = "macos")]
fn notched_screens() -> Vec<ScreenRect> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSScreen;

    let Some(mtm) = MainThreadMarker::new() else {
        return Vec::new();
    };
    let screens = NSScreen::screens(mtm);
    // The first screen is the primary one, whose bottom-left is the AppKit origin.
    let Some(primary) = screens.iter().next() else {
        return Vec::new();
    };
    let primary_height = primary.frame().size.height;
    screens
        .iter()
        .filter(|screen| screen.safeAreaInsets().top > 0.0)
        .map(|screen| {
            let frame = screen.frame();
            ScreenRect {
                x: frame.origin.x,
                y: primary_height - (frame.origin.y + frame.size.height),
                width: frame.size.width,
            }
        })
        .collect()
}

#[cfg(target_os = "macos")]
fn notch_screen() -> Option<ScreenRect> {
    notched_screens().into_iter().next()
}

#[cfg(not(target_os = "macos"))]
fn notch_screen() -> Option<ScreenRect> {
    None
}

/// Whether any connected screen has a notch, so Settings only offers the Notch
/// position on a Mac that can use it. Always false off macOS.
#[tauri::command]
#[specta::specta]
pub fn has_notch(app: AppHandle) -> bool {
    #[cfg(target_os = "macos")]
    {
        if objc2::MainThreadMarker::new().is_some() {
            return !notched_screens().is_empty();
        }
        run_on_main_wait(&app, Some(Duration::from_millis(500)), || {
            !notched_screens().is_empty()
        })
        .unwrap_or(false)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
        false
    }
}

/// Returns overlay position in logical coordinates (points on macOS).
///
/// The Bottom anchor uses the macOS work area (visibleFrame) so the overlay
/// tracks the Dock, above it when shown, at the screen edge when hidden.
/// This relies on tauri 2.11's work_area.position.y fix, the same
/// bug that led us to abandon work_area for full monitor bounds. Top and
/// the other platforms keep full monitor bounds plus the fixed offsets
/// (work_area is unreliable on Wayland; Windows' offset clears the taskbar).
///
/// We must use LogicalPosition (not PhysicalPosition) because Tauri/tao
/// converts PhysicalPosition using the scale factor of the monitor the window
/// is *currently* on, which is wrong when moving cross-monitor. Windows uses
/// `place_windows_overlay` instead (no single logical space across mixed DPI).
fn calculate_overlay_position(
    app_handle: &AppHandle,
    width: f64,
    height: f64,
) -> Option<(f64, f64)> {
    let position = settings::get_settings(app_handle).overlay_position;
    calculate_overlay_position_for(app_handle, width, height, position)
}

/// Where the compact recording pill sits, for the Ask When Unsure card to sit
/// beside it: its rectangle in logical points, and whether it hangs from the
/// top. With the overlay switched off this is where the bottom pill would be.
pub(crate) fn pill_placement(app_handle: &AppHandle) -> Option<Pill> {
    let settings = settings::get_settings(app_handle);
    let (edge, at_top) = if settings.overlay_style == OverlayStyle::None {
        (OverlayPosition::Bottom, false)
    } else {
        (
            settings.overlay_position,
            settings.overlay_position != OverlayPosition::Bottom,
        )
    };
    let (x, y) = calculate_overlay_position_for(app_handle, OVERLAY_WIDTH, OVERLAY_HEIGHT, edge)?;
    Some(Pill {
        rect: Rect {
            x,
            y,
            w: OVERLAY_WIDTH,
            h: OVERLAY_HEIGHT,
        },
        at_top,
    })
}

fn calculate_overlay_position_for(
    app_handle: &AppHandle,
    width: f64,
    height: f64,
    overlay_position: OverlayPosition,
) -> Option<(f64, f64)> {
    let monitor = get_monitor_with_cursor(app_handle)?;
    let scale = monitor.scale_factor();
    let monitor_x = monitor.position().x as f64 / scale;
    let monitor_y = monitor.position().y as f64 / scale;
    let monitor_width = monitor.size().width as f64 / scale;

    let x = monitor_x + (monitor_width - width) / 2.0;
    let y = match overlay_position {
        OverlayPosition::Top | OverlayPosition::Notch => {
            let notch = if overlay_position == OverlayPosition::Notch {
                notch_screen()
            } else {
                None
            };
            let monitor_rect = ScreenRect {
                x: monitor_x,
                y: monitor_y,
                width: monitor_width,
            };
            return Some(top_anchored_origin(
                overlay_position,
                width,
                monitor_rect,
                top_offset_for(&monitor),
                notch,
            ));
        }
        OverlayPosition::Bottom => {
            // work_area.position shares monitor.position's global coordinate
            // space, so no monitor offset is added.
            #[cfg(target_os = "macos")]
            let bottom = {
                let wa = monitor.work_area();
                (wa.position.y as f64 + wa.size.height as f64) / scale
            };
            #[cfg(not(target_os = "macos"))]
            let bottom = monitor_y + monitor.size().height as f64 / scale;

            bottom - height - OVERLAY_BOTTOM_OFFSET
        }
    };

    Some((x, y))
}

/// Current overlay window size in logical units (points), for repositioning
/// without assuming a fixed size (compact vs. streaming).
#[cfg(not(target_os = "windows"))]
fn current_overlay_logical_size(window: &tauri::webview::WebviewWindow) -> Option<(f64, f64)> {
    let size = window.inner_size().ok()?;
    let scale = window.scale_factor().ok()?;
    Some((size.width as f64 / scale, size.height as f64 / scale))
}

#[cfg(target_os = "windows")]
static WINDOWS_OVERLAY_IS_STREAMING: AtomicBool = AtomicBool::new(false);

/// Windows accessibility text size (Settings > Accessibility > Text size), a
/// separate axis from display scaling that WebView2 applies as a document zoom.
#[cfg(target_os = "windows")]
fn windows_text_scale_factor() -> f64 {
    // Absent until the user moves the slider off 100%; stored as a percentage.
    winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Accessibility")
        .and_then(|key| key.get_value::<u32, _>("TextScaleFactor"))
        .map(|percent| (percent as f64 / 100.0).clamp(1.0, 2.25))
        .unwrap_or(1.0)
}

/// Overlay rectangle in the destination monitor's physical pixels, so nothing
/// is converted through the window's previous-monitor DPI.
#[cfg(target_os = "windows")]
fn windows_overlay_bounds(
    monitor_position: PhysicalPosition<i32>,
    monitor_size: PhysicalSize<u32>,
    scale: f64,
    text_scale: f64,
    logical_width: f64,
    logical_height: f64,
    overlay_position: OverlayPosition,
) -> (i32, i32, i32, i32) {
    // Grow the window with the text scale; offsets stay DPI-only since the
    // card sits flush against the window's screen-edge side.
    let content_scale = scale * text_scale;
    let width = (logical_width * content_scale).round().max(1.0) as i32;
    let height = (logical_height * content_scale).round().max(1.0) as i32;
    let x = (monitor_position.x as f64 + (monitor_size.width as f64 - width as f64) / 2.0).round()
        as i32;
    let y = match overlay_position {
        OverlayPosition::Top | OverlayPosition::Notch => {
            (monitor_position.y as f64 + OVERLAY_TOP_OFFSET * scale).round() as i32
        }
        OverlayPosition::Bottom => (monitor_position.y as f64 + monitor_size.height as f64
            - height as f64
            - OVERLAY_BOTTOM_OFFSET * scale)
            .round() as i32,
    };

    (x, y, width, height)
}

/// Moves and sizes the overlay in one native SetWindowPos, bypassing tao's
/// current-DPI logical conversion that mislands cross-monitor moves.
#[cfg(target_os = "windows")]
fn place_windows_overlay(
    app_handle: &AppHandle,
    overlay_window: &tauri::webview::WebviewWindow,
    logical_width: f64,
    logical_height: f64,
) -> Result<(), String> {
    use windows::Win32::UI::WindowsAndMessaging::{SetWindowPos, SWP_NOACTIVATE, SWP_NOZORDER};

    let monitor = get_monitor_with_cursor(app_handle)
        .ok_or_else(|| "failed to determine the monitor containing the cursor".to_string())?;
    let text_scale = windows_text_scale_factor();
    let (x, y, width, height) = windows_overlay_bounds(
        *monitor.position(),
        *monitor.size(),
        monitor.scale_factor(),
        text_scale,
        logical_width,
        logical_height,
        settings::get_settings(app_handle).overlay_position,
    );
    let hwnd = overlay_window
        .hwnd()
        .map_err(|error| format!("failed to get overlay window handle: {error}"))?;

    OWN_MOVES.stamp();
    unsafe {
        SetWindowPos(
            hwnd,
            None,
            x,
            y,
            width,
            height,
            SWP_NOACTIVATE | SWP_NOZORDER,
        )
        .map_err(|error| format!("failed to set overlay bounds: {error}"))?;
    }

    log::debug!(
        "windows overlay bounds: x={} y={} width={} height={} scale={} text_scale={}",
        x,
        y,
        width,
        height,
        monitor.scale_factor(),
        text_scale
    );
    Ok(())
}

// The user can drag the pill aside during a dictation (a drag region in the
// page calls start_dragging). The dragged spot is never saved: the next show
// from hidden recomputes the placement, and while a drag stands our own
// repositioning stays out of the way.

/// The user moved the pill during this session. Cleared when it hides.
static USER_MOVED_PILL: AtomicBool = AtomicBool::new(false);

/// Our own set_position and set_size, to tell them from the user's drag.
static OWN_MOVES: OwnMoveGate = OwnMoveGate::new();

/// Whether we may place the pill. A fresh show always does; otherwise only
/// while the user has not dragged it.
fn should_reposition(user_moved: bool, fresh_show: bool) -> bool {
    fresh_show || !user_moved
}

fn handle_overlay_moved(window: &tauri::webview::WebviewWindow) {
    if !window.is_visible().unwrap_or(false) {
        return;
    }
    if !OWN_MOVES.is_own() {
        USER_MOVED_PILL.store(true, Ordering::SeqCst);
    }
}

fn watch_overlay_moves(window: &tauri::webview::WebviewWindow) {
    let watched = window.clone();
    window.on_window_event(move |event| {
        if matches!(event, tauri::WindowEvent::Moved(_)) {
            handle_overlay_moved(&watched);
        }
    });
}

/// Creates the recording overlay window and keeps it hidden by default
#[cfg(not(target_os = "macos"))]
pub fn create_recording_overlay(app_handle: &AppHandle) {
    // On Linux (Wayland), monitor detection often fails, but we don't need exact coordinates
    // for Layer Shell as we use anchors. On other platforms, we require a monitor.
    #[cfg(not(target_os = "linux"))]
    {
        let position = calculate_overlay_position(app_handle, OVERLAY_WIDTH, OVERLAY_HEIGHT);
        if position.is_none() {
            debug!("Failed to determine overlay position, not creating overlay window");
            return;
        }
    }

    // On X11 the overlay must stay resizable. tao turns resizing off on the
    // first map, and GTK then sizes a non-resizable window to its content's
    // natural size, which WebKitWebView reports as 200px tall. The window
    // grew past the 50px its position was computed for, and the card, anchored
    // to the window's bottom edge, was drawn below the screen. The
    // window has no decorations, so this offers the user nothing new.
    #[cfg(target_os = "linux")]
    let resizable = !utils::is_wayland();
    #[cfg(not(target_os = "linux"))]
    let resizable = false;

    // Position starts unset, update_overlay_position() sets the correct
    // LogicalPosition before the overlay is shown.
    let mut builder = WebviewWindowBuilder::new(
        app_handle,
        "recording_overlay",
        tauri::WebviewUrl::App("src/overlay/index.html".into()),
    )
    .title("Recording")
    .resizable(resizable)
    .inner_size(OVERLAY_WIDTH, OVERLAY_HEIGHT)
    .shadow(false)
    .maximizable(false)
    .minimizable(false)
    .closable(false)
    .accept_first_mouse(true)
    .decorations(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .transparent(true)
    .focusable(false)
    .focused(false)
    .visible(false);

    if let Some(data_dir) = crate::portable::data_dir() {
        builder = builder.data_directory(data_dir.join("webview"));
    }

    #[allow(unused_variables)]
    match builder.build() {
        Ok(window) => {
            #[cfg(target_os = "linux")]
            {
                // Try to initialize GTK layer shell, ignore errors if compositor doesn't support it
                if init_gtk_layer_shell(&window) {
                    debug!("GTK layer shell initialized for overlay window");
                } else {
                    debug!("GTK layer shell not available, falling back to regular window");
                    // X11 fallback: otherwise the WM activates the overlay on map and steals focus
                    if let Ok(gtk_window) = window.gtk_window() {
                        use gtk::prelude::GtkWindowExt;
                        gtk_window.set_focus_on_map(false);
                    }
                }
            }

            watch_overlay_moves(&window);
            debug!("Recording overlay window created successfully (hidden)");
        }
        Err(e) => {
            debug!("Failed to create recording overlay window: {}", e);
        }
    }
}

/// Creates the recording overlay panel and keeps it hidden by default (macOS)
#[cfg(target_os = "macos")]
pub fn create_recording_overlay(app_handle: &AppHandle) {
    if let Some((x, y)) = calculate_overlay_position(app_handle, OVERLAY_WIDTH, OVERLAY_HEIGHT) {
        // PanelBuilder creates a Tauri window then converts it to NSPanel.
        // The window remains registered, so get_webview_window() still works.
        match PanelBuilder::<_, RecordingOverlayPanel>::new(app_handle, "recording_overlay")
            .url(WebviewUrl::App("src/overlay/index.html".into()))
            .title("Recording")
            .position(tauri::Position::Logical(tauri::LogicalPosition { x, y }))
            .level(PanelLevel::Status)
            .size(tauri::Size::Logical(tauri::LogicalSize {
                width: OVERLAY_WIDTH,
                height: OVERLAY_HEIGHT,
            }))
            .has_shadow(false)
            .transparent(true)
            .no_activate(true)
            // NSPanel hides itself when the app deactivates unless told not to,
            // so switching away from Ghostwriter's own window mid-recording
            // would take the overlay down with no event at all.
            .hides_on_deactivate(false)
            .corner_radius(0.0)
            .style_mask(StyleMask::empty().borderless().nonactivating_panel())
            .with_window(|w| {
                // Built hidden: the panel's first time on screen must be as a
                // configured panel. A window that is shown once as an ordinary
                // window before the conversion is kept off other apps'
                // full-screen Spaces whenever Ghostwriter has a Dock icon (its
                // settings window is open), so the pill never appeared there.
                //
                // A click that lands while the panel is not key (it is shown
                // without making it key) must still reach the page, or the
                // first press on the cancel button or a drag start is lost.
                w.visible(false)
                    .decorations(false)
                    .transparent(true)
                    .focusable(false)
                    .accept_first_mouse(true)
            })
            .collection_behavior(
                // Stationary keeps it on screen through a Spaces swipe or
                // Mission Control instead of sliding out with the desktop,
                // like the system's own mic indicator.
                CollectionBehavior::new()
                    .can_join_all_spaces()
                    .stationary()
                    .ignores_cycle()
                    .full_screen_auxiliary(),
            )
            .build()
        {
            Ok(panel) => {
                if let Some(window) = app_handle.get_webview_window("recording_overlay") {
                    prevent_activation(&window);
                    watch_overlay_moves(&window);
                }
                panel.hide();
                watch_system_events(app_handle);
            }
            Err(e) => {
                log::error!("Failed to create recording overlay panel: {}", e);
            }
        }
    }
}

/// Tells the window server the panel never activates Ghostwriter.
///
/// The panel is converted from an ordinary window (`object_setClass`), which
/// skips NSPanel's init, where AppKit sets that tag for a non-activating panel;
/// `setStyleMask:` does not sync it. Without the tag, while Ghostwriter has a
/// Dock icon (its window is open), macOS treats the pill as an ordinary app
/// window and keeps it off another app's full-screen Space. The selector is
/// private, so it is skipped when AppKit lacks it. Same fix as
/// https://github.com/ahkohd/tauri-nspanel/pull/139
#[cfg(target_os = "macos")]
fn prevent_activation(window: &tauri::webview::WebviewWindow) {
    match with_ns_window(window, send_prevents_activation) {
        Some(true) => log::debug!("overlay: panel set to never activate the app"),
        Some(false) => log::warn!(
            "overlay: AppKit has no _setPreventsActivation:, the pill may not show over full-screen apps"
        ),
        None => log::error!("Failed to reach the overlay panel"),
    }
}

/// Logs the system events suspected of shutting the panel out of full-screen
/// Spaces (sleep, wake, a display change, a Space change), so the log shows
/// what came before the first "covered" line. After a Space change a visible
/// panel also joins any Space made since it was shown. Registered once, for
/// the life of the app.
#[cfg(target_os = "macos")]
fn watch_system_events(app_handle: &AppHandle) {
    use block2::RcBlock;
    use objc2_app_kit::{
        NSApplicationDidChangeScreenParametersNotification, NSWorkspace,
        NSWorkspaceActiveSpaceDidChangeNotification, NSWorkspaceDidWakeNotification,
        NSWorkspaceWillSleepNotification,
    };
    use objc2_foundation::{NSNotification, NSNotificationCenter, NSNotificationName};
    use std::ptr::NonNull;

    let workspace = NSWorkspace::sharedWorkspace().notificationCenter();
    let default = NSNotificationCenter::defaultCenter();
    // SAFETY: AppKit's notification names are immutable statics.
    let events: [(
        &NSNotificationCenter,
        &NSNotificationName,
        &'static str,
        bool,
    ); 4] = unsafe {
        [
            (
                &*workspace,
                NSWorkspaceWillSleepNotification,
                "Mac going to sleep",
                true,
            ),
            (
                &*workspace,
                NSWorkspaceDidWakeNotification,
                "Mac woke",
                true,
            ),
            (
                &*default,
                NSApplicationDidChangeScreenParametersNotification,
                "displays changed",
                true,
            ),
            (
                &*workspace,
                NSWorkspaceActiveSpaceDidChangeNotification,
                "Space changed",
                false,
            ),
        ]
    };
    for (center, name, what, info) in events {
        let handle = app_handle.clone();
        let block = RcBlock::new(move |_: NonNull<NSNotification>| {
            if info {
                log::info!("system: {what}");
                return;
            }
            log::debug!("system: {what}");
            if let Some(window) = handle.get_webview_window("recording_overlay") {
                with_ns_window(&window, |ns_window| {
                    if ns_window.isVisible() {
                        join_every_space(ns_window);
                    }
                });
            }
        });
        // SAFETY: with no queue the block runs on the thread that posts, which
        // AppKit's own notifications do on the main thread, so it may use the
        // panel.
        let token = unsafe {
            center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &block)
        };
        // The observers live as long as the app.
        std::mem::forget(token);
    }
}

/// Sends the private `_setPreventsActivation:` (see `prevent_activation`);
/// false when AppKit lacks it.
#[cfg(target_os = "macos")]
fn send_prevents_activation(ns_window: &objc2_app_kit::NSWindow) -> bool {
    use objc2::{msg_send, sel};
    let selector = sel!(_setPreventsActivation:);
    // SAFETY: called on the main thread with the live panel; the private
    // method is only sent after the panel says it has it, and it takes one
    // BOOL and returns nothing.
    unsafe {
        let responds: bool = msg_send![ns_window, respondsToSelector: selector];
        if responds {
            let _: () = msg_send![ns_window, _setPreventsActivation: true];
        }
        responds
    }
}

/// What the overlay was sent since it was last hidden, for an overlay page that
/// starts listening after a dictation has begun (the app opened by the command
/// that starts one).
static SENT: std::sync::Mutex<Vec<(&'static str, serde_json::Value)>> =
    std::sync::Mutex::new(Vec::new());

fn sent() -> std::sync::MutexGuard<'static, Vec<(&'static str, serde_json::Value)>> {
    SENT.lock().unwrap_or_else(|e| e.into_inner())
}

/// Keeps an event sent to the overlay for [`overlay_ready`]. A new show starts
/// over; the notice sent just ahead of it stays.
pub(crate) fn remember_sent(event: &'static str, payload: impl serde::Serialize) {
    let Ok(payload) = serde_json::to_value(payload) else {
        return;
    };
    let mut sent = sent();
    match event {
        "overlay-notice" => sent.clear(),
        "show-overlay" => sent.retain(|(name, _)| *name == "overlay-notice"),
        // A show that did not happen has nothing to follow it.
        _ if sent.is_empty() => return,
        // Live words and phases replace the ones before them.
        _ => sent.retain(|(name, _)| *name != event),
    }
    sent.push((event, payload));
}

/// The overlay page listens now: it gets what it missed.
#[tauri::command]
#[specta::specta]
pub fn overlay_ready(app: AppHandle) {
    let handle = app.clone();
    // On the main thread, where shows are sent from, so the order holds.
    let _ = app.run_on_main_thread(move || {
        replay(|event, payload| {
            let _ = handle.emit_to("recording_overlay", event, payload.clone());
        })
    });
}

/// Hands over everything kept, oldest first.
fn replay(mut emit: impl FnMut(&str, &serde_json::Value)) {
    for (event, payload) in sent().iter() {
        emit(event, payload);
    }
}

fn show_overlay_state(app_handle: &AppHandle, state: &str) {
    // Whether the overlay shows at all is governed by overlay_style; position
    // only chooses Top vs Bottom placement. Checked here (off the main thread)
    // so the common overlay-disabled case never pays for a main-thread hop.
    let settings = settings::get_settings(app_handle);
    if settings.overlay_style == OverlayStyle::None {
        return;
    }
    OVERLAY.note_session_shown(state);

    // The rest queries monitors and the cursor and mutates window geometry. On
    // Linux the monitor/cursor lookups hit GDK/Xlib on the process's shared X11
    // connection, which is only safe from the GTK main thread, running them on
    // a background thread corrupts the connection and hard-crashes the app
    //. Hop to the main thread on every platform to keep the
    // geometry path uniform (a no-op cost on Windows, and it also keeps macOS's
    // NSScreen access main-thread-correct). run_on_main_thread runs the closure
    // inline when already on the main thread, so this never deadlocks.
    let handle = app_handle.clone();
    let state = state.to_string();
    let _ = app_handle.run_on_main_thread(move || show_overlay_state_on_main(&handle, &state));
}

fn show_overlay_state_on_main(app_handle: &AppHandle, state: &str) {
    // Size the overlay for this state (compact vs. streaming), then position it.
    let (width, height) = overlay_dimensions(state);
    if let Some(overlay_window) = app_handle.get_webview_window("recording_overlay") {
        // Invalidate any delayed hide still in flight from a previous session
        // (see `OverlayLifecycle`).
        OVERLAY.bump_generation();

        // A show from hidden is a new dictation: the pill goes back to its
        // computed spot even if the last one was dragged away.
        let fresh_show = !overlay_window.is_visible().unwrap_or(false);
        if fresh_show {
            USER_MOVED_PILL.store(false, Ordering::SeqCst);
        }
        let reposition = should_reposition(USER_MOVED_PILL.load(Ordering::SeqCst), fresh_show);

        #[cfg(target_os = "linux")]
        let shown_with_layer_shell = if LAYER_SHELL_ACTIVE.load(Ordering::SeqCst) {
            let position = settings::get_settings(app_handle).overlay_position;
            match overlay_window.gtk_window() {
                Ok(gtk_window) => {
                    configure_layer_shell_surface(&gtk_window, position, width, height)
                }
                Err(error) => log::error!("Failed to access GTK overlay window: {error}"),
            }
            let _ = overlay_window.show();
            true
        } else {
            false
        };
        #[cfg(not(target_os = "linux"))]
        let shown_with_layer_shell = false;

        if !shown_with_layer_shell {
            OWN_MOVES.stamp();
            #[cfg(not(target_os = "windows"))]
            let _ =
                overlay_window.set_size(tauri::Size::Logical(tauri::LogicalSize { width, height }));
            #[cfg(target_os = "windows")]
            WINDOWS_OVERLAY_IS_STREAMING.store(is_live_state(state), Ordering::Relaxed);

            if reposition {
                place_overlay(app_handle, &overlay_window, width, height);
            }

            show_without_key(&overlay_window);

            // On Windows, aggressively re-assert "topmost" in the native Z-order after showing
            #[cfg(target_os = "windows")]
            force_overlay_topmost(&overlay_window);

            // Re-assert bounds after show(): the pre-show move crosses the DPI
            // boundary, and tao's WM_DPICHANGED reflow clobbers the first placement.
            #[cfg(target_os = "windows")]
            if reposition {
                if let Err(error) =
                    place_windows_overlay(app_handle, &overlay_window, width, height)
                {
                    log::error!("Failed to re-assert recording overlay position: {error}");
                }
            }
        }

        remember_sent("show-overlay", state);
        let _ = overlay_window.emit("show-overlay", state);

        #[cfg(target_os = "macos")]
        if OVERLAY.is_recording() {
            start_visibility_watchdog(app_handle);
        }
    }
}

/// Moves the overlay to its place for a window of `width` x `height`. Windows
/// has no single logical space across mixed DPI, so it places in pixels.
fn place_overlay(
    app_handle: &AppHandle,
    overlay_window: &tauri::webview::WebviewWindow,
    width: f64,
    height: f64,
) {
    #[cfg(target_os = "windows")]
    if let Err(error) = place_windows_overlay(app_handle, overlay_window, width, height) {
        log::error!("Failed to place recording overlay: {error}");
    }
    #[cfg(not(target_os = "windows"))]
    if let Some((x, y)) = calculate_overlay_position(app_handle, width, height) {
        OWN_MOVES.stamp();
        let _ =
            overlay_window.set_position(tauri::Position::Logical(tauri::LogicalPosition { x, y }));
    }
}

/// Orders the panel in, on every Space: a swipe to a full-screen app keeps it
/// in view.
#[cfg(target_os = "macos")]
fn order_front_everywhere(ns_window: &objc2_app_kit::NSWindow) {
    ns_window.orderFrontRegardless();
    join_every_space(ns_window);
}

#[cfg(target_os = "macos")]
fn join_every_space(ns_window: &objc2_app_kit::NSWindow) {
    let added = crate::macos_spaces::join_every_space(ns_window);
    if added > 0 {
        log::info!(
            "overlay: added to {added} missing Space(s): on_active_space={}",
            ns_window.isOnActiveSpace()
        );
    }
}

/// Puts the overlay on screen without making it the key window. tao's `show()`
/// calls `makeKeyAndOrderFront`, which would pull the keyboard away from the
/// app the user is dictating into now that the panel can become key.
fn show_without_key(overlay_window: &tauri::webview::WebviewWindow) {
    #[cfg(target_os = "macos")]
    if with_ns_window(overlay_window, order_front_everywhere).is_none() {
        log::error!("Failed to reach the overlay panel");
        let _ = overlay_window.show();
    }
    #[cfg(not(target_os = "macos"))]
    let _ = overlay_window.show();
}

/// Hands the keyboard back to the app the user is dictating into. Only the
/// panel's own click can make it key (see `RecordingOverlayPanel`); this ends
/// that before the paste, a state change or a hide. Ordering the panel out
/// makes the window server pick the frontmost app's window as key again, and
/// ordering it straight back keeps it on screen, in the same main-thread turn
/// so nothing flashes. Waits (briefly) for the main thread so a paste that
/// follows sees the keyboard already returned. Does nothing when the panel is
/// not key, which is every time but after an edit click.
#[cfg(target_os = "macos")]
pub fn release_keyboard(app_handle: &AppHandle) {
    let handle = app_handle.clone();
    let _ = run_on_main_wait(app_handle, Some(Duration::from_millis(300)), move || {
        resign_key_on_main(&handle)
    });
}

#[cfg(not(target_os = "macos"))]
pub fn release_keyboard(_app_handle: &AppHandle) {}

/// An arrow key was pressed while the Ghost Bar is up. The arrows are
/// released so later presses reach the panel natively, the panel becomes key
/// without activating the app (it is nonactivating, so the app being dictated
/// into stays frontmost and keeps its selection), and the overlay is told which
/// key to apply to its caret. `key` is "left", "right", "up" or "down".
#[cfg(target_os = "macos")]
pub fn edit_with_key(app_handle: &AppHandle, key: &str) {
    crate::shortcut::release_ghost_bar_arrows(app_handle);
    let handle = app_handle.clone();
    let key = key.to_string();
    // Not on the shortcut thread: it must not wait for the main thread.
    tauri::async_runtime::spawn(async move {
        let main_handle = handle.clone();
        let _ = run_on_main_wait(&handle, Some(Duration::from_millis(300)), move || {
            if let Some(window) = main_handle.get_webview_window("recording_overlay") {
                with_ns_window(&window, |ns_window| {
                    if !ns_window.isKeyWindow() {
                        log::info!("overlay: panel took the keyboard for an arrow-key edit");
                    }
                    ns_window.makeKeyWindow();
                });
            }
        });
        let _ = handle.emit_to("recording_overlay", "overlay-edit-key", key);
    });
}

#[cfg(not(target_os = "macos"))]
pub fn edit_with_key(_app_handle: &AppHandle, _key: &str) {}

#[cfg(target_os = "macos")]
fn resign_key_on_main(app_handle: &AppHandle) -> bool {
    let Some(window) = app_handle.get_webview_window("recording_overlay") else {
        return false;
    };
    with_ns_window(&window, |ns_window| {
        if !ns_window.isKeyWindow() {
            return false;
        }
        let was_visible = ns_window.isVisible();
        ns_window.orderOut(None);
        if was_visible {
            order_front_everywhere(ns_window);
        }
        log::info!("overlay: panel resigned key, keyboard returned to the frontmost app");
        true
    })
    .unwrap_or(false)
}

/// The user's edit of the live preview text for one dictation session.
struct OverlayEdit {
    session: u64,
    base: String,
    edited: String,
}

static OVERLAY_EDIT: std::sync::Mutex<Option<OverlayEdit>> = std::sync::Mutex::new(None);

fn edit_slot() -> std::sync::MutexGuard<'static, Option<OverlayEdit>> {
    OVERLAY_EDIT.lock().unwrap_or_else(|e| e.into_inner())
}

/// The id of the latest dictation, so the overlay can tag its edits.
#[tauri::command]
#[specta::specta]
pub fn get_overlay_session() -> u64 {
    OVERLAY.current_session()
}

/// Stores the user's edit of the live text: `base` is the preview as it stood
/// when they clicked it, `edited` what it reads now. Only the latest session's
/// edit is kept; one for an older session is dropped. macOS only: elsewhere the
/// overlay text isn't interactive and nothing is stored.
#[tauri::command]
#[specta::specta]
pub fn set_overlay_edit(session: u64, base: String, edited: String) {
    if cfg!(not(target_os = "macos")) || !OVERLAY.owns(session) {
        return;
    }
    *edit_slot() = Some(OverlayEdit {
        session,
        base,
        edited,
    });
}

/// The result of [`merge_session_edit`].
pub struct MergedEdit {
    /// The edited text plus the speech after it.
    pub text: String,
    /// The word fixes typed, against `base`.
    pub swaps: Vec<crate::overlay_edit::WordSwap>,
    /// The pill text as it stood when the user started editing.
    pub base: String,
    /// Quote pairs the user wrapped around words.
    pub quote_adds: Vec<crate::overlay_edit::QuoteAdd>,
    /// Quote pairs the user took off words.
    pub quote_removes: Vec<crate::overlay_edit::QuoteRemove>,
}

type Lessons = (
    Vec<crate::overlay_edit::WordSwap>,
    Vec<crate::overlay_edit::QuoteAdd>,
    Vec<crate::overlay_edit::QuoteRemove>,
);

/// What the learner gets from an edit; nothing is worked out with learning off.
fn learned_from(base: &str, edited: &str, learn: bool) -> Lessons {
    if !learn {
        return Lessons::default();
    }
    (
        crate::overlay_edit::word_swaps(base, edited),
        crate::overlay_edit::added_quotes(base, edited),
        crate::overlay_edit::removed_quotes(base, edited),
    )
}

/// Applies the session's stored edit, if any, to the final decode: the edited
/// text plus the speech after it, and the word fixes the user typed (see
/// `overlay_edit::word_swaps`; from the pill text alone, never the final
/// text). `None` when the user made no edit.
///
/// `heard` is the decode before the text rules, which is what the preview is
/// lined up with.
pub fn merge_session_edit(
    app: &AppHandle,
    session: u64,
    final_text: &str,
    heard: Option<&crate::managers::transcription::HeardText>,
) -> Option<MergedEdit> {
    let edit = edit_slot().take().filter(|edit| edit.session == session)?;
    // A caret moved or a word clicked, with nothing typed, is no edit: the
    // final decode is better than the preview the edit froze.
    if edit.edited.trim() == edit.base.trim() {
        return None;
    }
    let settings = crate::settings::get_settings(app);
    let (swaps, quote_adds, quote_removes) =
        learned_from(&edit.base, &edit.edited, settings.learn_from_edits);
    let said = heard.map_or(final_text, |heard| &heard.text);
    let said = &crate::overlay_edit::with_sums(said, &edit.base);
    let final_text = &crate::overlay_edit::with_sums(final_text, &edit.base);
    let text = crate::overlay_edit::merge_session(
        &edit.edited,
        &edit.base,
        (said, final_text),
        |base, rest| match heard {
            Some(heard) => heard.split_after(base, rest),
            None => crate::overlay_edit::EditSplit::plain(base, final_text, rest),
        },
    );
    Some(MergedEdit {
        text,
        swaps,
        base: edit.base,
        quote_adds,
        quote_removes,
    })
}

/// What the user typed in the live text of a dictation that couldn't be
/// transcribed. `None` when they changed nothing or deleted it all.
pub fn take_session_draft(session: u64) -> Option<String> {
    let edit = edit_slot().take().filter(|edit| edit.session == session)?;
    let draft = edit.edited.trim();
    (!draft.is_empty() && draft != edit.base.trim()).then(|| draft.to_string())
}

/// How the panel looks to the window server, as far as the watchdog can tell.
#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PanelVisibility {
    Visible,
    /// Ordered out by something other than us.
    OrderedOut,
    /// On screen but covered or on another Space.
    Occluded,
}

#[cfg(any(target_os = "macos", test))]
impl PanelVisibility {
    fn classify(is_visible: bool, occlusion_visible: bool) -> Self {
        match (is_visible, occlusion_visible) {
            (false, _) => Self::OrderedOut,
            (true, false) => Self::Occluded,
            (true, true) => Self::Visible,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Visible => "visible",
            Self::OrderedOut => "not visible",
            Self::Occluded => "occluded",
        }
    }
}

#[cfg(target_os = "macos")]
const WATCHDOG_INTERVAL: Duration = Duration::from_millis(500);

/// While a recording runs, checks twice a second that macOS still has the panel
/// on screen. Something outside our code can order it out (an app switch, a
/// Space change) or cover it, and nothing in the log would say so. A change is
/// logged once; a panel that was ordered out is put back. Idle outside
/// recordings: the thread ends with the recording.
#[cfg(target_os = "macos")]
fn start_visibility_watchdog(app_handle: &AppHandle) {
    let Some(session) = OVERLAY.claim_watchdog() else {
        return;
    };
    let handle = app_handle.clone();
    std::thread::spawn(move || {
        let last = std::sync::Arc::new(std::sync::Mutex::new(PanelVisibility::Visible));
        while OVERLAY.is_recording() && OVERLAY.owns(session) {
            std::thread::sleep(WATCHDOG_INTERVAL);
            let (handle, last) = (handle.clone(), last.clone());
            let _ = handle.clone().run_on_main_thread(move || {
                if OVERLAY.is_recording() && OVERLAY.owns(session) {
                    check_panel_visibility(&handle, session, &last);
                }
            });
        }
    });
}

#[cfg(target_os = "macos")]
fn check_panel_visibility(
    app_handle: &AppHandle,
    session: u64,
    last: &std::sync::Mutex<PanelVisibility>,
) {
    let Some(window) = app_handle.get_webview_window("recording_overlay") else {
        return;
    };
    with_ns_window(&window, |ns_window| {
        let now = PanelVisibility::classify(
            ns_window.isVisible(),
            ns_window
                .occlusionState()
                .contains(objc2_app_kit::NSWindowOcclusionState::Visible),
        );
        let mut last = last.lock().unwrap_or_else(|e| e.into_inner());
        let changed = *last != now;
        if changed {
            log::debug!(
                "overlay watchdog: panel {} (session {session})",
                now.label()
            );
            *last = now;
            if now == PanelVisibility::Occluded {
                explain_covered_panel(ns_window, session);
            }
        }
        // On every check, not only when the state changes: a Space can still be
        // settling when the first try runs. Logged once it worked, so a Mac
        // where it never does doesn't fill the log.
        if !ns_window.isOnActiveSpace() {
            crate::macos_spaces::join_every_space(ns_window);
            if changed && !ns_window.isOnActiveSpace() {
                resend_space_settings(ns_window);
            }
            if ns_window.isOnActiveSpace() {
                log::info!("overlay watchdog: panel back on this Space (session {session})");
            }
        }
        if now == PanelVisibility::OrderedOut {
            order_front_everywhere(ns_window);
            log::debug!("overlay watchdog: panel put back on screen (session {session})");
        }
    });
}

/// For a Mac where [`crate::macos_spaces`] couldn't help: sends the panel's own
/// Space settings again and orders it in. Once per change, never in a loop.
#[cfg(target_os = "macos")]
fn resend_space_settings(ns_window: &objc2_app_kit::NSWindow) {
    let behavior = ns_window.collectionBehavior();
    ns_window.setCollectionBehavior(objc2_app_kit::NSWindowCollectionBehavior::Default);
    ns_window.setCollectionBehavior(behavior);
    ns_window.orderFrontRegardless();
    log::info!(
        "overlay watchdog: Space settings sent again: on_active_space={}",
        ns_window.isOnActiveSpace()
    );
}

/// Logs why the pill is covered (another Space, or stacked under a window),
/// so a report of the pill hiding behind a full-screen app can be traced.
#[cfg(target_os = "macos")]
fn explain_covered_panel(ns_window: &objc2_app_kit::NSWindow, session: u64) {
    use objc2_app_kit::NSApplication;
    let on_active_space = ns_window.isOnActiveSpace();
    let behavior = ns_window.collectionBehavior();
    let frame = ns_window.frame();
    let screen = ns_window.screen().map(|s| s.frame());
    let policy = objc2::MainThreadMarker::new()
        .map(|mtm| NSApplication::sharedApplication(mtm).activationPolicy().0);
    let front = crate::unsure::platform::frontmost_app();
    log::info!(
        "overlay watchdog: covered (session {session}): on_active_space={on_active_space} \
         level={} behavior={:#x} alpha={:.2} frame=({:.0},{:.0} {:.0}x{:.0}) \
         screen={:?} policy={:?} front={:?}",
        ns_window.level(),
        behavior.0,
        ns_window.alphaValue(),
        frame.origin.x,
        frame.origin.y,
        frame.size.width,
        frame.size.height,
        screen.map(|s| (s.origin.x, s.origin.y, s.size.width, s.size.height)),
        policy,
        front,
    );
}

/// Notify the visible recording overlay that the input stream has delivered its
/// first sample chunk. Audio feedback uses the same backend readiness signal,
/// but this targeted event is skipped when overlays are disabled.
pub fn emit_recording_ready(app_handle: &AppHandle) {
    if !OVERLAY_ENABLED.load(Ordering::Relaxed) {
        return;
    }

    // Showing the overlay is also queued onto the main thread. Queue readiness
    // there as well so a very fast always-on stream cannot overtake show-overlay
    // and then get reset back to the arming state by the frontend.
    let handle = app_handle.clone();
    let _ = app_handle.run_on_main_thread(move || {
        remember_sent("recording-ready", ());
        let _ = handle.emit_to("recording_overlay", "recording-ready", ());
    });
}

/// Shows the recording overlay window with fade-in animation
pub fn show_recording_overlay(app_handle: &AppHandle) {
    show_overlay_state(app_handle, "recording");
}

/// Shows the larger streaming overlay that displays live transcription text
pub fn show_streaming_overlay(app_handle: &AppHandle) {
    show_overlay_state(app_handle, "streaming");
}

/// Shows the transcribing overlay window
pub fn show_transcribing_overlay(app_handle: &AppHandle) {
    release_keyboard(app_handle);
    show_overlay_state(app_handle, "transcribing");
}

/// Shows the processing overlay window
pub fn show_processing_overlay(app_handle: &AppHandle) {
    release_keyboard(app_handle);
    show_overlay_state(app_handle, "processing");
}

/// How long the "Cancelling…" pill stays before the overlay fades.
const CANCELLING_HOLD: Duration = Duration::from_millis(900);

/// Replaces the session's overlay with the compact "Cancelling…" pill, then
/// hides it after [`CANCELLING_HOLD`]. The delayed hide lands only if nothing
/// has shown since the pill (a newer dictation or a notice bumps the show
/// generation) and the dictation it ends is still the latest session.
pub fn show_cancelling_overlay(app_handle: &AppHandle) {
    release_keyboard(app_handle);
    if settings::get_settings(app_handle).overlay_style == OverlayStyle::None {
        hide_recording_overlay(app_handle, "cancelling with the overlay off");
        return;
    }
    // The dictation is over: a notice may now take the overlay.
    OVERLAY.end_recording();
    OVERLAY.note_session_shown("cancelling");
    let session = OVERLAY.current_session();
    let handle = app_handle.clone();
    // On the main thread for the same reason as show_overlay_state.
    let _ = app_handle.run_on_main_thread(move || {
        show_overlay_state_on_main(&handle, "cancelling");
        let generation = OVERLAY.generation();
        std::thread::spawn(move || {
            std::thread::sleep(CANCELLING_HOLD);
            if OVERLAY.generation() == generation && OVERLAY.owns(session) {
                hide_recording_overlay(&handle, "cancelling shown");
            } else {
                log::debug!("Skipping stale cancelling hide: something newer is showing");
            }
        });
    });
}

/// Shows `notice` in place of the session's overlay and fades it after
/// [`NOTICE_HOLD`] unless something newer has shown. With the overlay off, it
/// still hides the session's overlay in case the setting changed mid-session.
pub fn show_overlay_notice(app_handle: &AppHandle, notice: &Notice) {
    if !OVERLAY_ENABLED.load(Ordering::Relaxed) {
        hide_recording_overlay(app_handle, "notice with the overlay off");
        return;
    }
    // A recording in progress keeps the overlay: a notice would replace it and
    // then fade out while the user is still speaking. The notice stays in the
    // tray and footer, and a failure that matters ends the dictation, which
    // reports it once the recording is over.
    if !OVERLAY.notice_may_take_overlay() {
        log::debug!(
            "show overlay notice {:?}: skipped, a recording is in progress",
            notice.code
        );
        return;
    }
    log::debug!("show overlay notice {:?}", notice.code);
    release_keyboard(app_handle);
    crate::helpers::priority::end_dictation();
    OVERLAY.showing.store(false, Ordering::SeqCst);

    let state = notice_state(OVERLAY.live.load(Ordering::SeqCst));
    let handle = app_handle.clone();
    let notice = notice.clone();
    // On the main thread for the same reason as show_overlay_state.
    let _ = app_handle.run_on_main_thread(move || {
        remember_sent("overlay-notice", &notice);
        let _ = handle.emit_to("recording_overlay", "overlay-notice", notice);
        show_overlay_state_on_main(&handle, state);

        let generation = OVERLAY.note_notice_shown();
        std::thread::spawn(move || {
            std::thread::sleep(NOTICE_HOLD);
            if OVERLAY.generation() == generation {
                hide_recording_overlay(&handle, "notice hold expired");
            }
        });
    });
}

/// Hides the notice early, unless a new session has replaced it.
pub fn dismiss_overlay_notice(app_handle: &AppHandle) {
    if OVERLAY.notice_on_screen() {
        hide_recording_overlay(app_handle, "notice dismissed");
    }
}

/// Updates the overlay window position based on current settings
pub fn update_overlay_position(app_handle: &AppHandle) {
    // Positioning queries monitors/cursor (GDK/Xlib on Linux) and moves the
    // window, so it must run on the main thread, see show_overlay_state.
    let handle = app_handle.clone();
    let _ = app_handle.run_on_main_thread(move || update_overlay_position_on_main(&handle));
}

fn update_overlay_position_on_main(app_handle: &AppHandle) {
    if let Some(overlay_window) = app_handle.get_webview_window("recording_overlay") {
        if !should_reposition(USER_MOVED_PILL.load(Ordering::SeqCst), false) {
            return;
        }
        #[cfg(target_os = "linux")]
        if LAYER_SHELL_ACTIVE.load(Ordering::SeqCst) {
            let position = settings::get_settings(app_handle).overlay_position;
            match overlay_window.gtk_window() {
                Ok(gtk_window) => configure_layer_shell_position(&gtk_window, position),
                Err(error) => log::error!("Failed to access GTK overlay window: {error}"),
            }
            return;
        }

        #[cfg(target_os = "windows")]
        let (width, height) = {
            let state = if WINDOWS_OVERLAY_IS_STREAMING.load(Ordering::Relaxed) {
                "streaming"
            } else {
                "recording"
            };
            overlay_dimensions(state)
        };
        // Use the window's current size so centering stays correct whether the
        // overlay is in compact or streaming layout.
        #[cfg(not(target_os = "windows"))]
        let (width, height) = current_overlay_logical_size(&overlay_window)
            .unwrap_or((OVERLAY_WIDTH, OVERLAY_HEIGHT));
        place_overlay(app_handle, &overlay_window, width, height);
    }
}

/// Who may take the overlay down, kept free of window handles so the rules can
/// be tested. Every hide and every notice goes through it.
///
/// - `show_generation` is bumped by every show. A delayed hide (the 300 ms fade,
///   the notice hold) only lands if no show happened after it was scheduled, so
///   a hide left over from a finished transcription never takes down the
///   overlay of a session that started in the meantime.
/// - `session` is the id of the latest dictation. The tail of an earlier
///   dictation (a cancelled transcription unwinding, a late paste) hides the
///   overlay only while its own session is still the latest.
/// - `recording` is set from the start of a dictation until it stops. Nothing
///   but the user's cancel may take the overlay away while it is set, and a
///   notice raised meanwhile stays in the tray and footer.
struct OverlayLifecycle {
    show_generation: AtomicU64,
    /// The show generation of the latest notice; it's on screen while this
    /// matches `show_generation`.
    notice_generation: AtomicU64,
    session: AtomicU64,
    /// The session the visibility watchdog is running for.
    watched_session: AtomicU64,
    recording: AtomicBool,
    /// Set while the overlay shows a recording or transcribing session.
    showing: AtomicBool,
    /// Whether the overlay's current session uses the Live window. The style
    /// alone can't say: a model that doesn't stream gets the compact pill under
    /// Live too.
    live: AtomicBool,
}

impl OverlayLifecycle {
    const fn new() -> Self {
        Self {
            show_generation: AtomicU64::new(0),
            notice_generation: AtomicU64::new(u64::MAX),
            session: AtomicU64::new(0),
            watched_session: AtomicU64::new(0),
            recording: AtomicBool::new(false),
            showing: AtomicBool::new(false),
            live: AtomicBool::new(false),
        }
    }

    /// A dictation starts: returns its session id.
    fn begin_session(&self) -> u64 {
        self.recording.store(true, Ordering::SeqCst);
        self.session.fetch_add(1, Ordering::SeqCst) + 1
    }

    fn current_session(&self) -> u64 {
        self.session.load(Ordering::SeqCst)
    }

    /// Claims the watchdog for the current session; false if one already runs.
    #[cfg(any(target_os = "macos", test))]
    fn claim_watchdog(&self) -> Option<u64> {
        let session = self.current_session();
        (self.watched_session.swap(session, Ordering::SeqCst) != session).then_some(session)
    }

    fn owns(&self, session: u64) -> bool {
        self.current_session() == session
    }

    fn end_recording(&self) {
        self.recording.store(false, Ordering::SeqCst);
    }

    fn is_recording(&self) -> bool {
        self.recording.load(Ordering::SeqCst)
    }

    /// The overlay is shown for `state` (a session form, not a notice).
    fn note_session_shown(&self, state: &str) {
        self.showing.store(true, Ordering::SeqCst);
        self.live.store(is_live_state(state), Ordering::SeqCst);
    }

    /// The overlay is hidden, or about to be: nothing is showing a session.
    fn note_hidden(&self) {
        self.showing.store(false, Ordering::SeqCst);
        self.live.store(false, Ordering::SeqCst);
        self.recording.store(false, Ordering::SeqCst);
    }

    fn generation(&self) -> u64 {
        self.show_generation.load(Ordering::SeqCst)
    }

    fn bump_generation(&self) {
        self.show_generation.fetch_add(1, Ordering::SeqCst);
    }

    /// Whether a notice may replace the overlay: not while a recording is
    /// running, which a notice would end by fading out after its hold.
    fn notice_may_take_overlay(&self) -> bool {
        !self.is_recording()
    }

    /// A notice has taken the overlay at the current generation.
    fn note_notice_shown(&self) -> u64 {
        let generation = self.generation();
        self.notice_generation.store(generation, Ordering::SeqCst);
        generation
    }

    fn notice_on_screen(&self) -> bool {
        self.notice_generation.load(Ordering::SeqCst) == self.generation()
    }
}

static OVERLAY: OverlayLifecycle = OverlayLifecycle::new();

/// Starts a dictation's overlay session and returns its id. Call it when
/// recording starts; the dictation's later hides and notices carry the id.
pub fn begin_session() -> u64 {
    *edit_slot() = None;
    crate::helpers::priority::begin_dictation();
    OVERLAY.begin_session()
}

/// The id of the latest dictation, for a stop to remember.
pub fn current_session() -> u64 {
    OVERLAY.current_session()
}

/// Whether `session` is still the latest dictation, so its tail may touch the
/// shared overlay and tray.
pub fn owns_session(session: u64) -> bool {
    OVERLAY.owns(session)
}

/// The recording has stopped (or never began): a notice may take the overlay.
pub fn end_recording() {
    OVERLAY.end_recording();
}

/// Hides the recording overlay window with fade-out animation, whatever session
/// it shows. For the user's cancel, an expired notice and a changed setting;
/// the tail of a dictation uses [`hide_recording_overlay_for`]. `reason` names
/// the caller in the debug log.
pub fn hide_recording_overlay(app_handle: &AppHandle, reason: &'static str) {
    release_keyboard(app_handle);
    OVERLAY.note_hidden();
    crate::helpers::priority::end_dictation();
    // Always hide the overlay regardless of settings - if setting was changed while recording,
    // we still want to hide it properly
    if let Some(overlay_window) = app_handle.get_webview_window("recording_overlay") {
        log::debug!("hide overlay: {reason}");
        USER_MOVED_PILL.store(false, Ordering::SeqCst);
        // Snapshot before doing anything observable, so any show that lands
        // after this point invalidates the delayed hide below.
        let scheduled_at = OVERLAY.generation();
        // Emit event to trigger fade-out animation
        sent().clear();
        let _ = overlay_window.emit("hide-overlay", ());
        // Hide the window after a short delay to allow animation to complete,
        // unless a newer session has shown the overlay again by then.
        let window_clone = overlay_window.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            if OVERLAY.generation() != scheduled_at {
                log::debug!("Skipping stale overlay hide: a newer session is showing the overlay");
                return;
            }
            let _ = window_clone.hide();
        });
    }
}

/// Hides the overlay for the end of `session`, unless a newer dictation has
/// taken it over. Returns whether it hid.
pub fn hide_recording_overlay_for(
    app_handle: &AppHandle,
    session: u64,
    reason: &'static str,
) -> bool {
    if !OVERLAY.owns(session) {
        log::debug!(
            "skip hide overlay ({reason}): session {session} was replaced by {}",
            OVERLAY.current_session()
        );
        return false;
    }
    hide_recording_overlay(app_handle, reason);
    true
}

// Cached "overlay is enabled" flag, kept in sync with overlay_style. Avoids
// reading the Tauri store on every audio callback (~24 Hz during recording).
// Defaults to false so the audio path doesn't emit until lib.rs::setup
// populates the cache from initial settings.
static OVERLAY_ENABLED: AtomicBool = AtomicBool::new(false);

/// Tracks whether gtk-layer-shell was successfully initialized (Linux only).
/// Used to skip layer-shell calls when the window is a regular fallback.
#[cfg(target_os = "linux")]
static LAYER_SHELL_ACTIVE: AtomicBool = AtomicBool::new(false);

/// Update the cached overlay-enabled flag. Called from `lib.rs` at
/// startup after settings load, and from `change_overlay_style_setting`
/// whenever the user changes whether the overlay is shown.
pub fn update_overlay_enabled_cache(enabled: bool) {
    OVERLAY_ENABLED.store(enabled, Ordering::Relaxed);
}

pub fn emit_levels(app_handle: &AppHandle, levels: &[f32]) {
    // Skip emission when the overlay is disabled. The recording_overlay
    // window is created at boot regardless of overlay_style, so without this
    // guard a hidden overlay's WebKit subprocess still
    // processes every event. Each event drives some kind of WebKit
    // C++ allocation that accumulates without bound (mechanism not
    // directly characterized).
    // For users with `overlay_style: none` (the Linux default) this skip
    // eliminates the upstream driver of that accumulation.
    if !OVERLAY_ENABLED.load(Ordering::Relaxed) {
        return;
    }

    // Throttle to ~30 FPS. Even with the overlay enabled, the raw audio
    // callback fires far faster than the UI needs; capping emission rate
    // cuts the per-frame `eval_script`/IPC volume that drives the wry
    // memory growth (upstream tauri-apps/wry#1489).
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let last = LAST_MIC_LEVEL_EMIT.load(Ordering::Relaxed);
    if now.saturating_sub(last) < EMIT_THROTTLE_MS {
        return;
    }
    LAST_MIC_LEVEL_EMIT.store(now, Ordering::Relaxed);

    // Target only the overlay window. In Tauri 2 both `AppHandle::emit`
    // and `WebviewWindow::emit` broadcast to all webviews; Tauri's
    // listener filter then skips webviews with no registered listener
    // for the event, so the settings webview never received `mic-level`.
    // But the previous dual-call pattern still produced two `eval_script`
    // calls to the overlay per audio callback (one from each .emit()).
    // `emit_to` with the overlay's window label produces a single
    // eval_script call per callback, cutting the per-callback WebKit
    // dispatch work in half.
    let _ = app_handle.emit_to("recording_overlay", "mic-level", levels);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_on_later_speech_keeps_the_edited_draft() {
        for (base, edited) in [
            ("We can ship today.", "We can't ship today."),
            (
                "We can ship today. Pack first.",
                "We can't ship today. Pack first.",
            ),
            (
                "We can ship today. Pack first.",
                "We can't ship soon. Pack first.",
            ),
            ("We can ship today.", "We can ship today."),
        ] {
            *edit_slot() = Some(OverlayEdit {
                session: 7,
                base: base.into(),
                edited: edited.into(),
            });
            let draft = take_session_draft(7);
            assert_eq!(draft.as_deref(), (edited != base).then_some(edited));
            assert!(take_session_draft(7).is_none());
        }
    }

    #[test]
    fn a_late_overlay_gets_only_the_current_show_and_what_followed_it() {
        let names = || sent().iter().map(|(name, _)| *name).collect::<Vec<_>>();
        sent().clear();
        remember_sent("recording-ready", ());
        assert!(names().is_empty());
        remember_sent("show-overlay", "streaming");
        remember_sent("recording-ready", ());
        assert_eq!(names(), ["show-overlay", "recording-ready"]);
        // Live words reach it too, the latest ones only.
        use crate::managers::transcription::{send_frame, StreamTextEvent};
        for committed in ["one", "one two"] {
            let frame = StreamTextEvent {
                session: 7,
                committed: committed.into(),
                tentative: "three".into(),
            };
            let mut emitted = 0;
            send_frame(&frame, |_| emitted += 1);
            assert_eq!(emitted, 1);
        }
        assert_eq!(
            sent().last().cloned(),
            Some((
                "stream-text-event",
                serde_json::json!({ "session": 7, "committed": "one two", "tentative": "three" })
            ))
        );
        assert_eq!(names().len(), 3);
        // A page that starts listening after the only frame was sent.
        let mut heard = Vec::new();
        replay(|event, payload| heard.push((event.to_string(), payload.clone())));
        assert_eq!(heard[0].0, "show-overlay");
        assert_eq!(heard[2].0, "stream-text-event");
        assert_eq!(heard[2].1["committed"], "one two");
        remember_sent("show-overlay", "recording");
        assert_eq!(names(), ["show-overlay"]);
        remember_sent("overlay-notice", "code");
        remember_sent("show-overlay", "notice");
        assert_eq!(names(), ["overlay-notice", "show-overlay"]);
        sent().clear();
    }

    #[test]
    fn a_dragged_pill_is_only_repositioned_by_a_fresh_show() {
        assert!(should_reposition(false, false));
        assert!(should_reposition(false, true));
        assert!(should_reposition(true, true));
        assert!(!should_reposition(true, false));
    }

    #[test]
    fn notch_hangs_from_the_top_edge_of_the_notched_screen() {
        let external = ScreenRect {
            x: 0.0,
            y: 0.0,
            width: 2560.0,
        };
        let builtin = ScreenRect {
            x: 2560.0,
            y: 120.0,
            width: 1512.0,
        };
        // The cursor is on the external screen, the notch is on the built-in one.
        let (x, y) =
            top_anchored_origin(OverlayPosition::Notch, 300.0, external, 59.0, Some(builtin));
        assert_eq!((x, y), (2560.0 + (1512.0 - 300.0) / 2.0, 120.0));
    }

    #[test]
    fn notch_without_a_notched_screen_behaves_like_top() {
        let monitor = ScreenRect {
            x: -1920.0,
            y: 40.0,
            width: 1920.0,
        };
        let notch = top_anchored_origin(OverlayPosition::Notch, 300.0, monitor, 46.0, None);
        let top = top_anchored_origin(OverlayPosition::Top, 300.0, monitor, 46.0, None);
        assert_eq!(notch, top);
        assert_eq!(top, (-1920.0 + 810.0, 86.0));
    }

    #[test]
    fn top_ignores_a_notched_screen() {
        let monitor = ScreenRect {
            x: 0.0,
            y: 0.0,
            width: 1000.0,
        };
        let builtin = ScreenRect {
            x: 1000.0,
            y: 0.0,
            width: 1512.0,
        };
        let origin = top_anchored_origin(OverlayPosition::Top, 400.0, monitor, 10.0, Some(builtin));
        assert_eq!(origin, (300.0, 10.0));
    }

    #[test]
    fn a_stale_session_cannot_hide_the_overlay_of_a_newer_recording() {
        let lc = OverlayLifecycle::new();
        let first = lc.begin_session();
        lc.end_recording();
        // The user cancels and starts again while the first pipeline unwinds.
        let second = lc.begin_session();
        assert!(!lc.owns(first), "the first dictation's tail must not hide");
        assert!(lc.owns(second));
    }

    #[test]
    fn a_notice_cannot_take_the_overlay_while_recording() {
        let lc = OverlayLifecycle::new();
        lc.begin_session();
        assert!(!lc.notice_may_take_overlay());
        lc.end_recording();
        assert!(lc.notice_may_take_overlay());
    }

    #[test]
    fn the_watchdog_runs_once_per_session() {
        let lc = OverlayLifecycle::new();
        let first = lc.begin_session();
        assert_eq!(lc.claim_watchdog(), Some(first));
        assert_eq!(lc.claim_watchdog(), None);
        let second = lc.begin_session();
        assert_eq!(lc.claim_watchdog(), Some(second));
    }

    #[test]
    fn the_watchdog_tells_ordered_out_from_covered() {
        assert_eq!(
            PanelVisibility::classify(true, true),
            PanelVisibility::Visible
        );
        assert_eq!(
            PanelVisibility::classify(true, false),
            PanelVisibility::Occluded
        );
        assert_eq!(
            PanelVisibility::classify(false, false),
            PanelVisibility::OrderedOut
        );
    }

    #[test]
    fn a_hide_cancel_clears_recording() {
        let lc = OverlayLifecycle::new();
        lc.begin_session();
        lc.note_hidden();
        assert!(lc.notice_may_take_overlay());
    }

    #[test]
    fn a_delayed_hide_from_a_previous_show_is_invalidated_by_the_next_show() {
        let lc = OverlayLifecycle::new();
        lc.bump_generation();
        let scheduled_at = lc.generation();
        lc.bump_generation(); // the next recording shows
        assert_ne!(lc.generation(), scheduled_at);
    }

    #[test]
    fn a_notice_is_on_screen_only_until_the_next_show() {
        let lc = OverlayLifecycle::new();
        lc.bump_generation();
        lc.note_notice_shown();
        assert!(lc.notice_on_screen());
        lc.bump_generation();
        assert!(!lc.notice_on_screen());
    }

    #[test]
    fn a_notice_keeps_the_size_of_its_session() {
        for (session, live) in [("streaming", true), ("recording", false)] {
            assert_eq!(
                overlay_dimensions(notice_state(is_live_state(session))),
                overlay_dimensions(session)
            );
            assert_eq!(is_live_state(session), live);
        }
    }

    #[test]
    fn monitor_hit_test_uses_half_open_physical_bounds() {
        let position = PhysicalPosition::new(-2560, -200);
        let size = PhysicalSize::new(2560, 1440);

        assert!(is_mouse_within_monitor((-2560, -200), &position, &size));
        assert!(is_mouse_within_monitor((-1, 1239), &position, &size));
        assert!(!is_mouse_within_monitor((0, 0), &position, &size));
        assert!(!is_mouse_within_monitor((-1, 1240), &position, &size));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_cursor_hit_test_does_not_scale_physical_monitor_bounds() {
        let position = PhysicalPosition::new(1920, 0);
        let size = PhysicalSize::new(3840, 2160);
        let cursor = (5000, 1000);

        assert!(is_mouse_within_monitor(cursor, &position, &size));

        // This is the old mixed-coordinate comparison. It excludes a cursor
        // that is visibly inside a secondary display running at 150%.
        let scale = 1.5;
        let logical_position = PhysicalPosition::new(
            (position.x as f64 / scale) as i32,
            (position.y as f64 / scale) as i32,
        );
        let logical_size = PhysicalSize::new(
            (size.width as f64 / scale) as u32,
            (size.height as f64 / scale) as u32,
        );
        assert!(!is_mouse_within_monitor(
            cursor,
            &logical_position,
            &logical_size
        ));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_overlay_bounds_use_destination_monitor_scale() {
        let monitor_position = PhysicalPosition::new(1920, 0);
        let monitor_size = PhysicalSize::new(3840, 2160);

        assert_eq!(
            windows_overlay_bounds(
                monitor_position,
                monitor_size,
                1.5,
                1.0,
                OVERLAY_WIDTH,
                OVERLAY_HEIGHT,
                OverlayPosition::Bottom,
            ),
            (3600, 2022, 480, 78)
        );
        assert_eq!(
            windows_overlay_bounds(
                monitor_position,
                monitor_size,
                1.5,
                1.0,
                OVERLAY_WIDTH,
                OVERLAY_HEIGHT,
                OverlayPosition::Top,
            ),
            (3600, 6, 480, 78)
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_overlay_bounds_support_negative_monitor_origins() {
        assert_eq!(
            windows_overlay_bounds(
                PhysicalPosition::new(-2560, -200),
                PhysicalSize::new(2560, 1440),
                1.25,
                1.0,
                OVERLAY_STREAM_WIDTH,
                OVERLAY_STREAM_HEIGHT,
                OverlayPosition::Bottom,
            ),
            (-1540, 1030, 520, 160)
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_overlay_bounds_grow_with_text_scale_without_moving_the_anchored_edge() {
        let monitor_position = PhysicalPosition::new(-2560, -200);
        let monitor_size = PhysicalSize::new(2560, 1440);

        let (x, y, width, height) = windows_overlay_bounds(
            monitor_position,
            monitor_size,
            1.25,
            1.1,
            OVERLAY_STREAM_WIDTH,
            OVERLAY_STREAM_HEIGHT,
            OverlayPosition::Bottom,
        );
        // 416x128 logical at 1.25 DPI x 1.1 text, still centered horizontally.
        assert_eq!((x, y, width, height), (-1566, 1014, 572, 176));
        // Bottom edge unchanged from the 1.0 case above (1030 + 160).
        assert_eq!(y + height, 1190);

        let (_, top_y, _, _) = windows_overlay_bounds(
            monitor_position,
            monitor_size,
            1.25,
            1.1,
            OVERLAY_STREAM_WIDTH,
            OVERLAY_STREAM_HEIGHT,
            OverlayPosition::Top,
        );
        // Top offset rides the DPI scale alone, so the top edge doesn't move.
        assert_eq!(top_y, -195);
    }
}

#[cfg(test)]
mod learning_tests {
    use super::*;

    #[test]
    fn nothing_is_worked_out_with_learning_off() {
        let (swaps, added, removed) = learned_from("a jira bord", "a \"Jira\" board", false);
        assert!(swaps.is_empty() && added.is_empty() && removed.is_empty());
        assert!(!learned_from("a jira bord", "a jira board", true)
            .0
            .is_empty());
    }
}
