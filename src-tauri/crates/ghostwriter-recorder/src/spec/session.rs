use std::sync::{Arc, Mutex, Weak, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use super::harness::*;
use crate::backend::SampleFormat;
use crate::{AudioChunk, Channels, CollectingSink, ErrorKind, Recorder, RecorderConfig, Sink};

#[test]
fn exactly_the_audio_from_start_to_boundary_is_delivered() {
    let m = mic(16_000, 1);
    let rec = open_as::<Keeper>(&m, passthrough(160));
    feed(&m, &ramp(0, 500));
    settle();
    begin(&rec, Keeper::default());
    let body = ramp(1000, 1234);
    let tail = ramp(5000, 77);
    feed(&m, &body);
    let done = end_with(&rec, &m, &tail).unwrap();
    assert!(done.is_complete());
    let want: Vec<f32> = body.iter().chain(&tail).copied().collect();
    let k = done.sink;
    assert_eq!(k.real(), want);
    assert_eq!(k.frames(), 1311);
    assert!(k.chunks.iter().all(|c| c.0.len() == 160));
    let (last, rest) = k.chunks.split_last().unwrap();
    assert!(rest.iter().all(|c| c.1 == 160));
    assert_eq!(last.1, 1311 % 160);
    assert!(last.0[last.1..].iter().all(|&x| x == 0.0));
    assert_eq!((k.rate, k.channels), (16_000, 1));
}

#[test]
fn back_to_back_recordings_do_not_lose_or_leak() {
    let m = mic(16_000, 1);
    let rec = open_as::<Keeper>(&m, passthrough(480));
    for round in 0..4 {
        feed(&m, &ramp(9000 + round, 300));
        settle();
        begin(&rec, Keeper::default());
        let body = ramp(round * 10, 200 + round * 7);
        feed(&m, &body);
        let tail = [0.75f32 + round as f32];
        let done = end_with(&rec, &m, &tail).unwrap();
        let mut want = body.clone();
        want.extend_from_slice(&tail);
        assert_eq!(done.sink.real(), want, "round {round}");
    }
    begin(&rec, Keeper::default());
    feed(&m, &[0.5f32, 0.25]);
    let done = end_with(&rec, &m, &[0.125f32]).unwrap();
    assert_eq!(done.sink.real(), vec![0.5, 0.25, 0.125]);
}

#[test]
fn a_second_start_is_refused_and_hands_the_sink_back() {
    let m = mic(16_000, 1);
    let rec = open_as::<CollectingSink>(&m, passthrough(160));
    begin(&rec, CollectingSink::new());
    let refused = rec.start(CollectingSink::new()).unwrap_err();
    assert_eq!(refused.error.kind(), ErrorKind::AlreadyRecording);
    let _back: CollectingSink = refused.sink;
    end_with(&rec, &m, &[0.0f32]).unwrap();
    begin(&rec, CollectingSink::new());
}

#[test]
fn only_one_of_several_concurrent_stops_wins() {
    let m = mic(16_000, 1);
    let rec: Arc<Recorder<CollectingSink>> = Arc::new(open(&m, passthrough(160)));
    for _ in 0..5 {
        begin(&rec, CollectingSink::new());
        let outcomes: Vec<_> = thread::scope(|s| {
            let jobs: Vec<_> = (0..4).map(|_| s.spawn(|| rec.stop())).collect();
            let mut v = Vec::new();
            for j in jobs {
                while !j.is_finished() {
                    m.push(&[0.0f32; 16]);
                    thread::yield_now();
                }
                v.push(j.join().unwrap());
            }
            v
        });
        assert_eq!(outcomes.iter().filter(|r| r.is_ok()).count(), 1);
        assert!(
            outcomes
                .iter()
                .filter_map(|r| r.as_ref().err())
                .all(|e| e.kind() == ErrorKind::NotRecording)
        );
    }
}

#[test]
fn drop_and_close_release_the_stream() {
    let m = mic(16_000, 1);
    {
        let rec = open_as::<CollectingSink>(&m, passthrough(160));
        begin(&rec, CollectingSink::new());
        assert!(m.is_streaming());
    }
    assert!(!m.is_streaming());

    let m = mic(48_000, 2);
    let rec = open_as::<CollectingSink>(&m, RecorderConfig::speech());
    let t = Instant::now();
    rec.close().unwrap();
    assert!(t.elapsed() < Duration::from_secs(1));
    assert!(!m.is_streaming());
}

#[test]
fn a_sink_may_drop_its_own_recorder() {
    struct Dropper(Arc<Mutex<Option<Recorder<Dropper>>>>);
    impl Sink for Dropper {
        fn process_chunk(&mut self, _: AudioChunk<'_>) {
            drop(self.0.lock().unwrap().take());
        }
    }
    let m = mic(16_000, 1);
    let cell = Arc::new(Mutex::new(None));
    let rec = open_as::<Dropper>(&m, passthrough(160));
    begin(&rec, Dropper(Arc::clone(&cell)));
    *cell.lock().unwrap() = Some(rec);
    feed(&m, &ramp(0, 320));
    until("recorder closed by sink", || !m.is_streaming());
}

#[test]
fn stop_inside_the_sink_is_refused_and_the_recording_goes_on() {
    struct Meddler {
        rec: Arc<Mutex<Weak<Recorder<Meddler>>>>,
        report: Option<mpsc::Sender<ErrorKind>>,
        got: Vec<f32>,
    }
    impl Sink for Meddler {
        fn process_chunk(&mut self, c: AudioChunk<'_>) {
            if let Some(tx) = self.report.take() {
                let rec = self.rec.lock().unwrap().upgrade().unwrap();
                let _ = tx.send(rec.stop().err().expect("must fail").kind());
            }
            self.got.extend_from_slice(&c.samples[..c.valid_frames]);
        }
    }
    let m = mic(16_000, 1);
    let rec: Arc<Recorder<Meddler>> = Arc::new(open(&m, passthrough(160)));
    let (tx, rx) = mpsc::channel();
    begin(
        &rec,
        Meddler {
            rec: Arc::new(Mutex::new(Arc::downgrade(&rec))),
            report: Some(tx),
            got: Vec::new(),
        },
    );
    feed(&m, &ramp(0, 320));
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(1)).unwrap(),
        ErrorKind::StopFromSink
    );
    let done = end_with(&rec, &m, &ramp(320, 160)).unwrap();
    assert!(done.is_complete());
    assert_eq!(done.sink.got, ramp(0, 480));
}

