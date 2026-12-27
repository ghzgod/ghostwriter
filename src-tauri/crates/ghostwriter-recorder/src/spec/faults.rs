use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use super::harness::*;
use crate::backend::fake::Gate;
use crate::backend::{BackendError, BackendErrorKind};
use crate::{AudioChunk, CollectingSink, EndReason, Error, ErrorKind, Permission, Recorder, Sink};

fn gone() -> BackendError {
    BackendError::new(
        BackendErrorKind::DeviceNotAvailable,
        "kAudioHardwareBadDeviceError",
    )
}

fn failure_of(reason: &EndReason) -> &Error {
    match reason {
        EndReason::RecorderFailed(e) => e,
        other => panic!("expected RecorderFailed, got {other:?}"),
    }
}

fn torn_down(m: &crate::backend::fake::FakeBackend) {
    until("stream torn down", || !m.is_streaming());
}

#[test]
fn device_loss_mid_recording_keeps_audio_and_fails_the_recorder() {
    let m = mic(16_000, 1);
    let (rec, seen) = open_watched::<Keeper>(&m, passthrough(160), bounds());
    begin(&rec, Keeper::default());
    let body = ramp(0, 1000);
    feed(&m, &body);
    nap(30);
    assert!(m.report_error(gone()));
    let e = next_failure(&seen);
    assert_eq!(e.kind(), ErrorKind::DeviceLost);
    assert_eq!(e.device().unwrap().name, "Fake Mic");
    assert!(e.elapsed().is_some());
    assert_eq!(e.detail(), Some("kAudioHardwareBadDeviceError"));
    let text = e.to_string();
    assert!(text.starts_with("Fake Mic (Fake) disconnected "), "{text}");
    assert!(
        text.ends_with(" s into the stream: kAudioHardwareBadDeviceError"),
        "{text}"
    );
    torn_down(&m);

    let t = Instant::now();
    let done = rec.stop().unwrap();
    assert!(t.elapsed() < bounds().pause_ack);
    assert_eq!(failure_of(&done.end_reason).kind(), ErrorKind::DeviceLost);
    assert!(!done.is_complete());
    assert_eq!(done.sink.real(), body);
    expect_refused(rec.start(Keeper::default()), ErrorKind::DeviceLost);
    assert!(seen.try_recv().is_err());
}

#[test]
fn a_removed_device_under_a_live_stream_is_a_loss() {
    let m = mic(16_000, 1);
    let (rec, seen) = open_watched::<Keeper>(&m, passthrough(160), bounds());
    begin(&rec, Keeper::default());
    let body = ramp(0, 1000);
    feed(&m, &body);
    nap(30);
    m.remove_device();
    let e = next_failure(&seen);
    assert_eq!(e.kind(), ErrorKind::DeviceLost);
    assert_eq!(e.detail(), Some("the fake device was removed"));
    torn_down(&m);
    let done = rec.stop().unwrap();
    assert_eq!(failure_of(&done.end_reason).kind(), ErrorKind::DeviceLost);
    assert_eq!(done.sink.real(), body);
}

#[test]
fn idle_failures_surface_at_the_next_start() {
    let m = mic(16_000, 1);
    let rec = open_as::<CollectingSink>(&m, passthrough(160));
    assert!(m.report_error(BackendError::new(
        BackendErrorKind::StreamInvalidated,
        "AUDCLNT_E_RESOURCES_INVALIDATED"
    )));
    torn_down(&m);
    let e = rec.start(CollectingSink::new()).unwrap_err();
    assert_eq!(e.error.kind(), ErrorKind::StreamInvalidated);
    assert_eq!(rec.stop().unwrap_err().kind(), ErrorKind::NotRecording);
    rec.close().unwrap();

    let m = mic(16_000, 1);
    let (rec, seen) = open_watched::<CollectingSink>(&m, passthrough(160), bounds());
    m.remove_device();
    expect_failure(&seen, ErrorKind::DeviceLost);
    expect_refused(rec.start(CollectingSink::new()), ErrorKind::DeviceLost);
}

