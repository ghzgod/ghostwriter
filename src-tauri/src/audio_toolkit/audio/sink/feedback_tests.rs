//! Our own start chime, played through the speakers, reaches the microphone.
//! These tests push it through the real recording VAD smoothing and a
//! `CaptureSink`, and check that nothing of it ends up in the recording.

use super::{
    AudioFrameCallback, CaptureSink, CaptureVad, FeedbackWindow, LevelCallback, VadPolicy,
};
use crate::audio_toolkit::vad::{
    frames_for_duration_ms, EarshotVad, SileroVad, SmoothedVad, VoiceActivityDetector,
    VAD_OFFLINE_HANGOVER_MS, VAD_ONSET_MS, VAD_PREFILL_MS, VAD_STREAMING_HANGOVER_MS,
};
use ghostwriter_recorder::{AudioChunk, Sink};
use std::sync::{mpsc, Arc, Mutex};

const RATE: usize = 16_000;
const SOUNDS: [&str; 7] = ["chime", "ghost", "glass", "marimba", "pop", "tick", "wood"];
const GAINS: [f32; 3] = [1.0, 0.3, 0.1];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Backend {
    Earshot,
    Silero,
}

fn detector(backend: Backend) -> Option<CaptureVad> {
    let inner: Box<dyn VoiceActivityDetector> = match backend {
        Backend::Earshot => Box::new(EarshotVad::new(0.5).unwrap()),
        Backend::Silero => {
            let path = concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/resources/models/silero-vad-v6.2-F32.gguf"
            );
            match SileroVad::new(path, 0.3) {
                Ok(v) => Box::new(v),
                Err(e) => {
                    eprintln!("silero unavailable: {e}");
                    return None;
                }
            }
        }
    };
    let n = inner.frame_samples();
    let smoothed = SmoothedVad::new(
        inner,
        frames_for_duration_ms(VAD_PREFILL_MS, n),
        frames_for_duration_ms(VAD_OFFLINE_HANGOVER_MS, n),
        frames_for_duration_ms(VAD_ONSET_MS, n),
    );
    Some(CaptureVad::new(
        Box::new(smoothed),
        frames_for_duration_ms(VAD_OFFLINE_HANGOVER_MS, n),
        frames_for_duration_ms(VAD_STREAMING_HANGOVER_MS, n),
    ))
}

/// Start sound decoded to 16 kHz mono.
fn load_start(name: &str) -> Vec<f32> {
    let path = format!(
        "{}/resources/sounds/{name}_start.wav",
        env!("CARGO_MANIFEST_DIR")
    );
    let mut reader = hound::WavReader::open(path).unwrap();
    let spec = reader.spec();
    let ch = spec.channels as usize;
    let raw: Vec<f32> = reader
        .samples::<i16>()
        .map(|s| s.unwrap() as f32 / 32768.0)
        .collect();
    let mono: Vec<f32> = raw
        .chunks(ch)
        .map(|f| f.iter().sum::<f32>() / ch as f32)
        .collect();
    let ratio = spec.sample_rate as f32 / RATE as f32;
    let out_len = (mono.len() as f32 / ratio) as usize;
    (0..out_len)
        .map(|i| {
            // Box average over one output period, a cheap anti-alias filter.
            let a = (i as f32 * ratio) as usize;
            let b = (((i + 1) as f32 * ratio) as usize)
                .min(mono.len())
                .max(a + 1);
            mono[a..b].iter().sum::<f32>() / (b - a) as f32
        })
        .collect()
}

struct Noise(u32);
impl Noise {
    fn next(&mut self, amp: f32) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        ((self.0 >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0) * amp
    }
}

/// Noise floor, then `event` scaled by `gain`, then noise floor, with `lead_ms`
/// and `tail_ms` of floor around it.
fn scene(event: &[f32], gain: f32, lead_ms: usize, tail_ms: usize) -> Vec<f32> {
    let mut noise = Noise(7);
    let mut out = Vec::new();
    for _ in 0..lead_ms * RATE / 1000 {
        out.push(noise.next(0.002));
    }
    for s in event {
        out.push(s * gain + noise.next(0.002));
    }
    for _ in 0..tail_ms * RATE / 1000 {
        out.push(noise.next(0.002));
    }
    out
}

struct Run {
    kept: usize,
    emitted: Vec<f32>,
}

/// Feeds `audio` frame by frame. `window_until` is a sample index: the
/// feedback window is active for frames that start before it. `None` means
/// no window was ever marked.
fn run(
    backend: Backend,
    policy: VadPolicy,
    audio: &[f32],
    window_until: Option<usize>,
) -> Option<Run> {
    let vad = detector(backend)?;
    let n = vad.frame_samples();
    let fed = Arc::new(Mutex::new(Vec::new()));
    let on_audio: AudioFrameCallback = {
        let fed = Arc::clone(&fed);
        Arc::new(move |f: &[f32]| fed.lock().unwrap().extend_from_slice(f))
    };
    let on_levels: LevelCallback = Arc::new(|_| {});
    let (tx, _rx) = mpsc::channel();
    let window = FeedbackWindow::new();
    let mut sink =
        CaptureSink::new(vad, policy, on_levels, on_audio, tx).with_feedback_window(window.clone());
    let mut pos = 0;
    while pos + n <= audio.len() {
        match window_until {
            Some(until) if pos < until => window.mark_for_test(),
            _ => window.clear(),
        }
        sink.process_chunk(AudioChunk {
            samples: &audio[pos..pos + n],
            sample_rate: 16_000,
            channels: 1,
            valid_frames: n,
        });
        pos += n;
    }
    let captured = sink.finish();
    let emitted = fed.lock().unwrap().clone();
    Some(Run {
        kept: captured.samples.len(),
        emitted,
    })
}