#[test]
fn collecting_sink_leaves_padding_out() {
    let m = mic(16_000, 2);
    let cfg = RecorderConfig {
        channels: Channels::All,
        frames_per_chunk: Some(100),
        ..RecorderConfig::default()
    };
    let rec = open_as::<CollectingSink>(&m, cfg);
    begin(&rec, CollectingSink::new());
    let body = ramp(0, 260);
    feed(&m, &body);
    let done = end_with(&rec, &m, &[0.5f32, -0.5]).unwrap();
    let mut want = body;
    want.extend([0.5, -0.5]);
    assert_eq!(done.sink.into_samples(), want);
}

#[test]
fn headset_is_held_only_while_recording() {
    let m = mic(16_000, 1);
    let cfg = RecorderConfig {
        take_headset: true,
        ..passthrough(160)
    };
    let rec = open_as::<Keeper>(&m, cfg);
    for n in 1..=2 {
        begin(&rec, Keeper::default());
        until("held", || m.headset_holds().len() == 2 * n - 1);
        end_with(&rec, &m, &[0.5f32]).unwrap();
        until("released", || m.headset_holds().len() == 2 * n);
    }
    assert_eq!(m.headset_holds(), [true, false, true, false]);
}

#[test]
fn bad_requests_fail_at_open_and_good_ones_open() {
    let m = mic(48_000, 2);
    let base = RecorderConfig::default;
    let rejected: Vec<(RecorderConfig, ErrorKind)> = vec![
        (
            RecorderConfig {
                channels: Channels::Only(2),
                ..base()
            },
            ErrorKind::InvalidChannel,
        ),
        (
            RecorderConfig {
                sample_rate: Some(0),
                ..base()
            },
            ErrorKind::UnsupportedFormat,
        ),
        (
            RecorderConfig {
                sample_rate: Some(999),
                ..base()
            },
            ErrorKind::UnsupportedFormat,
        ),
        (
            RecorderConfig {
                sample_rate: Some(768_001),
                ..base()
            },
            ErrorKind::UnsupportedFormat,
        ),
        (
            RecorderConfig {
                frames_per_chunk: Some(0),
                ..base()
            },
            ErrorKind::UnsupportedFormat,
        ),
        (
            RecorderConfig {
                frames_per_chunk: Some(480_001),
                ..base()
            },
            ErrorKind::UnsupportedFormat,
        ),
        (
            RecorderConfig {
                frames_per_chunk: Some(usize::MAX),
                ..base()
            },
            ErrorKind::UnsupportedFormat,
        ),
    ];
    for (cfg, want) in rejected {
        let failure = match try_open::<CollectingSink>(&m, cfg.clone(), None, bounds()) {
            Ok(_) => panic!("{cfg:?} opened"),
            Err(f) => f,
        };
        assert_eq!(failure.kind(), want, "{cfg:?}");
        assert!(failure.detail().is_some());
        assert!(!m.is_streaming());
    }
    let accepted = vec![
        RecorderConfig {
            sample_rate: Some(1000),
            ..base()
        },
        RecorderConfig {
            sample_rate: Some(768_000),
            frames_per_chunk: Some(7_680_000),
            ..base()
        },
        RecorderConfig {
            channels: Channels::Only(1),
            ..base()
        },
        RecorderConfig {
            sample_rate: Some(44_056),
            ..base()
        },
    ];
    for cfg in accepted {
        try_open::<CollectingSink>(&m, cfg, None, bounds()).expect("opens");
    }
}

