//! The recording lifecycle as plain data: states, who may leave them, and
//! the timing rules around stopping.

use std::time::{Duration, Instant};

/// Samples per second the recognizer is fed.
const SPEECH_RATE: usize = 16_000;

#[derive(Clone, Debug)]
pub enum RecordingState {
    Idle,
    Recording { binding_id: String },
    Stopping,
}

#[derive(Clone, Debug)]
pub enum MicrophoneMode {
    AlwaysOn,
    OnDemand,
}

impl RecordingState {
    pub fn is_idle(&self) -> bool {
        matches!(self, Self::Idle)
    }

    /// Recording or Stopping: the span in which the UI reads "recording".
    pub fn is_live(&self) -> bool {
        !self.is_idle()
    }

    /// Whether `binding` owns the running recording.
    pub fn owned_by(&self, binding: &str) -> bool {
        matches!(self, Self::Recording { binding_id } if binding_id == binding)
    }
}

/// A clip shorter than one second is padded with silence to 1.25 s; empty
/// stays empty.
pub fn pad_short_clip(mut samples: Vec<f32>) -> Vec<f32> {
    if !samples.is_empty() && samples.len() < SPEECH_RATE {
        samples.resize(SPEECH_RATE * 5 / 4, 0.0);
    }
    samples
}

/// Keeps the recording open for `extra` after the key is released, in short
/// naps so a cancel is noticed within 25 ms. Returns true when it was cut
/// short by `cancelled`.
pub fn linger(extra: Duration, cancelled: impl Fn() -> bool) -> bool {
    let began = Instant::now();
    loop {
        if cancelled() {
            return true;
        }
        let left = extra.saturating_sub(began.elapsed());
        if left.is_zero() {
            return false;
        }
        std::thread::sleep(left.min(Duration::from_millis(25)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn only_the_owning_binding_may_stop() {
        let s = RecordingState::Recording {
            binding_id: "a".into(),
        };
        assert!(s.owned_by("a") && !s.owned_by("b"));
        assert!(!RecordingState::Idle.owned_by("a"));
        assert!(!RecordingState::Stopping.owned_by("a"));
    }

    #[test]
    fn recording_and_stopping_are_live_and_idle_is_not() {
        assert!(!RecordingState::Idle.is_live());
        assert!(RecordingState::Stopping.is_live());
        assert!(RecordingState::Recording {
            binding_id: "x".into()
        }
        .is_live());
        assert!(RecordingState::Idle.is_idle());
    }

    #[test]
    fn short_clips_are_padded_and_the_rest_pass_through() {
        assert!(pad_short_clip(Vec::new()).is_empty());
        let padded = pad_short_clip(vec![0.5; 100]);
        assert_eq!(padded.len(), 20_000);
        assert_eq!(padded[99], 0.5);
        assert_eq!(padded[100], 0.0);
        assert_eq!(pad_short_clip(vec![1.0; 16_000]).len(), 16_000);
        assert_eq!(pad_short_clip(vec![1.0; 15_999]).len(), 20_000);
    }

    #[test]
    fn lingering_waits_out_the_extra_time() {
        let started = Instant::now();
        assert!(!linger(Duration::from_millis(60), || false));
        assert!(started.elapsed() >= Duration::from_millis(60));
    }

    #[test]
    fn a_cancel_cuts_the_linger_short() {
        let polls = AtomicUsize::new(0);
        let started = Instant::now();
        let cut = linger(Duration::from_secs(5), || {
            polls.fetch_add(1, Ordering::SeqCst) >= 2
        });
        assert!(cut);
        assert!(started.elapsed() < Duration::from_secs(1));
    }
}
