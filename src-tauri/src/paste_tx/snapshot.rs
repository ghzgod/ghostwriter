//! What the clipboard held before a paste, so all of it can be put back.

use crate::clipboard::{clipboard_mark, write_text_to_clipboard};
use log::info;
use tauri::AppHandle;
use tauri_plugin_clipboard_manager::ClipboardExt;

/// Above this only the text or image is kept.
const MAX_SNAPSHOT_BYTES: usize = 256 * 1024 * 1024;

/// The new total, unless `more` would take it past the limit.
#[cfg_attr(target_os = "linux", allow(dead_code))]
fn within_limit(total: usize, more: usize) -> Option<usize> {
    total
        .checked_add(more)
        .filter(|sum| *sum <= MAX_SNAPSHOT_BYTES)
}

fn put_back<E: std::fmt::Display>(written: Result<(), E>) -> bool {
    if let Err(e) = &written {
        log::warn!("Could not put the previous clipboard back: {e}");
    }
    written.is_ok()
}

pub(crate) enum Snapshot {
    #[cfg(target_os = "macos")]
    Items(mac::Items),
    #[cfg(target_os = "windows")]
    Formats(win::Contents),
    #[cfg(target_os = "linux")]
    Rich(linux::Rich),
    Text(String),
    Image(tauri::image::Image<'static>),
    Empty,
}

/// Puts `text` on the clipboard. Returns what was there before and the
/// [`clipboard_mark`] the text has. The mark comes from the write itself: read
/// afterwards, it could already belong to something copied since.
#[cfg(not(target_os = "windows"))]
pub(crate) fn replace(app: &AppHandle, text: &str) -> Result<(Snapshot, i64), String> {
    let saved = Snapshot::take(app);
    #[cfg(target_os = "macos")]
    let mark = mac::publish(text)?;
    #[cfg(target_os = "linux")]
    let mark = write_text_to_clipboard(app, text).map(|()| clipboard_mark())?;
    Ok((saved, mark))
}

/// The same in one opening of the clipboard, so nothing is copied between.
#[cfg(target_os = "windows")]
pub(crate) fn replace(app: &AppHandle, text: &str) -> Result<(Snapshot, i64), String> {
    for _ in 0..3 {
        if let Some((contents, mark)) = win::replace(text, None)? {
            return Ok((Snapshot::Formats(contents), mark));
        }
        // Too much to hold whole: only its text or image is kept.
        let count = clipboard_mark();
        let saved = Snapshot::plain(app);
        if let Some((_, mark)) = win::replace(text, Some(count))? {
            return Ok((saved, mark));
        }
    }
    Err("The clipboard kept changing".to_string())
}

/// What tells one clipboard content from the next.
#[cfg(target_os = "macos")]
fn seen() -> i64 {
    clipboard_mark()
}

#[cfg(target_os = "linux")]
fn seen() -> crate::primary_selection::PrimaryRead {
    crate::primary_selection::clipboard_text()
}

/// Repeats `take` while something was copied during it. Reading can take a
/// while, and what it began with is not what the paste replaces then.
#[cfg_attr(target_os = "windows", allow(dead_code))]
fn settled<S: PartialEq, T>(seen: impl Fn() -> S, take: impl Fn() -> T) -> T {
    let mut before = seen();
    for _ in 0..3 {
        let taken = take();
        let after = seen();
        if after == before {
            return taken;
        }
        before = after;
    }
    take()
}

/// Lists of files end their lines with CRLF, and the carriage return comes along.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn without_line_end(path: std::path::PathBuf) -> std::path::PathBuf {
    match path.to_str().and_then(|path| path.strip_suffix('\r')) {
        Some(clean) => clean.into(),
        None => path,
    }
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn same_image(a: &tauri::image::Image<'static>, b: &tauri::image::Image<'static>) -> bool {
    (a.width(), a.height(), a.rgba()) == (b.width(), b.height(), b.rgba())
}

/// Reads again what `unsure` says has nothing to tell it from the next copy,
/// until two reads in a row are the same.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn reread<T>(
    mut taken: T,
    unsure: impl Fn(&T) -> bool,
    same: impl Fn(&T, &T) -> bool,
    take: impl Fn() -> T,
) -> T {
    for _ in 0..3 {
        if !unsure(&taken) {
            break;
        }
        let again = take();
        if same(&taken, &again) {
            break;
        }
        taken = again;
    }
    taken
}

