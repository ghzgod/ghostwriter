use crate::{Error, InputDevice};

/// Which channels the sink gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channels {
    /// Every device channel, interleaved.
    All,
    /// The mean of all device channels.
    MixToMono,
    /// A single zero-based channel.
    Only(u16),
}

impl Default for Channels {
    fn default() -> Self {
        Channels::All
    }
}

/// Which device to open and what the sink receives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecorderConfig {
    /// An `InputDevice::id`; `None` is the system default.
    pub device: Option<String>,
    /// macOS only: keep a Bluetooth headset on this Mac while recording.
    pub take_headset: bool,
    pub channels: Channels,
    /// Output rate; `None` keeps the device rate and skips resampling.
    pub sample_rate: Option<u32>,
    /// Frames per chunk; `None` is about 10 ms.
    pub frames_per_chunk: Option<usize>,
}

impl Default for RecorderConfig {
    fn default() -> Self {
        Self {
            device: None,
            sample_rate: None,
            channels: Channels::default(),
            frames_per_chunk: None,
            take_headset: false,
        }
    }
}

impl RecorderConfig {
    /// 16 kHz mono in 30 ms chunks, the usual speech-recognition input.
    pub fn speech() -> Self {
        RecorderConfig {
            sample_rate: Some(16_000),
            channels: Channels::MixToMono,
            frames_per_chunk: Some(480),
            ..Self::default()
        }
    }
}

/// A sample rate with a channel count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
    pub channels: u16,
    pub sample_rate: u32,
}

/// What an open recorder resolved to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecorderInfo {
    /// The format the sink sees.
    pub format: Format,
    pub frames_per_chunk: usize,
    pub device: InputDevice,
    /// The device's own format.
    pub device_format: Format,
}

/// Why a recording ended.
#[derive(Clone, Debug)]
pub enum EndReason {
    /// The sink panicked (message attached); the recorder is unaffected.
    SinkPanicked(String),
    StopCalled,
    /// The recorder failed; audio up to the failure was delivered.
    RecorderFailed(Error),
}
