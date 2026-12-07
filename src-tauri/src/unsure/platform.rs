//! What only the operating system knows: the app in front, and facts about the
//! input device.

use super::mic::Transport;
use std::collections::HashSet;
use std::time::Duration;

/// The app that was in front when a question was asked, so it can be brought
/// back before the paste. Opaque; made by [`capture_front_app`].
#[derive(Clone, Debug)]
pub struct FrontApp {
    /// The process id on macOS; the window handle on Windows.
    id: isize,
    /// A name for logs: the bundle id on macOS, empty elsewhere.
    label: String,
}

impl FrontApp {
    /// A name fit for a log line.
    pub fn label(&self) -> &str {
        if self.label.is_empty() {
            "the previous app"
        } else {
            &self.label
        }
    }
}

/// Notes the app in front, unless it is Ghostwriter itself or the platform
/// cannot say.
pub fn capture_front_app() -> Option<FrontApp> {
    imp::capture_front_app()
}

/// Brings `app` back to the front and waits up to `wait` until it is there.
/// True once it is frontmost. Safe from any thread.
pub fn restore_front_app(app: &FrontApp, wait: Duration) -> bool {
    imp::restore_front_app(app, wait)
}

/// An identifier for the app in front: the bundle id on macOS, the process's
/// executable name on Windows, empty elsewhere.
pub fn frontmost_app() -> String {
    imp::frontmost_app().unwrap_or_default()
}

/// The lowercase words in `text` that the system spell checker marks as
/// misspelled (apostrophes normalized to `'`), or `None` when this platform
/// has no system checker or it did not answer in time. `language` is a
/// language code such as "en" or "en-GB"; empty lets the system choose.
/// Words the person added to the system dictionary count as correct.
pub fn misspelled_words(
    app: &tauri::AppHandle,
    text: &str,
    language: &str,
) -> Option<HashSet<String>> {
    imp::misspelled_words(app, text, language)
}

/// The words of `text` at these UTF-16 `(start, length)` ranges, lowercased,
/// edge punctuation trimmed and curly apostrophes straightened.
#[cfg(any(target_os = "macos", target_os = "windows"))]
fn words_at(units: &[u16], ranges: &[(usize, usize)]) -> HashSet<String> {
    ranges
        .iter()
        .filter_map(|&(start, len)| units.get(start..start.checked_add(len)?))
        .map(String::from_utf16_lossy)
        .map(|w| w.replace('\u{2019}', "'").to_lowercase())
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_string())
        .filter(|w| !w.is_empty())
        .collect()
}

#[cfg(target_os = "macos")]
mod imp {
    use super::FrontApp;
    use objc2_app_kit::NSSpellChecker;
    use objc2_foundation::{NSNotFound, NSString};
    use std::collections::HashSet;

    /// How long a dictation waits for the main thread to run the check.
    const MAIN_THREAD_WAIT: Duration = Duration::from_millis(300);

    /// Runs the check on the main thread (AppKit's spell checker belongs
    /// there) and waits a short while for the answer.
    pub fn misspelled_words(
        app: &tauri::AppHandle,
        text: &str,
        language: &str,
    ) -> Option<HashSet<String>> {
        let (text, language) = (text.to_string(), language.to_string());
        crate::utils::run_on_main_wait(app, Some(MAIN_THREAD_WAIT), move || {
            check_here(&text, &language)
        })
        .flatten()
    }

