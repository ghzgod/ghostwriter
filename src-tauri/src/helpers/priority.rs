//! Scheduling priority for dictation work, applied per platform in one place.
//!
//! Nothing here runs or holds anything while Ghostwriter is idle: thread and
//! process classes are set once, and the macOS activity exists only between
//! the start of a dictation and the end of its paste.

use std::sync::Mutex;

/// Raises the calling thread to the highest class a normal user may use.
/// Call once at the start of a thread that does dictation work.
///
/// macOS: `QOS_CLASS_USER_INTERACTIVE`. Threads this thread creates afterwards
/// (such as GGML's pool) start with the creator's class on Darwin. Other
/// platforms: nothing (Linux gives a normal user no way to raise priority;
/// Windows is handled per process by [`raise_process`]).
pub fn raise_current_thread() {
    #[cfg(target_os = "macos")]
    {
        // SAFETY: plain pthread call on the current thread.
        let rc = unsafe {
            libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE, 0)
        };
        if rc != 0 {
            log::debug!("priority: could not set user-interactive QoS (error {rc})");
        }
    }
}

/// The calling thread's QoS class by name, for the log.
#[cfg(target_os = "macos")]
pub fn current_qos_name() -> &'static str {
    extern "C" {
        fn qos_class_self() -> u32;
    }
    // SAFETY: reads the calling thread's class; no arguments.
    match unsafe { qos_class_self() } {
        0x21 => "user-interactive",
        0x19 => "user-initiated",
        0x15 => "default",
        0x11 => "utility",
        0x09 => "background",
        0x00 => "unspecified",
        _ => "other",
    }
}

/// Not reported off macOS.
#[cfg(not(target_os = "macos"))]
pub fn current_qos_name() -> &'static str {
    "n/a"
}

/// Puts the thread that is about to decode at full priority and says, once per
/// process, which class it really runs in. Cheap enough to call before every
/// decode, which keeps a class lost anywhere along the way from sticking.
pub fn prepare_decode_thread() {
    static LOGGED: std::sync::Once = std::sync::Once::new();
    raise_current_thread();
    LOGGED.call_once(|| {
        log::info!("priority: decode thread qos={}", current_qos_name());
    });
}

/// Held while the current thread does work that only feeds the screen (the
/// live preview's repeat decodes): it runs on the efficiency cores. Dropping
/// it puts the thread back to full priority, so the final decode that follows
/// is not slowed.
///
/// macOS: `QOS_CLASS_UTILITY`, then `QOS_CLASS_USER_INTERACTIVE` again.
/// Windows: EcoQoS (`ThreadPowerThrottling`, execution speed) on, then off.
/// Linux: nothing.
#[must_use = "the thread returns to full priority when this is dropped"]
pub struct LowPriority(());

/// Lowers the calling thread until the returned guard is dropped.
pub fn lower_current_thread() -> LowPriority {
    #[cfg(target_os = "macos")]
    {
        // SAFETY: plain pthread call on the current thread.
        let rc =
            unsafe { libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0) };
        if rc != 0 {
            log::debug!("priority: could not set utility QoS (error {rc})");
        }
    }
    #[cfg(windows)]
    set_eco_qos(true);
    LowPriority(())
}

impl Drop for LowPriority {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        {
            // SAFETY: plain pthread call on the current thread.
            let rc = unsafe {
                libc::pthread_set_qos_class_self_np(
                    libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE,
                    0,
                )
            };
            if rc != 0 {
                log::debug!("priority: could not restore user-interactive QoS (error {rc})");
            }
        }
        #[cfg(windows)]
        set_eco_qos(false);
    }
}

/// Turns EcoQoS (execution speed throttling) on or off for the calling
/// thread. Off is an explicit "never throttle", not the system default.
#[cfg(windows)]
fn set_eco_qos(on: bool) {
    #[repr(C)]
    struct ThreadPowerThrottlingState {
        version: u32,
        control_mask: u32,
        state_mask: u32,
    }
    /// `THREAD_POWER_THROTTLING_CURRENT_VERSION`.
    const VERSION: u32 = 1;
    /// `THREAD_POWER_THROTTLING_EXECUTION_SPEED`.
    const EXECUTION_SPEED: u32 = 1;
    /// `ThreadPowerThrottling` in `THREAD_INFORMATION_CLASS`.
    const THREAD_POWER_THROTTLING: i32 = 3;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThread() -> isize;
        fn SetThreadInformation(
            thread: isize,
            class: i32,
            information: *const core::ffi::c_void,
            size: u32,
        ) -> i32;
    }
    let state = ThreadPowerThrottlingState {
        version: VERSION,
        control_mask: EXECUTION_SPEED,
        state_mask: if on { EXECUTION_SPEED } else { 0 },
    };
    // SAFETY: the pseudo handle of the current thread is always valid and
    // `state` is the structure the class expects, with its size.
    let ok = unsafe {
        SetThreadInformation(
            GetCurrentThread(),
            THREAD_POWER_THROTTLING,
            &state as *const ThreadPowerThrottlingState as *const core::ffi::c_void,
            core::mem::size_of::<ThreadPowerThrottlingState>() as u32,
        )
    };
    if ok == 0 {
        log::debug!("priority: could not set EcoQoS to {on}");
    }
}