#[test]
fn error_kinds_map_from_runtime_reports() {
    let cases = [
        (
            BackendErrorKind::StreamInvalidated,
            ErrorKind::StreamInvalidated,
        ),
        (
            BackendErrorKind::DeviceChanged,
            ErrorKind::StreamInvalidated,
        ),
        (
            BackendErrorKind::PermissionDenied,
            ErrorKind::PermissionDenied,
        ),
        (BackendErrorKind::UnsupportedConfig, ErrorKind::Backend),
        (BackendErrorKind::DeviceBusy, ErrorKind::Backend),
        (BackendErrorKind::Other, ErrorKind::Backend),
    ];
    for (reported, expected) in cases {
        let m = mic(16_000, 1);
        let (_rec, seen) = open_watched::<Keeper>(&m, passthrough(160), bounds());
        assert!(m.report_error(BackendError::new(reported, "x")));
        assert_eq!(
            seen.recv_timeout(PATIENCE).unwrap().kind(),
            expected,
            "{reported:?}"
        );
    }
}

#[test]
fn survivable_errors_do_not_fail_anything() {
    let m = mic(16_000, 1);
    let rec = open_as::<Keeper>(&m, passthrough(160));
    begin(&rec, Keeper::default());
    for _ in 0..3 {
        assert!(m.report_error(BackendError::new(BackendErrorKind::Xrun, "xrun")));
    }
    assert!(m.report_error(BackendError::new(BackendErrorKind::RealtimeDenied, "rt")));
    feed(&m, &ramp(0, 100));
    let done = end_with(&rec, &m, &[0.5f32]).unwrap();
    assert!(done.is_complete());
    assert!(m.is_streaming());
}

#[test]
fn an_overload_counts_only_when_audio_is_missing() {
    for (overload, complete) in [(true, false), (false, true)] {
        let m = mic(16_000, 1);
        let rec = open_as::<Keeper>(&m, passthrough(160));
        begin(&rec, Keeper::default());
        feed(&m, &ramp(0, 100));
        std::thread::sleep(Duration::from_millis(250));
        if overload {
            assert!(m.report_error(BackendError::new(BackendErrorKind::Xrun, "xrun")));
        }
        feed(&m, &ramp(100, 100));
        let done = end_with(&rec, &m, &[0.5f32]).unwrap();
        assert_eq!(done.is_complete(), complete, "{:?}", done.gap);
    }
}

#[test]
fn silence_from_the_device_fails_with_no_audio_even_for_empty_callbacks() {
    for empties in [false, true] {
        let m = mic(16_000, 1);
        let mut t = bounds();
        t.no_audio = Duration::from_millis(150);
        let (rec, seen) = open_watched::<Keeper>(&m, passthrough(160), t);
        begin(&rec, Keeper::default());
        let limit = Instant::now() + PATIENCE;
        let e = loop {
            if empties {
                m.push::<f32>(&[]);
            }
            if let Ok(e) = seen.try_recv() {
                break e;
            }
            assert!(Instant::now() < limit);
            nap(5);
        };
        assert_eq!(e.kind(), ErrorKind::NoAudio);
        assert!(!m.is_streaming());
        let done = rec.stop().unwrap();
        assert_eq!(failure_of(&done.end_reason).kind(), ErrorKind::NoAudio);
        assert!(done.sink.chunks.is_empty());
    }
}

#[test]
fn callbacks_that_stop_mid_recording_mean_stalled() {
    let m = mic(16_000, 1);
    let mut t = bounds();
    t.stall = Duration::from_millis(150);
    let (rec, seen) = open_watched::<Keeper>(&m, passthrough(160), t);
    begin(&rec, Keeper::default());
    feed(&m, &ramp(0, 500));
    expect_failure(&seen, ErrorKind::Stalled);
    let done = rec.stop().unwrap();
    assert_eq!(failure_of(&done.end_reason).kind(), ErrorKind::Stalled);
    assert_eq!(done.sink.real(), ramp(0, 500));
}

/// A stream of a block a millisecond that knows the longest time between two
/// of its blocks, whatever happened in that time.
struct Steady<'a> {
    mic: &'a crate::backend::fake::FakeBackend,
    last: Instant,
    longest: Duration,
}

impl Steady<'_> {
    fn stream_while(&mut self, mut go: impl FnMut() -> bool) {
        while go() {
            self.mic.push(&[0.2f32; 32]);
            self.longest = self.longest.max(self.last.elapsed());
            self.last = Instant::now();
            nap(1);
        }
    }

    fn stream_for(&mut self, ms: u64) {
        let until = Instant::now() + Duration::from_millis(ms);
        self.stream_while(|| Instant::now() < until);
    }
}

