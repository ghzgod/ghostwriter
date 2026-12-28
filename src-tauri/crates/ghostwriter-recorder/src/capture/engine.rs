//! The recorder engine. Three threads cooperate: the device thread owns the
//! platform stream, the delivery thread runs the sink, and a short-lived
//! thread calls the failure handler.

use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, Condvar, Mutex, atomic::Ordering, mpsc},
    thread::{self, JoinHandle, ThreadId},
    time::{Duration, Instant},
};

use super::bringup::{self, Opened};
use super::courier::{self, Order};
use super::ledger::{DeviceMsg, Ledger};
use super::mapping::{access_denied, denied_silently};
use super::monitor::check_freeze_at_stop;
use super::supervisor::{Handler, Supervisor};
use crate::backend::Backend;
use crate::{Error, ErrorKind, RecorderConfig, RecorderInfo, Sink, StartError, Stopped};

#[derive(Clone, Copy, Debug)]
pub(crate) struct Timeouts {
    /// Overall deadline of `stop`; longer than `pause_ack`.
    pub stop: Duration,
    /// Callback acknowledging the stop's pause.
    pub pause_ack: Duration,
    /// Watchdog period.
    pub watchdog_tick: Duration,
    /// Silence after open before `NoAudio`.
    pub no_audio: Duration,
    /// Callback silence during a recording before `Stalled`.
    pub stall: Duration,
    /// Delivery thread progress before `SinkStalled`.
    pub heartbeat: Duration,
    /// Platform stream build and start.
    pub open: Duration,
    /// Platform stream teardown.
    pub close: Duration,
    /// Delivery thread leaving the sink at close.
    pub delivery_exit: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        let secs = Duration::from_secs;
        let mut t = Timeouts {
            watchdog_tick: Duration::from_millis(50),
            stop: secs(5),
            pause_ack: secs(2),
            heartbeat: secs(10),
            stall: secs(5),
            no_audio: secs(10),
            delivery_exit: secs(1),
            close: secs(5),
            open: secs(10),
        };
        t.watchdog_tick = t.watchdog_tick.max(Duration::from_millis(1));
        t
    }
}

#[cfg(any(test, feature = "test-backend"))]
impl Timeouts {
    /// Tight bounds for tests: `open` and `close` both wait `open`, the
    /// watchdog bounds a slow machine could trip are pushed out a minute so
    /// the test decides when audio arrives.
    pub(crate) fn for_tests(open: Duration) -> Self {
        let minute = Duration::from_secs(60);
        Timeouts {
            open,
            close: open,
            delivery_exit: Duration::from_millis(500),
            no_audio: minute,
            stall: minute,
            heartbeat: minute,
            pause_ack: Duration::from_millis(500),
            stop: Duration::from_secs(2),
            watchdog_tick: Duration::from_millis(5),
        }
    }
}

/// A flag that flips when its guard is dropped, with a bounded wait.
#[derive(Clone, Default)]
struct Latch(Arc<(Mutex<bool>, Condvar)>);

struct LatchGuard(Latch);

impl Latch {
    fn guard(&self) -> LatchGuard {
        LatchGuard(self.clone())
    }

    fn wait(&self, limit: Duration) -> bool {
        let (lock, cv) = &*self.0;
        let (open, _) = cv
            .wait_timeout_while(lock.lock().unwrap(), limit, |done| !*done)
            .unwrap();
        *open
    }
}

impl Drop for LatchGuard {
    fn drop(&mut self) {
        let (lock, cv) = &*(self.0).0;
        *lock.lock().unwrap() = true;
        cv.notify_all();
    }
}

enum Outcome {
    Waiting,
    Ready(Result<Opened, Error>),
    Abandoned,
}

/// The device thread's hand-off to `open`. Dropping it unfulfilled reports
/// that the thread died.
struct Rendezvous {
    slot: Mutex<Outcome>,
    wake: Condvar,
}

impl Rendezvous {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            slot: Mutex::new(Outcome::Waiting),
            wake: Condvar::new(),
        })
    }

    /// Returns false if the opener already gave up.
    fn deliver(&self, result: Result<Opened, Error>) -> bool {
        let mut slot = self.slot.lock().unwrap();
        if matches!(*slot, Outcome::Abandoned) {
            return false;
        }
        *slot = Outcome::Ready(result);
        self.wake.notify_all();
        true
    }
}

struct DeliverOnDrop(Arc<Rendezvous>);