/// Whether the clipboard's `text` is only its `html` read as text. Without a
/// tag or an entity ("&amp;") the two say the same, and the text is worth
/// keeping.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn is_markup(text: &str, html: &str) -> bool {
    html.contains(['<', '&']) && text.trim() == html.trim()
}

impl Snapshot {
    #[cfg(target_os = "macos")]
    pub(crate) fn take(app: &AppHandle) -> Self {
        settled(seen, || Self::take_once(app))
    }

    /// The text tells one copy from the next. Images and files have none, so
    /// they are compared themselves.
    #[cfg(target_os = "linux")]
    pub(crate) fn take(app: &AppHandle) -> Self {
        let take = || settled(seen, || Self::take_once(app));
        reread(
            take(),
            |taken| matches!(taken, Self::Image(_) | Self::Rich(_)),
            |taken, again| match (taken, again) {
                (Self::Image(a), Self::Image(b)) => same_image(a, b),
                (Self::Rich(a), Self::Rich(b)) => a == b,
                _ => false,
            },
            take,
        )
    }

    #[cfg(target_os = "macos")]
    fn take_once(app: &AppHandle) -> Self {
        mac::read().map_or_else(|| Self::plain(app), Self::Items)
    }

    /// The text or the image alone.
    #[cfg(not(target_os = "linux"))]
    fn plain(app: &AppHandle) -> Self {
        let clipboard = app.clipboard();
        let text = clipboard.read_text().ok().filter(|t| !t.is_empty());
        if let Some(text) = text {
            return Self::Text(text);
        }
        // Only probed without text: reading an image decodes the full bitmap.
        match clipboard.read_image() {
            Ok(image) => Self::Image(image.to_owned()),
            Err(_) => Self::Empty,
        }
    }

    #[cfg(target_os = "linux")]
    fn take_once(_app: &AppHandle) -> Self {
        use crate::primary_selection::{clipboard_text, PrimaryRead};
        let text = match clipboard_text() {
            PrimaryRead::Saved(text) => Some(text),
            PrimaryRead::Empty | PrimaryRead::Unavailable => None,
        };
        if let Some(more) = linux::read(text.as_deref()) {
            return more;
        }
        if let Some(text) = text {
            return Self::Text(text);
        }
        linux::image().map_or(Self::Empty, Self::Image)
    }

    /// `mark` is the [`clipboard_mark`] of the transcript being replaced.
    /// `false` when what was there is lost.
    #[must_use]
    pub(crate) fn restore(&mut self, app: &AppHandle, mark: i64) -> bool {
        #[cfg(not(target_os = "windows"))]
        let _ = mark;
        let clipboard = app.clipboard();
        match self {
            #[cfg(target_os = "macos")]
            Self::Items(items) => mac::write(items),
            #[cfg(target_os = "windows")]
            Self::Formats(contents) => win::restore_unowned(contents, || clipboard_mark() == mark),
            #[cfg(target_os = "linux")]
            Self::Rich(rich) => linux::write(rich),
            Self::Text(text) => put_back(write_text_to_clipboard(app, text)),
            Self::Image(image) => {
                info!("Restoring image to clipboard");
                put_back(clipboard.write_image(image))
            }
            // Nothing was there, so don't leave the transcript behind.
            Self::Empty => put_back(clipboard.clear()),
        }
    }
}

#[cfg(target_os = "macos")]
pub(crate) mod mac {
    use objc2::rc::Retained;
    use objc2::runtime::ProtocolObject;
    use objc2_app_kit::{NSPasteboard, NSPasteboardItem, NSPasteboardWriting};
    use objc2_foundation::{NSArray, NSData, NSString};

    /// How long the previous clipboard may take to read before a paste.
    const READ_LIMIT: std::time::Duration = std::time::Duration::from_millis(700);

    /// Every pasteboard item, as its types and their data.
    pub(crate) type Items = Vec<Vec<(String, Vec<u8>)>>;

