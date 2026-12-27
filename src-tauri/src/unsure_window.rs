//! The "Ask When Unsure" pop-up: a small floating card that asks which word the
//! user meant. On macOS it is a non-activating panel that can still become key,
//! so typing works at once without Ghostwriter taking over from the app the
//! user is dictating into. Elsewhere it is a plain always-on-top window.
//!
//! The backend emits `unsure-question` and `unsure-dismissed`; this module only
//! shows and hides the window. The window is ordered in the moment a question
//! is emitted: a web view in an ordered-out window is hidden, so WebKit throttles
//! its timers and holds back its rendering, and the card would not draw (nor
//! report its height) until the window was visible. The page reports the
//! height of the card it has drawn, which is what the backend waits for (`is_shown`);
//! a page that never does is dismissed at the Card Load Limit, which hides the
//! window again. The page hides the window before it answers, because the
//! backend pastes right after the answer.

#[cfg(target_os = "macos")]
use crate::macos_window::with_ns_window;
use crate::settings::{self, CardSpot, UnsureCardPosition};
use crate::utils::{run_on_main_wait, OwnMoveGate};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Listener, LogicalPosition, LogicalSize, Manager, WindowEvent};
use tauri_specta::Event;

#[cfg(target_os = "macos")]
use tauri::WebviewUrl;
#[cfg(target_os = "macos")]
use tauri_nspanel::{tauri_panel, CollectionBehavior, PanelBuilder, PanelLevel, StyleMask};

#[cfg(not(target_os = "macos"))]
use tauri::WebviewWindowBuilder;

#[cfg(target_os = "macos")]
tauri_panel! {
    panel!(UnsureQuestionPanel {
        config: {
            // Key on show, so the keyboard works at once; non-activating, so the
            // app the user dictates into stays the active app.
            can_become_key_window: true,
            is_floating_panel: true
        }
    })
}

const LABEL: &str = "unsure_question";
const WIDTH: f64 = 420.0;
const MIN_HEIGHT: f64 = 120.0;
const MAX_HEIGHT: f64 = 420.0;
/// Until the page reports its real height after layout.
const START_HEIGHT: f64 = 200.0;
/// Top edge of the card as a share of the visible frame height.
const TOP_FRACTION: f64 = 0.30;

/// Last height the page reported, in logical points, as f64 bits.
static HEIGHT_BITS: AtomicU64 = AtomicU64::new(0);
/// A question is waiting for the page to draw it.
static AWAITING_CARD: AtomicBool = AtomicBool::new(false);
/// The card's page has drawn the current question and reported its height.
static SHOWN: AtomicBool = AtomicBool::new(false);
/// The window is ordered in (drawn or not yet).
static OPEN: AtomicBool = AtomicBool::new(false);
/// When the current question was emitted.
static EMITTED_AT: Mutex<Option<Instant>> = Mutex::new(None);
/// Milliseconds from the question being emitted to the window being ordered in;
/// `u64::MAX` until that has happened.
static ORDERED_IN_MS: AtomicU64 = AtomicU64::new(u64::MAX);

/// Whether the card for the current question has been drawn and shown.
pub fn is_shown() -> bool {
    SHOWN.load(Ordering::Acquire)
}

/// Whether the window is on screen, drawn or not.
fn is_open() -> bool {
    OPEN.load(Ordering::Acquire)
}

fn emitted_at() -> std::sync::MutexGuard<'static, Option<Instant>> {
    EMITTED_AT.lock().unwrap_or_else(|e| e.into_inner())
}

fn current_height() -> f64 {
    let bits = HEIGHT_BITS.load(Ordering::Relaxed);
    if bits == 0 {
        START_HEIGHT
    } else {
        f64::from_bits(bits)
    }
}

/// The window is larger than the card: room for its shadow, the card sitting
/// this far in from the top and bottom edges (see `UnsureQuestion.css`).
const CARD_INSET_TOP: f64 = 4.0;
const CARD_INSET_BOTTOM: f64 = 32.0;
/// Gap between the card and the recording pill.
const PILL_GAP: f64 = 12.0;
/// A drag has to rest this long before its spot is saved.
const MOVE_DEBOUNCE: Duration = Duration::from_millis(250);

/// A rectangle in logical points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

/// The recording pill, and whether it hangs from the top of the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pill {
    pub rect: Rect,
    pub at_top: bool,
}

