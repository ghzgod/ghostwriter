//! The computer's power state, for work that can slow down to save charge:
//! whether it runs on battery, how full the battery is, and whether the
//! operating system's own power saver is on.

use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long one answer is reused before the power source is asked again.
const REFRESH: Duration = Duration::from_secs(10);

/// What the power source says right now. Anything that can't be read is the
/// "nothing to save" answer: not on battery, no percentage, no saver.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PowerState {
    /// Running on battery power (unplugged laptop).
    pub on_battery: bool,
    /// Charge, 0 to 100. `None` on a desktop or when it can't be read.
    pub battery_percent: Option<u8>,
    /// The operating system's own saver is on (Low Power Mode, Battery
    /// Saver, the `low-power` platform profile).
    pub os_saver: bool,
}

impl PowerState {
    /// A battery is present: unplugged, or plugged in with a readable charge.
    pub fn has_battery(&self) -> bool {
        self.on_battery || self.battery_percent.is_some()
    }
}

static CACHE: Mutex<Option<(Instant, PowerState)>> = Mutex::new(None);

/// The power state, reused for 10 seconds.
pub fn state() -> PowerState {
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, value)) = *cache {
        if at.elapsed() < REFRESH {
            return value;
        }
    }
    let value = read();
    *cache = Some((Instant::now(), value));
    value
}

/// `/sys/firmware/acpi/platform_profile`: the saver is on when it reads
/// `low-power`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn parse_platform_profile(contents: &str) -> bool {
    contents.trim() == "low-power"
}

/// A `capacity` file: a whole percentage from 0 to 100.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn parse_capacity(contents: &str) -> Option<u8> {
    contents.trim().parse::<u8>().ok().filter(|p| *p <= 100)
}

#[cfg(target_os = "macos")]
fn read() -> PowerState {
    use std::ffi::{c_char, c_void, CStr};

    type CFTypeRef = *const c_void;
    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
    const K_CF_NUMBER_SINT32_TYPE: isize = 3;

    #[link(name = "IOKit", kind = "framework")]
    extern "C" {
        fn IOPSCopyPowerSourcesInfo() -> CFTypeRef;
        fn IOPSGetProvidingPowerSourceType(snapshot: CFTypeRef) -> CFTypeRef;
        fn IOPSCopyPowerSourcesList(snapshot: CFTypeRef) -> CFTypeRef;
        fn IOPSGetPowerSourceDescription(snapshot: CFTypeRef, source: CFTypeRef) -> CFTypeRef;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFRelease(cf: CFTypeRef);
        fn CFStringGetCString(
            string: CFTypeRef,
            buffer: *mut c_char,
            size: isize,
            encoding: u32,
        ) -> u8;
        fn CFStringCreateWithCString(
            allocator: CFTypeRef,
            cstr: *const c_char,
            encoding: u32,
        ) -> CFTypeRef;
        fn CFArrayGetCount(array: CFTypeRef) -> isize;
        fn CFArrayGetValueAtIndex(array: CFTypeRef, index: isize) -> CFTypeRef;
        fn CFDictionaryGetValue(dict: CFTypeRef, key: CFTypeRef) -> CFTypeRef;
        fn CFNumberGetValue(number: CFTypeRef, kind: isize, out: *mut c_void) -> u8;
    }

    /// A CFString's UTF-8 text, up to 31 bytes; `None` when null or longer.
    ///
    /// SAFETY: `string` is null or a live CFString.
    unsafe fn text(string: CFTypeRef) -> Option<[u8; 32]> {
        if string.is_null() {
            return None;
        }
        let mut buf = [0u8; 32];
        let ok = CFStringGetCString(
            string,
            buf.as_mut_ptr() as *mut c_char,
            buf.len() as isize,
            K_CF_STRING_ENCODING_UTF8,
        ) != 0;
        ok.then_some(buf)
    }

    /// One integer value of a power source description.
    ///
    /// SAFETY: `dict` is a live CFDictionary.
    unsafe fn number(dict: CFTypeRef, key: &CStr) -> Option<i32> {
        let key =
            CFStringCreateWithCString(std::ptr::null(), key.as_ptr(), K_CF_STRING_ENCODING_UTF8);
        if key.is_null() {
            return None;
        }
        let value = CFDictionaryGetValue(dict, key);
        CFRelease(key);
        if value.is_null() {
            return None;
        }
        let mut out: i32 = 0;
        let ok = CFNumberGetValue(
            value,
            K_CF_NUMBER_SINT32_TYPE,
            &mut out as *mut i32 as *mut c_void,
        );
        (ok != 0).then_some(out)
    }

    /// The internal battery's charge from the power source list.
    ///
    /// SAFETY: `snapshot` is a live power sources snapshot.
    unsafe fn percent(snapshot: CFTypeRef) -> Option<u8> {
        let list = IOPSCopyPowerSourcesList(snapshot);
        if list.is_null() {
            return None;
        }
        let type_key = CFStringCreateWithCString(
            std::ptr::null(),
            c"Type".as_ptr(),
            K_CF_STRING_ENCODING_UTF8,
        );
        let mut found = None;
        for index in 0..CFArrayGetCount(list) {
            let source = CFArrayGetValueAtIndex(list, index);
            let description = IOPSGetPowerSourceDescription(snapshot, source);
            if description.is_null() || type_key.is_null() {
                continue;
            }
            let kind = text(CFDictionaryGetValue(description, type_key));
            if !kind.is_some_and(|k| k.starts_with(b"InternalBattery\0")) {
                continue;
            }
            let current = number(description, c"Current Capacity");
            let max = number(description, c"Max Capacity");
            if let (Some(current), Some(max)) = (current, max) {
                if max > 0 && current >= 0 {
                    found = Some((current as i64 * 100 / max as i64).clamp(0, 100) as u8);
                    break;
                }
            }
        }
        if !type_key.is_null() {
            CFRelease(type_key);
        }
        CFRelease(list);
        found
    }

    // SAFETY: returns an owned snapshot or null.
    let snapshot = unsafe { IOPSCopyPowerSourcesInfo() };
    let (on_battery, battery_percent) = if snapshot.is_null() {
        (false, None)
    } else {
        // SAFETY: `snapshot` is live; the returned string is owned by it.
        let kind = unsafe { IOPSGetProvidingPowerSourceType(snapshot) };
        // SAFETY: `kind` is null or a live CFString.
        let battery = unsafe { text(kind) }.is_some_and(|k| k.starts_with(b"Battery Power\0"));
        // SAFETY: `snapshot` is live until released below.
        let percent = unsafe { percent(snapshot) };
        // SAFETY: we own the snapshot; nothing borrowed from it is used after this.
        unsafe { CFRelease(snapshot) };
        (battery, percent)
    };
    let os_saver = objc2_foundation::NSProcessInfo::processInfo().isLowPowerModeEnabled();
    PowerState {
        on_battery,
        battery_percent,
        os_saver,
    }
}

