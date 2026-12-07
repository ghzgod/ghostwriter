//! A scripted microphone for downstream test suites (feature `test-backend`).
//! Not for applications and outside semver.
//!
//! The test plays the audio thread: [`FakeMic::push`] runs one callback
//! block on the calling thread.

use crate::backend::fake::{FakeBackend, Gate};
use crate::backend::{BackendError, BackendErrorKind, DeviceFormat, SampleFormat};
use crate::capture::engine::Timeouts;
use crate::{Error, Recorder, RecorderConfig, Sink};
use std::{sync::Arc, time::Duration};

/// Errors a test can inject, at open or while streaming.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FakeError {
    /// `DeviceUnavailable` at open, `DeviceLost` while running.
    DeviceNotAvailable,
    DeviceBusy,
    PermissionDenied,
    /// Maps to `Backend`.
    Other,
}

impl From<FakeError> for BackendError {
    fn from(e: FakeError) -> Self {
        let kind = match e {
            FakeError::DeviceNotAvailable => BackendErrorKind::DeviceNotAvailable,
            FakeError::DeviceBusy => BackendErrorKind::DeviceBusy,
            FakeError::PermissionDenied => BackendErrorKind::PermissionDenied,
            FakeError::Other => BackendErrorKind::Other,
        };
        let note = "reported by the fake microphone";
        BackendError::new(kind, note)
    }
}

/// A parked platform call; `release` lets it continue.
#[derive(Clone, Debug)]
pub struct Held {
    gate: Gate,
}

impl Held {
    pub fn release(&self) {
        let Held { gate } = self;
        gate.open();
    }
}

/// A fake f32 device. Clones share it.
#[derive(Clone)]
pub struct FakeMic {
    backend: FakeBackend,
}

impl FakeMic {
    pub fn new(sample_rate: u32, channels: u16) -> Self {
        let format = DeviceFormat {
            channels,
            sample_rate,
            sample_format: SampleFormat::F32,
        };
        FakeMic {
            backend: FakeBackend::new(format),
        }
    }

    /// Opens a recorder here. Open and close wait `open_timeout`; the
    /// no-audio, stall and heartbeat checks are pushed out to a minute so
    /// the test decides when audio arrives.
    pub fn open<S: Sink>(
        &self,
        config: RecorderConfig,
        handler: Option<Box<dyn FnOnce(Error) + Send + 'static>>,
        open_timeout: Duration,
    ) -> Result<Recorder<S>, Error> {
        Recorder::from_backend(
            Arc::new(self.backend.clone()),
            config,
            handler,
            Timeouts::for_tests(open_timeout),
        )
    }

    /// Delivers one interleaved block; false when no stream is running.
    pub fn push(&self, samples: &[f32]) -> bool {
        FakeBackend::push(&self.backend, samples)
    }

    /// The next open fails with `error`.
    pub fn fail_next_open(&self, error: FakeError) {
        let platform = BackendError::from(error);
        self.backend.fail_next_open(platform);
    }

    /// Raises a stream error; false when no stream is running.
    pub fn report_error(&self, error: FakeError) -> bool {
        let platform = BackendError::from(error);
        self.backend.report_error(platform)
    }

    /// The next stream start hangs until released.
    pub fn hang_next_start(&self) -> Held {
        let gate = self.backend.hang_next_start();
        Held { gate }
    }

    pub fn is_streaming(&self) -> bool {
        FakeBackend::is_streaming(&self.backend)
    }

    /// Stream teardown hangs until released.
    pub fn hang_teardown(&self) -> Held {
        let gate = self.backend.hang_teardown();
        Held { gate }
    }
}
