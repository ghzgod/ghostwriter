//! The delivery thread: empties the ring, shapes audio into chunks and runs
//! the application's sink.

use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, atomic::Ordering::*, mpsc},
    time::{Duration, Instant},
};

use rtrb::Consumer;

use super::ledger::{Ledger, panic_text};
use super::shaper::Shaper;
use crate::{AudioChunk, EndReason, ErrorKind, Sink, Stopped};

const IDLE_WAIT: Duration = Duration::from_millis(10);
const SLICE: Duration = Duration::from_millis(50);

pub(crate) enum Order<S> {
    Begin(S, Instant),
    End(mpsc::Sender<Stopped<S>>),
    Quit,
}

/// Everything the thread owns, assembled when the device opens.
pub(crate) struct Feed {
    pub ring: Consumer<f32>,
    pub shaper: Shaper,
    pub in_hz: u32,
    pub width: usize,
    pub out_hz: u32,
    pub pause_wait: Duration,
}

/// Counters for one recording, used for the closing log line.
struct Tally {
    began: Instant,
    first_chunk: Option<Duration>,
    lost: u64,
    episodes: u32,
    frames_in: u64,
    frames_out: u64,
    quiet_run: u64,
    longest_quiet: u64,
    heard: bool,
}

impl Tally {
    fn new() -> Self {
        Self {
            began: Instant::now(),
            first_chunk: None,
            lost: 0,
            episodes: 0,
            frames_in: 0,
            frames_out: 0,
            quiet_run: 0,
            longest_quiet: 0,
            heard: false,
        }
    }

    fn scan(&mut self, raw: &[f32], width: usize) {
        for frame in raw.chunks_exact(width) {
            if frame.iter().any(|&x| x != 0.0) {
                self.longest_quiet = self.longest_quiet.max(self.quiet_run);
                self.quiet_run = 0;
                self.heard = true;
            } else {
                self.quiet_run += 1;
            }
        }
    }
}

struct Take<S> {
    sink: S,
    tally: Tally,
}

enum Phase<S> {
    Idle,
    Live(Take<S>),
    Over(Take<S>, EndReason),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
    Keep,
    Toss,
}

struct Courier<S> {
    ledger: Arc<Ledger>,
    feed_shaper: Shaper,
    width: usize,
    in_hz: u32,
    out_hz: u32,
    slice_samples: usize,
    pause_wait: Duration,
    up_since: Instant,
    heard_first: bool,
    phase: Phase<S>,
}

pub(crate) fn run<S: Sink>(feed: Feed, ledger: &Arc<Ledger>, orders: mpsc::Receiver<Order<S>>) {
    let Feed {
        mut ring,
        shaper,
        in_hz,
        width,
        out_hz,
        pause_wait,
    } = feed;
    let per_slice = (in_hz as u128 * SLICE.as_millis() / 1000).max(1) as usize * width;
    let mut c = Courier {
        ledger: Arc::clone(ledger),
        feed_shaper: shaper,
        width,
        in_hz,
        out_hz,
        slice_samples: per_slice,
        pause_wait,
        up_since: Instant::now(),
        heard_first: false,
        phase: Phase::Idle,
    };
    loop {
        c.ledger.beats.fetch_add(1, Relaxed);
        let mut next = match next_order(&orders, ring.slots() == 0) {
            Some(o) => o,
            None => return,
        };
        while let Some(order) = next {
            match order {
                Order::Begin(sink, sent) => c.begin(sink, sent, ring.slots() > 0),
                Order::End(reply) => {
                    if let Some(done) = c.conclude(&mut ring) {
                        let _ = reply.send(done);
                    }
                }
                Order::Quit => {
                    c.ledger.flags.pause_wanted.store(true, Release);
                    if !matches!(c.phase, Phase::Idle) {
                        log::debug!("recorder closed during a recording; discarded it");
                    }
                    return;
                }
            }
            next = match next_order(&orders, false) {
                Some(o) => o,
                None => return,
            };
        }

        if let (Some(err), true) = (c.ledger.failure(), c.is_live()) {
            c.drain_rest(&mut ring);
            c.flush_shaper();
            c.close_with(EndReason::RecorderFailed(err));
        }
        let mode = if c.is_live() { Use::Keep } else { Use::Toss };
        c.drain(&mut ring, mode, usize::MAX);
        let lost = c.take_loss();
        if c.is_live() {
            c.count_loss(lost);
        }
    }
}

/// Waits for the next order: with `block`, briefly if none is queued; without,
/// not at all. `None` means the sender is gone.
fn next_order<S>(orders: &mpsc::Receiver<Order<S>>, block: bool) -> Option<Option<Order<S>>> {
    if block {
        match orders.recv_timeout(IDLE_WAIT) {
            Ok(o) => Some(Some(o)),
            Err(mpsc::RecvTimeoutError::Timeout) => Some(None),
            Err(mpsc::RecvTimeoutError::Disconnected) => None,
        }
    } else {
        match orders.try_recv() {
            Ok(o) => Some(Some(o)),
            Err(mpsc::TryRecvError::Empty) => Some(None),
            Err(mpsc::TryRecvError::Disconnected) => None,
        }
    }
}

