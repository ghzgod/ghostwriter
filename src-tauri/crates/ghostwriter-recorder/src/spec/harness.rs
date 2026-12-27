use std::{
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};

use crate::backend::fake::FakeBackend;
use crate::backend::{DeviceFormat, InputSample, SampleFormat};
use crate::capture::engine::Timeouts;
use crate::{AudioChunk, Error, Recorder, RecorderConfig, Sink, Stopped};

pub const PATIENCE: Duration = Duration::from_secs(5);

pub fn bounds() -> Timeouts {
    Timeouts::for_tests(Duration::from_millis(2000))
}

pub fn mic(rate: u32, channels: u16) -> FakeBackend {
    mic_in(rate, channels, SampleFormat::F32)
}

pub fn mic_in(rate: u32, channels: u16, fmt: SampleFormat) -> FakeBackend {
    FakeBackend::new(DeviceFormat {
        sample_rate: rate,
        channels,
        sample_format: fmt,
    })
}

pub type Handler = Box<dyn FnOnce(Error) + Send + 'static>;

pub fn try_open<S: Sink>(
    mic: &FakeBackend,
    config: RecorderConfig,
    handler: Option<Handler>,
    t: Timeouts,
) -> Result<Recorder<S>, Error> {
    Recorder::from_backend(Arc::new(mic.clone()), config, handler, t)
}

pub fn open<S: Sink>(mic: &FakeBackend, config: RecorderConfig) -> Recorder<S> {
    try_open(mic, config, None, bounds()).expect("open")
}

pub fn open_watched<S: Sink>(
    mic: &FakeBackend,
    config: RecorderConfig,
    t: Timeouts,
) -> (Recorder<S>, mpsc::Receiver<Error>) {
    let (tx, rx) = mpsc::channel();
    let handler: Handler = Box::new(move |e| {
        let _ = tx.send(e);
    });
    (try_open(mic, config, Some(handler), t).expect("open"), rx)
}

pub fn until(what: &str, mut ready: impl FnMut() -> bool) {
    let limit = Instant::now() + PATIENCE;
    while !ready() {
        assert!(Instant::now() < limit, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(1));
    }
}

/// Starts a recording and lets the delivery thread take it up.
pub fn begin<S: Sink>(rec: &Recorder<S>, sink: S) {
    rec.start(sink).map_err(|e| e.error).expect("start");
    thread::sleep(Duration::from_millis(40));
}

/// Lets queued idle audio be drained before the next start, on a slow machine
/// too.
pub fn settle() {
    thread::sleep(Duration::from_millis(300));
}

/// Stops while delivering `last` as the block the callback is on when the
/// stop request lands.
pub fn end_with<S: Sink, T: InputSample>(
    rec: &Recorder<S>,
    mic: &FakeBackend,
    last: &[T],
) -> Result<Stopped<S>, Error> {
    thread::scope(|s| {
        let job = s.spawn(|| rec.stop());
        thread::sleep(Duration::from_millis(120));
        assert!(mic.push(last));
        job.join().unwrap()
    })
}

pub fn passthrough(fpc: usize) -> RecorderConfig {
    RecorderConfig {
        frames_per_chunk: Some(fpc),
        ..RecorderConfig::default()
    }
}

#[derive(Debug, Default)]
pub struct Keeper {
    pub chunks: Vec<(Vec<f32>, usize)>,
    pub rate: u32,
    pub channels: u16,
}

impl Keeper {
    pub fn real(&self) -> Vec<f32> {
        let ch = self.channels as usize;
        let mut out = Vec::new();
        for (s, v) in &self.chunks {
            out.extend_from_slice(&s[..v * ch]);
        }
        out
    }

    pub fn everything(&self) -> Vec<f32> {
        self.chunks.iter().flat_map(|(s, _)| s.clone()).collect()
    }

    pub fn frames(&self) -> usize {
        self.chunks.iter().map(|c| c.1).sum()
    }
}

impl Sink for Keeper {
    fn process_chunk(&mut self, c: AudioChunk<'_>) {
        self.rate = c.sample_rate;
        self.channels = c.channels;
        self.chunks.push((c.samples.to_vec(), c.valid_frames));
    }
}

pub fn ramp(from: usize, n: usize) -> Vec<f32> {
    (from..from + n)
        .map(|i| (i % 1000) as f32 / 1000.0 + 0.001)
        .collect()
}

pub fn next_failure(rx: &mpsc::Receiver<Error>) -> Error {
    match rx.recv_timeout(PATIENCE) {
        Ok(e) => e,
        Err(why) => panic!("no failure was reported: {why}"),
    }
}

pub fn expect_failure(rx: &mpsc::Receiver<Error>, kind: crate::ErrorKind) {
    let got = next_failure(rx).kind();
    assert!(got == kind, "failure was {got:?}, wanted {kind:?}");
}

pub fn expect_refused<S>(attempt: Result<(), crate::StartError<S>>, kind: crate::ErrorKind) {
    match attempt {
        Ok(()) => panic!("start was accepted, wanted {kind:?}"),
        Err(refused) => {
            let got = refused.error.kind();
            assert!(got == kind, "start failed with {got:?}, wanted {kind:?}");
        }
    }
}

/// Pushes a block that must be accepted (a stream is running).
pub fn feed<T: InputSample>(mic: &FakeBackend, block: &[T]) {
    let taken = mic.push(block);
    assert!(taken, "no stream was running");
}

pub fn nap(ms: u64) {
    thread::sleep(Duration::from_millis(ms));
}

pub fn open_as<S: Sink>(mic: &FakeBackend, config: RecorderConfig) -> Recorder<S> {
    open(mic, config)
}
