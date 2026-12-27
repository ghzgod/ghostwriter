//! The Linux PRIMARY selection (the text last highlighted, pasted with
//! middle-click). Shift+Insert reads it instead of the clipboard in many
//! terminals (kitty, Ghostty, Alacritty, foot, xterm, VTE/GNOME Terminal),
//! while GUI apps read the clipboard. Writing the transcript to both lets one
//! Shift+Insert paste it everywhere.
//!
//! Wayland uses wl-clipboard when it is installed (the same tool Ghostwriter uses for
//! the clipboard there); everything else goes through arboard.

//!
//! The child-process helpers also build for tests on other Unix systems, where
//! a stand-in program takes the place of wl-clipboard.

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use log::warn;
use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[cfg(target_os = "linux")]
use crate::utils::is_wayland;
#[cfg(target_os = "linux")]
use arboard::{ClearExtLinux, Clipboard, GetExtLinux, LinuxClipboardKind, SetExtLinux};
#[cfg(target_os = "linux")]
use std::sync::Mutex;

/// A frozen selection owner must not hang the paste: wl-paste waits for it.
pub(crate) const READ_TIMEOUT: Duration = Duration::from_millis(500);

/// The most selection text worth holding on to for a restore.
#[cfg(target_os = "linux")]
const READ_CAP: usize = 16 * 1024 * 1024;

/// What a selection held.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PrimaryRead {
    Empty,
    Saved(String),
    /// Unreadable, not text, too large or too slow: nothing to put back, and no
    /// grounds to clear it either.
    Unavailable,
}

/// Whether nothing is selected. Only the compositor's own answer proves it:
/// a selection in a format nobody asked for is not empty.
#[cfg(target_os = "linux")]
fn wayland_primary_is_empty() -> bool {
    use wl_clipboard_rs::paste::{get_mime_types, ClipboardType, Error, Seat};
    matches!(
        get_mime_types(ClipboardType::Primary, Seat::Unspecified),
        Err(Error::ClipboardEmpty)
    )
}

/// Whether arboard reads through X11. It makes the same choice: Wayland only
/// where the compositor lets a program without a window reach the clipboard.
#[cfg(target_os = "linux")]
pub(crate) fn arboard_uses_x11() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_none()
        || wl_clipboard_rs::utils::is_primary_selection_supported().is_err()
}

/// What to do with PRIMARY once the paste is over.
#[derive(Debug, PartialEq, Eq)]
enum Restore<'a> {
    Leave,
    Clear,
    Write(&'a str),
    /// What it holds now can't be read, so it is left alone, perhaps with the
    /// transcript on it.
    Unknown,
}

/// Only while PRIMARY still holds `ours`: anything else is newer than the paste.
fn restore_action<'a>(saved: &'a PrimaryRead, current: &PrimaryRead, ours: &str) -> Restore<'a> {
    if *current == PrimaryRead::Unavailable && *saved != PrimaryRead::Unavailable {
        return Restore::Unknown;
    }
    if !matches!(current, PrimaryRead::Saved(text) if text == ours) {
        return Restore::Leave;
    }
    match saved {
        PrimaryRead::Empty => Restore::Clear,
        PrimaryRead::Saved(text) => Restore::Write(text),
        PrimaryRead::Unavailable => Restore::Leave,
    }
}

fn reap(mut child: Child) -> PrimaryRead {
    let _ = child.kill();
    let _ = child.wait();
    PrimaryRead::Unavailable
}

