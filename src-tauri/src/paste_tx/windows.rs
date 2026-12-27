//! Windows reliable paste.
//!
//! Publishes the transcript as a *delayed-render* clipboard format
//! (`SetClipboardData(CF_UNICODETEXT, NULL)`) owned by a hidden message-only
//! window. Windows sends the owner `WM_RENDERFORMAT` when a consumer actually
//! requests the data, that message is the read receipt. The previous
//! clipboard contents (snapshotted with full format fidelity) are restored
//! once receipts go quiet (see `paste_tx::evaluate`). Each transaction has
//! a unique owner window. Check it again with the clipboard open, since
//! rendering our own delayed text can change the sequence number.
//!
//! Threading: clipboard ownership and delayed rendering are per-thread and
//! need a message pump, so the whole transaction lives on a dedicated worker
//! thread. The calling thread only sends the paste chord once the worker
//! signals the transcript is published, then returns; the wait, guarded
//! restore and auto-submit all finish on the worker.

use std::sync::{mpsc::Sender, Arc, Mutex, Once};
use std::thread;
use std::time::Instant;

use log::{error, info, warn};
use tauri::Manager;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    SetLastError, ERROR_SUCCESS, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM,
};

use super::send::{self, SendFacts, SendPlan, Target};
use super::snapshot::win;
use super::{
    before_chord, evaluate, keep_trying, send_chord, Cancelled, TxState, WaitDecision, CANCELLED,
};
use crate::clipboard::{report_after_paste, send_return_key, PasteOwner};
use crate::input::EnigoState;
use crate::notices::NoticeCode;
use crate::settings::{ClipboardHandling, PasteMethod};
use windows::Win32::Foundation::GlobalFree;
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardOwner, OpenClipboard, RegisterClipboardFormatW,
    SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetWindowLongPtrW, KillTimer, PostQuitMessage, RegisterClassW, SetTimer, SetWindowLongPtrW,
    GWLP_USERDATA, HWND_MESSAGE, MSG, WINDOW_EX_STYLE, WINDOW_STYLE, WM_DESTROYCLIPBOARD,
    WM_RENDERALLFORMATS, WM_RENDERFORMAT, WM_TIMER, WNDCLASSW,
};

const CLASS_NAME: PCWSTR = w!("GhostwriterPasteTxWindow");
const TIMER_ID: usize = 1;
const TIMER_INTERVAL_MS: u32 = 25;
pub(super) struct WinTxShared {
    state: Mutex<TxState>,
    text: String,
    snapshot: Mutex<win::Contents>,
    /// When a restore first found another program holding the clipboard.
    busy_since: Mutex<Option<Instant>>,
    // The message window belongs to the pump thread. Other threads only
    // use its identity for the clipboard API while the pump is alive.
    owner: std::sync::OnceLock<isize>,
    settled: Mutex<bool>,
    app_handle: tauri::AppHandle,
    plan: Option<SendPlan>,
    owner_paste: PasteOwner,
    /// An update waits until the clipboard is back.
    _working: crate::restart_hold::Starting,
    /// Where the chord was sent.
    target: Mutex<Option<Target>>,
    /// ClipboardHandling::CopyToClipboard, settle by leaving the transcript
    /// on the clipboard as plain text instead of restoring the snapshot.
    preserve_transcript: bool,
}

fn owns_clipboard(shared: &WinTxShared) -> bool {
    // SAFETY: this reads the owner without dereferencing a window handle.
    unsafe { GetClipboardOwner() }
        .is_ok_and(|owner| shared.owner.get() == Some(&(owner.0 as isize)))
}

/// Opening with a null window makes EmptyClipboard leave no owner and
/// prevents SetClipboardData. Check for an intervening copy after opening.
unsafe fn open_owned_clipboard(shared: &WinTxShared) -> bool {
    let Some(&raw) = shared.owner.get() else {
        return false;
    };
    if OpenClipboard(Some(HWND(raw as *mut _))).is_err() {
        return false;
    }
    if !owns_clipboard(shared) {
        let _ = CloseClipboard();
        return false;
    }
    true
}

/// The transaction currently holding the clipboard, if any. A new
/// transaction settles it before snapshotting (see `flush_pending`).
static PENDING: Mutex<Option<Arc<WinTxShared>>> = Mutex::new(None);

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn shared_ptr(hwnd: HWND) -> *const WinTxShared {
    GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const WinTxShared
}

