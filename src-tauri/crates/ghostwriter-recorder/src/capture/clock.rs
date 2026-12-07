//! Time stamps that can tell a suspended process from a slow one.

use std::time::{Duration, Instant};

/// A reading of the monotonic clock together with a clock that keeps
/// counting through system sleep.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Stamp {
    pub at: Instant,
    slept: Duration,
}

impl Stamp {
    pub fn now() -> Self {
        Self {
            slept: sleep_aware_now(),
            at: Instant::now(),
        }
    }

    #[cfg(test)]
    pub fn from_parts(at: Instant, slept: Duration) -> Self {
        Self { at, slept }
    }

    pub fn gap_since(&self, older: &Stamp) -> Duration {
        self.slept.saturating_sub(older.slept)
    }
}

#[cfg(target_os = "linux")]
fn sleep_aware_now() -> Duration {
    let mut spec = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: valid clock id and a valid out pointer.
    unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut spec) };
    Duration::new(spec.tv_sec as u64, spec.tv_nsec as u32)
}

#[cfg(not(target_os = "linux"))]
fn sleep_aware_now() -> Duration {
    static EPOCH: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    EPOCH.get_or_init(Instant::now).elapsed()
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Freeze {
    Brief,
    Idle(Duration),
    Recording(Duration),
}

/// Classifies the time between two checks. A gap shorter than `bound` is
/// ordinary; a longer one is a freeze, fatal only if a recording began
/// before the previous check.
pub(crate) fn classify_gap(
    prev: Stamp,
    now: Stamp,
    recording_from: Option<Instant>,
    bound: Duration,
) -> Freeze {
    let gap = now.gap_since(&prev);
    if gap < bound {
        return Freeze::Brief;
    }
    match recording_from {
        Some(t) if t <= prev.at => Freeze::Recording(gap),
        _ => Freeze::Idle(gap),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOUND: Duration = Duration::from_secs(5);

    fn stamp(anchor: Instant, wall_ms: u64, sleep_ms: u64) -> Stamp {
        Stamp::from_parts(
            anchor + Duration::from_millis(wall_ms),
            Duration::from_millis(sleep_ms),
        )
    }

    #[test]
    fn a_freeze_is_fatal_only_for_a_recording_that_spans_it() {
        let origin = Instant::now();
        let before = stamp(origin, 1_000, 1_000);
        let after_windows = stamp(origin, 101_000, 101_000);
        let hundred = Duration::from_secs(100);
        let started_earlier = Some(origin);
        assert_eq!(
            classify_gap(before, after_windows, started_earlier, BOUND),
            Freeze::Recording(hundred)
        );
        assert_eq!(
            classify_gap(before, after_windows, None, BOUND),
            Freeze::Idle(hundred)
        );
        let started_after = Some(after_windows.at);
        assert_eq!(
            classify_gap(before, after_windows, started_after, BOUND),
            Freeze::Idle(hundred)
        );
    }

    #[test]
    fn linux_style_clocks_still_reveal_the_gap() {
        let origin = Instant::now();
        let before = stamp(origin, 1_000, 1_000);
        // The monotonic clock barely moved; the sleep-aware one jumped.
        let after = stamp(origin, 1_050, 101_000);
        let found = classify_gap(before, after, Some(origin), BOUND);
        assert_eq!(found, Freeze::Recording(Duration::from_secs(100)));
    }

    #[test]
    fn ordinary_ticks_are_brief() {
        let origin = Instant::now();
        let found = classify_gap(
            stamp(origin, 1_000, 1_000),
            stamp(origin, 1_050, 1_050),
            Some(origin),
            BOUND,
        );
        assert_eq!(found, Freeze::Brief);
    }

    #[test]
    fn the_sleep_aware_clock_tracks_real_time() {
        let first = Stamp::now();
        std::thread::sleep(Duration::from_millis(20));
        let elapsed = Stamp::now().gap_since(&first);
        assert!(elapsed >= Duration::from_millis(20));
        assert!(elapsed < Duration::from_secs(5));
    }
}
