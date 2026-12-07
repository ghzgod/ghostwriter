//! The seam between the capture engine and the platform. `cpal/` is the
//! production implementation and `fake.rs` the scripted one used in tests.

pub(crate) mod cpal;
#[cfg(any(test, feature = "test-backend"))]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) mod fake;
#[cfg(target_os = "macos")]
pub(crate) mod headset_macos;
pub(crate) mod permission;

use std::{borrow::Cow, fmt};

use dasp_sample::{I24, Sample, U24};

use crate::{InputDevice, Permission};

/// Outcome of a platform call.
pub(crate) type Platform<T> = Result<T, BackendError>;

pub(crate) trait Backend: Send + Sync + 'static {
    fn permission_status(&self) -> Permission;

    /// True when a denied microphone yields silence instead of an error,
    /// so the engine has to consult the permission itself.
    fn denial_is_silent(&self) -> bool;

    fn list_input_devices(&self) -> Platform<Vec<InputDevice>>;

    /// `None` picks the default device. The device's OS format is final.
    fn open_device(&self, id: Option<&str>) -> Platform<Box<dyn OpenDevice>>;
}

/// A resolved device with no stream yet.
pub(crate) trait OpenDevice {
    fn format(&self) -> DeviceFormat;

    fn info(&self) -> &InputDevice;

    /// Builds and starts the stream. `data` runs on the audio thread, and
    /// `error` may as well.
    fn start(
        self: Box<Self>,
        data: DataCallback,
        error: ErrorCallback,
    ) -> Platform<Box<dyn InputStream>>;
}

/// A live stream; dropping it releases the device. Not `Send`.
pub(crate) trait InputStream {
    /// Reports a device that vanished without failing the stream. Called on
    /// every watchdog tick, so it must not block.
    fn check_device(&mut self) -> Platform<()> {
        Ok(())
    }

    /// Best effort: begin or end keeping a headset attached.
    fn hold_headset(&mut self, _hold: bool) {}
}

/// Audio-thread callback: no allocating, locking, logging or blocking.
pub(crate) type DataCallback = Box<dyn FnMut(InputData<'_>) + Send + 'static>;

pub(crate) type ErrorCallback = Box<dyn FnMut(BackendError) + Send + 'static>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DeviceFormat {
    pub sample_format: SampleFormat,
    pub sample_rate: u32,
    pub channels: u16,
}

/// A device sample type that converts to `f32` the way `cpal::Sample` does.
pub(crate) trait InputSample: Copy + Send + 'static {
    fn to_f32(self) -> f32;
    fn wrap(data: &[Self]) -> InputData<'_>;
}

/// Something that can consume a block of any supported sample type.
pub(crate) trait BlockVisitor {
    fn visit<T: InputSample>(self, block: &[T]);
}

/// Something that can run for the concrete sample type of a `SampleFormat`.
pub(crate) trait FormatVisitor {
    type Out;

    fn visit<T: ::cpal::SizedSample + InputSample>(self) -> Self::Out;
}

/// Declares `SampleFormat`, `InputData` and the per-type glue from one list.
/// Each row is the tag, the raw sample type and the matching cpal variant.
macro_rules! sample_kinds {
    ($(($tag:ident, $raw:ty, $cpal:ident)),+ $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(crate) enum SampleFormat {
            $($tag),+
        }

        impl SampleFormat {
            /// The format for a cpal one; `None` for formats we do not capture.
            pub fn from_cpal(format: ::cpal::SampleFormat) -> Option<Self> {
                match format {
                    $(::cpal::SampleFormat::$cpal => Some(SampleFormat::$tag),)+
                    _ => None,
                }
            }

            /// Runs `visitor` for this format's concrete sample type.
            pub fn dispatch<V: FormatVisitor>(self, visitor: V) -> V::Out {
                match self {
                    $(SampleFormat::$tag => visitor.visit::<$raw>()),+
                }
            }
        }

        /// One callback's worth of interleaved samples in the device's own type.
        #[derive(Debug, Clone, Copy)]
        pub(crate) enum InputData<'a> {
            $($tag(&'a [$raw])),+
        }

        impl InputData<'_> {
            /// Hands the block to `visitor` with its concrete sample type.
            pub fn accept<V: BlockVisitor>(self, visitor: V) {
                match self {
                    $(InputData::$tag(block) => visitor.visit(block)),+
                }
            }
        }

        $(
            impl InputSample for $raw {
                #[inline]
                fn to_f32(self) -> f32 {
                    Sample::to_sample::<f32>(self)
                }

                fn wrap(data: &[Self]) -> InputData<'_> {
                    InputData::$tag(data)
                }
            }
        )+
    };
}

sample_kinds!(
    (U8, u8, U8),
    (I8, i8, I8),
    (U16, u16, U16),
    (I16, i16, I16),
    (U24, U24, U24),
    (I24, I24, I24),
    (U32, u32, U32),
    (I32, i32, I32),
    (U64, u64, U64),
    (I64, i64, I64),
    (F32, f32, F32),
    (F64, f64, F64),
);

/// What a platform error means for the stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BackendErrorKind {
    DeviceBusy,
    PermissionDenied,
    /// No such device, no default, or it disappeared.
    DeviceNotAvailable,
    /// Real-time priority refused; the stream carries on.
    RealtimeDenied,
    /// The stream cannot continue as built.
    StreamInvalidated,
    /// Overrun or underrun; the stream carries on.
    Xrun,
    /// The device's format cannot be captured.
    UnsupportedConfig,
    /// Moved to a new default device, so no longer the one opened.
    DeviceChanged,
    Other,
}

impl BackendErrorKind {
    /// Whether the stream is unaffected by this error.
    pub fn stream_survives(self) -> bool {
        let harmless = [Self::Xrun, Self::RealtimeDenied];
        harmless.contains(&self)
    }
}

/// A classified platform error. Messages are verbatim except for survivable
/// errors, which use fixed text so the audio thread need not allocate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BackendError {
    pub message: Cow<'static, str>,
    pub kind: BackendErrorKind,
}

impl BackendError {
    pub fn new(kind: BackendErrorKind, message: impl Into<Cow<'static, str>>) -> Self {
        let message = message.into();
        BackendError { message, kind }
    }
}

impl fmt::Display for BackendError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(&self.message)
    }
}

impl std::error::Error for BackendError {}
