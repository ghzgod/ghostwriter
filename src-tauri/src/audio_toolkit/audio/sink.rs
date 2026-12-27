use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, OnceLock};
use std::time::{Duration, Instant};

use ghostwriter_recorder::{AudioChunk, Sink};

use crate::audio_toolkit::{
    audio::AudioVisualiser,
    constants,
    vad::{VadFrame, VoiceActivityDetector},
};

/// How 16 kHz mono frames should be filtered for one recording session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VadPolicy {
    /// Bypass VAD and forward every frame.
    Disabled,
    /// Current offline-tuned VAD profile.
    Offline,
    /// VAD profile with a longer post-speech tail for streaming-capable models.
    Streaming,
}

/// Extra time after a feedback sound's last sample during which the
/// microphone can still hear it: output buffering and the room.
const FEEDBACK_OUTPUT_MARGIN: Duration = Duration::from_millis(150);

/// When Ghostwriter's own feedback sounds are audible to the microphone.
/// `audio_feedback` marks it as each sound starts; the capture sink reads it
/// so a chime played through the speakers never counts as speech onset.
/// Cloning shares one window.
#[derive(Clone, Default)]
pub struct FeedbackWindow {
    /// Milliseconds since the process epoch, or 0 for no window.
    until_ms: Arc<AtomicU64>,
}

impl FeedbackWindow {
    pub fn new() -> Self {
        Self::default()
    }

    fn now_ms() -> u64 {
        static EPOCH: OnceLock<Instant> = OnceLock::new();
        // +1 so a window that ends at the epoch is never the 0 "none" value.
        EPOCH.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
    }

    /// A sound of `duration` starts playing now. Extends, never shortens, any
    /// window already open.
    pub fn mark(&self, duration: Duration) {
        let until = Self::now_ms() + (duration + FEEDBACK_OUTPUT_MARGIN).as_millis() as u64;
        self.until_ms.fetch_max(until, Ordering::AcqRel);
    }

    pub fn active(&self) -> bool {
        let until = self.until_ms.load(Ordering::Acquire);
        until != 0 && Self::now_ms() < until
    }

    #[cfg(test)]
    fn mark_for_test(&self) {
        self.until_ms.store(u64::MAX, Ordering::Release);
    }

    #[cfg(test)]
    fn clear(&self) {
        self.until_ms.store(0, Ordering::Release);
    }
}

/// A single VAD engine plus the two hangover-tail lengths its smoothing wrapper
/// should use. The offline and streaming policies are never active
/// concurrently, so one detector is reconfigured per recording rather than
/// kept as two resident engines.
pub struct CaptureVad {
    detector: Box<dyn VoiceActivityDetector>,
    offline_hangover_frames: usize,
    streaming_hangover_frames: usize,
}

impl CaptureVad {
    pub fn new(
        detector: Box<dyn VoiceActivityDetector>,
        offline_hangover_frames: usize,
        streaming_hangover_frames: usize,
    ) -> Self {
        assert!(
            detector.frame_samples() > 0,
            "VAD frame size must be non-zero"
        );
        Self {
            detector,
            offline_hangover_frames,
            streaming_hangover_frames,
        }
    }

    /// Samples per detector frame; the recorder delivers chunks of this size.
    pub fn frame_samples(&self) -> usize {
        self.detector.frame_samples()
    }

    /// Post-speech hangover tail (in detector frames) for the given policy.
    /// `Disabled` never reaches the detector, so it maps to the offline value.
    fn hangover_for(&self, policy: VadPolicy) -> usize {
        match policy {
            VadPolicy::Streaming => self.streaming_hangover_frames,
            VadPolicy::Offline | VadPolicy::Disabled => self.offline_hangover_frames,
        }
    }
}

/// Receives spectrum levels for the recording overlay.
pub type LevelCallback = Arc<dyn Fn(Vec<f32>) + Send + Sync + 'static>;
/// Receives each 16 kHz mono frame that passes the recording's VAD policy, in
/// order. Used to feed live streaming transcription as audio arrives.
pub type AudioFrameCallback = Arc<dyn Fn(&[f32]) + Send + Sync + 'static>;

/// What a finished recording hands back.
pub struct CapturedAudio {
    /// 16 kHz mono samples that passed the VAD policy.
    pub samples: Vec<f32>,
    /// Every sample received (pre-VAD) was exactly zero, e.g. a muted mic.
    /// False when no audio arrived at all.
    pub input_silent: bool,
    /// The detector the recording borrowed, for the next one.
    pub vad: CaptureVad,
}

/// One recording's consumer of 16 kHz mono audio from ghostwriter-recorder. Runs on
/// the recorder's delivery thread, never the real-time audio thread, so it
/// can run VAD inline. Chunks are exactly one VAD frame long.
pub struct CaptureSink {
    vad: CaptureVad,
    policy: VadPolicy,
    visualizer: AudioVisualiser,
    on_levels: LevelCallback,
    on_audio: AudioFrameCallback,
    /// Signalled on the first chunk: the device is delivering audio. Silence
    /// counts; readiness is not speech.
    ready: Option<mpsc::Sender<()>>,
    samples: Vec<f32>,
    heard_sound: bool,
    feedback: FeedbackWindow,
    /// What this recording has heard so far, shared so the recording manager
    /// can read it while recording.
    heard: Arc<Heard>,
}

/// What one recording has heard so far: any real sound (not digital
/// silence), and speech. Set once, never cleared.
#[derive(Debug, Default)]
pub struct Heard {
    sound: AtomicBool,
    speech: AtomicBool,
}