#[test]
fn healthy_streams_survive_tight_stall_bounds() {
    let bound = Duration::from_millis(100);
    let attempt = || {
        let m = mic(16_000, 1);
        let mut t = bounds();
        t.stall = bound;
        t.no_audio = bound;
        let (rec, seen) = open_watched::<Keeper>(&m, passthrough(160), t);
        let mut steady = Steady {
            mic: &m,
            last: Instant::now(),
            longest: Duration::ZERO,
        };
        let mut wrong = None;
        for _ in 0..4 {
            steady.stream_for(40);
            if let Err(refused) = rec.start(Keeper::default()) {
                wrong = Some(format!("{:?}", refused.error));
                break;
            }
            steady.stream_for(40);
            thread::scope(|s| {
                let job = s.spawn(|| rec.stop());
                steady.stream_while(|| !job.is_finished());
                match job.join().unwrap() {
                    Ok(done) if done.is_complete() => {}
                    Ok(done) => wrong = Some(format!("{:?}, {:?}", done.end_reason, done.gap)),
                    Err(e) => wrong = Some(format!("{e:?}")),
                }
            });
        }
        let wrong = wrong.or(seen.try_recv().ok().map(|e| format!("{e:?}")));
        (wrong, steady.longest.max(steady.last.elapsed()))
    };
    // A machine that kept this test waiting that long, or the thread that watches
    // the stream, gave no healthy stream, so such an attempt says nothing.
    for _ in 0..50 {
        let (wrong, longest) = attempt();
        let Some(wrong) = wrong else { return };
        assert!(
            longest >= bound / 2 || wrong.contains("the process was suspended"),
            "a stream with a block every {longest:?} at most ended with {wrong}"
        );
    }
    panic!("no attempt had a healthy stream");
}

#[test]
fn no_acknowledgement_during_stop_is_stalled_and_keeps_audio() {
    let m = mic(16_000, 1);
    let mut t = bounds();
    t.pause_ack = Duration::from_millis(150);
    let (rec, seen) = open_watched::<Keeper>(&m, passthrough(160), t);
    begin(&rec, Keeper::default());
    feed(&m, &ramp(0, 700));
    let done = rec.stop().unwrap();
    assert_eq!(failure_of(&done.end_reason).kind(), ErrorKind::Stalled);
    assert_eq!(done.sink.real(), ramp(0, 700));
    expect_failure(&seen, ErrorKind::Stalled);
    torn_down(&m);
}

#[test]
fn a_device_failure_during_the_stop_handshake_is_not_called_stalled() {
    let m = mic(16_000, 1);
    let mut t = bounds();
    t.pause_ack = Duration::from_secs(3);
    t.stop = Duration::from_secs(4);
    let rec = try_open::<Keeper>(&m, passthrough(160), None, t).unwrap();
    begin(&rec, Keeper::default());
    feed(&m, &ramp(0, 300));
    let t0 = Instant::now();
    let done = thread::scope(|s| {
        let job = s.spawn(|| rec.stop());
        nap(150);
        assert!(m.report_error(gone()));
        job.join().unwrap()
    })
    .unwrap();
    assert!(t0.elapsed() < Duration::from_secs(2));
    assert_eq!(failure_of(&done.end_reason).kind(), ErrorKind::DeviceLost);
    assert_eq!(done.sink.real(), ramp(0, 300));
}

#[test]
fn a_failed_stream_still_writing_cannot_hold_up_stop() {
    struct Plodder;
    impl Sink for Plodder {
        fn process_chunk(&mut self, _: AudioChunk<'_>) {
            nap(2);
        }
    }
    let m = mic(16_000, 1);
    let mut t = bounds();
    t.stop = Duration::from_secs(10);
    let rec = try_open::<Plodder>(&m, passthrough(1_600), None, t).unwrap();
    let hold = m.hang_teardown();
    begin(&rec, Plodder);
    let pushing = AtomicBool::new(true);
    let result = thread::scope(|s| {
        s.spawn(|| {
            while pushing.load(Ordering::Relaxed) {
                m.push(&[0.1f32; 1_600]);
                nap(1);
            }
        });
        nap(100);
        assert!(m.report_error(gone()));
        nap(100);
        let r = rec.stop();
        pushing.store(false, Ordering::Relaxed);
        r
    });
    let done = result.unwrap();
    assert_eq!(failure_of(&done.end_reason).kind(), ErrorKind::DeviceLost);
    hold.open();
}