/// Presses Send if it is safe to, at most once. Uses `try_lock` because the
/// paste caller may currently hold the enigo lock while waiting for this worker.
fn decide_send(shared: &WinTxShared, settled_early: bool) {
    let (receipt, ownership_lost, unconfirmed) = {
        let mut st = match shared.state.lock() {
            Ok(st) => st,
            Err(_) => return,
        };
        // A failed chord is reported as a failed paste, not as an unsent one.
        if st.send_decided || st.injection_failed {
            return;
        }
        st.send_decided = true;
        (
            st.any_receipt_after_injection(),
            st.ownership_lost,
            st.unconfirmed(),
        )
    };
    if unconfirmed && settled_early {
        send::owe_unconfirmed();
    }
    if unconfirmed && !settled_early {
        report_after_paste(
            &shared.app_handle,
            shared.owner_paste,
            NoticeCode::PasteUnconfirmed,
        );
        return;
    }
    let Some(plan) = shared.plan else {
        return;
    };
    let same_target = shared
        .target
        .lock()
        .is_ok_and(|before| send::same_target(before.as_ref(), send::capture().as_ref()));
    let facts = SendFacts {
        read: receipt,
        ownership_lost: ownership_lost || !owns_clipboard(shared),
        newer: plan.newer(),
        cancelled: plan.cancelled(&shared.app_handle),
        settled_early,
        same_target,
    };
    let sent = send::send_if_allowed(facts, || {
        let state = shared
            .app_handle
            .try_state::<EnigoState>()
            .ok_or("Enigo state not initialized")?;
        let mut enigo = state.0.try_lock().map_err(|_| "input state busy")?;
        send_return_key(&mut enigo, plan.key)
    });
    if !sent && settled_early {
        send::owe_unsent();
    } else if !sent {
        report_after_paste(
            &shared.app_handle,
            shared.owner_paste,
            NoticeCode::TextNotSent,
        );
    }
}

/// Renders the promised transcript into the clipboard, which must already be
/// open: the system opens it on our behalf for WM_RENDERFORMAT; every other
/// caller has to wrap this in OpenClipboard/CloseClipboard itself.
unsafe fn render_text(shared: &WinTxShared) -> bool {
    let wide_text: Vec<u16> = shared
        .text
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let Ok(hg) = GlobalAlloc(GMEM_MOVEABLE, wide_text.len() * 2) else {
        return false;
    };
    let ptr = GlobalLock(hg) as *mut u16;
    if ptr.is_null() {
        let _ = GlobalFree(Some(hg));
        return false;
    }
    std::ptr::copy_nonoverlapping(wide_text.as_ptr(), ptr, wide_text.len());
    let _ = GlobalUnlock(hg);
    if SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(hg.0))).is_err() {
        let _ = GlobalFree(Some(hg));
        return false;
    }
    true
}