#[test]
fn info_reports_resolved_formats() {
    let m = mic(44_100, 2);
    let rec = open_as::<CollectingSink>(&m, RecorderConfig::default());
    let i = rec.info();
    assert_eq!(
        (i.device_format.sample_rate, i.device_format.channels),
        (44_100, 2)
    );
    assert_eq!((i.format.sample_rate, i.format.channels), (44_100, 2));
    assert_eq!(i.frames_per_chunk, 441);
    assert_eq!(i.device.name, "Fake Mic");
    drop(rec);
    let rec = open_as::<CollectingSink>(&m, RecorderConfig::speech());
    let i = rec.info();
    assert_eq!(
        (i.format.sample_rate, i.format.channels, i.frames_per_chunk),
        (16_000, 1, 480)
    );
    drop(rec);
    let rec: Recorder<CollectingSink> = open(
        &m,
        RecorderConfig {
            channels: Channels::Only(1),
            sample_rate: Some(44_056),
            ..Default::default()
        },
    );
    assert_eq!(rec.info().frames_per_chunk, 441);
    assert_eq!(rec.info().format.channels, 1);
}

#[test]
fn channels_stay_apart_through_conversion() {
    let m = mic(48_000, 2);
    let cfg = RecorderConfig {
        sample_rate: Some(16_000),
        channels: Channels::All,
        frames_per_chunk: Some(480),
        ..Default::default()
    };
    let rec = open_as::<Keeper>(&m, cfg);
    let tone = |n: usize, off: usize| -> Vec<f32> {
        (0..n)
            .flat_map(|i| {
                let t = (i + off) as f64 / 48_000.0;
                [((6.283185307 * 440.0 * t).sin() * 0.5) as f32, 0.0]
            })
            .collect()
    };
    for round in 0..3 {
        begin(&rec, Keeper::default());
        for (i, n) in [1usize, 777, 1024, 3, 4000].iter().enumerate() {
            feed(&m, &tone(*n, i * 5000));
        }
        let done = end_with(&rec, &m, &tone(13, 0)).unwrap();
        assert_eq!(done.sink.channels, 2);
        let all = done.sink.everything();
        assert!(
            all.iter().skip(1).step_by(2).all(|&x| x == 0.0),
            "round {round}"
        );
        assert!(all.iter().step_by(2).any(|&x| x.abs() > 0.3));
    }
}