/// Where the window's top-left goes, in logical points. `area` is the work
/// area of the screen with the cursor, `areas` every screen's work area.
pub fn window_origin(
    position: UnsureCardPosition,
    spot: Option<CardSpot>,
    height: f64,
    area: Rect,
    areas: &[Rect],
    pill: Option<Pill>,
) -> (f64, f64) {
    let middle = (
        area.x + (area.w - WIDTH) / 2.0,
        area.y + area.h * TOP_FRACTION,
    );
    // The card is centered on the pill; `y` is the window's top for a card
    // whose top edge sits at `card_top` (top pill) or whose bottom edge sits at
    // `card_bottom` (bottom pill, so the card grows upward).
    let by_pill = |pill: Pill, card_top: f64, card_bottom: f64| {
        let x = pill.rect.x + (pill.rect.w - WIDTH) / 2.0;
        let y = if pill.at_top {
            card_top - CARD_INSET_TOP
        } else {
            card_bottom - (height - CARD_INSET_BOTTOM)
        };
        let x = x.min(area.x + area.w - WIDTH).max(area.x);
        // Only the card has to be on screen, not its shadow room.
        let y = y
            .min(area.y + area.h - (height - CARD_INSET_BOTTOM))
            .max(area.y);
        (x, y)
    };
    match position {
        UnsureCardPosition::ScreenMiddle => middle,
        UnsureCardPosition::ByRecordingPill => match pill {
            Some(pill) => by_pill(
                pill,
                pill.rect.y + pill.rect.h + PILL_GAP,
                pill.rect.y - PILL_GAP,
            ),
            None => middle,
        },
        UnsureCardPosition::InPlaceOfPill => match pill {
            Some(pill) => by_pill(pill, pill.rect.y, pill.rect.y + pill.rect.h),
            None => middle,
        },
        UnsureCardPosition::WhereLeft => match spot {
            // The card's top edge, at its middle, has to be on some screen.
            Some(spot)
                if areas
                    .iter()
                    .any(|a| a.contains(spot.x + WIDTH / 2.0, spot.y + CARD_INSET_TOP + 1.0)) =>
            {
                (spot.x, spot.y)
            }
            _ => middle,
        },
    }
}

/// Whether the card is placed relative to the recording pill.
fn follows_pill(position: UnsureCardPosition) -> bool {
    matches!(
        position,
        UnsureCardPosition::ByRecordingPill | UnsureCardPosition::InPlaceOfPill
    )
}

/// Our own placing and sizing of the window, to tell it from a drag.
static OWN_MOVES: OwnMoveGate = OwnMoveGate::new();
/// Bumped by every user move; a debounced save runs only for the latest.
static MOVE_GENERATION: AtomicU64 = AtomicU64::new(0);

fn work_area(monitor: &tauri::Monitor) -> Rect {
    let scale = monitor.scale_factor();
    let area = monitor.work_area();
    Rect {
        x: area.position.x as f64 / scale,
        y: area.position.y as f64 / scale,
        w: area.size.width as f64 / scale,
        h: area.size.height as f64 / scale,
    }
}

/// Puts the card where the Card Position setting says, sized to `height`.
fn place(app: &AppHandle, height: f64) {
    let Some(window) = app.get_webview_window(LABEL) else {
        return;
    };
    let Some(monitor) = crate::overlay::get_monitor_with_cursor(app) else {
        return;
    };
    let settings = settings::get_settings(app);
    let areas: Vec<Rect> = app
        .available_monitors()
        .map(|all| all.iter().map(work_area).collect())
        .unwrap_or_default();
    let pill = follows_pill(settings.unsure_card_position)
        .then(|| crate::overlay::pill_placement(app))
        .flatten();
    let (x, y) = window_origin(
        settings.unsure_card_position,
        settings.unsure_card_spot,
        height,
        work_area(&monitor),
        &areas,
        pill,
    );
    OWN_MOVES.stamp();
    let _ = window.set_size(LogicalSize::new(WIDTH, height));
    let _ = window.set_position(LogicalPosition::new(x, y));
}

/// The window moved. A move that is not ours, made while the card is up, is the
/// person dragging it: once it rests, its spot is saved and Card Position
/// switches to Where You Leave It.
fn on_moved(app: &AppHandle) {
    if !is_open() || OWN_MOVES.is_own() {
        return;
    }
    let generation = MOVE_GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(MOVE_DEBOUNCE).await;
        if MOVE_GENERATION.load(Ordering::Acquire) != generation || !is_open() {
            return;
        }
        save_spot(&app);
    });
}

