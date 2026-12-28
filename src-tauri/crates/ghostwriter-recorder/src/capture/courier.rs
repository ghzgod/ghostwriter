//! The delivery thread: empties the ring, shapes audio into chunks and runs
//! the application's sink.

use std::{
    collections::VecDeque,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, atomic::Ordering::*, mpsc},
    time::{Duration, Instant},
};

use rtrb::Consumer;

use super::ledger::{Ledger, Mark, panic_text};
use super::shaper::Shaper;
use crate::{AudioChunk, EndReason, ErrorKind, Sink, Stopped};

const IDLE_WAIT: Duration = Duration::from_millis(10);
const SLICE: Duration = Duration::from_millis(50);
/// Audio may stay this much late before some counts as missing, plus a 5000th
/// of the recording for clocks that run apart.
const GAP_SLACK: Duration = Duration::from_millis(50);
/// How far back the lateness at the end is read. Audio that was only held up
/// catches up within it.
const GAP_WINDOW: Duration = Duration::from_millis(150);
/// How many seconds on each side of a moment show whether audio was lost there.
/// Clocks that run apart move far less than [`GAP_SLACK`] in that time.
const STEP_SECONDS: usize = 3;

pub(crate) enum Order<S> {
    /// The sink, when it was sent, and where the recording begins.
    Begin(S, Instant, Mark),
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
    /// When the first audio came in, and how many frames it was.
    first_in: Option<(Instant, u64)>,
    /// How late audio was by the clock, in seconds since the first: the least
    /// so far, for what came in lately, and the least in each second.
    least_late: f64,
    late: VecDeque<(Instant, f64)>,
    seconds: Vec<(u64, f64)>,
    /// How many overloads the platform had reported before the recording.
    xruns_before: u64,
    /// How many it had when audio last came in, and when the first audio after
    /// the latest one did.
    xruns: u64,
    overloaded: Option<Instant>,
    lost: u64,
    episodes: u32,
    frames_in: u64,
    frames_out: u64,
    quiet_run: u64,
    longest_quiet: u64,
    heard: bool,
}

impl Tally {
    fn new(xruns_before: u64) -> Self {
        Self {
            began: Instant::now(),
            first_chunk: None,
            first_in: None,
            least_late: 0.0,
            late: VecDeque::new(),
            seconds: Vec::new(),
            xruns_before,
            xruns: xruns_before,
            overloaded: None,
            lost: 0,
            episodes: 0,
            frames_in: 0,
            frames_out: 0,
            quiet_run: 0,
            longest_quiet: 0,
            heard: false,
        }
    }

    fn arrived(&mut self, frames: u64, rate: u32, now: Instant, xruns: u64) {
        self.frames_in += frames;
        if xruns != self.xruns {
            self.xruns = xruns;
            self.overloaded = Some(now);
        }
        let (first, head) = *self.first_in.get_or_insert((now, frames));
        let covered = (self.frames_in - head + self.lost) as f64 / f64::from(rate);
        let late = now.duration_since(first).as_secs_f64() - covered;
        self.least_late = self.least_late.min(late);
        self.late.push_back((now, late));
        while self
            .late
            .front()
            .is_some_and(|(at, _)| now.duration_since(*at) > GAP_WINDOW)
        {
            self.late.pop_front();
        }
        let second = now.duration_since(first).as_secs();
        match self.seconds.last_mut() {
            Some((at, least)) if *at == second => *least = least.min(late),
            _ => self.seconds.push((second, late)),
        }
    }