impl<S: Sink> Courier<S> {
    fn is_live(&self) -> bool {
        matches!(self.phase, Phase::Live(_))
    }

    fn begin(&mut self, sink: S, sent: Instant, queued: bool) {
        log::debug!(
            "start applied {:?} after it was sent; the recording begins with {} audio",
            sent.elapsed(),
            if queued { "the queued" } else { "the next" }
        );
        self.ledger.flags.lost_frames.store(0, Release);
        self.ledger.xruns.store(0, Relaxed);
        self.feed_shaper.reset();
        let take = Take {
            sink,
            tally: Tally::new(),
        };
        self.phase = match self.ledger.failure() {
            Some(err) => Phase::Over(take, EndReason::RecorderFailed(err)),
            None => Phase::Live(take),
        };
    }

    /// Moves a live recording to the ended state; a first reason sticks.
    fn close_with(&mut self, reason: EndReason) {
        if let Phase::Live(_) = self.phase {
            if let Phase::Live(take) = std::mem::replace(&mut self.phase, Phase::Idle) {
                self.phase = Phase::Over(take, reason);
            }
        }
    }

    /// Frames the callback dropped since the last call.
    fn take_loss(&self) -> u64 {
        self.ledger.flags.lost_frames.swap(0, AcqRel)
    }

    fn count_loss(&mut self, frames: u64) {
        let take = match &mut self.phase {
            Phase::Live(t) | Phase::Over(t, _) => t,
            Phase::Idle => return,
        };
        if frames == 0 {
            return;
        }
        take.tally.lost = take.tally.lost.saturating_add(frames);
        take.tally.episodes += 1;
        if take.tally.episodes == 1 {
            log::warn!(
                "microphone capture ring dropped {frames} frames; continuing the active recording"
            );
        }
    }

    fn drain(&mut self, ring: &mut Consumer<f32>, mode: Use, cap: usize) -> usize {
        self.ledger.beats.fetch_add(1, Relaxed);
        let limit = cap.min(self.slice_samples);
        let usable = ring.slots().min(limit);
        let usable = usable - usable % self.width;
        if usable == 0 {
            return 0;
        }
        let block = ring.read_chunk(usable).expect("counted slots are readable");
        let (a, b) = block.as_slices();
        for part in [a, b] {
            if !part.is_empty() {
                self.handle_raw(part, mode);
            }
        }
        block.commit_all();
        usable
    }

    fn handle_raw(&mut self, raw: &[f32], mode: Use) {
        if !self.heard_first {
            self.heard_first = true;
            log::debug!(
                "first audio arrived {:?} after the stream started",
                self.up_since.elapsed()
            );
        }
        if mode == Use::Toss {
            return;
        }
        let width = self.width;
        let Phase::Live(take) = &mut self.phase else {
            return;
        };
        take.tally.frames_in += (raw.len() / width) as u64;
        take.tally.scan(raw, width);
        self.with_take(|shaper, emit| shaper.push(raw, emit));
    }

    fn flush_shaper(&mut self) {
        self.with_take(|shaper, emit| shaper.finish(emit));
    }

    /// Runs `feed` on the shaper, handing each chunk it emits to the live
    /// take's sink; does nothing unless a recording is live.
    fn with_take(
        &mut self,
        feed: impl FnOnce(
            &mut Shaper,
            &mut dyn FnMut(&[f32], usize),
        ) -> Result<(), super::shaper::ShapeError>,
    ) {
        let (width, out_hz) = (self.width, self.out_hz);
        let Phase::Live(take) = &mut self.phase else {
            return;
        };
        let mut crash = None;
        let outcome = feed(&mut self.feed_shaper, &mut |samples, valid| {
            hand_over(take, &mut crash, samples, valid, (out_hz, width as u16));
        });
        self.settle(crash, outcome);
    }

    fn settle(&mut self, crash: Option<String>, outcome: Result<(), super::shaper::ShapeError>) {
        if let Some(msg) = crash {
            self.close_with(EndReason::SinkPanicked(msg));
        }
        if let Err(e) = outcome {
            let err = self.ledger.fail_with(ErrorKind::Processing, e.to_string());
            self.close_with(EndReason::RecorderFailed(err));
        }
    }

    /// Empties what is in the ring now; a failed stream may still be writing.
    fn drain_rest(&mut self, ring: &mut Consumer<f32>) {
        let mut left = ring.slots();
        while left > 0 {
            let n = self.drain(ring, Use::Keep, left);
            if n == 0 {
                break;
            }
            left -= n;
        }
        self.count_loss(self.take_loss());
    }

