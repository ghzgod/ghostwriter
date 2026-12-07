//! Failure detection on the device thread: silence, stalls, a stuck sink
//! and process suspension.

use std::{
    sync::atomic::Ordering::Relaxed,
    time::{Duration, Instant},
};

use super::clock::{Freeze, Stamp, classify_gap};
use super::engine::Timeouts;
use super::ledger::Ledger;
use crate::ErrorKind;

/// An error kind and its detail text, before the ledger tags and records it.
type Verdict = (ErrorKind, String);

/// A counter and the moment it last moved.
struct Pulse {
    seen: u64,
    moved_at: Instant,
}

impl Pulse {
    fn new(at: Instant) -> Self {
        Self {
            seen: 0,
            moved_at: at,
        }
    }

    fn observe(&mut self, value: u64, now: Instant) -> bool {
        let moved = value != self.seen;
        if moved {
            self.seen = value;
            self.moved_at = now;
        }
        moved
    }

    fn shift(&mut self, by: Duration) {
        self.moved_at += by;
    }
}

pub(super) struct Monitor {
    born: Instant,
    callbacks: Pulse,
    beats: Pulse,
    idle_noted: bool,
}

impl Monitor {
    pub fn new(ledger: &Ledger) -> Self {
        let now = Instant::now();
        *ledger.last_check.lock().unwrap() = Stamp::now();
        Self {
            born: now,
            callbacks: Pulse::new(now),
            beats: Pulse::new(now),
            idle_noted: false,
        }
    }

    pub fn tick(&mut self, ledger: &Ledger, t: &Timeouts) {
        let stamp = Stamp::now();
        let now = stamp.at;
        let recording_from = ledger.recording_from();
        let (freeze, frozen_for) = {
            let mut last = ledger.last_check.lock().unwrap();
            let freeze = judge(ledger, *last, stamp, recording_from, t);
            let frozen_for = now.saturating_duration_since(last.at);
            *last = stamp;
            (freeze, frozen_for)
        };
        match freeze {
            Freeze::Idle(gap) => {
                log::info!(
                    "the process was suspended for {:.1} s while idle (system sleep?)",
                    gap.as_secs_f64()
                );
                self.born += frozen_for;
                self.callbacks.shift(frozen_for);
                self.beats.shift(frozen_for);
            }
            Freeze::Recording(_) => {
                self.refresh(ledger, now);
                return;
            }
            Freeze::Brief => {}
        }
        let calls = self.refresh(ledger, now);
        let verdict = self
            .audio_verdict(t, calls, recording_from, now)
            .or_else(|| self.sink_verdict(t, now));
        if let Some((kind, detail)) = verdict {
            ledger.fail_with(kind, detail);
        }
    }

    /// Reads both counters; returns the callback count.
    fn refresh(&mut self, ledger: &Ledger, now: Instant) -> u64 {
        let calls = ledger.flags.callbacks.load(Relaxed);
        let before = self.callbacks.moved_at;
        if self.callbacks.observe(calls, now) && self.idle_noted {
            self.idle_noted = false;
            log::debug!(
                "audio callbacks resumed after {:.1} s",
                (now - before).as_secs_f64()
            );
        }
        self.beats.observe(ledger.beats.load(Relaxed), now);
        calls
    }

    fn audio_verdict(
        &mut self,
        t: &Timeouts,
        calls: u64,
        recording_from: Option<Instant>,
        now: Instant,
    ) -> Option<Verdict> {
        if calls == 0 {
            let waited = now - self.born;
            if waited < t.no_audio {
                return None;
            }
            return Some((
                ErrorKind::NoAudio,
                format!(
                    "no audio {:.1} s after the stream started (bound {:.1} s)",
                    waited.as_secs_f64(),
                    t.no_audio.as_secs_f64()
                ),
            ));
        }
        if let Some(since) = recording_from {
            let quiet = now - self.callbacks.moved_at.max(since);
            return (quiet >= t.stall).then(|| {
                (
                    ErrorKind::Stalled,
                    format!(
                        "no audio callback for {:.1} s during a recording, after {calls} callbacks (bound {:.1} s)",
                        quiet.as_secs_f64(),
                        t.stall.as_secs_f64()
                    ),
                )
            });
        }
        let quiet = now - self.callbacks.moved_at;
        if quiet >= t.stall && !self.idle_noted {
            self.idle_noted = true;
            log::debug!(
                "no audio callbacks for {:.1} s while idle (system sleep?); not a failure unless it lasts into a recording",
                quiet.as_secs_f64()
            );
        }
        None
    }

    fn sink_verdict(&self, t: &Timeouts, now: Instant) -> Option<Verdict> {
        let stuck = now - self.beats.moved_at;
        (stuck >= t.heartbeat).then(|| {
            (
                ErrorKind::SinkStalled,
                format!(
                    "the delivery thread made no progress for {:.1} s (bound {:.1} s)",
                    stuck.as_secs_f64(),
                    t.heartbeat.as_secs_f64()
                ),
            )
        })
    }
}

/// `stop` repeats the suspension check, since callbacks may resume before
/// the next tick. Skipped once the recorder has failed.
pub(super) fn check_freeze_at_stop(ledger: &Ledger, t: &Timeouts) {
    let recording_from = ledger.recording_from();
    if ledger.has_failed() {
        return;
    }
    let last = ledger.last_check.lock().unwrap();
    judge(ledger, *last, Stamp::now(), recording_from, t);
}

/// Classifies the gap between two checks and fails the recorder when the
/// process was suspended during a recording.
fn judge(
    ledger: &Ledger,
    last: Stamp,
    now: Stamp,
    recording_from: Option<Instant>,
    t: &Timeouts,
) -> Freeze {
    let freeze = classify_gap(last, now, recording_from, t.stall);
    if let Freeze::Recording(gap) = freeze {
        ledger.fail_with(
            ErrorKind::Stalled,
            format!(
                "the process was suspended for {:.1} s during a recording (system sleep?), so the audio has a gap (bound {:.1} s)",
                gap.as_secs_f64(),
                t.stall.as_secs_f64()
            ),
        );
    }
    freeze
}