fn save_spot(app: &AppHandle) {
    let Some(window) = app.get_webview_window(LABEL) else {
        return;
    };
    let (Ok(position), Ok(scale)) = (window.outer_position(), window.scale_factor()) else {
        return;
    };
    let logical = position.to_logical::<f64>(scale);
    settings::update_settings(app, |settings| {
        settings.unsure_card_spot = Some(CardSpot {
            x: logical.x,
            y: logical.y,
        });
        settings.unsure_card_position = UnsureCardPosition::WhereLeft;
    });
    let _ = app.emit(
        "settings-changed",
        serde_json::json!({ "setting": "unsure_card_position", "value": "where_left" }),
    );
}

/// Orders the window in, at the last known height, and hands it the keyboard.
fn show(app: &AppHandle) {
    log::debug!("Ask When Unsure: showing the question card");
    OPEN.store(true, Ordering::Release);
    place(app, current_height());
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(window) = handle.get_webview_window(LABEL) else {
            return;
        };
        #[cfg(target_os = "macos")]
        match with_ns_window(&window, |ns_window| {
            ns_window.makeKeyAndOrderFront(None);
            crate::macos_spaces::join_every_space(ns_window);
            ns_window.isKeyWindow()
        }) {
            Some(is_key) => {
                note_ordered_in();
                // A key window sends key presses to its first responder. Until
                // the web view is that responder the page gets none of them,
                // and only a click into the card would hand it the keyboard.
                let panel = window.clone();
                let _ = window.with_webview(move |webview| {
                    // SAFETY: on macOS `inner` is the panel's live WKWebView (an
                    // NSView); `with_webview` runs this on the main thread.
                    let view = unsafe { &*(webview.inner() as *const objc2_app_kit::NSView) };
                    let took_keyboard = with_ns_window(&panel, |ns_window| {
                        let took = ns_window.makeFirstResponder(Some(view));
                        (took, ns_window.isKeyWindow())
                    });
                    log::debug!(
                        "Ask When Unsure: key window {is_key}, web view first responder {:?}",
                        took_keyboard
                    );
                    if matches!(took_keyboard, Some((false, _))) {
                        log::warn!("Ask When Unsure: the card's page did not take the keyboard");
                    }
                });
            }
            None => {
                log::error!("Failed to reach the question panel");
                let _ = window.show();
                note_ordered_in();
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = window.show();
            let _ = window.set_focus();
            note_ordered_in();
        }
    });
}

fn note_ordered_in() {
    let ms = (*emitted_at())
        .map(|at| at.elapsed().as_millis() as u64)
        .unwrap_or(0);
    ORDERED_IN_MS.store(ms, Ordering::Release);
}

/// The page reported the height of its first drawn card for this question.
fn note_drawn() {
    let Some(at) = *emitted_at() else { return };
    let drawn = at.elapsed().as_millis();
    let ordered = ORDERED_IN_MS.load(Ordering::Acquire);
    let ordered = if ordered == u64::MAX {
        "?".to_string()
    } else {
        ordered.to_string()
    };
    log::debug!("Ask When Unsure: card shown in {ordered} ms (drawn {drawn} ms)");
}

/// Hides the window; on macOS waits (briefly) for the main thread so the
/// keyboard is back with the frontmost app before this returns.
fn hide(app: &AppHandle) {
    AWAITING_CARD.store(false, Ordering::Release);
    SHOWN.store(false, Ordering::Release);
    OPEN.store(false, Ordering::Release);
    let handle = app.clone();
    let _ = run_on_main_wait(
        app,
        Some(std::time::Duration::from_millis(300)),
        move || {
            if let Some(window) = handle.get_webview_window(LABEL) {
                #[cfg(target_os = "macos")]
                if with_ns_window(&window, |ns_window| ns_window.orderOut(None)).is_none() {
                    let _ = window.hide();
                }
                #[cfg(not(target_os = "macos"))]
                let _ = window.hide();
            }
        },
    );
}

/// Called by the page after layout with the card's height in logical points.
#[tauri::command]
#[specta::specta]
pub fn set_unsure_panel_height(app: AppHandle, height: f64) {
    if !height.is_finite() {
        return;
    }
    let height = height.clamp(MIN_HEIGHT, MAX_HEIGHT);
    HEIGHT_BITS.store(height.to_bits(), Ordering::Relaxed);
    let by_pill = follows_pill(settings::get_settings(&app).unsure_card_position);
    if is_open() && by_pill {
        // Anchored to the pill: a card that grows keeps its spot against it.
        place(&app, height);
    } else if let Some(window) = app.get_webview_window(LABEL) {
        OWN_MOVES.stamp();
        let _ = window.set_size(LogicalSize::new(WIDTH, height));
    }
    // The first report for a question proves the page drew its card.
    if AWAITING_CARD.swap(false, Ordering::AcqRel) {
        SHOWN.store(true, Ordering::Release);
        note_drawn();
    }
}

