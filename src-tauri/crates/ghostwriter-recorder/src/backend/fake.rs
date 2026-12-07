//! A scripted backend for tests. The test thread acts as the platform's
//! audio thread: `push` runs the live stream's data callback right there.

use std::sync::{
    Arc, Condvar, Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
};

use super::{
    Backend, BackendError, BackendErrorKind, DataCallback, DeviceFormat, ErrorCallback,
    InputSample, InputStream, OpenDevice,
};
use crate::{InputDevice, Permission};

/// A latch a platform call can be parked on.
#[derive(Clone, Debug, Default)]
pub(crate) struct Gate(Arc<(Mutex<bool>, Condvar)>);

impl Gate {
    pub fn open(&self) {
        let (flag, cv) = &*self.0;
        *flag.lock().unwrap() = true;
        cv.notify_all();
    }

    pub fn wait(&self) {
        let (flag, cv) = &*self.0;
        drop(cv.wait_while(flag.lock().unwrap(), |open| !*open).unwrap());
    }
}

type Callbacks = (DataCallback, ErrorCallback);

struct Rig {
    device: InputDevice,
    format: DeviceFormat,
    live: Mutex<Option<Callbacks>>,
    open_error: Mutex<Option<BackendError>>,
    start_gate: Mutex<Option<Gate>>,
    teardown_gate: Mutex<Option<Gate>>,
    permission: Mutex<Permission>,
    holds: Mutex<Vec<bool>>,
    started: AtomicUsize,
    strict_denial: AtomicBool,
    unplugged: AtomicBool,
    buggy: AtomicBool,
}

/// One scripted device. Clones share it, so a test keeps a handle to drive
/// the stream a recorder opened.
#[derive(Clone)]
pub(crate) struct FakeBackend(Arc<Rig>);

impl FakeBackend {
    pub fn new(format: DeviceFormat) -> Self {
        let device = InputDevice {
            channels: Some(format.channels),
            name: String::from("Fake Mic"),
            id: String::from("fake:mic"),
            backend: String::from("Fake"),
            is_monitor: false,
            id_is_stable: true,
            is_default: true,
            occurrence: 0,
        };
        Self(Arc::new(Rig {
            device,
            format,
            live: Mutex::new(None),
            open_error: Mutex::new(None),
            start_gate: Mutex::new(None),
            teardown_gate: Mutex::new(None),
            permission: Mutex::new(Permission::Granted),
            holds: Mutex::new(Vec::new()),
            started: AtomicUsize::new(0),
            strict_denial: AtomicBool::new(false),
            unplugged: AtomicBool::new(false),
            buggy: AtomicBool::new(false),
        }))
    }

    /// Runs one data callback on this thread; false if nothing is streaming.
    pub fn push<T: InputSample>(&self, samples: &[T]) -> bool {
        let mut live = self.0.live.lock().unwrap();
        let Some((data, _)) = live.as_mut() else {
            return false;
        };
        data(T::wrap(samples));
        true
    }

    /// Runs the error callback; false if nothing is streaming.
    pub fn report_error(&self, error: BackendError) -> bool {
        let mut live = self.0.live.lock().unwrap();
        let Some((_, on_error)) = live.as_mut() else {
            return false;
        };
        on_error(error);
        true
    }

    pub fn fail_next_open(&self, error: BackendError) {
        *self.0.open_error.lock().unwrap() = Some(error);
    }

    pub fn hang_next_start(&self) -> Gate {
        let gate = Gate::default();
        *self.0.start_gate.lock().unwrap() = Some(gate.clone());
        gate
    }

    pub fn hang_teardown(&self) -> Gate {
        let gate = Gate::default();
        *self.0.teardown_gate.lock().unwrap() = Some(gate.clone());
        gate
    }

    pub fn set_permission(&self, permission: Permission) {
        *self.0.permission.lock().unwrap() = permission;
    }

    /// Makes denial fail the stream (WASAPI style) rather than go silent.
    pub fn set_denial_fails_stream(&self) {
        self.0.strict_denial.store(true, SeqCst);
    }

    /// The device goes away but its stream is left running (PulseAudio).
    pub fn remove_device(&self) {
        self.0.unplugged.store(true, SeqCst);
    }

    pub fn panic_in_check_device(&self) {
        self.0.buggy.store(true, SeqCst);
    }

    pub fn is_streaming(&self) -> bool {
        self.0.live.lock().unwrap().is_some()
    }

    pub fn headset_holds(&self) -> Vec<bool> {
        self.0.holds.lock().unwrap().clone()
    }

    pub fn streams_started(&self) -> usize {
        self.0.started.load(SeqCst)
    }
}

impl Backend for FakeBackend {
    fn denial_is_silent(&self) -> bool {
        !self.0.strict_denial.load(SeqCst)
    }

    fn permission_status(&self) -> Permission {
        *self.0.permission.lock().unwrap()
    }

    fn list_input_devices(&self) -> Result<Vec<InputDevice>, BackendError> {
        Ok(vec![self.0.device.clone()])
    }

    fn open_device(&self, id: Option<&str>) -> Result<Box<dyn OpenDevice>, BackendError> {
        if let Some(e) = self.0.open_error.lock().unwrap().take() {
            return Err(e);
        }
        match id {
            Some(wanted) if wanted != self.0.device.id => Err(BackendError::new(
                BackendErrorKind::DeviceNotAvailable,
                format!("No input device with ID {id:?}"),
            )),
            _ => Ok(Box::new(Candidate(self.clone()))),
        }
    }
}

struct Candidate(FakeBackend);

impl OpenDevice for Candidate {
    fn info(&self) -> &InputDevice {
        &(self.0).0.device
    }

    fn format(&self) -> DeviceFormat {
        (self.0).0.format
    }

    fn start(
        self: Box<Self>,
        data: DataCallback,
        error: ErrorCallback,
    ) -> Result<Box<dyn InputStream>, BackendError> {
        let rig = &(self.0).0;
        let parked = rig.start_gate.lock().unwrap().take();
        if let Some(gate) = parked {
            gate.wait();
        }
        let mut live = rig.live.lock().unwrap();
        if live.is_some() {
            return Err(BackendError::new(
                BackendErrorKind::DeviceBusy,
                "the fake runs one stream at a time",
            ));
        }
        *live = Some((data, error));
        rig.started.fetch_add(1, SeqCst);
        drop(live);
        Ok(Box::new(Running(self.0)))
    }
}

struct Running(FakeBackend);

impl InputStream for Running {
    fn hold_headset(&mut self, hold: bool) {
        (self.0).0.holds.lock().unwrap().push(hold);
    }

    fn check_device(&mut self) -> Result<(), BackendError> {
        let rig = &(self.0).0;
        if rig.buggy.load(SeqCst) {
            panic!("fake backend bug");
        }
        if rig.unplugged.load(SeqCst) {
            return Err(BackendError::new(
                BackendErrorKind::DeviceNotAvailable,
                "the fake device was removed",
            ));
        }
        Ok(())
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let rig = &(self.0).0;
        let parked = rig.teardown_gate.lock().unwrap().take();
        if let Some(gate) = parked {
            gate.wait();
        }
        *rig.live.lock().unwrap() = None;
    }
}
