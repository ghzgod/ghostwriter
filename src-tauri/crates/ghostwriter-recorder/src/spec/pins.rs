use super::harness::*;
use crate::{
    AudioChunk, Channels, CollectingSink, Error, ErrorKind, InputDevice, Recorder, RecorderConfig,
    Sink,
};

fn fnv(acc: &mut u64, word: u32) {
    for b in word.to_le_bytes() {
        *acc ^= b as u64;
        *acc = acc.wrapping_mul(0x100000001b3);
    }
}

/// A deterministic multi-tone stream, `n` frames of `ch` channels.
fn stream(rate: usize, ch: usize, n: usize) -> Vec<f32> {
    let mut v = Vec::with_capacity(n * ch);
    for i in 0..n {
        for c in 0..ch {
            let t = i as f64 / rate as f64;
            let f = 220.0 + 310.0 * c as f64;
            v.push(((6.283185307179586 * f * t).sin() * 0.4 + (i % 7) as f64 * 0.01) as f32);
        }
    }
    v
}

fn digest(in_hz: u32, dev_ch: u16, cfg: RecorderConfig) -> (usize, u64) {
    let m = mic(in_hz, dev_ch);
    let rec: Recorder<Keeper> = open(&m, cfg);
    begin(&rec, Keeper::default());
    let all = stream(in_hz as usize, dev_ch as usize, in_hz as usize / 2 + 123);
    let step = dev_ch as usize * 997;
    for blk in all.chunks(step) {
        assert!(m.push(blk));
        std::thread::sleep(std::time::Duration::from_micros(300));
    }
    let tail = stream(in_hz as usize, dev_ch as usize, 5);
    let done = end_with(&rec, &m, &tail).unwrap();
    assert!(done.is_complete());
    let k = done.sink;
    let mut h = 0xcbf29ce484222325u64;
    for (s, v) in &k.chunks {
        fnv(&mut h, *v as u32);
        for x in s {
            fnv(&mut h, x.to_bits());
        }
    }
    (k.frames(), h)
}

fn cfg(rate: Option<u32>, channels: Channels, fpc: usize) -> RecorderConfig {
    RecorderConfig {
        sample_rate: rate,
        channels,
        frames_per_chunk: Some(fpc),
        ..Default::default()
    }
}

#[test]
fn conversion_output_is_pinned() {
    let cases: [(u32, u16, RecorderConfig, usize, u64); 5] = [
        (
            48_000,
            1,
            cfg(Some(16_000), Channels::All, 480),
            8213,
            0x16347d00afa312a6,
        ),
        (
            44_100,
            2,
            cfg(Some(16_000), Channels::All, 480),
            8286,
            0x57dbbe2fd8608b01,
        ),
        (
            16_000,
            1,
            cfg(Some(48_000), Channels::All, 1000),
            25920,
            0x1e055868a01f1ff4,
        ),
        (
            48_000,
            2,
            cfg(None, Channels::MixToMono, 100),
            24128,
            0x7002238a34770482,
        ),
        (
            8_000,
            3,
            cfg(Some(16_000), Channels::Only(1), 160),
            9280,
            0x6e32853bbe5682fe,
        ),
    ];
    for (i, (rate, ch, c, frames, hash)) in cases.into_iter().enumerate() {
        let got = digest(rate, ch, c);
        assert_eq!(got, (frames, hash), "case {i}");
    }
}

#[test]
fn output_length_follows_the_delay_formula() {
    for (rate, expect_delay) in [(48_000u32, 171usize), (44_100, 240)] {
        let m = mic(rate, 1);
        let rec: Recorder<Keeper> = open(&m, cfg(Some(16_000), Channels::All, 480));
        begin(&rec, Keeper::default());
        let n = 4096usize;
        assert!(m.push(&stream(rate as usize, 1, n - 1)));
        let done = end_with(&rec, &m, &[0.5f32]).unwrap();
        let want = n * 16_000 / rate as usize + expect_delay;
        assert_eq!(done.sink.frames(), want, "{rate}");
    }
}