    /// How much audio is missing by the clock, beyond what the ring dropped,
    /// or `None` when what came in covers it. Audio that is held up is late
    /// once and then catches up; audio that is lost leaves everything after it
    /// late, so what counts is the least lateness.
    fn missing(&self) -> Option<Duration> {
        let (first, _) = self.first_in?;
        let (last, _) = self.late.back()?;
        // Right after an overload only what came in since shows a loss. What
        // was in time before it would hide one that a stop follows at once.
        let since = self.overloaded.filter(|at| *at >= self.late[0].0);
        let now = self
            .late
            .iter()
            .filter(|l| since.is_none_or(|at| l.0 >= at))
            .map(|l| l.1)
            .fold(f64::INFINITY, f64::min);
        // Many small losses add up over the recording, where the device's own
        // clock may run a little apart.
        let whole = Duration::try_from_secs_f64(now - self.least_late).unwrap_or_default();
        let slack = GAP_SLACK + last.duration_since(first) / 5000;
        // One loss shows against the seconds around it, however long it all is.
        let mut step = self.largest_step(now);
        if since.is_some() {
            let lately = self.seconds.len().saturating_sub(STEP_SECONDS);
            step = step.max(now - Self::least(&self.seconds[lately..]));
        }
        let single = Duration::try_from_secs_f64(step).unwrap_or_default();
        (whole > slack || single > GAP_SLACK).then_some(whole.max(single))
    }

    fn least(part: &[(u64, f64)]) -> f64 {
        part.iter().map(|l| l.1).fold(f64::INFINITY, f64::min)
    }