/// Runs `command` and takes its stdout as a selection, bounded in time and
/// size. Stdout is drained while waiting: a full pipe would otherwise stall
/// the child until the time limit.
pub(crate) fn read_child(mut command: Command, timeout: Duration, cap: usize) -> PrimaryRead {
    let spawned = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(e) => {
            warn!("Failed to run a selection helper: {e}");
            return PrimaryRead::Unavailable;
        }
    };
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        return reap(child);
    };
    let deadline = Instant::now() + timeout;
    // A diagnostic can fill its own pipe before stdout closes. Never wait
    // past the deadline for a descendant that inherited the descriptor.
    let (errors, diagnostic) = mpsc::channel();
    std::thread::spawn(move || {
        let mut message = String::new();
        let _ = stderr.take(4096).read_to_string(&mut message);
        let _ = errors.send(message);
    });
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut out = Vec::new();
        let read = stdout.take(cap as u64 + 1).read_to_end(&mut out);
        let _ = tx.send(read.map(|_| out));
    });
    let out = match rx.recv_timeout(timeout) {
        Ok(Ok(out)) if out.len() <= cap => out,
        _ => {
            warn!("A selection helper was too slow or sent too much");
            return reap(child);
        }
    };
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            _ => return reap(child),
        }
    };
    if !status.success() {
        // wl-paste exits non-zero both for no selection and for real failures.
        let message = diagnostic
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap_or_default();
        return if message.contains("Nothing is copied") || message.contains("No selection") {
            PrimaryRead::Empty
        } else {
            PrimaryRead::Unavailable
        };
    }
    match String::from_utf8(out) {
        Ok(text) if text.is_empty() => PrimaryRead::Empty,
        Ok(text) => PrimaryRead::Saved(text),
        Err(_) => PrimaryRead::Unavailable,
    }
}

/// Runs `command` with `text` on its standard input, so a transcript never
/// shows up in the process list or hits the argument size limit.
pub(crate) fn feed_child(mut command: Command, text: &str) -> Result<(), String> {
    // Stdio::null: wl-copy forks a server that would keep piped fds open.
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Failed to start the clipboard helper: {e}"))?;
    // A hung helper can block both write_all (large transcript) and wait
    // (small transcript). Use a single deadline for both operations.
    let deadline = Instant::now() + READ_TIMEOUT;
    let (tx, rx) = mpsc::channel();
    let stdin = child.stdin.take();
    let bytes = text.as_bytes().to_vec();
    std::thread::spawn(move || {
        let result = match stdin {
            Some(mut pipe) => pipe.write_all(&bytes),
            None => Err(std::io::ErrorKind::BrokenPipe.into()),
        };
        let _ = tx.send(result);
    });
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                reap(child);
                return Err("Clipboard helper did not finish".into());
            }
        }
    };
    rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .map_err(|_| "Clipboard write timed out".to_string())?
        .map_err(|e| format!("Failed to write to the clipboard helper: {e}"))?;
    if !status.success() {
        return Err(format!("The clipboard helper failed ({status})"));
    }
    Ok(())
}

/// arboard serves X11 selections from a background context that lives as
/// long as a `Clipboard` does, so keep one for the life of the process.
#[cfg(target_os = "linux")]
static ARBOARD: Mutex<Option<Clipboard>> = Mutex::new(None);

#[cfg(target_os = "linux")]
pub(crate) fn with_arboard<T>(
    f: impl FnOnce(&mut Clipboard) -> Result<T, arboard::Error>,
) -> Result<T, String> {
    let mut guard = ARBOARD.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_none() {
        *guard = Some(Clipboard::new().map_err(|e| format!("Failed to open clipboard: {e}"))?);
    }
    f(guard.as_mut().expect("initialized above")).map_err(|e| e.to_string())
}

/// Runs `work` on a thread of its own and waits for it no longer than `limit`.
fn bounded<T: Send + 'static>(
    limit: Duration,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(work());
    });
    rx.recv_timeout(limit).ok()
}

/// Reads through a clipboard of its own, so a program that offers something and
/// never sends it holds up neither this paste nor a later one.
#[cfg(target_os = "linux")]
pub(crate) fn read_bounded<T: Send + 'static>(
    limit: Duration,
    read: impl FnOnce(&mut Clipboard) -> Result<T, arboard::Error> + Send + 'static,
) -> Option<Result<T, arboard::Error>> {
    let done = bounded(limit, move || {
        Clipboard::new().and_then(|mut clipboard| read(&mut clipboard))
    });
    if done.is_none() {
        warn!("Another program was too slow to hand over what it copied");
    }
    done
}

#[cfg(target_os = "linux")]
fn use_wl_clipboard() -> bool {
    is_wayland() && which("wl-copy") && which("wl-paste")
}