    /// `None` when it can't all be held.
    pub(super) fn read() -> Option<Items> {
        read_from(&NSPasteboard::generalPasteboard(), READ_LIMIT)
    }

    fn read_from(pasteboard: &NSPasteboard, limit: std::time::Duration) -> Option<Items> {
        let start = std::time::Instant::now();
        let mut total = 0;
        let mut declared = false;
        let mut items = Vec::new();
        for item in pasteboard.pasteboardItems()?.iter() {
            let mut kept = Vec::new();
            for kind in item.types().iter() {
                declared = true;
                // Some apps only produce a type when asked, and the paste is
                // waiting: past the limit, what was read so far is what's kept.
                if total > 0 && start.elapsed() > limit {
                    break;
                }
                let Some(data) = item.dataForType(&kind) else {
                    continue;
                };
                total = super::within_limit(total, data.len())?;
                kept.push((kind.to_string(), data.to_vec()));
            }
            if !kept.is_empty() {
                items.push(kept);
            }
        }
        (!items.is_empty() || !declared).then_some(items)
    }

    pub(super) fn publish(text: &str) -> Result<i64, String> {
        publish_to(&NSPasteboard::generalPasteboard(), text)
    }

    fn publish_to(pasteboard: &NSPasteboard, text: &str) -> Result<i64, String> {
        // Clearing makes the app the owner and names the change. Adding the
        // text fails once another app has taken over.
        let mark = pasteboard.clearContents();
        // SAFETY: a constant of the framework.
        let kind = unsafe { objc2_app_kit::NSPasteboardTypeString };
        if pasteboard.setString_forType(&NSString::from_str(text), kind) {
            Ok(mark as i64)
        } else {
            Err("Failed to write to clipboard".to_string())
        }
    }

    pub(super) fn write(items: &Items) -> bool {
        write_to(&NSPasteboard::generalPasteboard(), items)
    }

    fn write_to(pasteboard: &NSPasteboard, items: &Items) -> bool {
        pasteboard.clearContents();
        let objects: Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>> = items
            .iter()
            .map(|types| {
                let item = NSPasteboardItem::new();
                for (kind, data) in types {
                    item.setData_forType(&NSData::with_bytes(data), &NSString::from_str(kind));
                }
                ProtocolObject::from_retained(item)
            })
            .collect();
        let written =
            objects.is_empty() || pasteboard.writeObjects(&NSArray::from_retained_slice(&objects));
        if !written {
            log::warn!("Could not put the previous clipboard back");
        }
        written
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// A busy computer can take longer than a paste may wait.
        const NO_LIMIT: std::time::Duration = std::time::Duration::MAX;

        /// Two threads asking for a unique pasteboard at once can get the same
        /// one, so these tests take turns.
        static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

        fn turn() -> std::sync::MutexGuard<'static, ()> {
            TURN.lock().unwrap_or_else(|e| e.into_inner())
        }

        #[test]
        fn the_same_words_copied_again_are_a_newer_copy() {
            let _turn = turn();
            let pasteboard = NSPasteboard::pasteboardWithUniqueName();
            let mark = publish_to(&pasteboard, "some words").expect("written");
            assert_eq!(pasteboard.changeCount() as i64, mark);
            let read = read_from(&pasteboard, NO_LIMIT).expect("readable");
            assert!(read[0].iter().any(|(_, data)| data == b"some words"));
            // Another app's copy, before anything else could look.
            let again = publish_to(&pasteboard, "some words").expect("written");
            // SAFETY: a private pasteboard, not used again.
            let _: () = unsafe { objc2::msg_send![&*pasteboard, releaseGlobally] };
            assert_ne!(again, mark);
        }

        #[test]
        fn every_item_and_type_comes_back() {
            let _turn = turn();
            // A private pasteboard, so the person's clipboard is left alone.
            let pasteboard = NSPasteboard::pasteboardWithUniqueName();
            let items: Items = vec![
                vec![
                    ("public.utf8-plain-text".into(), b"plain".to_vec()),
                    ("public.html".into(), b"<b>plain</b>".to_vec()),
                ],
                vec![("public.file-url".into(), b"file:///tmp/a".to_vec())],
            ];
            assert!(write_to(&pasteboard, &items));
            let read = read_from(&pasteboard, NO_LIMIT).expect("readable");
            // SAFETY: a private pasteboard, not used again.
            let _: () = unsafe { objc2::msg_send![&*pasteboard, releaseGlobally] };
            assert_eq!(read.len(), items.len());
            for (saved, kept) in items.iter().zip(&read) {
                for entry in saved {
                    assert!(kept.contains(entry), "{}", entry.0);
                }
            }
        }
    }
}