    /// The most the lateness rose between the seconds before a moment and the
    /// seconds after it. `now` is the lateness at the end.
    fn largest_step(&self, now: f64) -> f64 {
        (1..=self.seconds.len())
            .map(|at| {
                let before = Self::least(&self.seconds[at.saturating_sub(STEP_SECONDS)..at]);
                let end = at + STEP_SECONDS;
                let after = Self::least(&self.seconds[at..end.min(self.seconds.len())]);
                let after = if end > self.seconds.len() {
                    after.min(now)
                } else {
                    after
                };
                after - before
            })
            .fold(0.0, f64::max)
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
    /// Every frame taken out of the ring so far.
    taken: u64,
    /// The dropped frames seen so far.
    lost_seen: u64,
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
        taken: 0,
        lost_seen: 0,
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
                Order::Begin(sink, sent, from) => {
                    c.skip_to(&mut ring, from.kept);
                    c.begin(sink, sent, from, ring.slots() > 0);
                    c.ledger.flags.starting.store(false, SeqCst);
                }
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
        if c.is_live() {
            c.drain(&mut ring, Use::Keep, usize::MAX);
        } else {
            c.toss_idle(&mut ring);
        }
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

    fn begin(&mut self, sink: S, sent: Instant, from: Mark, queued: bool) {
        log::debug!(
            "start applied {:?} after it was sent; the recording begins with {} audio",
            sent.elapsed(),
            if queued { "the queued" } else { "the next" }
        );
        self.lost_seen = from.lost;
        self.feed_shaper.reset();
        let take = Take {
            sink,
            tally: Tally::new(from.xruns),
        };
        // The device may have failed since: the loop ends the recording then,
        // after taking what was heard up to the failure.
        self.phase = Phase::Live(take);
    }

    /// Throws away audio that no recording is to have. A start can come at any
    /// moment, so only what was counted before a look showed none is thrown away:
    /// what a start counts after that is never less.
    fn toss_idle(&mut self, ring: &mut Consumer<f32>) {
        let flags = &self.ledger.flags;
        let counted = flags.kept_frames.load(SeqCst);
        if !flags.starting.load(SeqCst) {
            let left = counted.saturating_sub(self.taken) as usize * self.width;
            self.drain(ring, Use::Toss, left);
        }
    }

    /// Throws away what is in the ring from before frame `from`.
    fn skip_to(&mut self, ring: &mut Consumer<f32>, from: u64) {
        while self.taken < from {
            let left = (from - self.taken) as usize * self.width;
            if self.drain(ring, Use::Toss, left) == 0 {
                break;
            }
        }
    }

    /// Moves a live recording to the ended state, with what was lost until now;
    /// a first reason sticks.
    fn close_with(&mut self, reason: EndReason) {
        if let Phase::Live(_) = self.phase {
            let lost = self.take_loss();
            self.count_loss(lost);
            if let Phase::Live(take) = std::mem::replace(&mut self.phase, Phase::Idle) {
                self.phase = Phase::Over(take, reason);
            }
        }
    }

    /// Frames the callback dropped since the last call.
    fn take_loss(&mut self) -> u64 {
        let total = self.ledger.flags.lost_frames.load(Acquire);
        total.saturating_sub(std::mem::replace(&mut self.lost_seen, total))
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
        self.taken += (usable / self.width) as u64;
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
        let (width, rate) = (self.width, self.in_hz);
        let Phase::Live(take) = &mut self.phase else {
            return;
        };
        let xruns = self.ledger.xruns.load(Relaxed);
        take.tally
            .arrived((raw.len() / width) as u64, rate, Instant::now(), xruns);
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
        let lost = self.take_loss();
        self.count_loss(lost);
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
            let lost = self.take_loss();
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
        let gap = self.report(&take.tally);
        announce(&take.tally, &reason);
        Some(Stopped {
            sink: take.sink,
            end_reason: reason,
            dropped_frames: take.tally.lost,
            gap,
        })
    }

    /// Logs what was odd about the take. Returns the audio the platform lost:
    /// it reports overloads that cost nothing too, so one only counts when the
    /// recording is also short.
    fn report(&self, t: &Tally) -> Option<Duration> {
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
        let xruns = self.ledger.xruns.load(Relaxed) - t.xruns_before;
        if xruns == 0 {
            return None;
        }
        let gap = t.missing();
        log::warn!(
            "the platform reported {xruns} xruns during the recording (missing audio: {gap:?}); they are not part of dropped_frames"
        );
        gap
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

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 16_000;

    struct Heard(Vec<f32>);
    impl Sink for Heard {
        fn process_chunk(&mut self, c: AudioChunk<'_>) {
            self.0.extend_from_slice(&c.samples[..c.valid_frames]);
        }
    }

    /// One for a microphone at [`RATE`] that isn't recording.
    fn courier<S: Sink>(ledger: &Arc<Ledger>) -> Courier<S> {
        Courier {
            ledger: Arc::clone(ledger),
            feed_shaper: Shaper::new(16_000, 16_000, 10, 1).unwrap(),
            width: 1,
            in_hz: RATE,
            out_hz: RATE,
            slice_samples: 800,
            pause_wait: Duration::from_secs(1),
            up_since: Instant::now(),
            heard_first: false,
            taken: 0,
            lost_seen: 0,
            phase: Phase::Idle,
        }
    }

    #[test]
    fn audio_that_comes_right_after_a_start_is_not_idle_audio() {
        let (tx, _rx) = mpsc::channel();
        let ledger = Arc::new(Ledger::new(tx));
        let (mut mic, mut ring) = rtrb::RingBuffer::new(1_000);
        let mut say = |x: f32, counted: bool| {
            (0..100).for_each(|_| mic.push(x).unwrap());
            if counted {
                ledger.flags.kept_frames.fetch_add(100, Release);
            }
        };
        let mut c = courier::<Heard>(&ledger);
        say(0.1, true);
        c.toss_idle(&mut ring);
        assert_eq!(ring.slots(), 0);
        // A block that isn't counted yet can belong to a start of right now.
        say(0.2, false);
        c.toss_idle(&mut ring);
        assert_eq!(ring.slots(), 100);
        ledger.flags.kept_frames.fetch_add(100, Release);

        // The thread found no order just before this start, then looks again.
        // What was lost and overloaded before it is not this recording's.
        ledger.flags.lost_frames.fetch_add(7, SeqCst);
        ledger.xruns.fetch_add(1, SeqCst);
        let from = ledger.mark_start();
        say(0.3, true);
        c.toss_idle(&mut ring);
        // Lost before the thread hears of the start, and seen while idle.
        ledger.flags.lost_frames.fetch_add(5, SeqCst);
        assert_eq!(c.take_loss(), 12);
        c.skip_to(&mut ring, from.kept);
        c.begin(Heard(Vec::new()), Instant::now(), from, true);
        let lost = c.take_loss();
        c.count_loss(lost);
        c.drain_rest(&mut ring);
        let Phase::Live(take) = &c.phase else {
            panic!("the recording ended")
        };
        assert_eq!(take.sink.0, vec![0.3; 100]);
        assert_eq!(take.tally.lost, 5);
        assert!(take.tally.overloaded.is_none());
        assert_eq!(c.take_loss(), 0);
    }

    struct Breaks;
    impl Sink for Breaks {
        fn process_chunk(&mut self, _: AudioChunk<'_>) {
            panic!("a full disk")
        }
    }

    #[test]
    fn what_was_lost_before_the_sink_broke_is_counted() {
        let (tx, _rx) = mpsc::channel();
        let ledger = Arc::new(Ledger::new(tx));
        let (mut mic, mut ring) = rtrb::RingBuffer::new(1_000);
        let mut c = courier::<Breaks>(&ledger);
        let from = ledger.mark_start();
        c.begin(Breaks, Instant::now(), from, true);
        (0..800).for_each(|_| mic.push(0.1).unwrap());
        ledger.flags.lost_frames.fetch_add(9, SeqCst);
        c.drain(&mut ring, Use::Keep, usize::MAX);
        let Phase::Over(take, EndReason::SinkPanicked(_)) = &c.phase else {
            panic!("the recording goes on")
        };
        assert_eq!((take.tally.lost, take.tally.episodes), (9, 1));
        assert_eq!(c.take_loss(), 0);
    }

    /// What is missing when 10 ms pieces come in at `times` (ms), which are
    /// the end of each piece as recorded plus any delay.
    fn missing(times: impl Iterator<Item = u64>) -> Option<Duration> {
        let start = Instant::now();
        let mut tally = Tally::new(0);
        for at in times {
            tally.arrived(160, RATE, start + Duration::from_millis(at), 0);
        }
        tally.missing()
    }

    #[test]
    fn a_loss_just_before_the_end_shows_after_an_overload() {
        for length in [1_000, 900_000] {
            for lost in [0, 100] {
                let start = Instant::now();
                let mut tally = Tally::new(0);
                for at in (0..length).step_by(10) {
                    tally.arrived(160, RATE, start + Duration::from_millis(at), 0);
                }
                for at in [length + lost, length + lost + 10] {
                    tally.arrived(160, RATE, start + Duration::from_millis(at), 1);
                }
                let gap = tally.missing().unwrap_or_default().as_millis();
                assert!(
                    (lost.saturating_sub(1)..=lost + 1).contains(&(gap as u64)),
                    "{length} {gap}"
                );
            }
        }
    }

    #[test]
    fn a_fifth_of_a_second_that_never_came_is_missing() {
        let whole = (0..300).map(|n| n * 10);
        assert_eq!(missing(whole.clone()), None);
        let gap = missing(whole.map(|at| if at < 1000 { at } else { at + 200 })).unwrap();
        assert!((195..=205).contains(&gap.as_millis()), "{gap:?}");
        // Also when the recording ends soon after it.
        let short = (0..104).map(|n| n * 10);
        let gap = missing(short.map(|at| if at < 1000 { at } else { at + 200 })).unwrap();
        assert!((195..=205).contains(&gap.as_millis()), "{gap:?}");
    }

    #[test]
    fn a_loss_shows_however_long_the_recording_is() {
        // Fifteen minutes on a clock that runs a little apart either way.
        for drift in [-1, 0, 1] {
            for at_loss in [30_000, 450_000, 899_000] {
                let times = (0..90_000_i64).map(|n| {
                    let at = n * 10;
                    let lost = if at < at_loss { 0 } else { 200 };
                    (at + drift * at / 10_000 + lost) as u64
                });
                let gap = missing(times).unwrap_or_default();
                assert!(gap.as_millis() >= 190, "{drift} {at_loss} {gap:?}");
            }
        }
    }

    #[test]
    fn audio_that_was_only_held_up_is_not_missing() {
        // Nothing for 300 ms, then all of it at once.
        let held = |at: u64| match at {
            1000..1300 => 1300,
            _ => at,
        };
        assert_eq!(missing((0..300).map(|n| held(n * 10))), None);
        assert_eq!(missing((0..130).map(|n| held(n * 10))), None);
        // A clock that runs a little apart.
        assert_eq!(missing((0..60_000).map(|n| n * 10 + n / 1000)), None);
    }
}