#[cfg(windows)]
fn read() -> PowerState {
    #[repr(C)]
    #[derive(Default)]
    struct SystemPowerStatus {
        ac_line_status: u8,
        battery_flag: u8,
        battery_life_percent: u8,
        system_status_flag: u8,
        battery_life_time: u32,
        battery_full_life_time: u32,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetSystemPowerStatus(status: *mut SystemPowerStatus) -> i32;
    }
    let mut status = SystemPowerStatus::default();
    // SAFETY: `status` is a correctly sized out parameter.
    if unsafe { GetSystemPowerStatus(&mut status) } == 0 {
        return PowerState::default();
    }
    // BatteryFlag 128 means no system battery; BatteryLifePercent 255 is unknown.
    let no_battery = status.battery_flag & 128 != 0;
    PowerState {
        // 0 means the charger is unplugged; 1 is plugged in, 255 unknown.
        on_battery: status.ac_line_status == 0 && !no_battery,
        battery_percent: (!no_battery && status.battery_life_percent <= 100)
            .then_some(status.battery_life_percent),
        // SystemStatusFlag 1: Battery Saver is on.
        os_saver: status.system_status_flag == 1,
    }
}

#[cfg(target_os = "linux")]
fn read() -> PowerState {
    let os_saver = std::fs::read_to_string("/sys/firmware/acpi/platform_profile")
        .map(|s| parse_platform_profile(&s))
        .unwrap_or(false);
    let mut state = PowerState {
        os_saver,
        ..PowerState::default()
    };
    let Ok(entries) = std::fs::read_dir("/sys/class/power_supply") else {
        return state;
    };
    for entry in entries.flatten() {
        let field = |name: &str| {
            std::fs::read_to_string(entry.path().join(name))
                .map(|s| s.trim().to_string())
                .unwrap_or_default()
        };
        // A mouse or headset reports as a "Device" scope battery.
        if field("type") != "Battery" || field("scope") == "Device" {
            continue;
        }
        if field("status") == "Discharging" {
            state.on_battery = true;
        }
        if state.battery_percent.is_none() {
            state.battery_percent = parse_capacity(&field("capacity"));
        }
    }
    state
}

#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
fn read() -> PowerState {
    PowerState::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_the_power_source_does_not_panic_and_is_cached() {
        let first = state().on_battery;
        assert_eq!(state().on_battery, first);
        assert_eq!(state(), state());
    }

    #[test]
    fn platform_profile_low_power_is_the_saver() {
        assert!(parse_platform_profile("low-power\n"));
        assert!(!parse_platform_profile("balanced\n"));
        assert!(!parse_platform_profile("performance"));
        assert!(!parse_platform_profile(""));
    }

    #[test]
    fn capacity_parses_a_percentage() {
        assert_eq!(parse_capacity("87\n"), Some(87));
        assert_eq!(parse_capacity("0"), Some(0));
        assert_eq!(parse_capacity("100"), Some(100));
        assert_eq!(parse_capacity("101"), None);
        assert_eq!(parse_capacity("-1"), None);
        assert_eq!(parse_capacity(""), None);
        assert_eq!(parse_capacity("Full"), None);
    }

    #[test]
    fn a_battery_is_present_when_unplugged_or_a_charge_reads() {
        let desktop = PowerState::default();
        assert!(!desktop.has_battery());
        let plugged = PowerState {
            battery_percent: Some(90),
            ..desktop
        };
        assert!(plugged.has_battery());
        let unplugged = PowerState {
            on_battery: true,
            ..desktop
        };
        assert!(unplugged.has_battery());
    }
}