#[derive(Debug)]
struct PanicsAt(usize, Keeper);
impl Sink for PanicsAt {
    fn process_chunk(&mut self, c: AudioChunk<'_>) {
        if self.1.chunks.len() == self.0 {
            panic!("sink bug at chunk {}", self.0);
        }
        self.1.process_chunk(c);
    }
}

#[test]
fn a_sink_panic_ends_only_that_recording() {
    let m = mic(16_000, 1);
    let (rec, seen) = open_watched::<PanicsAt>(&m, passthrough(160), bounds());
    begin(&rec, PanicsAt(2, Keeper::default()));
    feed(&m, &ramp(0, 800));
    let done = end_with(&rec, &m, &[0.0f32]).unwrap();
    match &done.end_reason {
        EndReason::SinkPanicked(msg) => assert_eq!(msg, "sink bug at chunk 2"),
        other => panic!("{other:?}"),
    }
    assert_eq!(done.sink.1.chunks.len(), 2);
    assert!(!done.is_complete());

    // The first one ended before its last block, which is still queued.
    begin(&rec, PanicsAt(usize::MAX, Keeper::default()));
    feed(&m, &ramp(0, 200));
    let done = end_with(&rec, &m, &[0.5f32]).unwrap();
    assert!(done.is_complete());
    assert_eq!(done.sink.1.frames(), 201);
    assert!(seen.try_recv().is_err());
}

#[test]
fn a_recording_that_ended_alone_still_holds_the_slot() {
    let m = mic(16_000, 1);
    let rec = open_as::<PanicsAt>(&m, passthrough(160));
    begin(&rec, PanicsAt(0, Keeper::default()));
    feed(&m, &ramp(0, 320));
    nap(60);
    let e = rec.start(PanicsAt(0, Keeper::default())).unwrap_err();
    assert_eq!(e.error.kind(), ErrorKind::AlreadyRecording);
    let done = rec.stop().unwrap();
    assert!(matches!(done.end_reason, EndReason::SinkPanicked(_)));
}

#[derive(Debug)]
struct Stuck(Gate);
impl Sink for Stuck {
    fn process_chunk(&mut self, _: AudioChunk<'_>) {
        self.0.wait();
    }
}

#[test]
fn a_sink_that_never_returns_trips_the_heartbeat() {
    let m = mic(16_000, 1);
    let mut t = bounds();
    t.heartbeat = Duration::from_millis(200);
    let (rec, seen) = open_watched::<Stuck>(&m, passthrough(160), t);
    let gate = Gate::default();
    begin(&rec, Stuck(gate.clone()));
    feed(&m, &ramp(0, 320));
    expect_failure(&seen, ErrorKind::SinkStalled);
    torn_down(&m);
    let t0 = Instant::now();
    assert_eq!(rec.stop().unwrap_err().kind(), ErrorKind::SinkStalled);
    assert!(t0.elapsed() < Duration::from_millis(500));
    expect_refused(rec.start(Stuck(gate.clone())), ErrorKind::SinkStalled);
    let t0 = Instant::now();
    rec.close().unwrap();
    assert!(t0.elapsed() < Duration::from_secs(2));
    gate.open();
}

#[test]
fn a_sink_stuck_inside_stop_trips_the_stop_deadline() {
    let m = mic(16_000, 1);
    let mut t = bounds();
    t.stop = Duration::from_millis(700);
    let (rec, seen) = open_watched::<Stuck>(&m, passthrough(160), t);
    let gate = Gate::default();
    begin(&rec, Stuck(gate.clone()));
    let result = thread::scope(|s| {
        let job = s.spawn(|| rec.stop());
        nap(120);
        feed(&m, &ramp(0, 320));
        job.join().unwrap()
    });
    assert_eq!(result.err().unwrap().kind(), ErrorKind::SinkStalled);
    expect_failure(&seen, ErrorKind::SinkStalled);
    torn_down(&m);
    expect_refused(rec.start(Stuck(gate.clone())), ErrorKind::SinkStalled);
    gate.open();
}