impl Drop for DeliverOnDrop {
    fn drop(&mut self) {
        let mut slot = self.0.slot.lock().unwrap();
        if matches!(*slot, Outcome::Waiting) {
            *slot = Outcome::Ready(Err(Error::new(ErrorKind::Processing)
                .with_detail("the device thread exited during open")));
            self.0.wake.notify_all();
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    Idle,
    Recording,
    Stopping,
}

struct Workers {
    device: JoinHandle<()>,
    device_done: Latch,
    delivery: JoinHandle<()>,
    delivery_done: Latch,
}

pub(crate) struct Engine<S> {
    pub(crate) ledger: Arc<Ledger>,
    backend: Arc<dyn Backend>,
    info: RecorderInfo,
    orders: mpsc::Sender<Order<S>>,
    sink_thread: ThreadId,
    slot: Mutex<Slot>,
    workers: Mutex<Option<Workers>>,
    timeouts: Timeouts,
    take_headset: bool,
}

fn spawn_failure(e: std::io::Error) -> String {
    format!("cannot spawn a thread: {e}")
}

impl<S> Engine<S>
where
    S: Sink,
{
    pub fn open(
        backend: Arc<dyn Backend>,
        config: RecorderConfig,
        handler: Option<Handler>,
        timeouts: Timeouts,
    ) -> Result<Engine<S>, Error> {
        let t0 = Instant::now();
        assert!(
            timeouts.stop > timeouts.pause_ack,
            "stop's deadline must exceed the pause-acknowledgement bound"
        );
        bringup::precheck(&config)?;
        let take_headset = config.take_headset;

        let (mail_tx, mail_rx) = mpsc::channel();
        let ledger = Arc::new(Ledger::new(mail_tx.clone()));
        let meeting = Rendezvous::new();
        let device_done = Latch::default();

        let device = {
            let (ledger, meeting, backend) = (
                Arc::clone(&ledger),
                Arc::clone(&meeting),
                Arc::clone(&backend),
            );
            let done = device_done.guard();
            thread::Builder::new()
                .name("ghostwriter-recorder-device".into())
                .spawn(move || {
                    let _done = done;
                    let _fallback = DeliverOnDrop(Arc::clone(&meeting));
                    let result = bringup::open_stream(&*backend, &config, &ledger, &timeouts);
                    let (stream, opened) = match result {
                        Ok(pair) => pair,
                        Err(e) => {
                            meeting.deliver(Err(e));
                            return;
                        }
                    };
                    if !meeting.deliver(Ok(opened)) {
                        log::warn!("the platform finished opening a stream after open timed out; releasing it");
                        drop(stream);
                        log::debug!("released the late-opened stream");
                        return;
                    }
                    Supervisor {
                        backend: &*backend,
                        stream: Some(stream),
                        ledger: &ledger,
                        inbox: mail_rx,
                        timeouts,
                        handler,
                    }
                    .run();
                })
                .map_err(|e| Error::new(ErrorKind::Backend).with_detail(spawn_failure(e)))?
        };

        let ready = {
            let guard = meeting.slot.lock().unwrap();
            let (mut guard, _) = meeting
                .wake
                .wait_timeout_while(guard, timeouts.open, |o| matches!(o, Outcome::Waiting))
                .unwrap();
            match std::mem::replace(&mut *guard, Outcome::Abandoned) {
                Outcome::Ready(r) => r,
                _ => {
                    drop(guard);
                    let error = ledger
                        .describe(ErrorKind::OpenTimedOut)
                        .with_detail(format!(
                            "no result within {:.1} s",
                            timeouts.open.as_secs_f64()
                        ));
                    log::warn!(
                        "{error}; the opening thread is detached and will release the stream if the platform call ever completes"
                    );
                    return Err(error);
                }
            }
        };
        let Opened { info, feed } = match ready {
            Ok(o) => o,
            Err(error) => {
                let _ = device.join();
                log::warn!("open failed: {error}");
                return Err(error);
            }
        };

        let (orders, order_rx) = mpsc::channel();
        let delivery_done = Latch::default();
        let delivery = {
            let ledger = Arc::clone(&ledger);
            let done = delivery_done.guard();
            thread::Builder::new()
                .name("ghostwriter-recorder-delivery".into())
                .spawn(move || {
                    let _done = done;
                    let job = AssertUnwindSafe(|| courier::run(feed, &ledger, order_rx));
                    if let Err(p) = catch_unwind(job) {
                        ledger.fail_panic("delivery", &*p);
                    }
                })
        };
        let delivery = match delivery {
            Ok(h) => h,
            Err(e) => {
                ledger.tell_device(DeviceMsg::Close);
                return Err(ledger
                    .describe(ErrorKind::Backend)
                    .with_detail(spawn_failure(e)));
            }
        };

        log::info!(
            "opened {} ({}) in {} ms at {} Hz, {} ch; delivering {} Hz, {} ch, {}-frame chunks",
            info.device.name,
            info.device.backend,
            t0.elapsed().as_millis(),
            info.device_format.sample_rate,
            info.device_format.channels,
            info.format.sample_rate,
            info.format.channels,
            info.frames_per_chunk
        );
        Ok(Self {
            ledger,
            backend,
            info,
            orders,
            sink_thread: delivery.thread().id(),
            slot: Mutex::new(Slot::Idle),
            workers: Mutex::new(Some(Workers {
                device,
                device_done,
                delivery,
                delivery_done,
            })),
            timeouts,
            take_headset,
        })
    }

    pub fn info(&self) -> &RecorderInfo {
        &self.info
    }

    pub fn start(&self, sink: S) -> Result<(), StartError<S>> {
        let mut slot = self.slot.lock().unwrap();
        let refuse = |error: Error, sink: S| Err(StartError { error, sink });
        if *slot != Slot::Idle {
            return refuse(Error::new(ErrorKind::AlreadyRecording), sink);
        }
        if let Some(error) = self.ledger.failure() {
            return refuse(error, sink);
        }
        if denied_silently(&*self.backend) {
            let error = self.ledger.fail(access_denied(&self.ledger));
            return refuse(error, sink);
        }
        // What the callback had written by now was said before the recording.
        // The consumer looks at the two in the other order (`toss_idle`).
        let flags = &self.ledger.flags;
        flags.starting.store(true, Ordering::SeqCst);
        let from = flags.kept_frames.load(Ordering::SeqCst);
        if let Err(mpsc::SendError(Order::Begin(sink, ..))) =
            self.orders.send(Order::Begin(sink, Instant::now(), from))
        {
            let error = self.ledger.fail(self.gone());
            return refuse(error, sink);
        }
        *slot = Slot::Recording;
        self.ledger.set_recording_from(Some(Instant::now()));
        if self.take_headset {
            self.ledger.tell_device(DeviceMsg::Headset(true));
        }
        Ok(())
    }

    fn gone(&self) -> Error {
        self.ledger
            .describe(ErrorKind::Processing)
            .with_detail("the delivery thread exited")
    }

    pub fn stop(&self) -> Result<Stopped<S>, Error> {
        if thread::current().id() == self.sink_thread {
            log::warn!("stop called from inside the sink; the recording continues");
            return Err(Error::new(ErrorKind::StopFromSink));
        }
        {
            let mut slot = self.slot.lock().unwrap();
            if *slot != Slot::Recording {
                return Err(Error::new(ErrorKind::NotRecording));
            }
            *slot = Slot::Stopping;
        }
        check_freeze_at_stop(&self.ledger, &self.timeouts);
        let result = self.collect();
        if self.take_headset {
            self.ledger.tell_device(DeviceMsg::Headset(false));
        }
        self.ledger.set_recording_from(None);
        *self.slot.lock().unwrap() = Slot::Idle;
        result
    }

    fn collect(&self) -> Result<Stopped<S>, Error> {
        if let Some(error) = self.ledger.failure() {
            if error.kind() == ErrorKind::SinkStalled {
                return Err(error);
            }
        }
        let (reply, answer) = mpsc::channel();
        if self.orders.send(Order::End(reply)).is_err() {
            return Err(self.ledger.fail(self.gone()));
        }
        match answer.recv_timeout(self.timeouts.stop) {
            Ok(done) => Ok(done),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let stalled = self
                    .ledger
                    .describe(ErrorKind::SinkStalled)
                    .with_detail(format!(
                        "stop did not complete within {:.1} s",
                        self.timeouts.stop.as_secs_f64()
                    ));
                let standing = self.ledger.fail(stalled.clone());
                if standing.kind() != ErrorKind::SinkStalled {
                    log::error!("recording lost: {stalled}");
                }
                Err(standing)
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(self
                .ledger
                .failure()
                .unwrap_or_else(|| self.ledger.fail(self.gone()))),
        }
    }
}

impl<S> Engine<S> {
    /// Discards any recording, releases the stream and waits (bounded) for
    /// both threads. Safe to call twice.
    pub fn shutdown(&self) -> Result<(), Error> {
        let Some(w) = self.workers.lock().unwrap().take() else {
            return Ok(());
        };
        let _ = self.orders.send(Order::Quit);
        self.ledger.tell_device(DeviceMsg::Close);

        let outcome = if w.device_done.wait(self.timeouts.close) {
            let _ = w.device.join();
            Ok(())
        } else {
            let error = self
                .ledger
                .describe(ErrorKind::CloseTimedOut)
                .with_detail(format!(
                    "the platform did not release the stream within {:.1} s",
                    self.timeouts.close.as_secs_f64()
                ));
            log::warn!(
                "{error}; the device thread is detached and the stream may stay open until the process exits"
            );
            Err(error)
        };

        if w.delivery.thread().id() == thread::current().id() {
            log::debug!("closed from inside the sink; the delivery thread exits after it returns");
        } else if w.delivery_done.wait(self.timeouts.delivery_exit) {
            let _ = w.delivery.join();
        } else {
            log::warn!("the delivery thread is still inside the sink; it is detached");
        }
        if outcome.is_ok() {
            log::debug!("recorder closed");
        }
        outcome
    }
}