    /// Pause handshake: let one boundary block through, draining until the
    /// callback confirms. Returns whether it was confirmed.
    fn pause_callback(&mut self, ring: &mut Consumer<f32>) -> bool {
        if self.ledger.has_failed() {
            return false;
        }
        let flags = &self.ledger.flags;
        flags.pause_seen.store(false, Relaxed);
        flags.pause_wanted.store(true, Release);
        let t0 = Instant::now();
        loop {
            if self.ledger.flags.pause_seen.load(Acquire) {
                return true;
            }
            if self.ledger.has_failed() {
                return false;
            }
            if t0.elapsed() >= self.pause_wait {
                self.ledger.fail_with(
                    ErrorKind::Stalled,
                    format!(
                        "the audio callback did not run for {:.1} s while stopping",
                        self.pause_wait.as_secs_f64()
                    ),
                );
                return false;
            }
            if self.drain(ring, Use::Keep, usize::MAX) == 0 {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    fn conclude(&mut self, ring: &mut Consumer<f32>) -> Option<Stopped<S>> {
        if matches!(self.phase, Phase::Idle) {
            return None;
        }
        if self.is_live() {
            let lost = self.ledger.flags.lost_frames.swap(0, AcqRel);
            self.count_loss(lost);
            let confirmed = self.pause_callback(ring);
            self.drain_rest(ring);
            self.flush_shaper();
            if confirmed {
                self.ledger.flags.pause_seen.store(false, Relaxed);
                self.ledger.flags.pause_wanted.store(false, Release);
            }
        }
        let standing = self.ledger.failure();
        let (take, reason) = match std::mem::replace(&mut self.phase, Phase::Idle) {
            Phase::Over(t, r) => (t, r),
            Phase::Live(t) => (
                t,
                standing.map_or(EndReason::StopCalled, EndReason::RecorderFailed),
            ),
            Phase::Idle => return None,
        };
        self.report(&take.tally);
        announce(&take.tally, &reason);
        Some(Stopped {
            sink: take.sink,
            end_reason: reason,
            dropped_frames: take.tally.lost,
        })
    }

    fn report(&self, t: &Tally) {
        let rate = self.in_hz as f64;
        let longest = t.longest_quiet.max(t.quiet_run);
        if t.frames_in > 0 && !t.heard {
            log::warn!(
                "the whole recording ({:.1} s) was exact digital silence: microphone access denied, a muted device, or a stale stream",
                t.frames_in as f64 / rate
            );
        } else if longest >= self.in_hz as u64 {
            log::debug!(
                "the recording contained {:.1} s of exact digital silence: a muted device or a stalled stream",
                longest as f64 / rate
            );
        }
        let xruns = self.ledger.xruns.swap(0, Relaxed);
        if xruns > 0 {
            log::warn!(
                "the platform reported {xruns} xruns during the recording; they are not part of dropped_frames"
            );
        }
    }
}

fn announce(t: &Tally, reason: &EndReason) {
    let secs = t.began.elapsed().as_secs_f64();
    let lead = match t.first_chunk {
        Some(d) => format!("first audio after {} ms", d.as_millis()),
        None => "no audio".to_owned(),
    };
    let loss = if t.lost > 0 {
        format!(", {} dropped in {} overruns", t.lost, t.episodes)
    } else {
        String::new()
    };
    let summary = format!("{lead}, {} frames{loss}", t.frames_out);
    match reason {
        EndReason::StopCalled if t.lost == 0 => {
            log::info!("recording stopped after {secs:.1} s: {summary}")
        }
        EndReason::StopCalled => {
            log::warn!("recording stopped after {secs:.1} s with audio dropped: {summary}")
        }
        EndReason::RecorderFailed(e) => {
            log::warn!(
                "recording ended early after {secs:.1} s ({:?}): {summary}",
                e.kind()
            )
        }
        EndReason::SinkPanicked(_) => {
            log::warn!("recording ended early after {secs:.1} s (SinkPanicked): {summary}")
        }
    }
}

/// Passes one chunk to the sink unless a panic already ended the take.
fn hand_over<S: Sink>(
    take: &mut Take<S>,
    crash: &mut Option<String>,
    samples: &[f32],
    valid: usize,
    (rate, channels): (u32, u16),
) {
    if crash.is_some() {
        return;
    }
    let chunk = AudioChunk {
        samples,
        sample_rate: rate,
        channels,
        valid_frames: valid,
    };
    match catch_unwind(AssertUnwindSafe(|| take.sink.process_chunk(chunk))) {
        Ok(()) => {
            take.tally
                .first_chunk
                .get_or_insert_with(|| take.tally.began.elapsed());
            take.tally.frames_out += valid as u64;
        }
        Err(payload) => {
            let msg = panic_text(payload.as_ref());
            log::error!("the sink panicked; ending the recording: {msg}");
            *crash = Some(msg);
        }
    }
}