/// Hides the pop-up. The page awaits this before it sends its answer.
#[tauri::command]
#[specta::specta]
pub fn hide_unsure_panel(app: AppHandle) {
    hide(&app);
}

/// Creates the pop-up hidden, and wires the backend's events to show and hide.
#[cfg(target_os = "macos")]
pub fn create_unsure_window(app: &AppHandle) {
    match PanelBuilder::<_, UnsureQuestionPanel>::new(app, LABEL)
        .url(WebviewUrl::App("src/unsure/index.html".into()))
        .title("Ghostwriter")
        .level(PanelLevel::Status)
        .size(tauri::Size::Logical(LogicalSize {
            width: WIDTH,
            height: START_HEIGHT,
        }))
        .has_shadow(false)
        .transparent(true)
        .no_activate(true)
        .hides_on_deactivate(false)
        .corner_radius(0.0)
        .style_mask(StyleMask::empty().borderless().nonactivating_panel())
        // Built hidden, like the Ghost Bar (see `overlay::create_recording_overlay`):
        // shown once before it is a panel, it stays off full-screen Spaces.
        .with_window(|w| {
            w.visible(false)
                .decorations(false)
                .transparent(true)
                .skip_taskbar(true)
        })
        .collection_behavior(
            CollectionBehavior::new()
                .can_join_all_spaces()
                .stationary()
                .ignores_cycle()
                .full_screen_auxiliary(),
        )
        .build()
    {
        Ok(panel) => {
            panel.hide();
            listen(app);
        }
        Err(e) => log::error!("Failed to create the question panel: {}", e),
    }
}