impl Heard {
    /// The microphone delivered something other than digital silence.
    pub fn sound(&self) -> bool {
        self.sound.load(Ordering::Acquire)
    }

    /// A frame was emitted as speech, or, with VAD disabled, real audio
    /// arrived (speech cannot be told from noise there).
    pub fn speech(&self) -> bool {
        self.speech.load(Ordering::Acquire)
    }
}

/// Spectrum window at 16 kHz: 32 ms, near the overlay's ~30 Hz refresh.
const VISUALIZER_WINDOW: usize = 512;
const VISUALIZER_BUCKETS: usize = 16;

impl CaptureSink {
    /// A sink for one recording. Resets the detector and applies the policy's
    /// hangover tail, so no state carries over from the previous recording.
    pub fn new(
        mut vad: CaptureVad,
        policy: VadPolicy,
        on_levels: LevelCallback,
        on_audio: AudioFrameCallback,
        ready: mpsc::Sender<()>,
    ) -> Self {
        if policy != VadPolicy::Disabled {
            let hangover = vad.hangover_for(policy);
            vad.detector.set_hangover_frames(hangover);
            vad.detector.reset();
        }
        Self {
            vad,
            policy,
            visualizer: AudioVisualiser::new(
                constants::WHISPER_SAMPLE_RATE,
                VISUALIZER_WINDOW,
                VISUALIZER_BUCKETS,
                400.0,
                4000.0,
            ),
            on_levels,
            on_audio,
            ready: Some(ready),
            samples: Vec::new(),
            heard_sound: false,
            feedback: FeedbackWindow::default(),
            heard: Arc::new(Heard::default()),
        }
    }

    /// Shares what this sink hears with the recording manager.
    pub fn with_heard(mut self, heard: Arc<Heard>) -> Self {
        self.heard = heard;
        self
    }

    /// Shares the window in which our own feedback sounds are audible.
    pub fn with_feedback_window(mut self, feedback: FeedbackWindow) -> Self {
        self.feedback = feedback;
        self
    }

    /// The detector, from a sink that never recorded (its start failed).
    pub fn into_vad(self) -> CaptureVad {
        self.vad
    }

    /// Hands back the recording and the detector. Logs what VAD still held
    /// back when the recording stopped.
    pub fn finish(mut self) -> CapturedAudio {
        // Diagnostic for audio still withheld when capture stopped; it is not
        // conclusive in either direction.
        if self.policy != VadPolicy::Disabled {
            if let Some(report) = self.vad.detector.tail_report() {
                log::debug!(
                    "VAD at stop: withheld tail {} frames (~{}ms, {} voiced), in_speech={}, onset_counter={}, hangover_counter={}",
                    report.withheld_frames,
                    report.withheld_frames * self.vad.frame_samples() * 1000
                        / constants::WHISPER_SAMPLE_RATE as usize,
                    report.withheld_voiced_frames,
                    report.in_speech,
                    report.onset_counter,
                    report.hangover_counter
                );
            }
        }
        // Frames the smoothing VAD still holds back may be a quiet final word;
        // append them when they contain voice.
        if self.policy != VadPolicy::Disabled {
            let tail = self.vad.detector.drain_tail();
            if !tail.is_empty() {
                // A short word released before the detector made up its mind.
                self.heard.speech.store(true, Ordering::Release);
                Self::emit(&mut self.samples, &self.on_audio, &tail);
            }
        }
        CapturedAudio {
            samples: self.samples,
            // `ready` is spent on the first chunk, so `None` means audio came.
            input_silent: self.ready.is_none() && !self.heard_sound,
            vad: self.vad,
        }
    }

    fn emit(samples: &mut Vec<f32>, on_audio: &AudioFrameCallback, frame: &[f32]) {
        samples.extend_from_slice(frame);
        on_audio(frame);
    }
}

impl Sink for CaptureSink {
    fn process_chunk(&mut self, chunk: AudioChunk<'_>) {
        if let Some(ready) = self.ready.take() {
            let _ = ready.send(());
        }
        if !self.heard_sound && !chunk.is_digital_silence() {
            self.heard_sound = true;
            self.heard.sound.store(true, Ordering::Release);
        }

        // Mono by construction: the recorder mixes down or picks one channel.
        let real = &chunk.samples[..chunk.valid_frames];
        if let Some(levels) = self.visualizer.feed(real) {
            (self.on_levels)(levels);
        }

        if self.policy == VadPolicy::Disabled {
            // Speech cannot be told from noise here, so any real audio counts.
            if self.heard_sound {
                self.heard.speech.store(true, Ordering::Release);
            }
            Self::emit(&mut self.samples, &self.on_audio, real);
            return;
        }

        // Our own feedback sound is audible to the microphone: it must not
        // open speech, though its frames stay in the pre-roll.
        let suppressed = self.feedback.active();
        self.vad.detector.set_onset_suppressed(suppressed);

        // The detector needs whole frames, so the final chunk goes in with its
        // zero padding; at most one frame of silence reaches the recording.
        match self
            .vad
            .detector
            .push_frame(chunk.samples)
            .unwrap_or(VadFrame::Speech(chunk.samples))
        {
            VadFrame::Speech(frame) => {
                self.heard.speech.store(true, Ordering::Release);
                Self::emit(&mut self.samples, &self.on_audio, frame)
            }
            VadFrame::Noise => {}
        }
    }
}

#[cfg(test)]
mod feedback_tests;
#[cfg(test)]
mod tests;
