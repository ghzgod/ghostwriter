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

fn converted(in_hz: u32, dev_ch: u16, cfg: RecorderConfig) -> Keeper {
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
    done.sink
}

/// The frames, and a hash of every bit of `k`.
fn digest(k: &Keeper) -> (usize, u64) {
    let mut h = 0xcbf29ce484222325u64;
    for (s, v) in &k.chunks {
        fnv(&mut h, *v as u32);
        for x in s {
            fnv(&mut h, x.to_bits());
        }
    }
    (k.frames(), h)
}

/// `n` samples of `k`, evenly spread over it.
fn spread(k: &Keeper, n: usize) -> Vec<f32> {
    let all: Vec<f32> = k.chunks.iter().flat_map(|(s, _)| s).copied().collect();
    (1..=n).map(|i| all[i * all.len() / (n + 1)]).collect()
}

fn cfg(rate: Option<u32>, channels: Channels, fpc: usize) -> RecorderConfig {
    RecorderConfig {
        sample_rate: rate,
        channels,
        frames_per_chunk: Some(fpc),
        ..Default::default()
    }
}

/// What `spread` finds in each case below.
#[rustfmt::skip]
const SAMPLES: [[f32; 24]; 5] = [
    [0.29812, 0.36361, -0.19517, -0.30544, 0.22896, 0.33479, -0.18433, -0.31708, 0.25969, 0.38900, -0.15653, -0.33052, 0.24631, 0.35956, -0.14315, -0.34153, 0.21833, 0.38497, -0.11499, -0.35074, 0.20461, 0.37944, -0.14174, 0.00000],
    [0.06787, 0.43597, 0.32501, -0.33245, 0.11726, -0.34966, -0.07654, -0.22708, 0.09512, 0.41594, -0.08182, -0.36109, -0.30536, 0.43924, 0.00533, 0.43475, 0.08136, 0.27463, -0.00843, -0.39258, 0.15561, 0.40910, 0.35614, 0.00000],
    [0.00000, 0.05841, 0.42921, 0.08505, -0.34766, -0.14725, 0.39556, 0.21491, -0.26821, -0.28683, 0.28676, 0.34773, -0.13678, -0.35599, 0.14948, 0.41740, 0.04429, -0.37921, -0.00026, 0.40419, 0.20725, -0.33209, -0.17970, 0.33821],
    [-0.08767, 0.03704, 0.32538, -0.38991, 0.28438, 0.05888, -0.11213, 0.02000, 0.14302, 0.07480, -0.26592, 0.42921, -0.19293, -0.02071, 0.13640, 0.04000, -0.03819, -0.01662, 0.31597, -0.34781, 0.23106, 0.05251, -0.08046, 0.06000],
    [0.00000, 0.00001, -0.10802, 0.45877, -0.11725, -0.29453, 0.33619, 0.20456, -0.36169, 0.09948, 0.39128, -0.27152, -0.17829, 0.37843, -0.01013, -0.37743, 0.27257, 0.25364, -0.31921, 0.01000, 0.42672, -0.17994, -0.25589, 0.34433],
];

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
        let got = converted(rate, ch, c);
        assert_eq!(got.frames(), frames, "case {i}");
        for (n, (x, want)) in spread(&got, 24).iter().zip(SAMPLES[i]).enumerate() {
            assert!(
                (x - want).abs() < 2e-5,
                "case {i}, sample {n}: {x}, not {want}"
            );
        }
        // The last bits of a sine and of a filter differ between processors, so
        // every bit is compared only where the hashes were made.
        if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            assert_eq!(digest(&got), (frames, hash), "case {i}");
        }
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