#[test]
fn the_handler_runs_once_even_if_it_panics() {
    let m = mic(16_000, 1);
    let calls = Arc::new(Mutex::new(0));
    let c = Arc::clone(&calls);
    let rec = try_open::<CollectingSink>(
        &m,
        passthrough(160),
        Some(Box::new(move |_| {
            *c.lock().unwrap() += 1;
            panic!("handler bug");
        })),
        bounds(),
    )
    .unwrap();
    assert!(m.report_error(gone()));
    until("handler", || *calls.lock().unwrap() == 1);
    m.report_error(gone());
    nap(60);
    assert_eq!(*calls.lock().unwrap(), 1);
    expect_refused(rec.start(CollectingSink::new()), ErrorKind::DeviceLost);
    rec.close().unwrap();
}

#[test]
fn a_device_thread_panic_is_reported_as_processing() {
    let m = mic(16_000, 1);
    let (rec, seen) = open_watched::<Keeper>(&m, passthrough(160), bounds());
    begin(&rec, Keeper::default());
    feed(&m, &ramp(0, 1000));
    m.panic_in_check_device();
    let e = next_failure(&seen);
    assert_eq!(e.kind(), ErrorKind::Processing);
    assert_eq!(
        e.detail(),
        Some("the device thread panicked: fake backend bug")
    );
    torn_down(&m);
    let done = rec.stop().unwrap();
    assert_eq!(failure_of(&done.end_reason).kind(), ErrorKind::Processing);
    assert_eq!(done.sink.real(), ramp(0, 1000));
    rec.close().unwrap();
}

#[test]
fn the_handler_may_stop_and_close_its_own_recorder() {
    let m = mic(16_000, 1);
    let cell: Arc<Mutex<Option<Recorder<Keeper>>>> = Arc::new(Mutex::new(None));
    let (tx, rx) = std::sync::mpsc::channel();
    let inner = Arc::clone(&cell);
    let rec = try_open::<Keeper>(
        &m,
        passthrough(160),
        Some(Box::new(move |_| {
            let rec = inner.lock().unwrap().take().unwrap();
            let stopped = rec.stop().map(|s| s.sink.real());
            let _ = tx.send((stopped, rec.close()));
        })),
        bounds(),
    )
    .unwrap();
    begin(&rec, Keeper::default());
    feed(&m, &ramp(0, 400));
    *cell.lock().unwrap() = Some(rec);
    assert!(m.report_error(gone()));
    let (stopped, closed) = rx.recv_timeout(PATIENCE).unwrap();
    assert_eq!(stopped.unwrap(), ramp(0, 400));
    closed.unwrap();
    assert!(!m.is_streaming());
}

#[test]
fn open_errors_map_to_kinds() {
    use BackendErrorKind as P;
    let table: [(&str, P, ErrorKind); 5] = [
        (
            "Failed to build input stream: Unauthorized",
            P::PermissionDenied,
            ErrorKind::PermissionDenied,
        ),
        (
            "No input device found",
            P::DeviceNotAvailable,
            ErrorKind::DeviceUnavailable,
        ),
        (
            "AUDCLNT_E_DEVICE_IN_USE",
            P::DeviceBusy,
            ErrorKind::DeviceBusy,
        ),
        ("odd", P::UnsupportedConfig, ErrorKind::Backend),
        ("something else", P::Other, ErrorKind::Backend),
    ];
    for (msg, platform, expected) in table {
        let m = mic(16_000, 1);
        m.fail_next_open(BackendError::new(platform, msg));
        let failure = try_open::<CollectingSink>(&m, passthrough(160), None, bounds())
            .err()
            .unwrap();
        assert_eq!(failure.kind(), expected);
        assert!(failure.detail().unwrap().ends_with(msg), "{failure}");
        assert_eq!(failure.elapsed(), None);
        assert!(!m.is_streaming());
    }
    let m = mic(16_000, 1);
    let cfg = crate::RecorderConfig {
        device: Some("fake:nope".into()),
        ..passthrough(160)
    };
    let e = try_open::<CollectingSink>(&m, cfg, None, bounds())
        .err()
        .unwrap();
    assert_eq!(e.kind(), ErrorKind::DeviceUnavailable);
}