#[test]
fn overrun_drops_whole_frames_and_is_counted() {
    struct Slow(crate::backend::fake::Gate, Keeper, Arc<Mutex<bool>>);
    impl Sink for Slow {
        fn process_chunk(&mut self, c: AudioChunk<'_>) {
            if self.1.chunks.is_empty() {
                *self.2.lock().unwrap() = true;
                self.0.wait();
            }
            self.1.process_chunk(c);
        }
    }
    let m = mic(16_000, 2);
    let cfg = RecorderConfig {
        channels: Channels::All,
        frames_per_chunk: Some(160),
        ..Default::default()
    };
    let rec = open_as::<Slow>(&m, cfg);
    let gate = crate::backend::fake::Gate::default();
    let entered = Arc::new(Mutex::new(false));
    begin(
        &rec,
        Slow(gate.clone(), Keeper::default(), Arc::clone(&entered)),
    );
    let block = |n: usize| -> Vec<f32> {
        (0..n)
            .flat_map(|i| [0.25 + i as f32 * 1e-6, -0.25])
            .collect()
    };
    feed(&m, &block(160));
    until("sink blocked", || *entered.lock().unwrap());
    let rounds = 3 * 16_000 / 999 + 1;
    for _ in 0..rounds {
        feed(&m, &block(999));
    }
    gate.open();
    let done = end_with(&rec, &m, &block(1)).unwrap();
    assert!(done.dropped_frames > 0);
    assert!(!done.is_complete());
    let real = done.sink.1.real();
    assert!(real.chunks_exact(2).all(|p| p[0] > 0.0 && p[1] < 0.0));
    let pushed = 160 + rounds as u64 * 999 + 1;
    assert_eq!(done.sink.1.frames() as u64 + done.dropped_frames, pushed);
}

#[test]
fn integer_samples_are_scaled_to_float() {
    let m = mic_in(16_000, 1, SampleFormat::I16);
    let rec = open_as::<CollectingSink>(&m, passthrough(4));
    begin(&rec, CollectingSink::new());
    feed(&m, &[i16::MIN, 0, 16_384]);
    let done = end_with(&rec, &m, &[i16::MAX]).unwrap();
    assert_eq!(
        done.sink.into_samples(),
        vec![-1.0, 0.0, 0.5, i16::MAX as f32 / 32_768.0]
    );
}

#[test]
fn mixdown_and_single_channel_selection() {
    let m = mic(16_000, 3);
    for (channels, want) in [
        (Channels::MixToMono, vec![2.0f32, 5.0]),
        (Channels::Only(2), vec![3.0, 6.0]),
        (Channels::Only(0), vec![1.0, 4.0]),
    ] {
        let cfg = RecorderConfig {
            channels,
            frames_per_chunk: Some(8),
            ..Default::default()
        };
        let rec = open_as::<CollectingSink>(&m, cfg);
        begin(&rec, CollectingSink::new());
        feed(&m, &[1.0f32, 2.0, 3.0]);
        let done = end_with(&rec, &m, &[4.0f32, 5.0, 6.0]).unwrap();
        assert_eq!(done.sink.into_samples(), want);
    }
}
