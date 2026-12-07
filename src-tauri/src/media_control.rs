//! Pause and resume the system's now-playing media around a recording.
//!
//! `pause_if_playing` only pauses something that is actually playing and says
//! so, so `resume` is only ever called for a pause we made. Every failure
//! (missing API, no player, timeout) reads as "nothing was playing": the
//! recording is never affected.

/// True when a `playerctl status` output means a player is playing.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn is_playing_status(output: &str) -> bool {
    output.trim().eq_ignore_ascii_case("playing")
}

/// Pauses the current media if it is playing. Returns true when it did.
pub fn pause_if_playing() -> bool {
    imp::pause_if_playing()
}

/// Resumes media that `pause_if_playing` paused. Always plays, never toggles.
pub fn resume() {
    imp::resume()
}

#[cfg(target_os = "macos")]
mod imp {
    use block2::RcBlock;
    use log::debug;
    use std::ffi::{c_void, CString};
    use std::sync::{mpsc, OnceLock};
    use std::time::Duration;

    const MEDIA_REMOTE: &str =
        "/System/Library/PrivateFrameworks/MediaRemote.framework/MediaRemote";
    const K_MR_PLAY: u32 = 0;
    const K_MR_PAUSE: u32 = 1;
    const REPLY_TIMEOUT: Duration = Duration::from_millis(300);

    type IsPlayingFn = unsafe extern "C" fn(*mut c_void, &block2::Block<dyn Fn(u8)>);
    type SendCommandFn = unsafe extern "C" fn(u32, *const c_void) -> u8;
    type GlobalQueueFn = unsafe extern "C" fn(isize, usize) -> *mut c_void;

    struct Api {
        is_playing: IsPlayingFn,
        send_command: SendCommandFn,
        /// A global dispatch queue as an address. Global queues are immortal
        /// and thread-safe, so sharing the address across threads is sound.
        queue: usize,
    }

    fn api() -> Option<&'static Api> {
        static API: OnceLock<Option<Api>> = OnceLock::new();
        API.get_or_init(load).as_ref()
    }

    fn load() -> Option<Api> {
        let path = CString::new(MEDIA_REMOTE).ok()?;
        // SAFETY: `path` is a valid NUL-terminated string. dlopen has no other
        // preconditions; a null return means the framework is unavailable.
        let handle = unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_LAZY) };
        if handle.is_null() {
            debug!("MediaRemote framework not available");
            return None;
        }
        let sym = |h: *mut c_void, name: &str| -> Option<*mut c_void> {
            let name = CString::new(name).ok()?;
            // SAFETY: `h` is a live handle or RTLD_DEFAULT and `name` is a
            // valid NUL-terminated string. Null means the symbol is missing.
            let p = unsafe { libc::dlsym(h, name.as_ptr()) };
            (!p.is_null()).then_some(p)
        };
        let is_playing = sym(handle, "MRMediaRemoteGetNowPlayingApplicationIsPlaying")?;
        let send_command = sym(handle, "MRMediaRemoteSendCommand")?;
        let global_queue = sym(libc::RTLD_DEFAULT, "dispatch_get_global_queue")?;
        // SAFETY: each symbol was resolved by name and its Rust signature
        // matches the C declaration (MediaRemote.h and <dispatch/queue.h>):
        // dispatch_queue_t + block taking Boolean; (u32, CFDictionaryRef) ->
        // Boolean; (intptr_t, uintptr_t) -> dispatch_queue_t. Function and data
        // pointers have the same size on every supported target.
        let (is_playing, send_command, global_queue) = unsafe {
            (
                std::mem::transmute::<*mut c_void, IsPlayingFn>(is_playing),
                std::mem::transmute::<*mut c_void, SendCommandFn>(send_command),
                std::mem::transmute::<*mut c_void, GlobalQueueFn>(global_queue),
            )
        };
        // SAFETY: identifier 0 is DISPATCH_QUEUE_PRIORITY_DEFAULT and flags
        // must be 0. A global queue (never the main queue, which would
        // deadlock while the caller waits) is returned, or null on failure.
        let queue = unsafe { global_queue(0, 0) };
        if queue.is_null() {
            return None;
        }
        Some(Api {
            is_playing,
            send_command,
            queue: queue as usize,
        })
    }

    fn send(api: &Api, command: u32) -> bool {
        // SAFETY: the function pointer was resolved with a matching signature;
        // a null options dictionary is accepted by MRMediaRemoteSendCommand.
        unsafe { (api.send_command)(command, std::ptr::null()) != 0 }
    }

    fn is_playing(api: &Api) -> bool {
        let (tx, rx) = mpsc::channel::<bool>();
        let block = RcBlock::new(move |playing: u8| {
            // The receiver is gone after a timeout; that is fine.
            let _ = tx.send(playing != 0);
        });
        // SAFETY: the function pointer was resolved with a matching signature.
        // `queue` is a global queue and `block` is copied by the callee, so it
        // outlives this call even if the reply arrives after our timeout.
        unsafe { (api.is_playing)(api.queue as *mut c_void, &block) };
        rx.recv_timeout(REPLY_TIMEOUT).unwrap_or(false)
    }

    pub fn pause_if_playing() -> bool {
        let Some(api) = api() else { return false };
        if !is_playing(api) {
            return false;
        }
        send(api, K_MR_PAUSE)
    }

    pub fn resume() {
        if let Some(api) = api() {
            send(api, K_MR_PLAY);
        }
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use std::process::Command;

    fn playerctl(args: &[&str]) -> Option<String> {
        let out = Command::new("playerctl").args(args).output().ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }

    pub fn pause_if_playing() -> bool {
        match playerctl(&["status"]) {
            Some(status) if super::is_playing_status(&status) => playerctl(&["pause"]).is_some(),
            _ => false,
        }
    }

    pub fn resume() {
        let _ = playerctl(&["play"]);
    }
}

#[cfg(target_os = "windows")]
mod imp {
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session,
        GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
    };
    use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

    fn current_session() -> windows::core::Result<Session> {
        // The caller runs on a plain worker thread. Joining the multithreaded
        // apartment lets the async calls below complete; an error just means
        // the thread already has an apartment, which is fine.
        // SAFETY: RoInitialize has no preconditions beyond being called on the
        // thread it initializes.
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
        Manager::RequestAsync()?.join()?.GetCurrentSession()
    }

    pub fn pause_if_playing() -> bool {
        let run = || -> windows::core::Result<bool> {
            let session = current_session()?;
            if session.GetPlaybackInfo()?.PlaybackStatus()? != Status::Playing {
                return Ok(false);
            }
            session.TryPauseAsync()?.join()
        };
        run().unwrap_or(false)
    }

    pub fn resume() {
        let run = || -> windows::core::Result<bool> { current_session()?.TryPlayAsync()?.join() };
        let _ = run();
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
mod imp {
    pub fn pause_if_playing() -> bool {
        false
    }

    pub fn resume() {}
}

#[cfg(test)]
mod tests {
    use super::is_playing_status;

    #[test]
    fn only_playing_counts() {
        assert!(is_playing_status("Playing\n"));
        assert!(is_playing_status(" playing "));
        assert!(!is_playing_status("Paused\n"));
        assert!(!is_playing_status("Stopped"));
        assert!(!is_playing_status(""));
    }
}
