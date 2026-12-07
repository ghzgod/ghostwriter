use crate::Error;
use crate::backend::{Backend, cpal::CpalBackend};
use crate::capture::open_error;

/// A microphone the system can open.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputDevice {
    pub name: String,
    /// Value for `RecorderConfig::device`.
    pub id: String,
    pub backend: String,
    /// A PulseAudio "Monitor of ..." source rather than a microphone.
    pub is_monitor: bool,
    pub is_default: bool,
    /// Disambiguates equal names: 0 for the first, 1 for the next.
    pub occurrence: u32,
    /// Channels at the OS format (for `Channels::Only`); `None` where
    /// reading it would open the device (ALSA).
    pub channels: Option<u16>,
    /// Whether `id` outlives a restart or replug; otherwise best effort.
    pub id_is_stable: bool,
}

/// Every input device. Callable any time, from any thread.
pub fn list_input_devices() -> Result<Vec<InputDevice>, Error> {
    let listed = CpalBackend::shared().list_input_devices();
    listed.map_err(|raw| open_error(raw, None))
}

/// Microphone permission as the OS reports it.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    Denied,
    Granted,
    NotDetermined,
    /// Unknowable up front (Linux, unreadable Windows settings); denial
    /// shows up when opening.
    Unknown,
}

/// A synchronous read of the permission; never prompts.
pub fn permission_status() -> Permission {
    crate::backend::permission::permission_status()
}

/// How a device attaches to the computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum TransportKind {
    BuiltIn,
    Usb,
    Bluetooth,
    Aggregate,
    Virtual,
    Other,
    /// Unreadable here, or the device was not found.
    #[default]
    Unknown,
}

/// OS-reported facts about an input device. Each is best effort: `None` or
/// `Unknown` means unreadable.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[non_exhaustive]
pub struct InputTraits {
    /// OS input volume, 0.0 to 1.0.
    pub volume: Option<f32>,
    pub transport: TransportKind,
    /// Nominal rate; a Bluetooth headset in call mode runs at 16 kHz or less.
    pub nominal_rate_hz: Option<f64>,
}

/// Reads the traits of the device with this `InputDevice::id`. Only macOS
/// reports anything today.
pub fn input_traits(device_id: &str) -> InputTraits {
    if cfg!(target_os = "macos") {
        macos_traits(device_id)
    } else {
        let _ = device_id;
        InputTraits::default()
    }
}

#[cfg(target_os = "macos")]
fn macos_traits(device_id: &str) -> InputTraits {
    crate::backend::headset_macos::input_traits(device_id).unwrap_or_default()
}

#[cfg(not(target_os = "macos"))]
fn macos_traits(_device_id: &str) -> InputTraits {
    InputTraits::default()
}
