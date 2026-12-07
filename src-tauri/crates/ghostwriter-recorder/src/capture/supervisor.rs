//! The device thread's life after a successful open: it owns the platform
//! stream, reacts to messages, runs the monitor and tears down on failure.

use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::mpsc::{Receiver, RecvTimeoutError},
    thread,
    time::Instant,
};

use super::engine::Timeouts;
use super::ledger::{DeviceMsg, Ledger};
use super::mapping::runtime_error;
use super::monitor::Monitor;
use crate::Error;
use crate::backend::{Backend, InputStream};

pub(super) type Handler = Box<dyn FnOnce(Error) + Send + 'static>;

pub(super) struct Supervisor<'a> {
    pub backend: &'a dyn Backend,
    pub stream: Option<Box<dyn InputStream>>,
    pub ledger: &'a Ledger,
    pub inbox: Receiver<DeviceMsg>,
    pub timeouts: Timeouts,
    pub handler: Option<Handler>,
}

impl Supervisor<'_> {
    /// Runs until close; a panic anywhere in the loop fails the recorder.
    pub fn run(mut self) {
        let outcome = catch_unwind(AssertUnwindSafe(|| self.serve()));
        let Err(payload) = outcome else {
            return;
        };
        let first = !self.ledger.has_failed();
        let error = self.ledger.fail_panic("device", &*payload);
        if first || self.stream.is_some() {
            log::error!("recorder failed: {error}");
        }
        if catch_unwind(AssertUnwindSafe(|| self.release())).is_err() {
            log::error!("releasing the stream panicked");
        }
        self.announce(error);
    }

    fn serve(&mut self) {
        let mut monitor = Monitor::new(self.ledger);
        loop {
            match self.inbox.recv_timeout(self.timeouts.watchdog_tick) {
                Ok(DeviceMsg::Platform(raw)) => {
                    if self.stream.is_some() {
                        let e = runtime_error(self.backend, self.ledger, raw);
                        self.ledger.fail(e);
                    }
                }
                Ok(DeviceMsg::Headset(hold)) => {
                    if let Some(s) = self.stream.as_mut() {
                        s.hold_headset(hold);
                    }
                }
                Ok(DeviceMsg::Failed) | Err(RecvTimeoutError::Timeout) => {}
                Ok(DeviceMsg::Close) | Err(RecvTimeoutError::Disconnected) => {
                    self.release();
                    return;
                }
            }
            if self.stream.is_some() && !self.ledger.has_failed() {
                monitor.tick(self.ledger, &self.timeouts);
            }
            self.poll_device();
            self.react_to_failure();
        }
    }

    fn poll_device(&mut self) {
        if self.ledger.has_failed() {
            return;
        }
        let Some(stream) = self.stream.as_mut() else {
            return;
        };
        if let Err(raw) = stream.check_device() {
            self.ledger
                .fail(runtime_error(self.backend, self.ledger, raw));
        }
    }

    fn react_to_failure(&mut self) {
        let Some(error) = self.ledger.failure() else {
            return;
        };
        if self.stream.is_none() {
            return;
        }
        log::log!(error.kind().failure_level(), "recorder failed: {error}");
        self.release();
        self.announce(error);
    }

    fn release(&mut self) {
        if let Some(stream) = self.stream.take() {
            let t0 = Instant::now();
            drop(stream);
            log::debug!("stream released in {:?}", t0.elapsed());
        }
    }

    /// Calls the failure handler (once) on a thread of its own.
    fn announce(&mut self, error: Error) {
        let Some(handler) = self.handler.take() else {
            return;
        };
        let spawned = thread::Builder::new()
            .name("ghostwriter-recorder-notify".into())
            .spawn(move || {
                if catch_unwind(AssertUnwindSafe(move || handler(error))).is_err() {
                    log::error!("the failure handler panicked");
                }
            });
        if let Err(e) = spawned {
            log::error!("cannot spawn the failure notification thread: {e}");
        }
    }
}
