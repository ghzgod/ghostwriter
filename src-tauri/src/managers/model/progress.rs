//! Turning transfer byte counts into `model-download-progress` events.

use super::download::{RateMeter, PROGRESS_THROTTLE, PROGRESS_TICK};
use super::DownloadProgress;
use hf_hub::api::tokio::Progress;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tauri::{AppHandle, Emitter};

/// Download id a standalone language detector transfer reports under, for
/// progress, completion and cancellation alike.
pub const LANGUAGE_DETECTOR_ID: &str = concat!("language", "-detector");

/// Where one file's progress is reported: under `model_id`, counting from
/// `offset`, against `total` (when unset: `offset` plus the file's own size).
/// Two files can thereby fill a single bar.
#[derive(Clone)]
pub(super) struct ProgressTarget {
    pub total: Option<u64>,
    pub offset: u64,
    pub model_id: String,
}

impl ProgressTarget {
    pub(super) fn own(model_id: &str) -> Self {
        ProgressTarget {
            model_id: model_id.to_owned(),
            offset: 0,
            total: None,
        }
    }

    pub(super) fn progress(
        &self,
        downloaded: u64,
        file_total: u64,
        bytes_per_sec: Option<f64>,
    ) -> DownloadProgress {
        let done = self.offset + downloaded;
        let total = self.total.unwrap_or(self.offset + file_total).max(done);
        DownloadProgress::new(self.model_id.clone(), done, total, bytes_per_sec)
    }
}

/// `(downloaded, total, bytes_per_sec)` ready to be turned into an event.
pub(super) type Reading = (u64, u64, Option<f64>);

/// The bookkeeping behind hf-hub's callbacks, free of any app handle.
pub(super) struct HubFeed {
    total: u64,
    downloaded: u64,
    /// Absent until the resume offset has arrived.
    meter: Option<RateMeter>,
    emitted_at: Instant,
    alive_at: Instant,
}

impl HubFeed {
    pub(super) fn at(now: Instant) -> Self {
        HubFeed {
            total: 0,
            downloaded: 0,
            meter: None,
            emitted_at: now,
            alive_at: now,
        }
    }

    pub(super) fn begin(&mut self, size: u64, now: Instant) {
        self.total = size;
        self.downloaded = 0;
        self.meter = None;
        self.alive_at = now;
    }

    /// The first call after `begin` carries the bytes already on disk, not
    /// transfer: they become the meter's baseline and go out immediately so
    /// the bar does not flash 0%.
    pub(super) fn advance(&mut self, size: u64, now: Instant) -> Option<Reading> {
        self.alive_at = now;
        if self.meter.is_none() {
            self.downloaded = size;
            self.meter = Some(RateMeter::new(size));
            self.emitted_at = now;
            return Some((size, self.total, None));
        }
        self.downloaded = self.downloaded.saturating_add(size);
        let finished = self.total > 0 && self.downloaded >= self.total;
        let quiet = now.duration_since(self.emitted_at) < PROGRESS_THROTTLE;
        if quiet && !finished {
            return None;
        }
        Some(self.read(now))
    }

    /// A reading during a lull, so the rate decays instead of freezing.
    pub(super) fn lull(&mut self, now: Instant) -> Option<Reading> {
        if self.meter.is_none() || now.duration_since(self.emitted_at) < PROGRESS_TICK {
            return None;
        }
        Some(self.read(now))
    }

    fn read(&mut self, now: Instant) -> Reading {
        self.emitted_at = now;
        let rate = self
            .meter
            .as_mut()
            .and_then(|m| m.sample(self.downloaded, now));
        (self.downloaded, self.total, rate)
    }

    fn last_byte_count(&self) -> u64 {
        self.total.max(self.downloaded)
    }
}

/// hf-hub clones its reporter, so the feed is shared.
#[derive(Clone)]
pub(super) struct HubReporter {
    app: AppHandle,
    target: ProgressTarget,
    feed: Arc<Mutex<HubFeed>>,
}

impl HubReporter {
    pub(super) fn new(app: AppHandle, target: ProgressTarget) -> Self {
        HubReporter {
            app,
            target,
            feed: Arc::new(Mutex::new(HubFeed::at(Instant::now()))),
        }
    }

    /// When the transfer last showed any sign of life.
    pub(super) fn alive_at(&self) -> Instant {
        self.feed.lock().unwrap().alive_at
    }

    /// Called by the stall watchdog on every wake.
    pub(super) fn tick(&self) {
        let reading = self.feed.lock().unwrap().lull(Instant::now());
        self.publish(reading);
    }

    fn publish(&self, reading: Option<Reading>) {
        if let Some((done, total, rate)) = reading {
            let _ = self.app.emit(
                "model-download-progress",
                self.target.progress(done, total, rate),
            );
        }
    }
}

impl Progress for HubReporter {
    async fn init(&mut self, size: usize, _filename: &str) {
        self.feed.lock().unwrap().begin(size as u64, Instant::now());
    }

    async fn update(&mut self, size: usize) {
        let reading = self
            .feed
            .lock()
            .unwrap()
            .advance(size as u64, Instant::now());
        self.publish(reading);
    }

    async fn finish(&mut self) {
        let end = self.feed.lock().unwrap().last_byte_count();
        self.publish(Some((end, end, None)));
    }
}
