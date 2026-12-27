//! The system output's mute switch. Every platform path is best effort and
//! silent on failure.

/// After our own mute: unmute unless the system was already muted before we
/// touched it. An unknown prior state unmutes, so audio is never stranded.
pub fn should_unmute(before: Option<bool>) -> bool {
    before != Some(true)
}

pub fn restore(before: Option<bool>) {
    if should_unmute(before) {
        set(false);
    }
}

#[cfg(target_os = "linux")]
mod tools {
    use std::process::{Command, Output};

    /// Runs `program` and returns its output only when it exited cleanly.
    pub fn run(program: &str, args: &[&str], plain_locale: bool) -> Option<Output> {
        let mut cmd = Command::new(program);
        cmd.args(args);
        if plain_locale {
            cmd.env("LC_ALL", "C");
        }
        cmd.output().ok().filter(|o| o.status.success())
    }

    pub fn text(out: &Output) -> String {
        String::from_utf8_lossy(&out.stdout).into_owned()
    }
}

#[cfg(target_os = "windows")]
mod endpoint {
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{eMultimedia, eRender};
    use windows::Win32::Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx};
    use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED};

    /// Volume interface of the default render device, if one can be reached.
    pub fn default_volume() -> Option<IAudioEndpointVolume> {
        // SAFETY: plain COM calls on this thread; initialization that already
        // happened elsewhere is reported as an error we ignore.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let device = enumerator
                .GetDefaultAudioEndpoint(eRender, eMultimedia)
                .ok()?;
            device
                .Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None)
                .ok()
        }
    }
}

/// The default output device's mute switch through CoreAudio, the same one
/// AppleScript's `output muted` reaches but in well under a millisecond.
#[cfg(target_os = "macos")]
pub mod coreaudio {
    use std::ffi::c_void;
    use std::mem::size_of;

    #[repr(C)]
    struct Address {
        selector: u32,
        scope: u32,
        element: u32,
    }

    const fn code(tag: &[u8; 4]) -> u32 {
        u32::from_be_bytes(*tag)
    }

    const SYSTEM: u32 = 1;
    const WHICH_OUTPUT: Address = Address {
        selector: code(b"dOut"),
        scope: code(b"glob"),
        element: 0,
    };
    const MUTE_SWITCH: Address = Address {
        selector: code(b"mute"),
        scope: code(b"outp"),
        element: 0,
    };

    type Status = i32;
    type Object = u32;

    #[link(name = "CoreAudio", kind = "framework")]
    unsafe extern "C" {
        fn AudioObjectGetPropertyData(
            target: Object,
            at: *const Address,
            q_len: u32,
            q_ptr: *const c_void,
            io_len: *mut u32,
            out: *mut c_void,
        ) -> Status;
        fn AudioObjectSetPropertyData(
            target: Object,
            at: *const Address,
            q_len: u32,
            q_ptr: *const c_void,
            in_len: u32,
            value: *const c_void,
        ) -> Status;
    }

    fn fetch(object: u32, at: &Address) -> Option<u32> {
        let mut out = 0u32;
        let mut len = size_of::<u32>() as u32;
        // SAFETY: `out` is a u32 and `len` says so; CoreAudio writes no more.
        let status = unsafe {
            AudioObjectGetPropertyData(
                object,
                at,
                0,
                std::ptr::null(),
                &mut len,
                std::ptr::addr_of_mut!(out).cast(),
            )
        };
        if status == 0 {
            Some(out)
        } else {
            None
        }
    }

    fn output_device() -> Option<u32> {
        fetch(SYSTEM, &WHICH_OUTPUT).filter(|id| *id != 0)
    }

    pub fn get() -> Option<bool> {
        let device = output_device()?;
        fetch(device, &MUTE_SWITCH).map(|raw| raw != 0)
    }