unsafe extern "system" fn paste_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let shared = shared_ptr(hwnd);
    match msg {
        WM_RENDERFORMAT => {
            if !shared.is_null() {
                let shared = &*shared;
                let requested = Instant::now();
                if wparam.0 as u32 == CF_UNICODETEXT.0 as u32 && render_text(shared) {
                    if let Ok(mut st) = shared.state.lock() {
                        st.record_receipt(requested);
                    }
                }
            }
            LRESULT(0)
        }
        WM_RENDERALLFORMATS => {
            // Sent when the window is destroyed while an unrendered promise is
            // still on the clipboard, not a consumer read, so no receipt.
            // Unlike WM_RENDERFORMAT the system does not open the clipboard on
            // our behalf here: open it and confirm we still own it first.
            if !shared.is_null() {
                let shared = &*shared;
                if OpenClipboard(Some(hwnd)).is_ok() {
                    if GetClipboardOwner()
                        .map(|owner| owner == hwnd)
                        .unwrap_or(false)
                    {
                        render_text(shared);
                    }
                    let _ = CloseClipboard();
                }
            }
            LRESULT(0)
        }
        WM_DESTROYCLIPBOARD => {
            if !shared.is_null() {
                if let Ok(mut st) = (&*shared).state.lock() {
                    st.ownership_lost = true;
                }
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if !shared.is_null() {
                on_timer(hwnd, &*shared);
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn ensure_window_class(hinstance: HINSTANCE) {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let wc = WNDCLASSW {
            lpfnWndProc: Some(paste_wnd_proc),
            hInstance: hinstance,
            lpszClassName: CLASS_NAME,
            ..Default::default()
        };
        unsafe {
            RegisterClassW(&wc);
        }
    });
}

/// If a previous transaction is still holding the clipboard, settle it now so
/// the snapshot below captures the user's original clipboard content. The
/// previous worker observes `settled` on its next timer tick and tears down
/// without restoring.
pub(super) fn flush_pending() {
    let previous = match PENDING.lock() {
        Ok(mut slot) => slot.take(),
        Err(_) => None,
    };
    let Some(previous) = previous else {
        return;
    };
    let Ok(mut settled) = previous.settled.lock() else {
        return;
    };
    if *settled {
        return;
    }
    decide_send(&previous, true);
    // This thread owns no clipboard window yet, so it can wait here.
    let since = Instant::now();
    while owns_clipboard(&previous) && !unsafe { settle_clipboard(&previous) } {
        if !keep_trying(since, Instant::now()) {
            give_up_on_clipboard(&previous);
            break;
        }
        thread::sleep(std::time::Duration::from_millis(20));
    }
    *settled = true;
}

/// Settle-time clipboard handling once we know we still own the clipboard:
/// restore the snapshot, or, for ClipboardHandling::CopyToClipboard, replace
/// the concealed promise with plain transcript text, so clipboard history and
/// managers record it and it survives this transaction's window going away.
/// Returns `false` if another program holds the clipboard: try again.
unsafe fn settle_clipboard(shared: &WinTxShared) -> bool {
    if !keeps_transcript(shared) {
        return restore_snapshot(shared);
    }
    if !open_owned_clipboard(shared) {
        return !owns_clipboard(shared);
    }
    let copied = EmptyClipboard().is_ok() && render_text(shared);
    let _ = CloseClipboard();
    if !copied {
        report_after_paste(
            &shared.app_handle,
            shared.owner_paste,
            NoticeCode::ClipboardCopyFailed,
        );
        return true;
    }
    info!("[reliable-paste] left transcript on clipboard as plain text");
    true
}

fn keeps_transcript(shared: &WinTxShared) -> bool {
    shared.preserve_transcript && !shared.state.lock().is_ok_and(|st| st.injection_failed)
}

fn give_up_on_clipboard(shared: &WinTxShared) {
    warn!("[reliable-paste] the clipboard stayed busy; leaving it as it is");
    if keeps_transcript(shared) {
        report_after_paste(
            &shared.app_handle,
            shared.owner_paste,
            NoticeCode::ClipboardCopyFailed,
        );
    } else {
        report_not_restored(shared);
    }
}

fn report_not_restored(shared: &WinTxShared) {
    // A failed paste has a notice of its own, which matters more.
    if !shared.state.lock().is_ok_and(|st| st.injection_failed) {
        report_after_paste(
            &shared.app_handle,
            shared.owner_paste,
            NoticeCode::ClipboardNotRestored,
        );
    }
}

/// Restores the snapshotted clipboard contents. Safe to call from any thread.
/// Returns `false` if another program holds the clipboard.
unsafe fn restore_snapshot(shared: &WinTxShared) -> bool {
    if !open_owned_clipboard(shared) {
        return !owns_clipboard(shared);
    }
    let restored = EmptyClipboard().is_ok()
        && shared
            .snapshot
            .lock()
            .is_ok_and(|mut contents| win::write(&mut contents));
    let _ = CloseClipboard();
    if restored {
        info!("[reliable-paste] restored previous clipboard");
    } else {
        report_not_restored(shared);
    }
    true
}

/// Keeps what the clipboard holds and publishes the transcript as a
/// delayed-render promise plus clipboard history / cloud / monitoring opt-out
/// markers (the same formats Chrome uses for Incognito copies). All in one
/// opening: something copied between two would be lost.
unsafe fn publish(hwnd: HWND, shared: &WinTxShared) -> Result<(), String> {
    OpenClipboard(Some(hwnd)).map_err(|e| format!("OpenClipboard failed: {e}"))?;
    let contents = win::read();
    if let Ok(mut slot) = shared.snapshot.lock() {
        *slot = contents;
    }
    let published = publish_formats();
    let closed = CloseClipboard();
    published?;
    closed.map_err(|e| format!("CloseClipboard failed: {e}"))?;
    Ok(())
}

/// Everything `publish` does while the clipboard is open, split out so
/// `publish` closes the clipboard on every path, bailing out while holding it
/// open (and possibly already emptied) would strand the clipboard and leave
/// the legacy fallback snapshotting nothing.
unsafe fn publish_formats() -> Result<(), String> {
    EmptyClipboard().map_err(|e| format!("EmptyClipboard failed: {e}"))?;

    for (name, value) in [
        ("ExcludeClipboardContentFromMonitorProcessing", 1u32),
        ("CanIncludeInClipboardHistory", 0u32),
        ("CanUploadToCloudClipboard", 0u32),
    ] {
        let name_wide = wide(name);
        let format = RegisterClipboardFormatW(PCWSTR(name_wide.as_ptr()));
        if format == 0 {
            continue;
        }
        if let Ok(hg) = GlobalAlloc(GMEM_MOVEABLE, std::mem::size_of::<u32>()) {
            let ptr = GlobalLock(hg) as *mut u32;
            if !ptr.is_null() {
                *ptr = value;
                let _ = GlobalUnlock(hg);
                if SetClipboardData(format, Some(HANDLE(hg.0))).is_err() {
                    let _ = GlobalFree(Some(hg));
                }
            } else {
                let _ = GlobalFree(Some(hg));
            }
        }
    }

    // NULL handle = delayed rendering: we are only asked for the data (via
    // WM_RENDERFORMAT) when a consumer actually reads it. SetClipboardData
    // returns the handle it was given, so for delayed rendering success is
    // also NULL and the windows crate reports it as an Err carrying
    // GetLastError(). Only a nonzero thread error is a real failure, and the
    // thread error must be cleared first so a stale value from an earlier
    // call can't masquerade as one.
    SetLastError(ERROR_SUCCESS);
    if let Err(e) = SetClipboardData(CF_UNICODETEXT.0 as u32, None) {
        if e.code().is_err() {
            return Err(format!("SetClipboardData failed: {e}"));
        }
    }
    Ok(())
}

fn on_timer(_hwnd: HWND, shared: &WinTxShared) {
    // Never block this window's message pump while the next worker is
    // settling it. EmptyClipboard can synchronously message this window.
    let Ok(mut settled) = shared.settled.try_lock() else {
        return;
    };
    if *settled {
        unsafe { PostQuitMessage(0) };
        return;
    }
    let (receipt, ownership_lost, injection_failed) = {
        let st = match shared.state.lock() {
            Ok(st) => st,
            Err(_) => return,
        };
        if matches!(evaluate(&st, Instant::now()), WaitDecision::KeepWaiting) {
            return;
        }
        (
            st.any_receipt_after_injection(),
            st.ownership_lost,
            st.injection_failed,
        )
    };
    // A busy clipboard brings this back on every tick; say why only once.
    if shared.busy_since.lock().is_ok_and(|busy| busy.is_some()) {
        log::trace!("[reliable-paste] settling: the clipboard is busy, trying again");
    } else if ownership_lost {
        info!("[reliable-paste] settling: clipboard ownership lost");
    } else if receipt {
        info!("[reliable-paste] settling: reads went quiet");
    } else if injection_failed {
        info!("[reliable-paste] settling: chord injection failed, restoring quickly");
    } else {
        info!("[reliable-paste] settling: no read within timeout, restoring anyway");
    }

    decide_send(shared, false);

    if !ownership_lost && owns_clipboard(shared) {
        if !unsafe { settle_clipboard(shared) } {
            // Retried on the next tick: sleeping here would stall the pump a
            // reader of our promise may be waiting on.
            if let Ok(mut busy) = shared.busy_since.lock() {
                if keep_trying(*busy.get_or_insert_with(Instant::now), Instant::now()) {
                    return;
                }
            }
            give_up_on_clipboard(shared);
        }
    } else {
        info!("[reliable-paste] clipboard changed externally; leaving it untouched");
    }

    *settled = true;
    if let Ok(mut slot) = PENDING.lock() {
        let is_us = slot
            .as_ref()
            .map(|pending| Arc::as_ptr(pending) as *const WinTxShared == shared as *const _)
            .unwrap_or(false);
        if is_us {
            *slot = None;
        }
    }

    unsafe {
        PostQuitMessage(0);
    }
}

unsafe fn destroy_window_and_shared(hwnd: HWND) {
    let ptr = shared_ptr(hwnd);
    let _ = DestroyWindow(hwnd);
    if !ptr.is_null() {
        drop(Arc::from_raw(ptr));
    }
}

fn pump_thread(shared: Arc<WinTxShared>, ready: Sender<Result<(), String>>) {
    unsafe {
        // Settle any previous transaction first so the snapshot captures the
        // user's original clipboard, not the previous transcript.
        flush_pending();

        let hinstance = match GetModuleHandleW(PCWSTR::null()) {
            Ok(hmodule) => HINSTANCE(hmodule.0),
            Err(e) => {
                let _ = ready.send(Err(format!("GetModuleHandle failed: {e}")));
                return;
            }
        };
        ensure_window_class(hinstance);

        let hwnd = match CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            CLASS_NAME,
            w!("GhostwriterPasteTx"),
            WINDOW_STYLE::default(),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(hinstance),
            None,
        ) {
            Ok(hwnd) => hwnd,
            Err(e) => {
                let _ = ready.send(Err(format!("CreateWindowEx failed: {e}")));
                return;
            }
        };
        SetWindowLongPtrW(
            hwnd,
            GWLP_USERDATA,
            Arc::into_raw(shared.clone()) as *const _ as isize,
        );

        let _ = shared.owner.set(hwnd.0 as isize);
        if let Err(e) = publish(hwnd, &shared) {
            // publish may have emptied the clipboard before failing; put the
            // snapshot back so the legacy fallback's own snapshot captures the
            // user's clipboard, not an empty one. Does nothing while the
            // clipboard isn't this window's.
            restore_snapshot(&shared);
            destroy_window_and_shared(hwnd);
            let _ = ready.send(Err(e));
            return;
        }
        // The timer puts the clipboard back and ends this thread.
        if SetTimer(Some(hwnd), TIMER_ID, TIMER_INTERVAL_MS, None) == 0 {
            restore_snapshot(&shared);
            destroy_window_and_shared(hwnd);
            let _ = ready.send(Err("SetTimer failed".to_string()));
            return;
        }
        shared.state.lock().unwrap().published_at = Instant::now();
        if let Ok(mut slot) = PENDING.lock() {
            *slot = Some(shared.clone());
        }
        let _ = ready.send(Ok(()));

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = DispatchMessageW(&msg);
        }

        let _ = KillTimer(Some(hwnd), TIMER_ID);
        destroy_window_and_shared(hwnd);
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn run(
    text: &str,
    app_handle: &tauri::AppHandle,
    paste_method: &PasteMethod,
    enigo: &mut enigo::Enigo,
    plan: Option<SendPlan>,
    owner: PasteOwner,
    clipboard_handling: ClipboardHandling,
    cancelled: &Cancelled,
) -> Result<bool, String> {
    if cancelled() {
        return Err(CANCELLED.to_string());
    }
    let shared = Arc::new(WinTxShared {
        state: Mutex::new(TxState::new()),
        text: text.to_string(),
        snapshot: Mutex::new(win::Contents::default()),
        busy_since: Mutex::new(None),
        owner: std::sync::OnceLock::new(),
        settled: Mutex::new(false),
        app_handle: app_handle.clone(),
        plan,
        owner_paste: owner,
        _working: crate::restart_hold::work(),
        target: Mutex::new(None),
        preserve_transcript: clipboard_handling == ClipboardHandling::CopyToClipboard,
    });

    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let shared_for_pump = shared.clone();
    thread::spawn(move || {
        crate::helpers::priority::raise_current_thread();
        pump_thread(shared_for_pump, ready_tx)
    });

    // Wait until the transcript is actually published (or the worker reports
    // why it could not) before injecting the chord.
    match ready_rx.recv() {
        Ok(Ok(())) => {}
        Ok(Err(e)) => return Err(e),
        Err(_) => return Err("reliable paste worker died before publishing".to_string()),
    }
    info!("[reliable-paste] published transcript (delayed render)");

    if let (Some(_), Ok(mut target)) = (plan, shared.target.lock()) {
        *target = send::capture();
    }

    let ours = owns_clipboard(&shared) && shared.state.lock().is_ok_and(|st| !st.ownership_lost);
    let gate = before_chord(cancelled(), ours);
    // Mark injection *before* sending: enigo holds the chord for ~100ms and a
    // fast target may legitimately read while the chord is still held.
    if let Ok(mut st) = shared.state.lock() {
        st.injected_at = Some(Instant::now());
    }
    let chord = gate.clone().and_then(|()| send_chord(enigo, paste_method));
    let key_sent = chord.is_ok();
    match chord {
        Ok(()) => {
            info!("[reliable-paste] paste chord sent ({paste_method:?})");
        }
        Err(e) => {
            // Keep the transaction alive: the worker restores the clipboard
            // after the short failed-injection timeout.
            if let Ok(mut st) = shared.state.lock() {
                st.injection_failed = true;
                // A cancel needs no wait at all.
                st.cancelled = gate.as_ref().is_err_and(|e| e == CANCELLED);
            }
            error!("[reliable-paste] failed to send paste chord: {e}");
        }
    }
    if gate.is_err_and(|e| e == CANCELLED) {
        return Err(CANCELLED.to_string());
    }

    Ok(key_sent)
}