    /// The check itself, on the calling thread.
    pub fn check_here(text: &str, language: &str) -> Option<HashSet<String>> {
        let checker = NSSpellChecker::sharedSpellChecker();
        let units: Vec<u16> = text.replace('\u{2019}', "'").encode_utf16().collect();
        let string = NSString::from_str(&String::from_utf16_lossy(&units));
        let language = (!language.trim().is_empty()).then(|| NSString::from_str(language.trim()));
        let tag = NSSpellChecker::uniqueSpellDocumentTag();
        let mut ranges: Vec<(usize, usize)> = Vec::new();
        let mut start = 0usize;
        while start < units.len() {
            // SAFETY: the word count out-pointer is null, which is allowed.
            let range = unsafe {
                checker.checkSpellingOfString_startingAt_language_wrap_inSpellDocumentWithTag_wordCount(
                    &string,
                    start as isize,
                    language.as_deref(),
                    false,
                    tag,
                    std::ptr::null_mut(),
                )
            };
            if range.location == NSNotFound as usize || range.length == 0 {
                break;
            }
            ranges.push((range.location, range.length));
            let next = range.location + range.length;
            if next <= start {
                break;
            }
            start = next;
        }
        checker.closeSpellDocumentWithTag(tag);
        Some(super::words_at(&units, &ranges))
    }
    use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication, NSWorkspace};
    use std::time::{Duration, Instant};

    /// The app in front, if the system can say.
    fn front() -> Option<objc2::rc::Retained<NSRunningApplication>> {
        NSWorkspace::sharedWorkspace().frontmostApplication()
    }

    pub fn frontmost_app() -> Option<String> {
        front()?.bundleIdentifier().map(|id| id.to_string())
    }

    fn front_pid() -> Option<i32> {
        front().map(|a| a.processIdentifier())
    }

    pub fn capture_front_app() -> Option<FrontApp> {
        let app = front()?;
        let pid = app.processIdentifier();
        if pid == NSRunningApplication::currentApplication().processIdentifier() {
            return None;
        }
        Some(FrontApp {
            id: pid as isize,
            label: app
                .bundleIdentifier()
                .map(|id| id.to_string())
                .unwrap_or_default(),
        })
    }

    pub fn restore_front_app(app: &FrontApp, wait: Duration) -> bool {
        let pid = app.id as i32;
        if front_pid() == Some(pid) {
            return true;
        }
        let Some(target) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
        else {
            return false;
        };
        // Plain activation: the app brings back its own focused window and field.
        let _ = target.activateWithOptions(NSApplicationActivationOptions::empty());
        let started = Instant::now();
        loop {
            if front_pid() == Some(pid) {
                return true;
            }
            if started.elapsed() >= wait {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

#[cfg(target_os = "windows")]
mod imp {
    use super::FrontApp;
    use std::collections::HashSet;
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, SetForegroundWindow};

    /// The Windows spell checker (ISpellChecker) for the language, run on
    /// the calling thread; COM is joined as multithreaded first.
    pub fn misspelled_words(
        _app: &tauri::AppHandle,
        text: &str,
        language: &str,
    ) -> Option<HashSet<String>> {
        use windows::core::HSTRING;
        use windows::Win32::Globalization::{ISpellCheckerFactory, SpellCheckerFactory};
        use windows::Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
        };
        let tag = match language.trim().replace('_', "-") {
            l if l.is_empty() || l.eq_ignore_ascii_case("en") => "en-US".to_string(),
            l => l,
        };
        let normalized = text.replace('\u{2019}', "'");
        let units: Vec<u16> = normalized.encode_utf16().collect();
        // SAFETY: COM calls on this thread; every interface is released on
        // drop, and the text buffer outlives the Check call.
        unsafe {
            // Fails harmlessly when the thread already joined COM.
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let factory: ISpellCheckerFactory =
                CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER).ok()?;
            let tag = HSTRING::from(tag);
            if !factory.IsSupported(&tag).ok()?.as_bool() {
                return None;
            }
            let checker = factory.CreateSpellChecker(&tag).ok()?;
            let errors = checker.Check(&HSTRING::from(normalized.as_str())).ok()?;
            let mut ranges: Vec<(usize, usize)> = Vec::new();
            loop {
                let mut error = None;
                // S_OK (0) hands back an error; S_FALSE (1) ends the list.
                if errors.Next(&mut error).0 != 0 {
                    break;
                }
                let Some(error) = error else { break };
                let (Ok(start), Ok(len)) = (error.StartIndex(), error.Length()) else {
                    continue;
                };
                ranges.push((start as usize, len as usize));
            }
            Some(super::words_at(&units, &ranges))
        }
    }

    pub fn capture_front_app() -> Option<FrontApp> {
        // SAFETY: plain Win32 query.
        let window = unsafe { GetForegroundWindow() };
        if window.is_invalid() {
            return None;
        }
        Some(FrontApp {
            id: window.0 as isize,
            label: frontmost_app().unwrap_or_default(),
        })
    }

    pub fn restore_front_app(app: &FrontApp, wait: Duration) -> bool {
        let window = HWND(app.id as *mut core::ffi::c_void);
        // SAFETY: plain Win32 calls on a handle that may have gone stale; both
        // fail harmlessly then.
        let front = || unsafe { GetForegroundWindow() } == window;
        if front() {
            return true;
        }
        let _ = unsafe { SetForegroundWindow(window) };
        let started = Instant::now();
        loop {
            if front() {
                return true;
            }
            if started.elapsed() >= wait {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    pub fn frontmost_app() -> Option<String> {
        use windows::core::PWSTR;
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::{
            OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
            PROCESS_QUERY_LIMITED_INFORMATION,
        };
        use windows::Win32::UI::WindowsAndMessaging::{
            GetForegroundWindow, GetWindowThreadProcessId,
        };
        // SAFETY: plain Win32 calls; the process handle is closed before returning.
        unsafe {
            let window = GetForegroundWindow();
            if window.is_invalid() {
                return None;
            }
            let mut pid = 0u32;
            if GetWindowThreadProcessId(window, Some(&mut pid)) == 0 {
                return None;
            }
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buf = vec![0u16; 1024];
            let mut len = buf.len() as u32;
            let named = QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
            .is_ok();
            let _ = CloseHandle(handle);
            if !named {
                return None;
            }
            let path = String::from_utf16_lossy(&buf[..len as usize]);
            path.rsplit(['\\', '/'])
                .next()
                .map(|name| name.to_lowercase())
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod imp {
    use super::FrontApp;
    use std::collections::HashSet;
    use std::time::Duration;

    pub fn misspelled_words(
        _app: &tauri::AppHandle,
        _text: &str,
        _language: &str,
    ) -> Option<HashSet<String>> {
        None
    }

    pub fn frontmost_app() -> Option<String> {
        None
    }

    pub fn capture_front_app() -> Option<FrontApp> {
        None
    }

    pub fn restore_front_app(_app: &FrontApp, _wait: Duration) -> bool {
        false
    }
}

/// What the OS says about an input device.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DeviceTraits {
    pub transport: Transport,
    pub nominal_rate_hz: Option<f64>,
    pub volume: Option<f32>,
}

/// Reads the traits of the device with this recorder id.
pub fn input_traits(device_id: &str) -> DeviceTraits {
    let t = ghostwriter_recorder::input_traits(device_id);
    DeviceTraits {
        transport: t.transport.into(),
        nominal_rate_hz: t.nominal_rate_hz,
        volume: t.volume,
    }
}

#[cfg(test)]
mod front_app_tests {
    use super::*;

    #[test]
    fn label_falls_back_when_empty() {
        let app = FrontApp {
            id: 1,
            label: String::new(),
        };
        assert_eq!(app.label(), "the previous app");
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    #[test]
    fn unsupported_platforms_capture_nothing() {
        assert!(capture_front_app().is_none());
        let app = FrontApp {
            id: 1,
            label: String::new(),
        };
        assert!(!restore_front_app(&app, Duration::from_millis(1)));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn system_spell_checker_flags_only_real_misspellings() {
        let flagged = imp::check_here(
            "we don\u{2019}t have an app on GitHub and a mockup, but armetrics is odd",
            "en",
        )
        .expect("macOS has a spell checker");
        // Only words every macOS dictionary knows: macOS 15 and later flag "subreddit".
        for fine in ["don't", "app", "github", "mockup"] {
            assert!(!flagged.contains(fine), "{fine} was flagged: {flagged:?}");
        }
        assert!(flagged.contains("armetrics"), "{flagged:?}");
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "needs a window server"]
    fn restoring_the_current_front_app_is_quick() {
        if let Some(app) = capture_front_app() {
            let started = std::time::Instant::now();
            assert!(restore_front_app(&app, Duration::from_millis(500)));
            assert!(started.elapsed() < Duration::from_millis(200));
        }
    }
}