/// Raises the whole process, once at startup. Logs what was applied.
pub fn raise_process() {
    log::info!("priority: {}", apply_process());
}

/// Same as [`raise_process`] for the engine child, at debug level.
pub fn raise_worker_process() {
    log::debug!("priority: {}", apply_process());
}

#[cfg(windows)]
fn apply_process() -> &'static str {
    use windows::Win32::System::Threading::{
        GetCurrentProcess, SetPriorityClass, ABOVE_NORMAL_PRIORITY_CLASS,
    };
    // Above normal only: HIGH and REALTIME can starve the system.
    // SAFETY: the pseudo handle of the current process is always valid.
    match unsafe { SetPriorityClass(GetCurrentProcess(), ABOVE_NORMAL_PRIORITY_CLASS) } {
        Ok(()) => "process above normal",
        Err(_) => "process priority unchanged (SetPriorityClass failed)",
    }
}

#[cfg(target_os = "macos")]
fn apply_process() -> &'static str {
    "dictation threads user-interactive"
}

#[cfg(not(any(windows, target_os = "macos")))]
fn apply_process() -> &'static str {
    // Linux: a normal user can't raise priority (nice < 0 and real-time
    // classes need privileges), so there is nothing to apply.
    "unchanged (no unprivileged raise on this platform)"
}

/// Held for the span of one dictation. On macOS it is an `NSProcessInfo`
/// activity (user initiated, latency critical) that stops App Nap and timer
/// coalescing from delaying the app; dropping it ends the activity. Elsewhere
/// it is empty.
pub struct DictationActivity {
    #[cfg(target_os = "macos")]
    token: Option<
        objc2::rc::Retained<objc2::runtime::ProtocolObject<dyn objc2::runtime::NSObjectProtocol>>,
    >,
}

// The token is only handed back to NSProcessInfo, which is thread safe.
#[cfg(target_os = "macos")]
unsafe impl Send for DictationActivity {}
#[cfg(target_os = "macos")]
unsafe impl Sync for DictationActivity {}

impl DictationActivity {
    pub fn begin() -> Self {
        #[cfg(target_os = "macos")]
        {
            use objc2_foundation::{NSActivityOptions, NSProcessInfo, NSString};
            // UserInitiated without IdleSystemSleepDisabled: the Mac may still
            // sleep when idle; only App Nap and timer coalescing are held off.
            let options = NSActivityOptions::UserInitiatedAllowingIdleSystemSleep
                | NSActivityOptions::LatencyCritical;
            let token = NSProcessInfo::processInfo().beginActivityWithOptions_reason(
                options,
                &NSString::from_str("Ghostwriter dictation"),
            );
            Self { token: Some(token) }
        }
        #[cfg(not(target_os = "macos"))]
        {
            Self {}
        }
    }
}

impl Drop for DictationActivity {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        if let Some(token) = self.token.take() {
            // SAFETY: `token` came from beginActivityWithOptions:reason: and is
            // ended exactly once.
            unsafe { objc2_foundation::NSProcessInfo::processInfo().endActivity(&token) };
        }
    }
}

/// The dictation in flight. A new dictation replaces (and so ends) the old
/// one; every place that ends a dictation's overlay calls [`end_dictation`].
static CURRENT: Mutex<Option<DictationActivity>> = Mutex::new(None);

/// A dictation starts recording: hold the activity until [`end_dictation`].
pub fn begin_dictation() {
    let activity = DictationActivity::begin();
    *CURRENT.lock().unwrap_or_else(|e| e.into_inner()) = Some(activity);
}

/// The dictation ended (pasted, cancelled, failed or empty). Safe to call
/// when none is held.
pub fn end_dictation() {
    CURRENT.lock().unwrap_or_else(|e| e.into_inner()).take();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raise_and_activity_do_not_panic() {
        raise_current_thread();
        let activity = DictationActivity::begin();
        drop(activity);
        begin_dictation();
        begin_dictation();
        end_dictation();
        end_dictation();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn lowered_thread_is_utility_then_restored() {
        extern "C" {
            fn qos_class_self() -> u32;
        }
        std::thread::spawn(|| {
            raise_current_thread();
            let low = lower_current_thread();
            // QOS_CLASS_UTILITY
            assert_eq!(unsafe { qos_class_self() }, 0x11);
            drop(low);
            assert_eq!(unsafe { qos_class_self() }, 0x21);
        })
        .join()
        .unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn prepared_decode_thread_reads_back_user_interactive() {
        std::thread::spawn(|| {
            // Even from a lowered state, as after a battery preview.
            let low = lower_current_thread();
            assert_eq!(current_qos_name(), "utility");
            std::mem::forget(low);
            prepare_decode_thread();
            assert_eq!(current_qos_name(), "user-interactive");
        })
        .join()
        .unwrap();
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn lowering_does_not_panic() {
        drop(lower_current_thread());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn thread_is_user_interactive_after_raise() {
        extern "C" {
            fn qos_class_self() -> u32;
        }
        std::thread::spawn(|| {
            raise_current_thread();
            // QOS_CLASS_USER_INTERACTIVE
            assert_eq!(unsafe { qos_class_self() }, 0x21);
        })
        .join()
        .unwrap();
    }
}