/// Windows formats whose handle is a block of memory that can be copied.
/// The rest are GDI handles, or private to their owner.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn copyable_format(format: u32) -> bool {
    !matches!(
        format,
        // CF_BITMAP (kept separately), METAFILEPICT, PALETTE, ENHMETAFILE,
        // OWNERDISPLAY, the DSP formats, and the private and GDI ranges.
        2 | 3 | 9 | 14 | 0x80..=0x83 | 0x8E | 0x200..=0x3FF
    )
}

#[cfg(target_os = "windows")]
pub(crate) mod win {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    use windows::core::w;
    use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
    use windows::Win32::Graphics::Gdi::{DeleteObject, HGDIOBJ};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData, GetClipboardOwner,
        GetClipboardSequenceNumber, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
    };
    use windows::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
    };
    use windows::Win32::System::Ole::CF_BITMAP;
    use windows::Win32::UI::WindowsAndMessaging::{
        CopyImage, CreateWindowExW, DestroyWindow, GDI_IMAGE_TYPE, HWND_MESSAGE, IMAGE_FLAGS,
        WINDOW_EX_STYLE, WINDOW_STYLE,
    };

    const IMAGE_BITMAP_TYPE: GDI_IMAGE_TYPE = GDI_IMAGE_TYPE(0);
    const LR_CREATEDIBSECTION_FLAG: IMAGE_FLAGS = IMAGE_FLAGS(0x2000);

    /// A duplicated bitmap, deleted unless the clipboard takes it.
    struct OwnedBitmap(usize);

    impl Drop for OwnedBitmap {
        fn drop(&mut self) {
            // SAFETY: the handle is our own copy, still not given away.
            unsafe {
                let _ = DeleteObject(HGDIOBJ(self.0 as *mut _));
            }
        }
    }

    #[derive(Default)]
    pub(crate) struct Contents {
        formats: Vec<(u32, Vec<u8>)>,
        bitmap: Option<OwnedBitmap>,
        /// Something was left out for size.
        over_limit: bool,
    }

    /// Copies the clipboard, which must be open.
    pub(crate) unsafe fn read() -> Contents {
        let mut contents = Contents::default();
        let mut total = 0;
        let mut format = 0u32;
        loop {
            format = EnumClipboardFormats(format);
            if format == 0 {
                break;
            }
            if format == CF_BITMAP.0 as u32 {
                // GDI object, not global memory: duplicate the handle instead.
                if let Ok(handle) = GetClipboardData(format) {
                    if let Ok(copy) =
                        CopyImage(handle, IMAGE_BITMAP_TYPE, 0, 0, LR_CREATEDIBSECTION_FLAG)
                    {
                        contents.bitmap = Some(OwnedBitmap(copy.0 as usize));
                    }
                }
                continue;
            }
            if !super::copyable_format(format) {
                continue;
            }
            let Ok(handle) = GetClipboardData(format) else {
                continue;
            };
            let hg = HGLOBAL(handle.0);
            let size = GlobalSize(hg);
            if size == 0 {
                continue;
            }
            let Some(sum) = super::within_limit(total, size) else {
                contents.over_limit = true;
                continue;
            };
            let ptr = GlobalLock(hg) as *const u8;
            if ptr.is_null() {
                continue;
            }
            total = sum;
            let data = std::slice::from_raw_parts(ptr, size).to_vec();
            let _ = GlobalUnlock(hg);
            contents.formats.push((format, data));
        }
        contents
    }

    /// A block of global memory that holds `data`.
    unsafe fn filled(data: &[u8]) -> Option<HGLOBAL> {
        let block = GlobalAlloc(GMEM_MOVEABLE, data.len()).ok()?;
        let ptr = GlobalLock(block) as *mut u8;
        if ptr.is_null() {
            let _ = GlobalFree(Some(block));
            return None;
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len());
        let _ = GlobalUnlock(block);
        Some(block)
    }

    /// Hands `block` to the clipboard, which must be open and emptied, or frees
    /// it: SetClipboardData takes ownership only on success.
    unsafe fn give(format: u32, block: HGLOBAL) -> bool {
        let given = SetClipboardData(format, Some(HANDLE(block.0))).is_ok();
        if !given {
            let _ = GlobalFree(Some(block));
        }
        given
    }

    /// Writes `contents` to the clipboard, which must be open and emptied.
    /// `false` when some of it is lost.
    #[must_use]
    pub(crate) unsafe fn write(contents: &mut Contents) -> bool {
        let mut complete = true;
        for (format, data) in &contents.formats {
            let set = filled(data).is_some_and(|block| give(*format, block));
            complete &= set;
        }
        if let Some(bitmap) = contents.bitmap.take() {
            let handle = HANDLE(bitmap.0 as *mut _);
            if SetClipboardData(CF_BITMAP.0 as u32, Some(handle)).is_ok() {
                std::mem::forget(bitmap);
            } else {
                complete = false;
            }
        }
        if !complete {
            log::warn!("Not every format of the previous clipboard could be put back");
        }
        complete
    }

    /// Opens the clipboard, waiting out another program that holds it for as
    /// long as `wanted` still says so.
    unsafe fn open_waiting(owner: Option<HWND>, wanted: impl Fn() -> bool) -> bool {
        let since = Instant::now();
        while wanted() {
            if OpenClipboard(owner).is_ok() {
                if wanted() {
                    return true;
                }
                let _ = CloseClipboard();
                return false;
            }
            if !crate::paste_tx::keep_trying(since, Instant::now()) {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }

    /// Tells this transcript from everything else ever copied.
    fn new_token() -> [u8; 16] {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let now = std::time::UNIX_EPOCH
            .elapsed()
            .map_or(0, |since| since.as_nanos() as u64);
        let count = COUNT.fetch_add(1, Ordering::Relaxed) ^ (u64::from(std::process::id()) << 32);
        let mut token = [0; 16];
        token[..8].copy_from_slice(&now.to_le_bytes());
        token[8..].copy_from_slice(&count.to_le_bytes());
        token
    }

    /// For the timed paste, which has no clipboard window of its own: puts
    /// `text` on the clipboard and returns what was there and the clipboard's
    /// count for the text. `None`, with nothing changed, when what is there
    /// can't all be held, or when `known` is given and is no longer its count.
    pub(super) fn replace(
        text: &str,
        known: Option<i64>,
    ) -> Result<Option<(Contents, i64)>, String> {
        let text = text
            .encode_utf16()
            .chain(std::iter::once(0))
            .flat_map(u16::to_le_bytes)
            .collect();
        let token = new_token();
        // SAFETY: the window lives until its count is read, and the clipboard
        // is closed again before that.
        unsafe {
            let marker = RegisterClipboardFormatW(w!("GhostwriterTranscript"));
            let window = message_window()?;
            let swapped = swap(window, text, (marker, &token), known);
            let count = owned_count(window);
            let _ = DestroyWindow(window);
            let Some(saved) = swapped? else {
                return Ok(None);
            };
            let mark = match count {
                Some(count) if GetClipboardSequenceNumber() == count => Some(count),
                // Taking the owner away may count as a change of its own, and
                // so does another program's copy. Only the token tells which.
                _ => transcript_count(marker, &token),
            };
            // Without a count nothing is pasted and that other copy stays.
            Ok(Some((saved, mark.map_or(i64::MIN, i64::from))))
        }
    }

    /// The part of [`replace`] with the clipboard open: closed again on every
    /// way out, and never left empty.
    unsafe fn swap(
        window: HWND,
        text: Vec<u8>,
        (marker, token): (u32, &[u8]),
        known: Option<i64>,
    ) -> Result<Option<Contents>, String> {
        const CF_UNICODETEXT: u32 = 13;
        // Filled before the clipboard is emptied, so little can fail after.
        let block = filled(&text).ok_or("No memory for the clipboard")?;
        if !open_waiting(Some(window), || true) {
            let _ = GlobalFree(Some(block));
            return Err("Another program holds the clipboard".to_string());
        }
        let same = known.is_none_or(|known| i64::from(GetClipboardSequenceNumber()) == known);
        let mut saved = read();
        if !same || (known.is_none() && saved.over_limit) {
            let _ = CloseClipboard();
            let _ = GlobalFree(Some(block));
            return Ok(None);
        }
        let result = if EmptyClipboard().is_err() {
            let _ = GlobalFree(Some(block));
            Err("The clipboard could not be emptied".to_string())
        } else if give(CF_UNICODETEXT, block) {
            if marker != 0 {
                if let Some(block) = filled(token) {
                    give(marker, block);
                }
            }
            Ok(Some(saved))
        } else {
            let _ = write(&mut saved);
            Err("Failed to write to clipboard".to_string())
        };
        let _ = CloseClipboard();
        result
    }

    /// The clipboard's count, if it still holds the transcript with `token`.
    unsafe fn transcript_count(marker: u32, token: &[u8]) -> Option<u32> {
        if marker == 0 || !open_waiting(None, || true) {
            return None;
        }
        let ours = GetClipboardData(marker).is_ok_and(|handle| holds(HGLOBAL(handle.0), token));
        let count = GetClipboardSequenceNumber();
        let _ = CloseClipboard();
        ours.then_some(count)
    }

    unsafe fn holds(block: HGLOBAL, bytes: &[u8]) -> bool {
        if GlobalSize(block) < bytes.len() {
            return false;
        }
        let ptr = GlobalLock(block) as *const u8;
        if ptr.is_null() {
            return false;
        }
        let same = std::slice::from_raw_parts(ptr, bytes.len()) == bytes;
        let _ = GlobalUnlock(block);
        same
    }

    /// The clipboard's count while `window` is still its owner.
    unsafe fn owned_count(window: HWND) -> Option<u32> {
        loop {
            let count = GetClipboardSequenceNumber();
            if !GetClipboardOwner().is_ok_and(|owner| owner == window) {
                return None;
            }
            if GetClipboardSequenceNumber() == count {
                return Some(count);
            }
        }
    }

    /// Setting data needs an owner window.
    unsafe fn message_window() -> Result<HWND, String> {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            w!("GhostwriterClipboard"),
            WINDOW_STYLE::default(),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        )
        .map_err(|e| format!("No window to own the clipboard: {e}"))
    }

    /// `false` when it could not all be put back while the clipboard was still
    /// `unchanged`: a newer copy is meant to stay.
    pub(super) fn restore_unowned(contents: &mut Contents, unchanged: impl Fn() -> bool) -> bool {
        // SAFETY: the window lives until the clipboard is closed, and real
        // handles outlive it.
        unsafe {
            let Ok(window) = message_window() else {
                log::warn!("Could not put the previous clipboard back");
                return false;
            };
            let restored = if open_waiting(Some(window), &unchanged) {
                let restored = EmptyClipboard().is_ok() && write(contents);
                let _ = CloseClipboard();
                restored
            } else {
                !unchanged()
            };
            if !restored {
                log::warn!("Could not put the previous clipboard back");
            }
            let _ = DestroyWindow(window);
            restored
        }
    }
}