#[test]
fn error_text_is_stable() {
    let dev = InputDevice {
        id: "i".into(),
        name: "Mic".into(),
        occurrence: 0,
        backend: "BE".into(),
        is_default: true,
        id_is_stable: true,
        channels: None,
        is_monitor: false,
    };
    let table: [(ErrorKind, &str, &str); 17] = [
        (
            ErrorKind::DeviceUnavailable,
            "no input device is available",
            "Mic (BE) is not available",
        ),
        (
            ErrorKind::DeviceBusy,
            "the input device is in use by another application",
            "Mic (BE) is in use by another application",
        ),
        (
            ErrorKind::PermissionDenied,
            "microphone access was denied",
            "Mic (BE) access was denied",
        ),
        (
            ErrorKind::UnsupportedFormat,
            "the requested format is not supported",
            "Mic (BE) cannot deliver the requested format",
        ),
        (
            ErrorKind::InvalidChannel,
            "the requested channel does not exist",
            "Mic (BE) has no such channel",
        ),
        (
            ErrorKind::OpenTimedOut,
            "the input device did not finish opening in time",
            "Mic (BE) did not finish opening in time",
        ),
        (
            ErrorKind::NoAudio,
            "the input device never delivered audio",
            "Mic (BE) never delivered audio",
        ),
        (
            ErrorKind::DeviceLost,
            "the input device disconnected",
            "Mic (BE) disconnected",
        ),
        (
            ErrorKind::StreamInvalidated,
            "the input stream was invalidated",
            "Mic (BE) stream was invalidated",
        ),
        (
            ErrorKind::Stalled,
            "the input device stopped delivering audio",
            "Mic (BE) stopped delivering audio",
        ),
        (
            ErrorKind::SinkStalled,
            "the sink stopped returning",
            "the sink stopped returning",
        ),
        (
            ErrorKind::Backend,
            "the audio backend reported an error",
            "Mic (BE) reported an error",
        ),
        (
            ErrorKind::Processing,
            "audio processing failed (a bug in ghostwriter-recorder)",
            "audio processing failed (a bug in ghostwriter-recorder)",
        ),
        (
            ErrorKind::AlreadyRecording,
            "a recording is already active",
            "a recording is already active",
        ),
        (
            ErrorKind::NotRecording,
            "there is no recording to stop",
            "there is no recording to stop",
        ),
        (
            ErrorKind::StopFromSink,
            "stop cannot be called from inside the sink",
            "stop cannot be called from inside the sink",
        ),
        (
            ErrorKind::CloseTimedOut,
            "the input device did not finish closing in time",
            "Mic (BE) did not finish closing in time",
        ),
    ];
    for (kind, bare, with_dev) in table {
        assert_eq!(Error::new(kind).to_string(), bare);
        let full = Error::new(kind).with_device(dev.clone()).with_detail("why");
        assert_eq!(full.to_string(), format!("{with_dev}: why"));
        let timed = Error::new(kind).with_elapsed(std::time::Duration::from_millis(1500));
        assert_eq!(timed.to_string(), format!("{bare} 1.5 s into the stream"));
    }
    let e = Error::new(ErrorKind::DeviceLost)
        .with_device(dev)
        .with_elapsed(std::time::Duration::from_secs(2))
        .with_detail("x");
    assert_eq!(
        e.to_string(),
        "Mic (BE) disconnected 2.0 s into the stream: x"
    );
    assert_eq!(
        (
            e.kind(),
            e.detail(),
            e.elapsed().is_some(),
            e.device().is_some()
        ),
        (ErrorKind::DeviceLost, Some("x"), true, true)
    );
}

#[test]
fn configs_and_chunks_behave() {
    let s = RecorderConfig::speech();
    assert_eq!(
        (
            s.device.clone(),
            s.sample_rate,
            s.channels,
            s.frames_per_chunk,
            s.take_headset
        ),
        (None, Some(16_000), Channels::MixToMono, Some(480), false)
    );
    let d = RecorderConfig::default();
    assert_eq!(
        (d.sample_rate, d.channels, d.frames_per_chunk),
        (None, Channels::All, None)
    );

    let samples = [0.0f32, 0.0, 0.0, 0.5, 0.0, 0.0];
    let silent = AudioChunk {
        samples: &samples,
        sample_rate: 16_000,
        channels: 1,
        valid_frames: 3,
    };
    assert!(silent.is_digital_silence());
    let loud = AudioChunk {
        valid_frames: 4,
        ..silent
    };
    assert!(!loud.is_digital_silence());

    let mut sink = CollectingSink::new();
    sink.process_chunk(loud);
    sink.process_chunk(silent);
    assert_eq!(sink.into_samples(), vec![0.0, 0.0, 0.0, 0.5, 0.0, 0.0, 0.0]);
    let mut boxed: Box<dyn Sink> = Box::new(CollectingSink::new());
    boxed.process_chunk(silent);
}