#[cfg(target_os = "linux")]
pub(crate) fn which(tool: &str) -> bool {
    Command::new("which")
        .arg(tool)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

#[cfg(target_os = "linux")]
fn x11_primary_is_empty() -> bool {
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt};

    let Ok((conn, _)) = x11rb::connect(None) else {
        return false;
    };
    let Ok(request) = conn.get_selection_owner(AtomEnum::PRIMARY.into()) else {
        return false;
    };
    request
        .reply()
        .is_ok_and(|reply| reply.owner == x11rb::NONE)
}

/// Asked where arboard read from: the other one can't tell.
#[cfg(target_os = "linux")]
fn primary_is_empty() -> bool {
    if arboard_uses_x11() {
        x11_primary_is_empty()
    } else {
        wayland_primary_is_empty()
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn read() -> PrimaryRead {
    if use_wl_clipboard() {
        let mut command = Command::new("wl-paste");
        command.args(["--primary", "--no-newline", "--type", "text"]);
        return read_child(command, READ_TIMEOUT, READ_CAP);
    }
    let read = read_bounded(READ_TIMEOUT, |c| {
        c.get().clipboard(LinuxClipboardKind::Primary).text()
    });
    match read {
        Some(Ok(text)) if text.is_empty() => PrimaryRead::Empty,
        Some(Ok(text)) if text.len() > READ_CAP => PrimaryRead::Unavailable,
        Some(Ok(text)) => PrimaryRead::Saved(text),
        // arboard returns this error for both an empty selection and an
        // unsupported non-text selection. Only a missing owner proves empty.
        Some(Err(arboard::Error::ContentNotAvailable)) if primary_is_empty() => PrimaryRead::Empty,
        Some(Err(_)) | None => PrimaryRead::Unavailable,
    }
}

/// The clipboard's text. `Empty` also when it holds something that is not text.
#[cfg(target_os = "linux")]
pub(crate) fn clipboard_text() -> PrimaryRead {
    match read_bounded(READ_TIMEOUT, |c| c.get().text()) {
        Some(Ok(text)) if !text.is_empty() => PrimaryRead::Saved(text),
        Some(Ok(_)) | Some(Err(arboard::Error::ContentNotAvailable)) => PrimaryRead::Empty,
        Some(Err(_)) | None => PrimaryRead::Unavailable,
    }
}

/// The clipboard's plain text, asked for as that. arboard takes the first kind
/// of text that is offered, which can be the markup.
#[cfg(target_os = "linux")]
pub(crate) fn wayland_plain_text() -> Option<String> {
    use wl_clipboard_rs::paste::{get_contents, ClipboardType, MimeType, Seat};
    let plain = MimeType::Specific("text/plain");
    bounded(READ_TIMEOUT, move || {
        let (pipe, _) = get_contents(ClipboardType::Regular, Seat::Unspecified, plain).ok()?;
        let mut text = String::new();
        pipe.take(READ_CAP as u64 + 1)
            .read_to_string(&mut text)
            .ok()?;
        (!text.is_empty() && text.len() <= READ_CAP).then_some(text)
    })?
}

/// Puts `text` on PRIMARY.
#[cfg(target_os = "linux")]
pub(crate) fn write(text: &str) -> Result<(), String> {
    if use_wl_clipboard() {
        let mut command = Command::new("wl-copy");
        command.arg("--primary");
        return feed_child(command, text).map_err(|e| {
            format!("wl-copy --primary failed (does the compositor support the primary selection?): {e}")
        });
    }
    with_arboard(|c| c.set().clipboard(LinuxClipboardKind::Primary).text(text))
}

/// Puts back what [`read`] saved, if PRIMARY still holds `ours`. `false` when
/// that failed.
#[cfg(target_os = "linux")]
#[must_use]
pub(crate) fn restore(saved: PrimaryRead, ours: &str) -> bool {
    let mut current = read();
    if current == PrimaryRead::Unavailable {
        current = read();
    }
    let result = match restore_action(&saved, &current, ours) {
        Restore::Leave => return true,
        Restore::Unknown => Err("it could not be read".to_string()),
        Restore::Clear => clear(),
        Restore::Write(text) => write(text),
    };
    if let Err(e) = &result {
        warn!("Failed to restore the primary selection: {e}");
    }
    result.is_ok()
}

#[cfg(target_os = "linux")]
fn clear() -> Result<(), String> {
    if use_wl_clipboard() {
        let mut command = Command::new("wl-copy");
        command.args(["--primary", "--clear"]);
        return feed_child(command, "");
    }
    with_arboard(|c| c.clear_with().clipboard(LinuxClipboardKind::Primary))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn sh(script: &str) -> Command {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        command
    }

    fn read_sh(script: &str, cap: usize) -> PrimaryRead {
        read_child(sh(script), Duration::from_secs(5), cap)
    }

    #[test]
    fn empty_and_unicode_selections_are_told_apart() {
        assert_eq!(read_sh("true", 64), PrimaryRead::Empty);
        assert_eq!(
            read_sh("echo 'Nothing is copied' >&2; exit 1", 64),
            PrimaryRead::Empty
        );
        assert_eq!(
            read_sh("echo 'compositor gone' >&2; exit 1", 64),
            PrimaryRead::Unavailable
        );
        assert_eq!(
            read_sh("printf 'žluťoučký 東京'", 64),
            PrimaryRead::Saved("žluťoučký 東京".to_string())
        );
    }

    #[test]
    fn a_selection_larger_than_the_pipe_is_read_whole() {
        let size = 4 * 1024 * 1024;
        let script = format!("head -c {size} /dev/zero | tr '\\0' a");
        assert_eq!(
            read_sh(&script, 16 * 1024 * 1024),
            PrimaryRead::Saved("a".repeat(size))
        );
    }

    #[test]
    fn over_the_cap_is_unavailable() {
        assert_eq!(
            read_sh("exec cat /dev/zero", 1024),
            PrimaryRead::Unavailable
        );
    }

    #[test]
    fn a_stalled_producer_is_given_up_on() {
        let started = Instant::now();
        let read = read_child(sh("exec sleep 30"), Duration::from_millis(200), 64);
        assert_eq!(read, PrimaryRead::Unavailable);
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_read_that_never_ends_is_given_up_on() {
        let started = Instant::now();
        let (hold, never) = mpsc::channel::<()>();
        let stuck = bounded(Duration::from_millis(50), move || never.recv().is_ok());
        assert_eq!(stuck, None);
        assert!(started.elapsed() < Duration::from_secs(5));
        drop(hold);
        assert_eq!(bounded(Duration::from_secs(5), || 7), Some(7));
    }

    #[test]
    fn a_stalled_clipboard_writer_cannot_block_a_paste() {
        let started = Instant::now();
        assert!(feed_child(sh("exec sleep 30"), &"x".repeat(4 * 1024 * 1024)).is_err());
        assert!(feed_child(sh("exec sleep 30"), "").is_err());
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn text_reaches_the_helper_on_stdin() {
        let text = "a".repeat(1024 * 1024);
        let check = format!("test \"$(wc -c | tr -d ' ')\" = {}", text.len());
        assert_eq!(feed_child(sh(&check), &text), Ok(()));
        assert!(feed_child(sh("cat >/dev/null; exit 1"), "x").is_err());
    }

    #[test]
    fn only_our_own_text_is_replaced() {
        let ours = PrimaryRead::Saved("ours".to_string());
        let theirs = PrimaryRead::Saved("newer".to_string());
        let saved = PrimaryRead::Saved("before".to_string());
        assert_eq!(
            restore_action(&saved, &ours, "ours"),
            Restore::Write("before")
        );
        assert_eq!(
            restore_action(&PrimaryRead::Empty, &ours, "ours"),
            Restore::Clear
        );
        assert_eq!(
            restore_action(&PrimaryRead::Unavailable, &ours, "ours"),
            Restore::Leave
        );
        for current in [theirs, PrimaryRead::Empty] {
            assert_eq!(restore_action(&saved, &current, "ours"), Restore::Leave);
        }
        assert_eq!(
            restore_action(&saved, &PrimaryRead::Unavailable, "ours"),
            Restore::Unknown
        );
    }
}
