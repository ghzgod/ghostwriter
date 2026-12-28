//! State shared by the caller, the audio callback and the worker threads.

use std::any::Any;
use std::sync::{
    Mutex, OnceLock,
    atomic::{AtomicBool, AtomicU64, Ordering::SeqCst},
    mpsc::Sender,
};
use std::time::Instant;

use super::clock::Stamp;
use crate::backend::BackendError;
use crate::{Error, ErrorKind, InputDevice};

/// Lock-free counters and the pause handshake between callback and consumer.
#[derive(Default)]
pub(crate) struct Flags {
    pub pause_wanted: AtomicBool,
    pub pause_seen: AtomicBool,
    /// Every frame that found no room in the ring so far.
    pub lost_frames: AtomicU64,
    /// Every frame put in the ring so far.
    pub kept_frames: AtomicU64,
    /// A recording is being started: from here on no audio is thrown away
    /// before the consumer knows where it begins.
    pub starting: AtomicBool,
    pub callbacks: AtomicU64,
}

/// Messages for the thread that owns the platform stream.
pub(crate) enum DeviceMsg {
    Platform(BackendError),
    Failed,
    Close,
    Headset(bool),
}

pub(crate) struct Ledger {
    pub flags: Flags,
    pub beats: AtomicU64,
    /// Every overload the platform reported so far.
    pub xruns: AtomicU64,
    pub last_check: Mutex<Stamp>,
    recording_from: Mutex<Option<Instant>>,
    verdict: OnceLock<Error>,
    device: OnceLock<InputDevice>,
    stream_up: OnceLock<Instant>,
    mailbox: Sender<DeviceMsg>,
}

/// Where a recording begins: what the counters read when it was asked for.
#[derive(Clone, Copy, Default)]
pub(crate) struct Mark {
    pub kept: u64,
    pub lost: u64,
    pub xruns: u64,
}

impl Ledger {
    /// Holds on to all audio from here on and says where that is. What is lost
    /// after this belongs to the recording, also before the consumer hears of it.
    pub fn mark_start(&self) -> Mark {
        self.flags.starting.store(true, SeqCst);
        // The frames last: a callback in between counts as a loss too many,
        // never as one too few.
        let (xruns, lost) = (
            self.xruns.load(SeqCst),
            self.flags.lost_frames.load(SeqCst),
        );
        Mark {
            kept: self.flags.kept_frames.load(SeqCst),
            lost,
            xruns,
        }
    }

    pub fn new(mailbox: Sender<DeviceMsg>) -> Self {
        Self {
            flags: Flags::default(),
            beats: AtomicU64::new(0),
            xruns: AtomicU64::new(0),
            last_check: Mutex::new(Stamp::now()),
            recording_from: Mutex::new(None),
            verdict: OnceLock::new(),
            device: OnceLock::new(),
            stream_up: OnceLock::new(),
            mailbox,
        }
    }

    pub fn recording_from(&self) -> Option<Instant> {
        *self.recording_from.lock().unwrap()
    }

    pub fn set_recording_from(&self, when: Option<Instant>) {
        *self.recording_from.lock().unwrap() = when;
    }

    pub fn note_device(&self, device: InputDevice) {
        let _ = self.device.set(device);
    }

    pub fn note_stream_up(&self) {
        let _ = self.stream_up.set(Instant::now());
    }

    pub fn failure(&self) -> Option<Error> {
        self.verdict.get().cloned()
    }

    pub fn has_failed(&self) -> bool {
        self.verdict.get().is_some()
    }

    /// An error of this kind, tagged with the device and stream age if known.
    pub fn describe(&self, kind: ErrorKind) -> Error {
        let base = Error::new(kind);
        let base = match self.device.get() {
            Some(d) => base.with_device(d.clone()),
            None => base,
        };
        match self.stream_up.get() {
            Some(t0) => base.with_elapsed(t0.elapsed()),
            None => base,
        }
    }

    /// Records the first failure and wakes the device thread; returns the
    /// failure that stands, which may be an earlier one.
    pub fn fail(&self, error: Error) -> Error {
        if self.verdict.set(error).is_ok() {
            let _ = self.mailbox.send(DeviceMsg::Failed);
        }
        self.failure().expect("a failure was just recorded")
    }

    /// Fails the recorder with `kind` and `detail`, tagged like [`Ledger::describe`].
    pub fn fail_with(&self, kind: ErrorKind, detail: impl Into<String>) -> Error {
        self.fail(self.describe(kind).with_detail(detail))
    }

    /// Fails the recorder because the named thread panicked.
    pub fn fail_panic(&self, thread: &str, payload: &(dyn Any + Send)) -> Error {
        self.fail_with(
            ErrorKind::Processing,
            format!("the {thread} thread panicked: {}", panic_text(payload)),
        )
    }

    pub fn tell_device(&self, msg: DeviceMsg) {
        let _ = self.mailbox.send(msg);
    }
}

pub(crate) fn panic_text(payload: &(dyn Any + Send)) -> String {
    match (
        payload.downcast_ref::<&str>(),
        payload.downcast_ref::<String>(),
    ) {
        (Some(s), _) => (*s).to_owned(),
        (None, Some(s)) => s.clone(),
        _ => "non-string panic payload".to_owned(),
    }
}