#[test]
fn a_hung_open_times_out_and_the_late_stream_lets_go() {
    let m = mic(16_000, 1);
    let gate = m.hang_next_start();
    let mut t = bounds();
    t.open = Duration::from_millis(200);
    let t0 = Instant::now();
    let e = try_open::<CollectingSink>(&m, passthrough(160), None, t)
        .err()
        .unwrap();
    assert_eq!(e.kind(), ErrorKind::OpenTimedOut);
    assert!(t0.elapsed() < Duration::from_secs(1));
    gate.open();
    until("late start", || m.streams_started() == 1);
    until("late release", || !m.is_streaming());
}

#[test]
fn a_hung_teardown_times_out_close() {
    let m = mic(16_000, 1);
    let mut t = bounds();
    t.close = Duration::from_millis(200);
    let rec = try_open::<CollectingSink>(&m, passthrough(160), None, t).unwrap();
    let gate = m.hang_teardown();
    let t0 = Instant::now();
    assert_eq!(rec.close().unwrap_err().kind(), ErrorKind::CloseTimedOut);
    assert!(t0.elapsed() < Duration::from_secs(1));
    gate.open();
    until("release", || !m.is_streaming());
}

#[test]
fn denied_access_is_caught_at_open_start_and_runtime() {
    let m = mic(16_000, 1);
    m.set_permission(Permission::Denied);
    let e = try_open::<CollectingSink>(&m, passthrough(160), None, bounds())
        .err()
        .unwrap();
    assert_eq!(e.kind(), ErrorKind::PermissionDenied);
    assert_eq!(e.device().unwrap().name, "Fake Mic");
    assert!(
        e.detail()
            .unwrap()
            .to_lowercase()
            .contains("privacy & security")
    );
    assert_eq!(m.streams_started(), 0);
    m.set_permission(Permission::NotDetermined);
    try_open::<CollectingSink>(&m, passthrough(160), None, bounds()).unwrap();

    let m = mic(16_000, 1);
    let (rec, seen) = open_watched::<CollectingSink>(&m, passthrough(160), bounds());
    m.set_permission(Permission::Denied);
    expect_refused(
        rec.start(CollectingSink::new()),
        ErrorKind::PermissionDenied,
    );
    expect_failure(&seen, ErrorKind::PermissionDenied);
    torn_down(&m);
    m.set_permission(Permission::Granted);
    expect_refused(
        rec.start(CollectingSink::new()),
        ErrorKind::PermissionDenied,
    );
}

#[test]
fn platforms_that_refuse_denied_streams_are_not_pre_blocked() {
    let m = mic(16_000, 1);
    m.set_denial_fails_stream();
    m.set_permission(Permission::Denied);
    let rec = open_as::<Keeper>(&m, passthrough(160));
    begin(&rec, Keeper::default());
    feed(&m, &ramp(0, 100));
    assert!(end_with(&rec, &m, &[0.5f32]).unwrap().is_complete());
}

#[test]
fn only_an_unplug_while_denied_becomes_permission_denied() {
    let m = mic(16_000, 1);
    m.set_denial_fails_stream();
    let (rec, seen) = open_watched::<Keeper>(&m, passthrough(160), bounds());
    begin(&rec, Keeper::default());
    feed(&m, &ramp(0, 100));
    m.set_permission(Permission::Denied);
    assert!(m.report_error(gone()));
    let e = next_failure(&seen);
    assert_eq!(e.kind(), ErrorKind::PermissionDenied);
    let d = e.detail().unwrap();
    assert!(
        d.to_lowercase().contains("privacy & security")
            && d.contains("kAudioHardwareBadDeviceError")
    );
    let done = rec.stop().unwrap();
    assert_eq!(
        failure_of(&done.end_reason).kind(),
        ErrorKind::PermissionDenied
    );
    assert_eq!(done.sink.frames(), 100);

    for (perm, reported, kind) in [
        (Permission::Granted, gone(), ErrorKind::DeviceLost),
        (
            Permission::Denied,
            BackendError::new(BackendErrorKind::StreamInvalidated, "Element not found"),
            ErrorKind::StreamInvalidated,
        ),
    ] {
        let m = mic(16_000, 1);
        m.set_denial_fails_stream();
        m.set_permission(perm);
        let (_rec, seen) = open_watched::<Keeper>(&m, passthrough(160), bounds());
        assert!(m.report_error(reported));
        assert_eq!(seen.recv_timeout(PATIENCE).unwrap().kind(), kind);
    }
}
