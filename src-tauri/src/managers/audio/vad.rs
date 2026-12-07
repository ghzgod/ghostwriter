//! Voice-activity detectors: construction for each backend, and the slot
//! that lends the one detector to whichever recording is running.

use crate::audio_toolkit::vad::{
    frames_for_duration_ms, EarshotVad, SmoothedVad, VAD_OFFLINE_HANGOVER_MS, VAD_ONSET_MS,
    VAD_PREFILL_MS, VAD_STREAMING_HANGOVER_MS,
};
use crate::audio_toolkit::{CaptureVad, SileroVad, SpeechScorer, VoiceActivityDetector};
use crate::settings::VadBackend;
use anyhow::{anyhow, Result};
use log::{info, warn};
use tauri::Manager;

const SILERO_THRESHOLD: f32 = 0.3;
const EARSHOT_THRESHOLD: f32 = 0.5;
const SILERO_MODEL: &str = "resources/models/silero-vad-v6.2-F32.gguf";

/// A fresh scorer without a recording's smoothing. Long-form chunking uses it
/// too, so every path follows the selected backend.
pub fn create_detector(
    backend: VadBackend,
    app: &tauri::AppHandle,
) -> Result<Box<dyn SpeechScorer>> {
    match backend {
        VadBackend::Earshot => {
            let scorer = EarshotVad::new(EARSHOT_THRESHOLD)
                .map_err(|e| anyhow!("Failed to create EarshotVad: {e}"))?;
            Ok(Box::new(scorer))
        }
        VadBackend::Silero => {
            let model = app
                .path()
                .resolve(SILERO_MODEL, tauri::path::BaseDirectory::Resource)
                .map_err(|e| anyhow!("Failed to resolve VAD path: {e}"))?;
            let scorer = SileroVad::new(model, SILERO_THRESHOLD)
                .map_err(|e| anyhow!("Failed to create SileroVad: {e}"))?;
            Ok(Box::new(scorer))
        }
    }
}

/// A scorer wrapped in a recording's pre-roll, onset and offline hangover.
/// The time-based profile is converted per frame size, since Earshot frames
/// are 16 ms and Silero's are 32 ms.
pub fn create_smoothed_detector(
    backend: VadBackend,
    app: &tauri::AppHandle,
) -> Result<SmoothedVad> {
    let scorer: Box<dyn VoiceActivityDetector> = create_detector(backend, app)?;
    let per_frame = scorer.frame_samples();
    let frames = |ms| frames_for_duration_ms(ms, per_frame);
    Ok(SmoothedVad::new(
        scorer,
        frames(VAD_PREFILL_MS),
        frames(VAD_OFFLINE_HANGOVER_MS),
        frames(VAD_ONSET_MS),
    ))
}

pub fn create_capture_vad(backend: VadBackend, app: &tauri::AppHandle) -> Result<CaptureVad> {
    let smoothed = create_smoothed_detector(backend, app)?;
    let per_frame = smoothed.frame_samples();
    info!(
        "Initialized {:?} VAD backend ({} samples/frame)",
        backend, per_frame
    );
    let offline = frames_for_duration_ms(VAD_OFFLINE_HANGOVER_MS, per_frame);
    let streaming = frames_for_duration_ms(VAD_STREAMING_HANGOVER_MS, per_frame);
    Ok(CaptureVad::new(Box::new(smoothed), offline, streaming))
}

/// Anything with a fixed frame size.
pub trait Framed {
    fn frame_samples(&self) -> usize;
}

impl Framed for CaptureVad {
    fn frame_samples(&self) -> usize {
        CaptureVad::frame_samples(self)
    }
}

/// Holds the detector between recordings. While one is running the slot
/// remembers only the frame size, so a microphone opened meanwhile still gets
/// chunks of the right size. A recording that loses its sink loses the
/// detector; the next one reloads it.
pub enum Slot<T> {
    Unloaded,
    Ready(T),
    Lent { frame_samples: usize },
}

impl<T: Framed> Slot<T> {
    pub fn ensure(&mut self, load: impl FnOnce() -> Result<T>) -> Result<()> {
        if matches!(self, Slot::Unloaded) {
            *self = Slot::Ready(load()?);
        }
        Ok(())
    }

    pub fn frame_samples(&self) -> Option<usize> {
        match self {
            Slot::Unloaded => None,
            Slot::Ready(v) => Some(v.frame_samples()),
            Slot::Lent { frame_samples } => Some(*frame_samples),
        }
    }

    /// Takes the detector for a new recording. Only valid while idle, so a
    /// detector still marked lent belongs to a lost sink and is reloaded.
    pub fn lend(&mut self, load: impl FnOnce() -> Result<T>) -> Result<T> {
        if matches!(self, Slot::Lent { .. }) {
            warn!("The last recording did not return its VAD detector; reloading it");
            *self = Slot::Unloaded;
        }
        self.ensure(load)?;
        match std::mem::replace(self, Slot::Unloaded) {
            Slot::Ready(v) => {
                *self = Slot::Lent {
                    frame_samples: v.frame_samples(),
                };
                Ok(v)
            }
            other => {
                *self = other;
                Err(anyhow!("VAD is not available"))
            }
        }
    }

    pub fn give_back(&mut self, v: T) {
        *self = Slot::Ready(v);
    }

    /// The detector went down with a lost sink.
    pub fn forget(&mut self) {
        *self = Slot::Unloaded;
    }

    pub fn swap_in(&mut self, v: T) -> Slot<T> {
        std::mem::replace(self, Slot::Ready(v))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake(usize);
    impl Framed for Fake {
        fn frame_samples(&self) -> usize {
            self.0
        }
    }

    fn load(n: usize) -> impl FnOnce() -> Result<Fake> {
        move || Ok(Fake(n))
    }

    #[test]
    fn lending_loads_once_and_remembers_the_frame_size() {
        let mut slot: Slot<Fake> = Slot::Unloaded;
        assert_eq!(slot.frame_samples(), None);
        let lent = slot.lend(load(512)).unwrap();
        assert_eq!(lent.0, 512);
        assert!(matches!(slot, Slot::Lent { frame_samples: 512 }));
        assert_eq!(slot.frame_samples(), Some(512));
        slot.give_back(lent);
        assert!(matches!(slot, Slot::Ready(_)));
    }

    #[test]
    fn a_stale_loan_is_reloaded_before_lending_again() {
        let mut slot: Slot<Fake> = Slot::Lent { frame_samples: 256 };
        let fresh = slot.lend(load(512)).unwrap();
        assert_eq!(fresh.0, 512);
    }

    #[test]
    fn a_failed_load_leaves_the_slot_empty() {
        let mut slot: Slot<Fake> = Slot::Unloaded;
        assert!(slot.lend(|| Err(anyhow!("no model"))).is_err());
        assert!(matches!(slot, Slot::Unloaded));
    }

    #[test]
    fn ensure_never_replaces_a_loaded_detector() {
        let mut slot = Slot::Ready(Fake(1));
        slot.ensure(|| panic!("already loaded")).unwrap();
        assert_eq!(slot.frame_samples(), Some(1));
    }

    #[test]
    fn swapping_in_returns_the_previous_slot_for_rollback() {
        let mut slot = Slot::Ready(Fake(1));
        let previous = slot.swap_in(Fake(2));
        assert_eq!(slot.frame_samples(), Some(2));
        slot = previous;
        assert_eq!(slot.frame_samples(), Some(1));
        slot.forget();
        assert_eq!(slot.frame_samples(), None);
    }
}
