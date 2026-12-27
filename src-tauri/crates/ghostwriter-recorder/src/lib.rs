//! Microphone capture with exact, ordered, fixed-size audio chunks.
//!
//! Open a [`Recorder`] on a device, `start` it with a [`Sink`], and `stop`
//! to get the sink back together with an [`EndReason`] and a count of
//! dropped frames. Chunks arrive on an ordinary thread at the rate and
//! channel layout requested in [`RecorderConfig`].
//!
//! ```no_run
//! use ghostwriter_recorder::{CollectingSink, Recorder, RecorderConfig};
//! use std::time::Duration;
//!
//! # fn main() -> Result<(), ghostwriter_recorder::Error> {
//! let recorder = Recorder::open_with_failure_handler(RecorderConfig::speech(), |err| {
//!     eprintln!("microphone failed: {err}");
//! })?;
//! recorder.start(CollectingSink::new())?;
//! std::thread::sleep(Duration::from_secs(2));
//! let stopped = recorder.stop()?;
//! if !stopped.is_complete() {
//!     eprintln!("recording ended early: {:?}", stopped.end_reason);
//! }
//! let samples = stopped.sink.into_samples();
//! # let _ = samples;
//! # Ok(())
//! # }
//! ```

mod backend;
mod capture;
mod device;
mod error;
mod sink;
#[cfg(test)]
mod spec;
#[doc(hidden)]
#[cfg(feature = "test-backend")]
pub mod testing;
mod types;

pub use device::{
    InputDevice, InputTraits, Permission, TransportKind, input_traits, list_input_devices,
    permission_status,
};
pub use error::{Error, ErrorKind};
pub use sink::{AudioChunk, CollectingSink, Sink};
pub use types::{Channels, EndReason, Format, RecorderConfig, RecorderInfo};

#[cfg(any(test, feature = "test-backend"))]
use backend::Backend;
use backend::cpal::CpalBackend;
use capture::engine::{Engine, Timeouts};
use std::fmt;
#[cfg(any(test, feature = "test-backend"))]
use std::sync::Arc;

/// What `stop` hands back.
#[derive(Debug)]
pub struct Stopped<S> {
    /// Frames the ring had no room for, counted at the device rate.
    pub dropped_frames: u64,
    /// Audio the platform lost before it reached the ring, when it said so and
    /// the recording is that much shorter than the clock.
    pub gap: Option<std::time::Duration>,
    pub end_reason: EndReason,
    /// The sink lent to `start`.
    pub sink: S,
}

impl<S> Stopped<S> {
    /// Ended by `stop` with nothing dropped or missing.
    pub fn is_complete(&self) -> bool {
        let clean_stop = matches!(self.end_reason, EndReason::StopCalled);
        clean_stop && self.dropped_frames == 0 && self.gap.is_none()
    }
}

/// `start` was refused; the sink is returned untouched.
pub struct StartError<S> {
    pub sink: S,
    /// `AlreadyRecording`, or the failure the recorder is in.
    pub error: Error,
}

impl<S> From<StartError<S>> for Error {
    fn from(refused: StartError<S>) -> Error {
        let StartError { error, .. } = refused;
        error
    }
}

impl<S> fmt::Debug for StartError<S> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_struct("StartError")
            .field("error", &self.error)
            .finish_non_exhaustive()
    }
}

impl<S> fmt::Display for StartError<S> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str("cannot start recording: ")?;
        fmt::Display::fmt(&self.error, out)
    }
}

impl<S> std::error::Error for StartError<S> {}

/// An open microphone. Owned, `Send` and `Sync`; dropping it closes it.
/// All recordings share one sink type, so use an enum or `Box<dyn Sink>`
/// for variety.
pub struct Recorder<S> {
    pub(crate) engine: Engine<S>,
}

type FailureHandler = Box<dyn FnOnce(Error) + Send + 'static>;

impl<S: Sink> Recorder<S> {
    /// Opens a recorder on `backend` with explicit bounds, for tests.
    #[cfg(any(test, feature = "test-backend"))]
    pub(crate) fn from_backend(
        backend: Arc<dyn Backend>,
        config: RecorderConfig,
        handler: Option<FailureHandler>,
        timeouts: Timeouts,
    ) -> Result<Self, Error> {
        let engine = Engine::open(backend, config, handler, timeouts)?;
        Ok(Recorder { engine })
    }

    fn launch(config: RecorderConfig, handler: Option<FailureHandler>) -> Result<Self, Error> {
        let backend = CpalBackend::shared();
        let engine = Engine::open(backend, config, handler, Timeouts::default())?;
        Ok(Recorder { engine })
    }

    /// Opens the device at its OS format. Audio can take seconds to begin
    /// (Bluetooth); a device that never delivers fails with `NoAudio`.
    /// Without a handler a failure shows up only at the next `start`/`stop`.
    pub fn open(config: RecorderConfig) -> Result<Self, Error> {
        Self::launch(config, None)
    }

    /// Like `open`, with `handler` called as soon as the recorder fails.
    pub fn open_with_failure_handler(
        config: RecorderConfig,
        handler: impl FnOnce(Error) + Send + 'static,
    ) -> Result<Self, Error> {
        Self::launch(config, Some(Box::new(handler)))
    }

    /// The device and formats in use.
    pub fn info(&self) -> &RecorderInfo {
        Engine::info(&self.engine)
    }

    /// Begins a recording into `sink` without waiting for audio.
    pub fn start(&self, sink: S) -> Result<(), StartError<S>> {
        Engine::start(&self.engine, sink)
    }

    /// Ends the recording and returns the sink, even after a failure or a
    /// sink panic. A recording that ended by itself still needs this call
    /// before the next `start`.
    ///
    /// Errors: `NotRecording`, `StopFromSink` (the recording goes on), or a
    /// lost sink (usually `SinkStalled`).
    pub fn stop(&self) -> Result<Stopped<S>, Error> {
        Engine::stop(&self.engine)
    }

    /// Closes the microphone, discarding any recording in progress.
    pub fn close(self) -> Result<(), Error> {
        Engine::shutdown(&self.engine)
    }
}

impl<S> Drop for Recorder<S> {
    fn drop(&mut self) {
        let closed = Engine::shutdown(&self.engine);
        if let Err(e) = closed {
            log::warn!("closing the recorder on drop failed: {e}");
        }
    }
}

#[allow(dead_code)]
fn auto_trait_audit() {
    fn needs_send<T: Send>() {}
    fn needs_sync<T: Sync>() {}
    needs_send::<Recorder<CollectingSink>>();
    needs_sync::<Recorder<CollectingSink>>();
    needs_send::<(Stopped<CollectingSink>, StartError<CollectingSink>, Error)>();
}