#[cfg(target_os = "linux")]
pub(crate) mod linux {
    use std::path::PathBuf;
    use std::time::Duration;

    use tauri::image::Image;

    use super::Snapshot;
    use crate::primary_selection::{read_bounded, wayland_plain_text, with_arboard, READ_TIMEOUT};

    /// An image is decoded whole before it is returned.
    const IMAGE_TIMEOUT: Duration = Duration::from_secs(2);

    /// What plain text or an image alone would lose.
    #[derive(PartialEq)]
    pub(crate) enum Rich {
        Files(Vec<PathBuf>),
        Html { html: String, text: Option<String> },
    }

    /// `None` when plain `text`, or an image without any, is all there is.
    pub(super) fn read(text: Option<&str>) -> Option<Snapshot> {
        if let Some(Ok(files)) = read_bounded(READ_TIMEOUT, |c| c.get().file_list()) {
            if !files.is_empty() {
                let files = files.into_iter().map(super::without_line_end).collect();
                return Some(Snapshot::Rich(Rich::Files(files)));
            }
        }
        let html = read_bounded(READ_TIMEOUT, |c| c.get().html())?.ok()?;
        // Wayland gives the markup as the text where it is offered first.
        let wayland = !crate::primary_selection::arboard_uses_x11();
        let text = match text {
            Some(text) if wayland && super::is_markup(text, &html) => wayland_plain_text(),
            other => other.map(str::to_string),
        };
        // Without text, an image is worth more than the markup around it.
        if text.is_none() {
            if let Some(image) = image() {
                return Some(Snapshot::Image(image));
            }
        }
        Some(Snapshot::Rich(Rich::Html { html, text }))
    }

