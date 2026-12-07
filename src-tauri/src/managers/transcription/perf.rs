//! Counters for one live stream, logged now and then and once more when it
//! ends.

use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use log::{debug, info};

/// Least time between two progress lines in the log.
const LOG_EVERY: Duration = Duration::from_secs(5);

/// Sample rate of the audio that is streamed.
const STREAM_RATE: f64 = 16_000.0;

/// Audio seconds decoded per second of compute; 0 when no compute is
/// recorded yet.
pub(super) fn real_time_factor(audio_secs: f64, compute_secs: f64) -> f64 {
    match compute_secs > 0.0 {
        true => audio_secs / compute_secs,
        false => 0.0,
    }
}

/// Where the model had got to after its latest update, in ms and a revision.
#[derive(Default, Clone, Copy)]
struct Progress {
    revision: i32,
    input_received_ms: i64,
    audio_committed_ms: i64,
    buffered_ms: i64,
}

pub(super) struct StreamPerf {
    frames: u64,
    emitted: u64,
    samples: u64,
    compute: Duration,
    last_log: Instant,
    latest: Progress,
}

pub(super) fn lock_perf(perf: &Mutex<StreamPerf>) -> MutexGuard<'_, StreamPerf> {
    perf.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl StreamPerf {
    pub(super) fn new() -> Self {
        StreamPerf {
            frames: 0,
            emitted: 0,
            samples: 0,
            compute: Duration::ZERO,
            last_log: Instant::now(),
            latest: Progress::default(),
        }
    }

    pub(super) fn record_feed(&mut self, samples: usize) {
        self.frames += 1;
        self.samples += samples as u64;
    }

    pub(super) fn record_compute(&mut self, elapsed: Duration) {
        self.compute += elapsed;
    }

    pub(super) fn record_update(&mut self, update: &transcribe_cpp::StreamUpdate) {
        self.latest = Progress {
            revision: update.revision,
            input_received_ms: update.input_received_ms,
            audio_committed_ms: update.audio_committed_ms,
            buffered_ms: update.buffered_ms,
        };
    }

    pub(super) fn record_emit(&mut self) {
        self.emitted += 1;
    }

    /// Logs a progress line unless one went out within [`LOG_EVERY`].
    pub(super) fn maybe_log(&mut self) {
        if self.last_log.elapsed() >= LOG_EVERY {
            self.last_log = Instant::now();
            debug!("Live preview perf: {}", self.summary());
        }
    }

    pub(super) fn log_finalized(&self, chars: usize) {
        info!(
            "Live preview finalized in {:.2}s of model compute: {}, {} chars",
            self.compute_secs(),
            self.summary(),
            chars
        );
    }

    fn summary(&self) -> String {
        let (audio, compute) = (self.audio_secs(), self.compute_secs());
        let Progress {
            revision,
            input_received_ms,
            audio_committed_ms,
            buffered_ms,
        } = self.latest;
        format!(
            "{audio:.2}s streamed audio, {compute:.2}s model compute ({:.2}x real-time), \
             input_received={:.2}s, committed_audio={:.2}s, buffered={buffered_ms}ms, \
             revision={revision}, {} frames fed, {} updates emitted",
            real_time_factor(audio, compute),
            input_received_ms as f64 / 1000.0,
            audio_committed_ms as f64 / 1000.0,
            self.frames,
            self.emitted,
        )
    }

    fn audio_secs(&self) -> f64 {
        self.samples as f64 / STREAM_RATE
    }

    fn compute_secs(&self) -> f64 {
        self.compute.as_secs_f64()
    }
}