const POLICIES: [(VadPolicy, &str); 2] = [
    (VadPolicy::Streaming, "streaming"),
    (VadPolicy::Offline, "offline"),
];

/// Voiced, syllable-modulated, formant-shaped audio: what the VADs accept as
/// speech. No recorded speech fixture ships with the repo.
fn speech_like(ms: usize) -> Vec<f32> {
    let n = ms * RATE / 1000;
    (0..n)
        .map(|i| {
            let t = i as f32 / RATE as f32;
            let f0 = 120.0 + 12.0 * (2.0 * std::f32::consts::PI * 3.0 * t).sin();
            let syllable = 0.55 + 0.45 * (2.0 * std::f32::consts::PI * 4.0 * t).sin().abs();
            let mut v = 0.0;
            for h in 1..40 {
                let f = f0 * h as f32;
                let formant: f32 = [700.0f32, 1200.0, 2600.0]
                    .iter()
                    .map(|c| (-((f - c) / 350.0).powi(2)).exp())
                    .sum();
                v += formant * (2.0 * std::f32::consts::PI * f * t).sin() / h as f32;
            }
            v * syllable * 0.5
        })
        .collect()
}

fn ms_to_samples(ms: usize) -> usize {
    ms * RATE / 1000
}

/// The start chime alone, with its feedback window open (sound length plus the
/// output margin from the first frame): nothing may reach the recording.
#[test]
fn start_sound_alone_never_reaches_the_recording_inside_its_window() {
    println!("RESULT backend policy sound gain kept_without kept_with_window");
    for backend in [Backend::Earshot, Backend::Silero] {
        for (policy, pname) in POLICIES {
            for name in SOUNDS {
                let chime = load_start(name);
                for gain in GAINS {
                    let lead = 300;
                    let audio = scene(&chime, gain, lead, 1500);
                    let window_end = ms_to_samples(lead) + chime.len() + ms_to_samples(150);
                    let Some(with) = run(backend, policy, &audio, Some(window_end)) else {
                        continue;
                    };
                    let without = run(backend, policy, &audio, None).unwrap().kept;
                    println!(
                        "RESULT {backend:?} {pname} {name} {gain} {without} {}",
                        with.kept
                    );
                    assert_eq!(
                        with.kept, 0,
                        "{backend:?} {pname} {name} gain {gain} leaked into the recording"
                    );
                    assert!(with.emitted.is_empty());
                }
            }
        }
    }
}

/// The user starts talking while the chime is still playing: everything they
/// said is kept, including the frames from inside the window via pre-roll.
#[test]
fn speech_that_starts_during_the_window_is_kept_whole() {
    let chime = load_start("chime");
    let speech = speech_like(1200);
    for backend in [Backend::Earshot, Backend::Silero] {
        for (policy, _) in POLICIES {
            let lead = 300;
            let speech_at = ms_to_samples(lead + 100);
            let mut audio = scene(&chime, 0.3, lead, 1500 + 1200);
            for (i, s) in speech.iter().enumerate() {
                audio[speech_at + i] += s;
            }
            let window_end = ms_to_samples(lead) + chime.len() + ms_to_samples(150);
            assert!(speech_at < window_end);
            let Some(with) = run(backend, policy, &audio, Some(window_end)) else {
                continue;
            };
            let without_window = run(backend, policy, &audio, None).unwrap();
            assert!(
                with.kept >= speech.len(),
                "{backend:?} {policy:?}: kept {} of {} speech samples",
                with.kept,
                speech.len()
            );
            assert_eq!(with.kept, with.emitted.len());
            assert!(
                without_window.kept > 0,
                "{backend:?} speech fixture is not speech"
            );
        }
    }
}

/// With no window ever marked the sink behaves as before.
#[test]
fn without_a_window_speech_alone_is_kept_and_silence_is_not() {
    let speech = scene(&speech_like(1000), 1.0, 500, 1500);
    let quiet = scene(&[], 1.0, 3000, 0);
    for backend in [Backend::Earshot, Backend::Silero] {
        for (policy, _) in POLICIES {
            let Some(r) = run(backend, policy, &speech, None) else {
                continue;
            };
            assert!(
                r.kept >= ms_to_samples(1000),
                "{backend:?} {policy:?} {}",
                r.kept
            );
            assert_eq!(run(backend, policy, &quiet, None).unwrap().kept, 0);
        }
    }
}

#[test]
fn report_clicks_and_plain_noise() {
    // Keyboard-click-like: 8 ms decaying broadband burst.
    let mut n = Noise(99);
    let click: Vec<f32> = (0..128)
        .map(|i| n.next(1.0) * (-(i as f32) / 30.0).exp())
        .collect();
    let mut audio = scene(&[], 1.0, 300, 0);
    for _ in 0..3 {
        audio.extend(scene(&click, 0.5, 400, 0));
    }
    audio.extend(scene(&[], 1.0, 1000, 0));
    let quiet = scene(&[], 1.0, 2500, 0);
    for backend in [Backend::Earshot, Backend::Silero] {
        for (policy, _) in POLICIES {
            assert_eq!(run(backend, policy, &audio, None).map_or(0, |r| r.kept), 0);
            assert_eq!(run(backend, policy, &quiet, None).map_or(0, |r| r.kept), 0);
        }
    }
}

#[test]
fn the_window_opens_on_mark_and_closes_after_sound_plus_margin() {
    let w = FeedbackWindow::new();
    assert!(!w.active());
    w.mark(std::time::Duration::from_millis(50));
    assert!(w.active());
    std::thread::sleep(std::time::Duration::from_millis(400));
    assert!(!w.active());
}