    pub(super) fn image() -> Option<Image<'static>> {
        let image = read_bounded(IMAGE_TIMEOUT, |c| c.get_image())?.ok()?;
        let (width, height) = (image.width as u32, image.height as u32);
        Some(Image::new_owned(image.bytes.into_owned(), width, height))
    }

    pub(super) fn write(rich: &Rich) -> bool {
        let result = match rich {
            Rich::Files(files) => with_arboard(|c| c.set().file_list(files)),
            Rich::Html { html, text } => {
                with_arboard(|c| c.set().html(html.as_str(), text.as_deref()))
            }
        };
        super::put_back(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup_given_as_text_is_not_text() {
        let html = "<img src=\"photo.png\">\n";
        assert!(is_markup("<img src=\"photo.png\">", html));
        assert!(!is_markup("photo", html));
        assert!(!is_markup("plain words", "plain words"));
        assert!(is_markup("salt &amp; sand", "salt &amp; sand"));
    }

    #[test]
    fn something_copied_during_the_read_is_what_is_kept() {
        let (clipboard, reads) = (std::cell::Cell::new(1), std::cell::Cell::new(0));
        let kept = settled(
            || clipboard.get(),
            || {
                let held = clipboard.get();
                reads.set(reads.get() + 1);
                // Copied while the first read was still going.
                clipboard.set(2);
                held
            },
        );
        assert_eq!((kept, reads.get()), (2, 2));
    }

    #[test]
    fn an_image_copied_over_another_one_is_what_is_kept() {
        let reads = std::cell::Cell::new(0);
        let take = || {
            reads.set(reads.get() + 1);
            // The first read began before the second image was copied.
            if reads.get() == 1 {
                "first"
            } else {
                "second"
            }
        };
        let kept = reread(take(), |_| true, |a, b| a == b, take);
        assert_eq!((kept, reads.get()), ("second", 3));
        let image = |shade| tauri::image::Image::new_owned(vec![shade; 4], 1, 1);
        assert!(same_image(&image(1), &image(1)) && !same_image(&image(1), &image(2)));
        // Text is told apart by itself.
        reads.set(0);
        assert_eq!(reread(take(), |_| false, |a, b| a == b, take), "first");
        assert_eq!(reads.get(), 1);
    }

    #[test]
    fn a_copied_file_keeps_its_name_without_the_line_end() {
        for (listed, file) in [("/a/one.txt\r", "/a/one.txt"), ("/a/two.txt", "/a/two.txt")] {
            assert_eq!(without_line_end(listed.into()), std::path::Path::new(file));
        }
    }

    #[test]
    fn the_size_limit_is_on_the_total() {
        assert_eq!(
            within_limit(0, MAX_SNAPSHOT_BYTES),
            Some(MAX_SNAPSHOT_BYTES)
        );
        assert_eq!(within_limit(1, MAX_SNAPSHOT_BYTES), None);
        assert_eq!(within_limit(1, usize::MAX), None);
    }

    #[test]
    fn handles_that_are_not_memory_are_left_out() {
        for format in [1, 8, 13, 15, 17, 0xC001] {
            assert!(copyable_format(format), "{format}");
        }
        for format in [2, 3, 9, 14, 0x80, 0x83, 0x8E, 0x200, 0x2FF, 0x300, 0x3FF] {
            assert!(!copyable_format(format), "{format}");
        }
    }
}