    /// False when the device has no mute switch CoreAudio can set.
    pub fn set(mute: bool) -> bool {
        let Some(device) = output_device() else {
            return false;
        };
        let raw = u32::from(mute);
        // SAFETY: `raw` is a u32 and the size passed matches.
        let status = unsafe {
            AudioObjectSetPropertyData(
                device,
                &MUTE_SWITCH,
                0,
                std::ptr::null(),
                size_of::<u32>() as u32,
                std::ptr::addr_of!(raw).cast(),
            )
        };
        status == 0
    }
}

#[cfg(target_os = "windows")]
pub fn set(mute: bool) {
    if let Some(volume) = endpoint::default_volume() {
        // SAFETY: the interface is live for the duration of the call.
        let _ = unsafe { volume.SetMute(mute, std::ptr::null()) };
    }
}

#[cfg(target_os = "windows")]
pub fn get() -> Option<bool> {
    let volume = endpoint::default_volume()?;
    // SAFETY: the interface is live for the duration of the call.
    unsafe { volume.GetMute().ok().map(|m| m.as_bool()) }
}

#[cfg(target_os = "linux")]
pub fn set(mute: bool) {
    let flag = if mute { "1" } else { "0" };
    let attempts: [(&str, [&str; 3]); 2] = [
        ("wpctl", ["set-mute", "@DEFAULT_AUDIO_SINK@", flag]),
        ("pactl", ["set-sink-mute", "@DEFAULT_SINK@", flag]),
    ];
    if attempts
        .iter()
        .any(|(program, args)| tools::run(program, args, false).is_some())
    {
        return;
    }
    let word = if mute { "mute" } else { "unmute" };
    let _ = std::process::Command::new("amixer")
        .args(["set", "Master", word])
        .output();
}

#[cfg(target_os = "linux")]
pub fn get() -> Option<bool> {
    if let Some(out) = tools::run("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"], false) {
        return Some(tools::text(&out).contains("[MUTED]"));
    }
    if let Some(out) = tools::run("pactl", &["get-sink-mute", "@DEFAULT_SINK@"], true) {
        let said = tools::text(&out).to_lowercase();
        if let Some(answer) = ["yes", "no"].iter().find(|w| said.contains(**w)) {
            return Some(*answer == "yes");
        }
    }
    let out = tools::run("amixer", &["get", "Master"], true)?;
    let said = tools::text(&out);
    ["[off]", "[on]"]
        .iter()
        .find(|tag| said.contains(**tag))
        .map(|tag| *tag == "[off]")
}

#[cfg(target_os = "macos")]
pub fn set(mute: bool) {
    if coreaudio::set(mute) {
        return;
    }
    log::debug!("Output device has no mute switch CoreAudio can set; using osascript");
    let script = format!("set volume output muted {mute}");
    let _ = std::process::Command::new("osascript")
        .args(["-e", &script])
        .output();
}

#[cfg(target_os = "macos")]
pub fn get() -> Option<bool> {
    if let Some(known) = coreaudio::get() {
        return Some(known);
    }
    let out = std::process::Command::new("osascript")
        .args(["-e", "output muted of (get volume settings)"])
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    let said = String::from_utf8_lossy(&out.stdout);
    ["true", "false"]
        .iter()
        .find(|w| said.trim() == **w)
        .map(|w| *w == "true")
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
pub fn set(_mute: bool) {}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
pub fn get() -> Option<bool> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_system_that_was_not_already_muted_is_unmuted() {
        assert!(should_unmute(Some(false)));
        assert!(should_unmute(None));
        assert!(!should_unmute(Some(true)));
    }

    // Read only, so running the tests never mutes anything.
    #[cfg(target_os = "macos")]
    #[test]
    fn coreaudio_reads_the_same_switch_as_applescript() {
        // A dictation on this Mac can flip the switch between the two reads, so
        // only a pair with the same answer on both sides of it counts.
        for _ in 0..5 {
            let Some(before) = coreaudio::get() else {
                return;
            };
            let out = std::process::Command::new("osascript")
                .args(["-e", "output muted of (get volume settings)"])
                .output()
                .unwrap();
            let script = String::from_utf8_lossy(&out.stdout).trim() == "true";
            if coreaudio::get() == Some(before) {
                assert_eq!(before, script);
                return;
            }
        }
    }
}