#[cfg(not(target_os = "macos"))]
pub fn create_unsure_window(app: &AppHandle) {
    let mut builder = WebviewWindowBuilder::new(
        app,
        LABEL,
        tauri::WebviewUrl::App("src/unsure/index.html".into()),
    )
    .title("Ghostwriter")
    .resizable(false)
    .inner_size(WIDTH, START_HEIGHT)
    .shadow(false)
    .maximizable(false)
    .minimizable(false)
    .closable(false)
    .decorations(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .transparent(true)
    .focused(false)
    .visible(false);

    if let Some(data_dir) = crate::portable::data_dir() {
        builder = builder.data_directory(data_dir.join("webview"));
    }

    match builder.build() {
        Ok(_) => listen(app),
        Err(e) => log::error!("Failed to create the question window: {}", e),
    }
}

/// Shows the real card with a sample question so the person can place it. Its
/// answer pastes and learns nothing (see `unsure::SAMPLE_ID`).
#[tauri::command]
#[specta::specta]
pub fn show_sample_unsure_question(app: AppHandle) {
    if is_open() {
        return;
    }
    let settings = settings::get_settings(&app);
    let secs = settings::clamp_unsure_answer_secs(settings.unsure_answer_secs);
    let _ = crate::unsure::sample_question(secs).emit(&app);
}

fn listen(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(LABEL) {
        let handle = app.clone();
        window.on_window_event(move |event| {
            if matches!(event, WindowEvent::Moved(_)) {
                on_moved(&handle);
            }
        });
    }
    // The window is ordered in at once so its page is live and can draw; the
    // page's first height report marks the card as shown (see `is_shown`).
    let shower = app.clone();
    app.listen_any("unsure-question", move |_| {
        SHOWN.store(false, Ordering::Release);
        ORDERED_IN_MS.store(u64::MAX, Ordering::Release);
        *emitted_at() = Some(Instant::now());
        AWAITING_CARD.store(true, Ordering::Release);
        show(&shower);
    });
    let handle = app.clone();
    app.listen_any("unsure-dismissed", move |_| hide(&handle));
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = Rect {
        x: 0.0,
        y: 25.0,
        w: 1440.0,
        h: 875.0,
    };
    const BOTTOM_PILL: Pill = Pill {
        rect: Rect {
            x: 587.0,
            y: 833.0,
            w: 266.0,
            h: 52.0,
        },
        at_top: false,
    };
    const TOP_PILL: Pill = Pill {
        rect: Rect {
            x: 587.0,
            y: 47.0,
            w: 266.0,
            h: 52.0,
        },
        at_top: true,
    };

    fn origin(
        position: UnsureCardPosition,
        spot: Option<CardSpot>,
        pill: Option<Pill>,
    ) -> (f64, f64) {
        window_origin(position, spot, 200.0, SCREEN, &[SCREEN], pill)
    }

    #[test]
    fn screen_middle_is_centred_at_thirty_percent() {
        let (x, y) = origin(UnsureCardPosition::ScreenMiddle, None, None);
        assert_eq!(x, (1440.0 - WIDTH) / 2.0);
        assert_eq!(y, 25.0 + 875.0 * TOP_FRACTION);
    }

    #[test]
    fn card_sits_twelve_points_above_a_bottom_pill() {
        let (x, y) = origin(UnsureCardPosition::ByRecordingPill, None, Some(BOTTOM_PILL));
        assert_eq!(x + WIDTH / 2.0, 587.0 + 133.0);
        let card_bottom = y + 200.0 - CARD_INSET_BOTTOM;
        assert_eq!(card_bottom, 833.0 - 12.0);
    }

    #[test]
    fn a_taller_card_grows_upward_from_a_bottom_pill() {
        let short = window_origin(
            UnsureCardPosition::ByRecordingPill,
            None,
            200.0,
            SCREEN,
            &[SCREEN],
            Some(BOTTOM_PILL),
        );
        let tall = window_origin(
            UnsureCardPosition::ByRecordingPill,
            None,
            260.0,
            SCREEN,
            &[SCREEN],
            Some(BOTTOM_PILL),
        );
        assert_eq!(short.1 - tall.1, 60.0);
    }

    #[test]
    fn card_sits_twelve_points_below_a_top_pill() {
        let (_, y) = origin(UnsureCardPosition::ByRecordingPill, None, Some(TOP_PILL));
        let card_top = y + CARD_INSET_TOP;
        assert_eq!(card_top, 47.0 + 52.0 + 12.0);
    }

    #[test]
    fn in_place_of_a_bottom_pill_shares_its_bottom_edge() {
        let (x, y) = origin(UnsureCardPosition::InPlaceOfPill, None, Some(BOTTOM_PILL));
        assert_eq!(x + WIDTH / 2.0, 587.0 + 133.0);
        assert_eq!(y + 200.0 - CARD_INSET_BOTTOM, 833.0 + 52.0);
    }

    #[test]
    fn in_place_of_a_bottom_pill_grows_upward() {
        let at = |h| {
            window_origin(
                UnsureCardPosition::InPlaceOfPill,
                None,
                h,
                SCREEN,
                &[SCREEN],
                Some(BOTTOM_PILL),
            )
        };
        assert_eq!(at(200.0).1 - at(260.0).1, 60.0);
    }

    #[test]
    fn in_place_of_a_top_pill_shares_its_top_edge_and_grows_downward() {
        let (x, y) = origin(UnsureCardPosition::InPlaceOfPill, None, Some(TOP_PILL));
        assert_eq!(x + WIDTH / 2.0, 587.0 + 133.0);
        assert_eq!(y + CARD_INSET_TOP, 47.0);
        let tall = window_origin(
            UnsureCardPosition::InPlaceOfPill,
            None,
            300.0,
            SCREEN,
            &[SCREEN],
            Some(TOP_PILL),
        );
        assert_eq!(tall.1, y);
    }

    #[test]
    fn in_place_of_the_pill_with_no_pill_falls_back_to_the_middle() {
        assert_eq!(
            origin(UnsureCardPosition::InPlaceOfPill, None, None),
            origin(UnsureCardPosition::ScreenMiddle, None, None)
        );
    }

    #[test]
    fn no_pill_falls_back_to_the_middle() {
        assert_eq!(
            origin(UnsureCardPosition::ByRecordingPill, None, None),
            origin(UnsureCardPosition::ScreenMiddle, None, None)
        );
    }

    #[test]
    fn where_left_uses_a_spot_on_screen() {
        let spot = CardSpot { x: 100.0, y: 300.0 };
        assert_eq!(
            origin(UnsureCardPosition::WhereLeft, Some(spot), None),
            (100.0, 300.0)
        );
    }

    #[test]
    fn where_left_off_screen_or_unset_falls_back_to_the_middle() {
        let middle = origin(UnsureCardPosition::ScreenMiddle, None, None);
        let gone = CardSpot {
            x: 5000.0,
            y: 300.0,
        };
        assert_eq!(
            origin(UnsureCardPosition::WhereLeft, Some(gone), None),
            middle
        );
        assert_eq!(origin(UnsureCardPosition::WhereLeft, None, None), middle);
    }
}
