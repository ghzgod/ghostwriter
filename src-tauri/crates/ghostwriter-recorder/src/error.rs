use std::{fmt, sync::Arc, time::Duration};

use crate::InputDevice;

/// A recorder error. Branch on [`Error::kind`]; `Display` is for logs.
#[derive(Debug, Clone)]
pub struct Error {
    body: Arc<Body>,
}

#[derive(Debug)]
struct Body {
    kind: ErrorKind,
    detail: Option<String>,
    device: Option<InputDevice>,
    elapsed: Option<Duration>,
}

impl Error {
    pub(crate) fn new(kind: ErrorKind) -> Self {
        let body = Body {
            kind,
            detail: None,
            device: None,
            elapsed: None,
        };
        Error {
            body: Arc::new(body),
        }
    }

    fn edit(mut self, change: impl FnOnce(&mut Body)) -> Self {
        if Arc::get_mut(&mut self.body).is_none() {
            let b = &*self.body;
            self.body = Arc::new(Body {
                kind: b.kind,
                detail: b.detail.clone(),
                device: b.device.clone(),
                elapsed: b.elapsed,
            });
        }
        change(Arc::get_mut(&mut self.body).expect("sole owner"));
        self
    }

    pub(crate) fn with_device(self, device: InputDevice) -> Self {
        self.edit(|b| b.device = Some(device))
    }

    pub(crate) fn with_elapsed(self, elapsed: Duration) -> Self {
        self.edit(|b| b.elapsed = Some(elapsed))
    }

    pub(crate) fn with_detail(self, detail: impl Into<String>) -> Self {
        let detail = detail.into();
        self.edit(|b| b.detail = Some(detail))
    }

    pub fn kind(&self) -> ErrorKind {
        self.body.kind
    }

    /// The platform's own wording, or which setting was refused.
    pub fn detail(&self) -> Option<&str> {
        self.body.detail.as_deref()
    }

    /// The device involved, once one was resolved.
    pub fn device(&self) -> Option<&InputDevice> {
        self.body.device.as_ref()
    }

    /// Stream age when the error happened; `None` before the stream began.
    pub fn elapsed(&self) -> Option<Duration> {
        self.body.elapsed
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Body {
            kind,
            detail,
            device,
            elapsed,
        } = &*self.body;
        let (bare, named) = kind.phrases();
        match device.as_ref().filter(|_| kind.mentions_device()) {
            Some(d) => write!(f, "{} ({}) {}", d.name, d.backend, named)?,
            None => f.write_str(bare)?,
        }
        if let Some(t) = elapsed {
            write!(f, " {:.1} s into the stream", t.as_secs_f64())?;
        }
        match detail {
            Some(text) => write!(f, ": {text}"),
            None => Ok(()),
        }
    }
}

impl std::error::Error for Error {}

/// What went wrong and what to do about it.
///
/// - `DeviceUnavailable`, `DeviceBusy`, `OpenTimedOut`: retry, or pick
///   another device.
/// - `PermissionDenied`: send the user to the privacy settings, then open
///   a new recorder.
/// - `UnsupportedFormat`, `InvalidChannel`: change the config.
/// - `NoAudio`, `DeviceLost`, `StreamInvalidated`, `Stalled`, `Backend`:
///   the recorder stays failed; open a new one.
/// - `AlreadyRecording`, `NotRecording`, `StopFromSink`, `SinkStalled`: an
///   application bug.
/// - `Processing`: a bug in this crate.
/// - `CloseTimedOut`: log it; the platform may hold the device until exit.
///
/// A failure reaches the handler, every later `start`, and `stop` as
/// [`EndReason::RecorderFailed`](crate::EndReason). Never match on `detail`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ErrorKind {
    AlreadyRecording,
    NotRecording,
    StopFromSink,
    CloseTimedOut,
    Processing,
    SinkStalled,
    Backend,
    Stalled,
    StreamInvalidated,
    DeviceLost,
    NoAudio,
    OpenTimedOut,
    InvalidChannel,
    UnsupportedFormat,
    PermissionDenied,
    DeviceBusy,
    DeviceUnavailable,
}

impl ErrorKind {
    /// Whether `Display` names the device when one is attached.
    fn mentions_device(self) -> bool {
        use ErrorKind::*;
        !matches!(
            self,
            SinkStalled | Processing | AlreadyRecording | NotRecording | StopFromSink
        )
    }

    /// Log level for a recorder failing with this kind: warn when the
    /// environment changed, error when this crate or the sink is at fault.
    pub(crate) fn failure_level(self) -> log::Level {
        use ErrorKind::*;
        match self {
            NoAudio | DeviceLost | StreamInvalidated | Stalled | PermissionDenied | Backend => {
                log::Level::Warn
            }
            _ => log::Level::Error,
        }
    }

    /// `Display` text: standalone, and as the tail after a device name.
    fn phrases(self) -> (&'static str, &'static str) {
        use ErrorKind::*;
        match self {
            DeviceUnavailable => ("no input device is available", "is not available"),
            DeviceBusy => (
                "the input device is in use by another application",
                "is in use by another application",
            ),
            PermissionDenied => ("microphone access was denied", "access was denied"),
            UnsupportedFormat => (
                "the requested format is not supported",
                "cannot deliver the requested format",
            ),
            InvalidChannel => (
                "the requested channel does not exist",
                "has no such channel",
            ),
            OpenTimedOut => (
                "the input device did not finish opening in time",
                "did not finish opening in time",
            ),
            NoAudio => (
                "the input device never delivered audio",
                "never delivered audio",
            ),
            DeviceLost => ("the input device disconnected", "disconnected"),
            StreamInvalidated => ("the input stream was invalidated", "stream was invalidated"),
            Stalled => (
                "the input device stopped delivering audio",
                "stopped delivering audio",
            ),
            SinkStalled => ("the sink stopped returning", "the sink stopped returning"),
            Backend => ("the audio backend reported an error", "reported an error"),
            Processing => (
                "audio processing failed (a bug in ghostwriter-recorder)",
                "audio processing failed (a bug in ghostwriter-recorder)",
            ),
            AlreadyRecording => (
                "a recording is already active",
                "a recording is already active",
            ),
            NotRecording => (
                "there is no recording to stop",
                "there is no recording to stop",
            ),
            StopFromSink => (
                "stop cannot be called from inside the sink",
                "stop cannot be called from inside the sink",
            ),
            CloseTimedOut => (
                "the input device did not finish closing in time",
                "did not finish closing in time",
            ),
        }
    }
}
