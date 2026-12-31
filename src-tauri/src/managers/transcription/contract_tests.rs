//! Behavior that must survive any restructuring of the transcription
//! manager: everything reachable without a running app.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use transcribe_cpp::{Backend, Capabilities, Task, TimestampKind, Token, Transcript, Word};

use super::policy::{batch_decode, live_decode, BatchDecode, LiveDecode, ModelTraits};
use super::preview::{preview_text, should_run, PreviewClock, Tick};
use super::*;
use crate::audio_toolkit::chunking::chunk_timings;
use crate::audio_toolkit::OutputLanguageEvidence as Evidence;
use crate::audio_toolkit::WordConfidence;
use crate::engine_supervisor::{EngineError, LoadedInfo};
use crate::helpers::saver::Tier;
use crate::language_detection::{LanguageDecision, LanguageSource};
use crate::settings::{
    AppSettings, ChineseScript, CloseMatchMode, CustomMark, MarkSpacing,
    TranscribeAcceleratorSetting, WordAlias,
};
fn strings(codes: &[&str]) -> Vec<String> {
    codes.iter().map(|c| c.to_string()).collect()
}

fn caps(streaming: bool, translate: bool, languages: &[&str], kind: TimestampKind) -> Capabilities {
    Capabilities {
        native_sample_rate: 16_000,
        languages: strings(languages),
        translate_target_languages: Vec::new(),
        max_timestamp_kind: kind,
        supports_language_detect: false,
        supports_translate: translate,
        supports_streaming: streaming,
        supports_spec_decode: false,
        max_audio_ms: 0,
    }
}

fn loaded(capabilities: Capabilities, vocabulary: bool, long_form: bool) -> LoadedInfo {
    LoadedInfo {
        arch: "arch".into(),
        variant: "variant".into(),
        backend: "cpu".into(),
        device: "cpu".into(),
        on_gpu: false,
        capabilities,
        supports_initial_prompt: false,
        supports_long_form: long_form,
        supports_vocabulary: vocabulary,
    }
}

fn decision(language: Option<&str>, source: LanguageSource) -> LanguageDecision {
    LanguageDecision {
        language: language.map(str::to_string),
        source,
    }
}

fn spoken(words: &[(&str, f32)]) -> Vec<WordConfidence> {
    words
        .iter()
        .map(|(key, p)| WordConfidence {
            key: key.to_string(),
            p: *p,
        })
        .collect()
}

fn transcript(text: &str, language: Option<&str>) -> Transcript {
    Transcript {
        text: text.to_string(),
        raw_text: text.to_string(),
        language: language.map(str::to_string),
        ..Transcript::default()
    }
}

fn timed_word(text: &str, t0_ms: i64, t1_ms: i64, first_token: i32) -> Word {
    Word {
        text: text.to_string(),
        t0_ms,
        t1_ms,
        first_token,
        n_tokens: 1,
        ..Word::default()
    }
}

fn token(p: f32) -> Token {
    Token {
        p,
        ..Token::default()
    }
}

// ---- policy -------------------------------------------------------------

#[test]
fn decode_policy_matrix() {
    let traits = |streaming, long_form| ModelTraits {
        streaming,
        long_form,
    };
    // (streaming, long_form, chunking, live, batch)
    let rows = [
        (false, false, false, LiveDecode::None, BatchDecode::Whole),
        (
            false,
            false,
            true,
            LiveDecode::Chunked,
            BatchDecode::Chunked,
        ),
        (false, true, false, LiveDecode::None, BatchDecode::Whole),
        (false, true, true, LiveDecode::Chunked, BatchDecode::Whole),
        (true, false, false, LiveDecode::Stream, BatchDecode::Whole),
        (true, false, true, LiveDecode::Stream, BatchDecode::Whole),
        (true, true, false, LiveDecode::Stream, BatchDecode::Whole),
        (true, true, true, LiveDecode::Stream, BatchDecode::Whole),
    ];
    for (streaming, long_form, chunking, live, batch) in rows {
        let model = traits(streaming, long_form);
        assert_eq!(live_decode(model, chunking), live, "{model:?} {chunking}");
        assert_eq!(batch_decode(model, chunking), batch, "{model:?} {chunking}");
    }
}

#[test]
fn model_traits_read_the_loaded_model() {
    let info = loaded(caps(true, false, &[], TimestampKind::Auto), false, true);
    assert_eq!(
        ModelTraits::of(&info),
        ModelTraits {
            streaming: true,
            long_form: true
        }
    );
}

// ---- preview schedule ---------------------------------------------------

fn due() -> Tick {
    Tick {
        ms_since_last: 800,
        ms_since_end: 800,
        last_took_ms: 300,
        new_speech: true,
        chunk_pending: false,
        open_secs: 3.0,
        tier: Tier::Full,
        stopping: false,
    }
}

#[test]
fn preview_gate_table() {
    let cases: Vec<(&str, Tick, bool)> = vec![
        ("all clear", due(), true),
        (
            "first preview",
            Tick {
                ms_since_last: u64::MAX,
                ms_since_end: u64::MAX,
                ..due()
            },
            true,
        ),
        (
            "interval short by 1ms",
            Tick {
                ms_since_last: 699,
                ..due()
            },
            false,
        ),
        (
            "interval met",
            Tick {
                ms_since_last: 700,
                ..due()
            },
            true,
        ),
        (
            "battery short",
            Tick {
                tier: Tier::Battery,
                ms_since_last: 1499,
                ..due()
            },
            false,
        ),
        (
            "battery met",
            Tick {
                tier: Tier::Battery,
                ms_since_last: 1500,
                ..due()
            },
            true,
        ),
        (
            "no new speech",
            Tick {
                new_speech: false,
                ..due()
            },
            false,
        ),
        (
            "chunk pending",
            Tick {
                chunk_pending: true,
                ..due()
            },
            false,
        ),
        (
            "open audio too short",
            Tick {
                open_secs: 0.49,
                ..due()
            },
            false,
        ),
        (
            "open audio just enough",
            Tick {
                open_secs: 0.5,
                ..due()
            },
            true,
        ),
        (
            "cooldown holds",
            Tick {
                last_took_ms: 300,
                ms_since_end: 599,
                ..due()
            },
            false,
        ),
        (
            "cooldown over",
            Tick {
                last_took_ms: 300,
                ms_since_end: 600,
                ..due()
            },
            true,
        ),
        (
            "quick preview, short interval met",
            Tick {
                last_took_ms: 150,
                ms_since_last: 400,
                ms_since_end: 300,
                ..due()
            },
            true,
        ),
        (
            "quick preview, short interval held",
            Tick {
                last_took_ms: 150,
                ms_since_last: 399,
                ms_since_end: 300,
                ..due()
            },
            false,
        ),
        (
            "200 ms preview keeps the full interval",
            Tick {
                last_took_ms: 200,
                ms_since_last: 699,
                ms_since_end: 500,
                ..due()
            },
            false,
        ),
        (
            "cooldown capped, held",
            Tick {
                last_took_ms: 2700,
                ms_since_last: 5000,
                ms_since_end: 1199,
                ..due()
            },
            false,
        ),
        (
            "cooldown capped, over",
            Tick {
                last_took_ms: 2700,
                ms_since_last: 5000,
                ms_since_end: 1200,
                ..due()
            },
            true,
        ),
    ];
    for (name, tick, expected) in cases {
        assert_eq!(should_run(tick), expected, "{name}");
    }
}

#[test]
fn preview_clock_follows_feeds_and_runs() {
    let mut clock = PreviewClock::new();
    assert_eq!(clock.wait(Tier::Full), None);
    clock.note_feed(false);
    assert_eq!(
        clock.wait(Tier::Full),
        None,
        "next feed decides before a first run"
    );
    clock.ran(Instant::now());
    assert_eq!(clock.wait(Tier::Full), None, "nothing new since");
    clock.note_feed(false);
    let left = clock.wait(Tier::Full).expect("interval still running");
    assert!(left <= Duration::from_millis(700));
    assert!(clock.wait(Tier::Battery).expect("battery") > left);

    let mut chunky = PreviewClock::new();
    chunky.note_feed(true);
    assert!(chunky.tick(3.0, Tier::Full).chunk_pending);
    assert!(!chunky.tick(3.0, Tier::Full).chunk_pending, "reported once");
    let first = chunky.tick(3.0, Tier::Full);
    assert_eq!(first.ms_since_last, u64::MAX);
    assert_eq!(first.ms_since_end, u64::MAX);
    assert!(first.new_speech);
}

// ---- stream commands and routing ---------------------------------------

fn feed(n: f32) -> StreamCmd {
    StreamCmd::Feed(vec![n])
}

#[test]
fn queued_commands_drain_in_order_up_to_the_end() {
    let (reply, _rx) = mpsc::channel();
    let drained = drain_commands(vec![feed(1.0), feed(2.0), feed(3.0)]);
    assert_eq!(drained.feeds, vec![vec![1.0], vec![2.0], vec![3.0]]);
    assert!(drained.end.is_none());

    let drained = drain_commands(vec![
        feed(1.0),
        StreamCmd::Finalize { reply, samples: 7 },
        feed(2.0),
    ]);
    assert_eq!(drained.feeds, vec![vec![1.0]]);
    assert!(matches!(
        drained.end,
        Some(StreamCmd::Finalize { samples: 7, .. })
    ));

    let drained = drain_commands(vec![feed(1.0), StreamCmd::Cancel, feed(2.0)]);
    assert_eq!(drained.feeds.len(), 1);
    assert!(matches!(drained.end, Some(StreamCmd::Cancel)));

    let drained = drain_commands(Vec::<StreamCmd>::new());
    assert!(drained.feeds.is_empty() && drained.end.is_none());
}

#[test]
fn draining_a_channel_takes_what_is_queued() {
    let (tx, rx) = mpsc::channel();
    for n in 0..25 {
        tx.send(feed(n as f32)).unwrap();
    }
    let drained = drain_commands(std::iter::from_fn(|| rx.try_recv().ok()));
    assert_eq!(drained.feeds.len(), 25);
    assert!(rx.try_recv().is_err());
}

#[test]
fn an_idle_worker_answers_finalize_with_no_result() {
    let (tx, rx) = mpsc::channel();
    let (reply, answer) = mpsc::channel();
    tx.send(feed(1.0)).unwrap();
    tx.send(StreamCmd::Finalize { reply, samples: 3 }).unwrap();
    tx.send(feed(2.0)).unwrap();
    drain_until_finalize(rx);
    assert!(matches!(answer.try_recv(), Ok(Ok(None))));
    // The command after the finalize was never read.
    assert!(tx.send(feed(3.0)).is_err());
}

#[test]
fn an_idle_worker_stops_on_cancel_or_a_closed_channel() {
    let (tx, rx) = mpsc::channel();
    tx.send(feed(1.0)).unwrap();
    tx.send(StreamCmd::Cancel).unwrap();
    drain_until_finalize(rx);
    assert!(tx.send(feed(2.0)).is_err());

    let (tx, rx) = mpsc::channel::<StreamCmd>();
    drop(tx);
    drain_until_finalize(rx);
}

#[test]
fn router_opens_feeds_takes_and_clears() {
    let router = StreamRouter::new();
    assert!(!router.is_open());
    router.feed(&[0.5]);

    let (rx, cancelled) = router.open();
    assert!(router.is_open());
    assert!(!cancelled.load(Ordering::Acquire));
    router.feed(&[0.1, 0.2]);
    assert!(matches!(rx.try_recv(), Ok(StreamCmd::Feed(pcm)) if pcm == [0.1, 0.2]));

    let route = router.take().expect("route was open");
    assert!(!router.is_open());
    assert!(router.take().is_none());
    router.feed(&[0.3]);
    assert!(rx.try_recv().is_err(), "a taken route takes no more audio");
    route.tx.send(StreamCmd::Cancel).unwrap();
    assert!(matches!(rx.try_recv(), Ok(StreamCmd::Cancel)));

    let (_rx, flag) = router.open();
    router.clear(&cancelled);
    assert!(router.is_open(), "an earlier worker leaves a newer route");
    router.clear(&flag);
    assert!(!router.is_open());
    assert!(router.take().is_none());
}

#[test]
fn live_cancel_survives_take_and_ignores_stale_exits() {
    let router = StreamRouter::new();
    let (_rx, flag) = router.open();
    let _route = router.take();
    assert!(!flag.load(Ordering::Acquire));
    router.cancel_live();
    assert!(flag.load(Ordering::Acquire));
    router.live_done(&flag);

    let (_rx2, flag2) = router.open();
    router.live_done(&flag);
    router.cancel_live();
    assert!(
        flag2.load(Ordering::Acquire),
        "a stale exit keeps the new flag"
    );

    router.live_done(&flag2);
    let (_rx3, flag3) = router.open();
    router.live_done(&flag2);
    router.cancel_live();
    assert!(flag3.load(Ordering::Acquire));
}

#[test]
fn worker_guard_only_clears_its_own_flags() {
    let make = |id: u64, active: u64| {
        let slot = Arc::new(AtomicU64::new(active));
        let live = Arc::new(AtomicBool::new(true));
        let guard = StreamWorkerGuard {
            worker_id: id,
            active_stream_worker: Arc::clone(&slot),
            stream_active: Arc::clone(&live),
            router: Arc::new(StreamRouter::new()),
            cancelled: Arc::new(AtomicBool::new(false)),
        };
        (guard, slot, live)
    };
    let (guard, slot, live) = make(4, 4);
    drop(guard);
    assert_eq!(slot.load(Ordering::Acquire), 0);
    assert!(!live.load(Ordering::Acquire));

    let (guard, slot, live) = make(4, 9);
    drop(guard);
    assert_eq!(
        slot.load(Ordering::Acquire),
        9,
        "a newer worker keeps its slot"
    );
    assert!(live.load(Ordering::Acquire));
}

#[test]
fn loading_guard_clears_the_flag_and_survives_poison() {
    let flag = Arc::new(Mutex::new(true));
    let cv = Arc::new(Condvar::new());
    drop(LoadingGuard {
        is_loading: Arc::clone(&flag),
        loading_condvar: Arc::clone(&cv),
    });
    assert!(!*flag.lock().unwrap());

    let poisoned = Arc::new(Mutex::new(true));
    let twin = Arc::clone(&poisoned);
    let _ = thread::spawn(move || {
        let _held = twin.lock().unwrap();
        panic!("poison");
    })
    .join();
    drop(LoadingGuard {
        is_loading: Arc::clone(&poisoned),
        loading_condvar: cv,
    });
    assert!(!*poisoned.lock().unwrap_or_else(|e| e.into_inner()));
}

// ---- wire shapes --------------------------------------------------------

#[test]
fn event_and_accelerator_shapes_are_stable() {
    use serde_json::{json, to_value};
    assert_eq!(
        to_value(StreamTextEvent {
            session: 3,
            committed: "a".into(),
            tentative: "b".into()
        })
        .unwrap(),
        json!({"session": 3, "committed": "a", "tentative": "b"})
    );
    assert_eq!(
        to_value(StreamPhaseEvent {
            phase: StreamPhase::Listening,
            kind: None
        })
        .unwrap(),
        json!({"phase": "listening"})
    );
    assert_eq!(
        to_value(StreamPhaseEvent {
            phase: StreamPhase::Working,
            kind: Some(StreamWorkKind::Polishing)
        })
        .unwrap(),
        json!({"phase": "working", "kind": "polishing"})
    );
    assert_eq!(
        to_value(StreamWorkKind::Transcribing).unwrap(),
        json!("transcribing")
    );
    assert_eq!(
        to_value(ModelStateEvent {
            event_type: "unloaded".into(),
            model_id: None,
            model_name: Some("m".into()),
            error: None
        })
        .unwrap(),
        json!({"event_type": "unloaded", "model_id": null, "model_name": "m", "error": null})
    );
    assert_eq!(
        to_value(AvailableAccelerators {
            transcribe: strings(&["cpu"]),
            gpu_devices: vec![GpuDeviceOption {
                id: "k".into(),
                name: "n".into(),
                total_vram_mb: 8
            }],
        })
        .unwrap(),
        json!({"transcribe": ["cpu"], "gpu_devices": [{"id": "k", "name": "n", "total_vram_mb": 8}]})
    );
}

#[test]
fn panic_payloads_are_described() {
    let text: Box<dyn std::any::Any + Send> = Box::new("static");
    let owned: Box<dyn std::any::Any + Send> = Box::new(String::from("owned"));
    let other: Box<dyn std::any::Any + Send> = Box::new(17_u8);
    assert_eq!(panic_payload_message(text.as_ref()), "static");
    assert_eq!(panic_payload_message(owned.as_ref()), "owned");
    assert_eq!(panic_payload_message(other.as_ref()), "unknown panic");
}

// ---- accelerators -------------------------------------------------------

#[test]
fn accelerator_choice_by_host() {
    let all = [
        TranscribeAcceleratorSetting::Auto,
        TranscribeAcceleratorSetting::Cpu,
        TranscribeAcceleratorSetting::Gpu,
    ];
    for setting in all {
        assert_eq!(effective_transcribe_accelerator(setting, false), setting);
        assert_eq!(
            effective_transcribe_accelerator(setting, true),
            TranscribeAcceleratorSetting::Cpu
        );
        assert_eq!(
            select_transcribe_backend_for_host(setting, true),
            Backend::Cpu
        );
    }
    let normal = [Backend::Auto, Backend::Cpu, Backend::Auto];
    for (setting, backend) in all.into_iter().zip(normal) {
        assert_eq!(select_transcribe_backend_for_host(setting, false), backend);
    }
    assert_eq!(
        available_transcribe_accelerators(false),
        ["auto", "cpu", "gpu"]
    );
    assert_eq!(available_transcribe_accelerators(true), ["cpu"]);
}

#[test]
fn gpu_device_is_resolved_only_for_the_gpu_setting() {
    let key = Some("dev-1");
    assert_eq!(
        resolve_gpu_device(TranscribeAcceleratorSetting::Gpu, key),
        Some("dev-1".to_string())
    );
    assert_eq!(
        resolve_gpu_device(TranscribeAcceleratorSetting::Gpu, None),
        None
    );
    for other in [
        TranscribeAcceleratorSetting::Auto,
        TranscribeAcceleratorSetting::Cpu,
    ] {
        assert_eq!(resolve_gpu_device(other, key), None);
    }
}

// ---- language, run plan and run setup ----------------------------------

#[test]
fn translation_task_table() {
    // (translate, supported, source, translated)
    let rows = [
        (true, true, Some("es"), true),
        (true, true, None, true),
        (true, true, Some("en"), false),
        (true, false, Some("es"), false),
        (false, true, Some("es"), false),
        (false, false, None, false),
    ];
    for (translate, supported, source, translated) in rows {
        let (task, target) = cpp_translation_task(translate, supported, source);
        assert_eq!(matches!(task, Task::Translate), translated, "{rows:?}");
        assert_eq!(target.as_deref(), translated.then_some("en"));
    }
}

#[test]
fn run_plan_only_hints_advertised_languages() {
    let plan = transcribe_cpp_run_plan("auto", false, true, &strings(&["en"]));
    assert_eq!(plan.language, None);
    let plan = transcribe_cpp_run_plan("de", false, true, &strings(&["en"]));
    assert_eq!(plan.language, None);
    let plan = transcribe_cpp_run_plan("en", false, false, &[]);
    assert_eq!(plan.language, None);
    let plan = transcribe_cpp_run_plan("en", false, false, &strings(&["en", "de"]));
    assert_eq!(plan.language.as_deref(), Some("en"));
    assert!(matches!(plan.task, Task::Transcribe));
    assert_eq!(plan.target_language, None);

    let plan = transcribe_cpp_run_plan("es", true, true, &strings(&["en", "es"]));
    assert!(matches!(plan.task, Task::Translate));
    assert_eq!(plan.target_language.as_deref(), Some("en"));
    let plan = transcribe_cpp_run_plan("en", true, true, &strings(&["en", "es"]));
    assert!(matches!(plan.task, Task::Transcribe));
    let plan = transcribe_cpp_run_plan("es", true, false, &strings(&["en", "es"]));
    assert!(matches!(plan.task, Task::Transcribe));
    // Translating needs a language hint to know the source is not English,
    // but an unadvertised one leaves auto, which still translates.
    let plan = transcribe_cpp_run_plan("fr", true, true, &strings(&["en", "es"]));
    assert_eq!(plan.language, None);
    assert!(matches!(plan.task, Task::Translate));
}

#[test]
fn evidence_resolution_table() {
    let with_selected = |selected: &str| AppSettings {
        selected_language: selected.to_string(),
        ..Default::default()
    };
    let langs = |codes: &[&str]| strings(codes);
    type Row = (
        &'static str,
        AppSettings,
        Option<&'static str>,
        bool,
        Vec<String>,
        bool,
        Evidence,
    );
    let rows: Vec<Row> = vec![
        (
            "translated wins",
            with_selected("pt"),
            Some("pt"),
            false,
            langs(&["en", "pt"]),
            true,
            Evidence::TranslatedToEnglish,
        ),
        (
            "detected hint",
            with_selected("auto"),
            Some("de"),
            true,
            langs(&["de"]),
            false,
            Evidence::Detected("de".into()),
        ),
        (
            "selected hint",
            with_selected("pt-BR"),
            Some("pt"),
            false,
            langs(&["en", "pt"]),
            false,
            Evidence::UserSelected("pt".into()),
        ),
        (
            "alias of the selection",
            with_selected("no"),
            Some("nb"),
            false,
            langs(&["nb"]),
            false,
            Evidence::UserSelected("nb".into()),
        ),
        (
            "model fallback hint",
            with_selected("pt"),
            Some("en"),
            false,
            langs(&["en", "de"]),
            false,
            Evidence::ModelConstrained("en".into()),
        ),
        (
            "auto hint is no evidence",
            with_selected("auto"),
            Some("auto"),
            false,
            langs(&["en", "de"]),
            false,
            Evidence::Unknown,
        ),
        (
            "empty hint is no evidence",
            with_selected("en"),
            Some(""),
            false,
            langs(&["en", "de"]),
            false,
            Evidence::Unknown,
        ),
        (
            "single language model",
            with_selected("auto"),
            None,
            false,
            langs(&["en"]),
            false,
            Evidence::ModelConstrained("en".into()),
        ),
        (
            "ignored selection",
            with_selected("en"),
            None,
            false,
            langs(&["en", "de", "pt"]),
            false,
            Evidence::Unknown,
        ),
        (
            "nothing known",
            with_selected("auto"),
            None,
            false,
            Vec::new(),
            false,
            Evidence::Unknown,
        ),
    ];
    for (name, settings, hint, detected, supported, translated, expected) in rows {
        assert_eq!(
            resolve_output_language_evidence(&settings, hint, detected, &supported, translated),
            expected,
            "{name}"
        );
    }
}

#[test]
fn model_detection_only_upgrades_unknown() {
    let up = with_model_detected_language;
    let some = |s: &str| Some(s.to_string());
    assert_eq!(
        up(Evidence::Unknown, some("en")),
        Evidence::ModelDetected("en".into())
    );
    assert_eq!(up(Evidence::Unknown, some("auto")), Evidence::Unknown);
    assert_eq!(up(Evidence::Unknown, some("")), Evidence::Unknown);
    assert_eq!(up(Evidence::Unknown, None), Evidence::Unknown);
    assert_eq!(
        up(Evidence::UserSelected("pt".into()), some("en")),
        Evidence::UserSelected("pt".into())
    );
    assert_eq!(
        up(Evidence::TranslatedToEnglish, some("en")),
        Evidence::TranslatedToEnglish
    );
}

#[test]
fn timestamp_kind_follows_confidence_needs() {
    let settings = |mode, words: &[&str], ask| AppSettings {
        close_match_mode: mode,
        custom_words: strings(words),
        ask_when_unsure: ask,
        ..Default::default()
    };
    let info = |streaming, kind| loaded(caps(streaming, false, &[], kind), false, false);
    use CloseMatchMode::{Always, Off, WhenUnsure};
    let rows = [
        // (settings, streaming, finest kind, expected)
        (
            settings(WhenUnsure, &["x"], false),
            false,
            TimestampKind::Token,
            TimestampKind::Token,
        ),
        (
            settings(WhenUnsure, &["x"], false),
            false,
            TimestampKind::Word,
            TimestampKind::Word,
        ),
        (
            settings(WhenUnsure, &["x"], false),
            false,
            TimestampKind::Segment,
            TimestampKind::Auto,
        ),
        (
            settings(WhenUnsure, &["x"], false),
            false,
            TimestampKind::None,
            TimestampKind::Auto,
        ),
        (
            settings(WhenUnsure, &["x"], false),
            true,
            TimestampKind::Word,
            TimestampKind::Auto,
        ),
        (
            settings(WhenUnsure, &[], false),
            false,
            TimestampKind::Word,
            TimestampKind::Auto,
        ),
        (
            settings(Always, &["x"], false),
            false,
            TimestampKind::Word,
            TimestampKind::Auto,
        ),
        (
            settings(Off, &["x"], true),
            false,
            TimestampKind::Word,
            TimestampKind::Word,
        ),
        (
            settings(Off, &[], true),
            true,
            TimestampKind::Word,
            TimestampKind::Auto,
        ),
        (
            settings(Off, &[], false),
            false,
            TimestampKind::Token,
            TimestampKind::Auto,
        ),
    ];
    for (settings, streaming, kind, expected) in rows {
        assert_eq!(
            confidence_timestamps(&info(streaming, kind), &settings),
            expected
        );
    }
}

#[test]
fn vocabulary_is_filtered_by_model_support() {
    let words = strings(&["Alpha", "Beta"]);
    assert_eq!(vocabulary_for_model(true, &words), words);
    assert!(vocabulary_for_model(false, &words).is_empty());

    let plain = AppSettings {
        custom_words: words.clone(),
        ask_when_unsure: false,
        ..Default::default()
    };
    assert_eq!(vocabulary_terms(&plain), words);
}

#[test]
fn echoed_vocabulary_is_told_from_speech() {
    let list = ["Alpha", "Beta", "Gamma", "Delta"].map(String::from);
    let echoes = [
        "Alpha Beta Gamma Delta.",
        "Beta Gamma Delta",
        "Hm Alpha, beta gamma delta",
    ];
    let speech = [
        "",
        "Okay.",
        "Alpha and Beta",
        "Delta Gamma Beta",
        "I told Alpha to ask Beta about Gamma, then left for the day.",
    ];
    for text in echoes {
        assert!(echoes_vocabulary(text, &list), "{text}");
    }
    for text in speech {
        assert!(!echoes_vocabulary(text, &list), "{text}");
    }
    assert!(!echoes_vocabulary("Alpha Beta Gamma", &[]));
    assert!(!echoes_vocabulary("Alpha Beta Gamma", &["".to_string()]));
}

#[test]
fn run_setup_gates_translation_language_and_vocabulary() {
    let settings = AppSettings {
        translate_to_english: true,
        custom_words: strings(&["Zed"]),
        ask_when_unsure: false,
        ..Default::default()
    };
    // Whisper-like: advertises languages and translation, takes vocabulary.
    let info = loaded(
        caps(false, true, &["en", "es"], TimestampKind::Word),
        true,
        true,
    );
    let setup = run_setup(
        &info,
        &settings,
        decision(Some("es"), LanguageSource::Selected),
    );
    assert!(matches!(setup.run_options.task, Task::Translate));
    assert_eq!(setup.run_options.language.as_deref(), Some("es"));
    assert_eq!(setup.run_options.target_language.as_deref(), Some("en"));
    assert_eq!(setup.run_options.vocabulary, strings(&["Zed"]));
    assert!(setup.custom_words_prompted());
    assert!(setup.output_was_translated);
    assert_eq!(
        setup.language,
        decision(Some("es"), LanguageSource::Selected)
    );
    assert_eq!(setup.languages, strings(&["en", "es"]));
    assert_eq!(setup.applied_language_hint.as_deref(), Some("es"));

    // A language the model does not advertise runs without one, and the
    // decision then reads as the model's own.
    let setup = run_setup(
        &info,
        &settings,
        decision(Some("fr"), LanguageSource::Detected),
    );
    assert_eq!(setup.run_options.language, None);
    assert_eq!(setup.language, decision(None, LanguageSource::Model));
    assert!(setup.output_was_translated, "auto source still translates");

    // Unadvertised and undecided stay as they are.
    let setup = run_setup(&info, &settings, decision(None, LanguageSource::Fallback));
    assert_eq!(setup.language, decision(None, LanguageSource::Fallback));

    // No vocabulary support: nothing is handed over.
    let bare = loaded(caps(false, false, &[], TimestampKind::Auto), false, false);
    let setup = run_setup(&bare, &settings, decision(None, LanguageSource::Model));
    assert!(setup.run_options.vocabulary.is_empty());
    assert!(!setup.custom_words_prompted());
    assert!(matches!(setup.run_options.task, Task::Transcribe));
}

#[test]
fn run_setup_reports_spoken_and_output_language() {
    let settings = AppSettings {
        selected_language: "auto".into(),
        ..Default::default()
    };
    let info = loaded(
        caps(false, false, &["en", "de"], TimestampKind::Auto),
        false,
        false,
    );

    let model_chose = run_setup(&info, &settings, decision(None, LanguageSource::Model));
    assert_eq!(
        model_chose.spoken_language(Some("de")).language.as_deref(),
        Some("de")
    );
    for unusable in [Some(""), Some("auto"), None] {
        assert_eq!(model_chose.spoken_language(unusable).language, None);
    }
    assert_eq!(
        model_chose.output_language(&settings, Some("de".into())),
        Evidence::ModelDetected("de".into())
    );
    assert_eq!(
        model_chose.output_language(&settings, None),
        Evidence::Unknown
    );

    let picked = run_setup(
        &info,
        &settings,
        decision(Some("en"), LanguageSource::Selected),
    );
    assert_eq!(
        picked.spoken_language(Some("de")).language.as_deref(),
        Some("en")
    );
    let detected = run_setup(
        &info,
        &settings,
        decision(Some("de"), LanguageSource::Detected),
    );
    assert_eq!(
        detected.output_language(&settings, Some("en".into())),
        Evidence::Detected("de".into())
    );
}

// ---- chunk joining and errors ------------------------------------------

#[test]
fn chunks_join_and_agree_on_language() {
    assert_eq!(join_chunks(Vec::new()), (String::new(), None));
    assert_eq!(
        join_chunks(vec![transcript("  one ", Some("en"))]),
        ("  one ".to_string(), Some("en".to_string()))
    );
    let (text, language) = join_chunks(vec![
        transcript("First part.", Some("en")),
        transcript("Second part.", Some("en")),
    ]);
    assert_eq!(language.as_deref(), Some("en"));
    assert!(text.starts_with("First part."));
    assert!(text.ends_with("Second part."));

    let mixed = [transcript("a", Some("en")), transcript("b", Some("de"))];
    assert_eq!(agreed_language(&mixed), None);
    let partial = [transcript("a", Some("en")), transcript("b", None)];
    assert_eq!(agreed_language(&partial), None);
    let none = [transcript("a", None), transcript("b", None)];
    assert_eq!(agreed_language(&none), None);
    assert_eq!(agreed_language(&[]), None);
}

#[test]
fn chunk_confidences_and_timings_run_across_chunks() {
    let mut first = transcript("hello world", None);
    first.words = vec![
        timed_word("hello", 0, 400, 0),
        timed_word("world", 400, 900, 1),
    ];
    first.tokens = vec![token(0.9), token(0.4)];
    let mut second = transcript("again", None);
    second.words = vec![timed_word("again", 1000, 1500, 0)];
    second.tokens = vec![token(0.7)];
    let both = vec![first, second];

    let confidences = chunk_confidences(&both);
    assert_eq!(
        confidences
            .iter()
            .map(|c| c.key.as_str())
            .collect::<Vec<_>>(),
        ["hello", "world", "again"]
    );
    assert_eq!(
        confidences.iter().map(|c| c.p).collect::<Vec<_>>(),
        [0.9, 0.4, 0.7]
    );
    assert_eq!(
        chunk_timings(&both),
        Some(vec![(0, 400), (400, 900), (1000, 1500)])
    );

    // A chunk with text but no word times makes the timings unusable; an
    // empty one is skipped.
    let untimed = vec![both[0].clone(), transcript("late words", None)];
    assert_eq!(chunk_timings(&untimed), None);
    let blank = vec![both[0].clone(), transcript("   ", None)];
    assert_eq!(chunk_timings(&blank), Some(vec![(0, 400), (400, 900)]));
    assert!(chunk_confidences(&[]).is_empty());
}

#[test]
fn engine_errors_keep_cancel_recognisable() {
    let cancelled = engine_error(EngineError::Cancelled);
    assert!(matches!(
        cancelled.downcast_ref::<EngineError>(),
        Some(EngineError::Cancelled)
    ));
    let failed = engine_error(EngineError::Failed("boom".into()));
    assert!(failed.downcast_ref::<EngineError>().is_none());
    assert_eq!(
        failed.to_string(),
        "transcribe-cpp transcription failed: boom"
    );
}

#[test]
fn real_time_factor_table() {
    assert_eq!(real_time_factor(8.0, 2.0), 4.0);
    assert_eq!(real_time_factor(8.0, 0.0), 0.0);
    assert_eq!(real_time_factor(0.0, 3.0), 0.0);
}

// ---- post-processing ----------------------------------------------------

fn finished_text(
    raw: &str,
    settings: &AppSettings,
    prompted: bool,
    evidence: &Evidence,
    supported: &[String],
) -> String {
    post_process_transcription_text(
        raw.to_string(),
        settings,
        prompted,
        &[],
        evidence,
        supported,
    )
    .text
}

#[test]
fn post_processing_cases() {
    let english = Evidence::UserSelected("en".into());
    let chinese = |script| AppSettings {
        chinese_script: script,
        filler_word_removal_enabled: false,
        ..Default::default()
    };
    let auto = AppSettings {
        selected_language: "auto".into(),
        ..Default::default()
    };
    let supported = strings(&["en", "pt", "es", "de"]);
    type PostCase = (
        &'static str,
        String,
        AppSettings,
        Evidence,
        Vec<String>,
        &'static str,
    );
    let cases: Vec<PostCase> = vec![
        (
            "glued words split for english",
            "The BookRed Archive stalled".into(),
            AppSettings::default(),
            english.clone(),
            strings(&["en", "de"]),
            "The Book Red Archive stalled",
        ),
        (
            "glued words kept for german",
            "The BookRed Archive stalled".into(),
            AppSettings::default(),
            Evidence::UserSelected("de".into()),
            strings(&["en", "de"]),
            "The BookRed Archive stalled",
        ),
        (
            "japanese is not rewritten",
            "学校に行きます".into(),
            chinese(ChineseScript::TraditionalTw),
            Evidence::ModelDetected("ja".into()),
            strings(&["zh", "ja", "en"]),
            "学校に行きます",
        ),
        (
            "mixed chinese english converts",
            "我跟你说，Oh my god.".into(),
            chinese(ChineseScript::TraditionalTw),
            Evidence::ModelDetected("en".into()),
            strings(&["zh", "en", "ja"]),
            "我跟你說，Oh my god.",
        ),
        (
            "unknown chinese converts",
            "我們今天下午一起去學校圖書館看書。".into(),
            chinese(ChineseScript::Simplified),
            Evidence::Unknown,
            strings(&["zh", "en", "ja"]),
            "我们今天下午一起去学校图书馆看书。",
        ),
        (
            "gated filler survives without evidence",
            "um uhm ok".into(),
            auto.clone(),
            Evidence::Unknown,
            strings(&["en", "pt"]),
            "um ok",
        ),
        (
            "confident text detection removes gated filler",
            "um so the weather forecast said it would probably rain throughout the whole weekend"
                .into(),
            auto.clone(),
            Evidence::Unknown,
            supported.clone(),
            "so the weather forecast said it would probably rain throughout the whole weekend",
        ),
        (
            "portuguese um is kept",
            "eu vi um carro na rua ontem de manhã quando fui ao mercado".into(),
            auto.clone(),
            Evidence::Unknown,
            supported.clone(),
            "eu vi um carro na rua ontem de manhã quando fui ao mercado",
        ),
    ];
    for (name, raw, settings, evidence, supported, expected) in cases {
        assert_eq!(
            finished_text(&raw, &settings, false, &evidence, &supported),
            expected,
            "{name}"
        );
    }
}

#[test]
fn fuzzy_correction_waits_on_what_the_model_was_told() {
    let settings = AppSettings {
        selected_language: "en".into(),
        custom_words: strings(&["Ghostwriter"]),
        ..Default::default()
    };
    let en = Evidence::UserSelected("en".into());
    let supported = strings(&["en"]);
    let said = "i use ghostwriter every day";
    assert_eq!(finished_text(said, &settings, true, &en, &supported), said);
    assert_eq!(
        finished_text(said, &settings, false, &en, &supported),
        "i use Ghostwriter every day"
    );
}

#[test]
fn word_changes_come_back_with_the_text() {
    let settings = AppSettings {
        selected_language: "en".into(),
        custom_words: strings(&["Ghostwriter"]),
        ..Default::default()
    };
    let done = post_process_transcription_text(
        "i use ghostwriter".to_string(),
        &settings,
        false,
        &[],
        &Evidence::UserSelected("en".into()),
        &strings(&["en"]),
    );
    assert_eq!(done.text, "i use Ghostwriter");
    assert!(done.word_changes.iter().any(|c| c.to == "Ghostwriter"));
}

#[test]
fn a_rewrite_only_some_sentences_get_is_taken_back_where_it_was_made() {
    let settings = AppSettings {
        selected_language: "en".into(),
        word_aliases: vec![crate::settings::WordAlias {
            word: "new".into(),
            heard: strings(&["new file"]),
            replace: Some(crate::settings::AliasReplace::Always),
            only_with: strings(&["size"]),
        }],
        ..Default::default()
    };
    let said = "Open the new file. Check the new file size.";
    let done = post_process_transcription_text(
        said.to_string(),
        &settings,
        false,
        &[],
        &Evidence::UserSelected("en".into()),
        &strings(&["en"]),
    );
    assert_eq!(done.text, "Open the new file. Check the new size.");
    let change = &done.word_changes[0];
    assert_eq!(change.at, Some(1));
    let back = crate::managers::history::revert(
        &done.text,
        None,
        &done.word_changes,
        (&change.from, &change.to, change.at),
    );
    assert_eq!(back.text, said);
}

#[test]
fn spelling_follows_the_english_spoken() {
    let supported = strings(&["en", "es"]);
    let en = Evidence::UserSelected("en".into());
    let speaks = |codes: &[&str]| AppSettings {
        spoken_languages: strings(codes),
        ..Default::default()
    };
    assert_eq!(
        finished_text("I'm honoured", &speaks(&["en-US"]), true, &en, &supported),
        "I'm honored"
    );
    assert_eq!(
        finished_text(
            "my favorite color",
            &speaks(&["en-GB"]),
            true,
            &en,
            &supported
        ),
        "my favourite colour"
    );
    assert_eq!(
        finished_text(
            "I'm honoured",
            &AppSettings::default(),
            true,
            &en,
            &supported
        ),
        "I'm honored"
    );
}

#[test]
fn spoken_punctuation_survives_post_processing() {
    let said = "I want to show them how the other ones do it on the quote campus unquote";
    let supported = strings(&["en", "es"]);
    let en = Evidence::UserSelected("en".into());
    let settings = AppSettings::default();
    assert_eq!(
        finished_text(said, &settings, true, &en, &supported),
        "I want to show them how the other ones do it on the \"campus\""
    );
    assert_eq!(
        finished_text(
            "dear Sam new paragraph thanks",
            &settings,
            true,
            &en,
            &supported
        ),
        "dear Sam\n\nThanks"
    );

    // Symbol names, through the number and spacing steps around them.
    for (said, typed) in [
        (
            "This is a function slash API call.",
            "This is a function/API call.",
        ),
        ("That costs dollar sign 500.", "That costs $500."),
        (
            "It is seventy degree sign outside.",
            "It is 70\u{b0} outside.",
        ),
        (
            "Run backtic git status backtik now.",
            "Run `git status` now.",
        ),
        (
            "They slash prices every winter.",
            "They slash prices every winter.",
        ),
        // A mark is all that was said.
        ("plus sign", "+"),
        ("Plus sign.", "+"),
        // These names need words beside them, and stay words without.
        ("Question mark.", "Question mark."),
        ("Period.", "Period."),
        ("Forward slash.", "Forward slash."),
        // Nothing was.
        (".", ""),
        ("New line.", ""),
    ] {
        assert_eq!(
            finished_text(said, &settings, true, &en, &supported),
            typed,
            "{said}"
        );
    }

    // Off, or another language: the built-in names stay words.
    let off = AppSettings {
        spoken_punctuation: false,
        ..Default::default()
    };
    assert_eq!(finished_text(said, &off, true, &en, &supported), said);
    let es = Evidence::UserSelected("es".into());
    assert_eq!(finished_text(said, &settings, true, &es, &supported), said);

    // The person's own marks apply in any language, switch or not.
    let own = AppSettings {
        spoken_punctuation: false,
        custom_marks: vec![CustomMark {
            said: "coma".into(),
            typed: ",".into(),
            spacing: MarkSpacing::Before,
        }],
        ..Default::default()
    };
    assert_eq!(
        finished_text("hola coma amigo", &own, true, &es, &supported),
        "hola, amigo"
    );
}

#[test]
fn spoken_patterns_write_an_email_address() {
    let supported = strings(&["en", "es"]);
    let en = Evidence::UserSelected("en".into());
    let settings = AppSettings::default();
    assert_eq!(
        finished_text(
            "my email is fern dot quill at inkwell dot io",
            &settings,
            true,
            &en,
            &supported
        ),
        "my email is fern.quill@inkwell.io"
    );

    // The person's own list rules: with the patterns removed the words stay.
    let none = AppSettings {
        spoken_patterns: Vec::new(),
        ..Default::default()
    };
    let text = finished_text(
        "my email is fern dot quill at inkwell dot io",
        &none,
        true,
        &en,
        &supported,
    );
    assert!(!text.contains('@'), "{text}");
}

#[test]
fn close_match_eligibility_table() {
    let settings = |mode, words: &[&str]| AppSettings {
        close_match_mode: mode,
        custom_words: strings(words),
        ..Default::default()
    };
    use CloseMatchMode::{Always, Off, WhenUnsure};
    let sure = spoken(&[("hello", 0.99), ("world", 0.99)]);
    let doubtful = spoken(&[("hello", 0.99), ("world", 0.05)]);

    let skip = |e: CloseMatchEligibility| matches!(e, CloseMatchEligibility::Skip);
    assert!(skip(close_match_eligibility(
        &settings(Always, &[]),
        "a b",
        &[],
        false
    )));
    assert!(skip(close_match_eligibility(
        &settings(Off, &["x"]),
        "a b",
        &[],
        false
    )));
    assert!(matches!(
        close_match_eligibility(&settings(Always, &["x"]), "a b", &[], true),
        CloseMatchEligibility::Words(None)
    ));
    // WhenUnsure: no confidence means check unless the model was prompted.
    assert!(matches!(
        close_match_eligibility(&settings(WhenUnsure, &["x"]), "hello world", &[], false),
        CloseMatchEligibility::Words(Some(flags)) if flags == [true, true]
    ));
    assert!(skip(close_match_eligibility(
        &settings(WhenUnsure, &["x"]),
        "hello world",
        &[],
        true
    )));
    assert!(skip(close_match_eligibility(
        &settings(WhenUnsure, &["x"]),
        "hello world",
        &sure,
        false
    )));
    assert!(matches!(
        close_match_eligibility(&settings(WhenUnsure, &["x"]), "hello world", &doubtful, false),
        CloseMatchEligibility::Words(Some(flags)) if flags == [false, true]
    ));
}

#[test]
fn merged_word_split_follows_the_output_language() {
    let settings = |selected: &str| AppSettings {
        selected_language: selected.into(),
        ..Default::default()
    };
    let rows = [
        (settings("auto"), Evidence::Unknown, true),
        (settings("en-US"), Evidence::Unknown, true),
        (settings("de"), Evidence::Unknown, false),
        (settings("de"), Evidence::UserSelected("EN_gb".into()), true),
        (
            settings("auto"),
            Evidence::ModelDetected("de".into()),
            false,
        ),
        (settings("auto"), Evidence::TranslatedToEnglish, true),
        (
            settings("auto"),
            Evidence::UserSelected("english".into()),
            false,
        ),
    ];
    for (settings, evidence, expected) in rows {
        assert_eq!(
            merged_word_split_applies(&settings, &evidence),
            expected,
            "{} {evidence:?}",
            settings.selected_language
        );
    }
}

#[test]
fn failing_cleanup_falls_back_to_the_raw_text() {
    let raw = "原始轉錄。".to_string();
    assert_eq!(
        fail_open_text_transform(raw.clone(), |_| panic!("cleanup broke")),
        raw
    );
    assert_eq!(
        fail_open_text_transform("abc".into(), |text| text.to_uppercase()),
        "ABC"
    );
}

#[test]
fn preview_script_converts_by_the_text_as_a_whole() {
    let preview = PreviewScript::new(ChineseScript::TraditionalTw, &Evidence::Unknown);
    assert_eq!(
        preview.convert("我跟你说，", "I forgot my laptop"),
        ("我跟你說，".to_string(), "I forgot my laptop".to_string())
    );
    assert_eq!(
        preview.convert("学校に", "行きます"),
        ("学校に".to_string(), "行きます".to_string())
    );
    assert_eq!(
        preview.convert("plain", " text"),
        ("plain".to_string(), " text".to_string())
    );
}

#[test]
fn preview_text_keeps_numbers_as_words() {
    let settings = AppSettings {
        selected_language: "en".into(),
        custom_words: Vec::new(),
        ..Default::default()
    };
    let info = loaded(
        caps(false, false, &["en"], TimestampKind::Auto),
        false,
        false,
    );
    let setup = run_setup(
        &info,
        &settings,
        decision(Some("en"), LanguageSource::Selected),
    );
    let shown = preview_text("one two three".to_string(), &[], &settings, &setup);
    assert_eq!(shown, "one two three");
    let final_text = finished_text(
        "one two three",
        &settings,
        false,
        &Evidence::UserSelected("en".into()),
        &strings(&["en"]),
    );
    assert!(!final_text.is_empty());
}

#[test]
fn language_evidence_flows_into_cleanup() {
    let traditional = AppSettings {
        chinese_script: ChineseScript::TraditionalTw,
        ..Default::default()
    };
    let japanese = "学校に行きます";
    let jp_langs = strings(&["zh", "ja", "en"]);
    for evidence in [
        Evidence::ModelDetected("ja".into()),
        Evidence::UserSelected("en".into()),
        Evidence::TranslatedToEnglish,
    ] {
        assert_eq!(
            finished_text(japanese, &traditional, false, &evidence, &jp_langs),
            japanese,
            "{evidence:?}"
        );
    }

    // A long mixed Mandarin and English run that the model tagged English.
    let mixed = AppSettings {
        chinese_script: ChineseScript::TraditionalTw,
        filler_word_removal_enabled: false,
        ..Default::default()
    };
    assert_eq!(
        finished_text(
            "欸我跟你说，我今天早上本来想要去咖啡厅工作，结果一打开电脑就发现，Oh my god, I forgot to charge my laptop last night.",
            &mixed,
            false,
            &Evidence::ModelDetected("en".into()),
            &strings(&["zh", "en", "ja"]),
        ),
        "欸我跟你說，我今天早上本來想要去咖啡廳工作，結果一打開電腦就發現，Oh my god, I forgot to charge my laptop last night."
    );

    // Portuguese keeps its "um": the UI language never counts as evidence.
    let portuguese = AppSettings {
        app_language: "en".into(),
        selected_language: "pt-BR".into(),
        ..Default::default()
    };
    let supported = strings(&["en", "pt"]);
    let evidence =
        resolve_output_language_evidence(&portuguese, Some("pt"), false, &supported, false);
    assert_eq!(evidence, Evidence::UserSelected("pt".into()));
    assert_eq!(
        finished_text("eu vi um carro", &portuguese, false, &evidence, &supported),
        "eu vi um carro"
    );

    // A selection the model ignored (it detects on its own) is no evidence.
    let ignored = AppSettings {
        selected_language: "en".into(),
        ..Default::default()
    };
    let three = strings(&["en", "de", "pt"]);
    let evidence = resolve_output_language_evidence(&ignored, None, false, &three, false);
    assert_eq!(evidence, Evidence::Unknown);
    assert_eq!(
        finished_text("eu vi um carro", &ignored, false, &evidence, &three),
        "eu vi um carro"
    );

    // A hint the plan dropped is no evidence either.
    let plan = transcribe_cpp_run_plan("en", false, false, &[]);
    assert_eq!(plan.language, None);
    assert_eq!(
        resolve_output_language_evidence(&ignored, plan.language.as_deref(), false, &[], false),
        Evidence::Unknown
    );
}

#[test]
fn a_long_custom_word_list_read_back_is_not_a_transcript() {
    let list: Vec<String> = "Ghostwriter|Qwen|VRAM|Alder|Birch|Cedar|Fir 6.1 Sol"
        .split('|')
        .map(str::to_owned)
        .collect();
    let readbacks = [
        "Ghostwriter Qwen VRAM Alder Birch Cedar Fir 6.1 Sol.",
        "手 Ghostwriter Qwen VRAM Alder Birch Cedar Fir 6.1 Sol.",
        "Alder Birch Cedar Fir 6.1 Sol",
        "Ich bin ein Ghostwriter Qwen VRAM Alder Birch Cedar Fir 6.1 Sol",
    ];
    assert!(readbacks.iter().all(|text| echoes_vocabulary(text, &list)));
    let real_speech = [
        "",
        "Okay.",
        "I asked Alder to compare Birch and Cedar on my Ghostwriter fork.",
        "Alder Birch",
        "Fir 6.1 Sol",
        "Cedar, Birch, Alder",
    ];
    for text in real_speech {
        assert!(!echoes_vocabulary(text, &list), "{text}");
    }
    assert!(!echoes_vocabulary("Ghostwriter Qwen VRAM", &[]));
}

#[test]
fn preview_text_corrects_only_the_words_the_final_text_corrects() {
    let settings = AppSettings {
        selected_language: "en".into(),
        close_match_mode: CloseMatchMode::WhenUnsure,
        custom_words: strings(&["Kubernetes"]),
        ..Default::default()
    };
    let info = loaded(
        caps(false, false, &["en"], TimestampKind::Word),
        false,
        false,
    );
    let setup = run_setup(
        &info,
        &settings,
        decision(Some("en"), LanguageSource::Selected),
    );
    let raw = "deploy it to kubernetis today";
    let sure = spoken(&[
        ("deploy", 0.99),
        ("it", 0.99),
        ("to", 0.99),
        ("kubernetis", 0.98),
        ("today", 0.99),
    ]);
    let final_text = post_process_transcription_text(
        raw.to_string(),
        &settings,
        setup.custom_words_prompted(),
        &sure,
        &setup.output_language(&settings, None),
        &setup.languages,
    )
    .text;
    assert_eq!(
        preview_text(raw.to_string(), &sure, &settings, &setup),
        final_text
    );
    // With no confidences every word counts as unsure, so the preview would
    // fix a word the model was sure of and the pasted text would undo it.
    assert_ne!(
        preview_text(raw.to_string(), &[], &settings, &setup),
        final_text
    );
}

/// The pasted text when `edited` was typed over the preview `base`.
fn edited_over(base: &str, edited: &str, raw: &str, settings: &AppSettings) -> String {
    let language = settings.selected_language.clone();
    let heard = outcome::HeardText::of(
        raw,
        settings,
        false,
        &[],
        &Evidence::UserSelected(language.clone()),
        &[language],
    );
    let said = crate::overlay_edit::with_sums(&heard.text, base);
    let finished = heard.split_after(base, "").whole;
    crate::overlay_edit::merge_session(edited, base, (&said, &finished), |base, rest| {
        heard.split_after(base, rest)
    })
}

/// An edit that is what was said, or that only adds to it, is pasted once, with
/// everything said after it.
#[test]
fn an_edit_that_was_said_since_is_pasted_once() {
    let settings = crate::settings::get_default_settings();
    for (base, edited, raw, pasted) in [
        (
            "Add salt and flower",
            "Add salt and flour",
            "Add salt & flour before baking.",
            "Add salt and flour before baking.",
        ),
        (
            "Write X plus two",
            "Write X plus two in red",
            "Write X + 2 on the board.",
            "Write X plus two in red on the board.",
        ),
        (
            "Type five five five",
            "Type five five five twice",
            "Type 5 5 5 and press enter.",
            "Type five five five twice and press enter.",
        ),
        (
            "I saw him",
            "I saw him him",
            "I saw him go home.",
            "I saw him him go home.",
        ),
        (
            "Press OK",
            "Press oK",
            "Press OK to continue.",
            "Press oK to continue.",
        ),
        (
            "2 million tickets",
            "Three million tickets",
            "2 million tickets were sold.",
            "Three million tickets were sold.",
        ),
        (
            "We got home. Um",
            "We got home",
            "We got home. It was already dark.",
            "We got home. It was already dark.",
        ),
        (
            "Please the",
            "Please bring",
            "Please bring the code to the front desk.",
            "Please bring the code to the front desk.",
        ),
        (
            "We know 5+3 and 5+4",
            "We know 5+3 and 5+4 today",
            "We know five plus three and five plus four by heart.",
            "We know 5+3 and 5+4 today by heart.",
        ),
    ] {
        assert_eq!(edited_over(base, edited, raw, &settings), pasted, "{raw}");
    }
}

#[test]
fn an_attached_sign_stays_with_its_word_after_the_text_rules() {
    let mut settings = crate::settings::get_default_settings();
    settings.selected_language = "en".into();
    settings.number_format.enabled = false;
    for (base, edited, raw, expected) in [
        (
            "Please write flower",
            "Please write 90",
            "Please write 90 degree sign beside the angle.",
            "Please write 90° beside the angle.",
        ),
        (
            "Set the volume to 5 0",
            "Set the volume to 50",
            "Set the volume to 50% please.",
            "Set the volume to 50% please.",
        ),
        (
            "I code in",
            "I code in C",
            "I code in C# every day.",
            "I code in C# every day.",
        ),
    ] {
        assert_eq!(edited_over(base, edited, raw, &settings), expected, "{raw}");
    }
}

#[test]
fn a_filler_or_mark_seen_in_the_preview_can_be_edited() {
    let mut settings = crate::settings::get_default_settings();
    settings.selected_language = "en".into();
    settings.filler_word_removal_enabled = false;
    settings.spoken_punctuation = true;
    assert_eq!(
        edited_over(
            "We need um",
            "We need more",
            "We need new line bread.",
            &settings
        ),
        "We need more\nBread."
    );
    settings.spoken_punctuation = false;
    for (base, edited, raw, expected) in [
        (
            "We are um",
            "We are definitely",
            "We're not leaving early.",
            "We are definitely not leaving early.",
        ),
        (
            "They are um",
            "They are probably",
            "They're not coming.",
            "They are probably not coming.",
        ),
        (
            "We are um",
            "We are definitely",
            "We are not leaving early.",
            "We are definitely not leaving early.",
        ),
        (
            "We should um",
            "We should therefore",
            "We should not approve it.",
            "We should therefore not approve it.",
        ),
        (
            "We are um not leaving early.",
            "We are definitely not leaving early.",
            "We're not leaving early. Keep going.",
            "We are definitely not leaving early. Keep going.",
        ),
        (
            "Save 15%",
            "Save 50",
            "Save 50% on every order.",
            "Save 50 on every order.",
        ),
        (
            "Pay €5",
            "Pay 5",
            "Pay 5€ for parking.",
            "Pay 5 for parking.",
        ),
        (
            "I said \"stop",
            "I said \"wait!",
            "I said \"wait\" today.",
            "I said \"wait!\" today.",
        ),
        (
            "He wrote (stop",
            "He wrote (wait!",
            "He wrote (wait) today.",
            "He wrote (wait!) today.",
        ),
        (
            "Please call uh",
            "Please call Vezly",
            "Please call Vezlie tomorrow.",
            "Please call Vezly tomorrow.",
        ),
        (
            "We are um",
            "We are",
            "We're not leaving early.",
            "We are not leaving early.",
        ),
        (
            "It is late semi colon",
            "It is late",
            "It is late; we should go.",
            "It is late; we should go.",
        ),
    ] {
        assert_eq!(edited_over(base, edited, raw, &settings), expected, "{raw}");
    }
}

#[test]
fn a_correction_survives_clicks_on_later_speech() {
    let mut settings = crate::settings::get_default_settings();
    settings.selected_language = "en".into();
    for (base, edited, raw, expected) in [
        (
            "We can ship today.",
            "We can't ship today.",
            "We can ship today.",
            "We can't ship today.",
        ),
        (
            "We can ship today. Pack first.",
            "We can't ship today. Pack first.",
            "We can ship today. Pack first.",
            "We can't ship today. Pack first.",
        ),
        (
            "We can ship today. Pack first.",
            "We can't ship soon. Pack first.",
            "We can ship today. Pack first.",
            "We can't ship soon. Pack first.",
        ),
        (
            "We can ship today.",
            "We can't ship soon.",
            "We can ship today. Pack first.",
            "We can't ship soon. Pack first.",
        ),
        (
            "Please call uh tomorrow.",
            "Please call Vezly tomorrow.",
            "Please call Vezlie tomorrow. Keep going.",
            "Please call Vezly tomorrow. Keep going.",
        ),
        (
            "Set the volume to 5 0 please.",
            "Set the volume to 50% please.",
            "Set the volume to 50% please. Keep going.",
            "Set the volume to 50% please. Keep going.",
        ),
        (
            "I code in every day.",
            "I code in C# every day.",
            "I code in C# every day. Keep going.",
            "I code in C# every day. Keep going.",
        ),
        (
            "It is late semi colon we should go.",
            "It is late; we should go.",
            "It is late; we should go. Keep going.",
            "It is late; we should go. Keep going.",
        ),
    ] {
        assert_ne!(base, edited);
        assert_eq!(edited_over(base, edited, raw, &settings), expected, "{raw}");
    }
}

#[test]
fn an_edit_loses_no_speech_to_a_rule_that_spans_it() {
    let mut wrong = Vec::new();
    let mut settings = crate::settings::get_default_settings();
    settings.selected_language = "en".into();
    settings.number_format.enabled = true;
    settings.word_aliases = vec![WordAlias {
        word: "report".into(),
        heard: vec!["project status update".into()],
        replace: None,
        only_with: Vec::new(),
    }];
    for (base, edited, raw, merged) in [
        (
            "review project status",
            "check project status",
            "review project status update tomorrow",
            "check report tomorrow",
        ),
        // The preview of a model that can't stream has the entry applied.
        (
            "review report",
            "check report",
            "review project status update tomorrow",
            "check report tomorrow",
        ),
        (
            "add one two",
            "take one two",
            "add one two then twelve boxes",
            "take one two then 12 boxes",
        ),
        ("send it", "mail it", "send it", "mail it"),
        // The rest of a number stays with it.
        (
            "we hav two",
            "we have two",
            "we hav two million three hundred thousand of them",
            "we have 2,300,000 of them",
        ),
        (
            "we hav two",
            "we have two",
            "we hav two million dollars for twelve boxes",
            "we have $2 million for 12 boxes",
        ),
        (
            "we hav two and",
            "we have two and",
            "we hav two and a half million users",
            "we have two and a half million users",
        ),
        (
            "we hav one",
            "we have one",
            "we hav one hundred twenty three people",
            "we have 123 people",
        ),
        (
            "we hav a hundred and",
            "we have a hundred and",
            "we hav a hundred and twenty people",
            "we have 120 people",
        ),
        (
            "we hav 2 thousand",
            "we have 2 thousand",
            "we hav 2 thousand 500 dollars for it",
            "we have 2 thousand 500 dollars for it",
        ),
        (
            "This is a function",
            "That is a function",
            "This is a function slash API call.",
            "That is a function/API call.",
        ),
        // The words said since had joined the edit.
        (
            "This is a function/API call.",
            "That is a function/API call.",
            "This is a function slash API call. It works.",
            "That is a function/API call. It works.",
        ),
        (
            "name it user",
            "call it user",
            "name it user underscore id",
            "call it user_id",
        ),
        // The full stop was only where the speech had stopped.
        (
            "This is a function.",
            "That is a function",
            "This is a function slash API call.",
            "That is a function/API call.",
        ),
        (
            "This is a function.",
            "That is a function.",
            "This is a function slash API call.",
            "That is a function/API call.",
        ),
        (
            "the answer is 5",
            "the answer is 6",
            "the answer is 5+2",
            "the answer is 6+2",
        ),
        (
            "pay five",
            "pay six",
            "pay five hundred dollars. Then twelve boxes",
            "pay six hundred dollars. Then 12 boxes",
        ),
        (
            "we need twenty",
            "we need thirty",
            "we need twenty five boxes today",
            "we need thirty five boxes today",
        ),
        (
            "it is twenty degrees.",
            "it is 21.",
            "it is twenty degrees. Don't go out.",
            "it is 21. Don't go out.",
        ),
        (
            "it is 20 degrees.",
            "it is 21 degrees.",
            "it is 20 degrees. Don't go out.",
            "it is 21 degrees. Don't go out.",
        ),
        (
            "I paid 5 dollars.",
            "I paid 6 dollars.",
            "I paid 5 dollars. Don't send more.",
            "I paid 6 dollars. Don't send more.",
        ),
        (
            "pay five",
            "pay 6",
            "pay five thousand dollars today",
            "pay 6 thousand dollars today",
        ),
        (
            "it is twenty percent",
            "it is 6",
            "it is twenty percent, then more",
            "it is 6, then more",
        ),
        // The model wrote the sign itself this time.
        (
            "it is twenty percent",
            "it is 6",
            "it is 20%, then more",
            "it is 6, then more",
        ),
        (
            "it is twenty percent",
            "it is 21%",
            "it is 20%, then more",
            "it is 21%, then more",
        ),
        (
            "it is twenty percent",
            "that is twenty percent",
            "it is 20%, then more",
            "that is 20%, then more",
        ),
        (
            "meet at 5",
            "meet at 6pm",
            "meet at 5 p.m. tomorrow",
            "meet at 6pm tomorrow",
        ),
        (
            "we have 20",
            "we have 21",
            "we have 20 AM radio stations",
            "we have 21 AM radio stations",
        ),
        (
            "we need 5",
            "we need 5 today",
            "we need 5 plus sign 2",
            "we need 5 today + 2",
        ),
        (
            "we need 5",
            "we need 5 today",
            "we need 5 + 2",
            "we need 5 today + 2",
        ),
    ] {
        let got = edited_over(base, edited, raw, &settings);
        if got != merged {
            wrong.push(format!("{base} | {edited} | {raw} | {merged} | {got}"));
        }
    }
    for (base, edited, raw, merged) in [
        // The model wrote the number itself this time, or no longer does.
        (
            "we need twenty five",
            "we want twenty five",
            "we need 25 boxes",
            "we want 25 boxes",
        ),
        (
            "we need 25",
            "we want 25",
            "we need twenty five boxes",
            "we want 25 boxes",
        ),
        // "$20" is only half of what was edited.
        (
            "it costs twenty",
            "it is twenty",
            "it costs twenty dollars today",
            "it is $20 today",
        ),
        (
            "we visit our web site",
            "we open our web site",
            "we visit our website twice",
            "we open our website twice",
        ),
    ] {
        let got = edited_over(base, edited, raw, &settings);
        if got != merged {
            wrong.push(format!("{base} | {edited} | {raw} | {merged} | {got}"));
        }
    }
    // The number rule leaves a row of numbers like this one as it is.
    assert_eq!(
        edited_over(
            "add one two",
            "take one two",
            "add one two twelve boxes",
            &settings
        ),
        "take one two twelve boxes"
    );
    // The number went on after the edit, or is in digits with that off.
    for on in [true, false] {
        settings.number_format.enabled = on;
        for (base, edited, raw, merged) in [
            (
                "we paid 20",
                "they paid 20",
                "we paid $20 today",
                "they paid $20 today",
            ),
            (
                "we need one hundred and twenty five",
                "they need one hundred and twenty five",
                "we need 125 boxes today",
                "they need 125 boxes today",
            ),
            (
                "we need twelve thousand three hundred and forty five",
                "they need twelve thousand three hundred and forty five",
                "we need 12345 boxes today",
                "they need 12345 boxes today",
            ),
            (
                "we need twenty",
                "they need twenty",
                "we need 25 boxes",
                "they need 25 boxes",
            ),
            (
                "we need one hundred",
                "they need one hundred",
                "we need 125 boxes",
                "they need 125 boxes",
            ),
            ("twenty", "about twenty", "25 boxes", "about 25 boxes"),
            (
                "it costs twenty",
                "it is twenty",
                "it costs $20 today",
                "it is $20 today",
            ),
            (
                "call at 3",
                "ring at 3",
                "call at 3:30pm tomorrow",
                if on {
                    "ring at 3:30 PM tomorrow"
                } else {
                    "ring at 3:30pm tomorrow"
                },
            ),
            (
                "call at three",
                "ring at three",
                "call at 3pm tomorrow",
                if on {
                    "ring at 3 PM tomorrow"
                } else {
                    "ring at 3pm tomorrow"
                },
            ),
            (
                "we need twenty",
                "they need twenty",
                "we need 20kg today",
                "they need 20kg today",
            ),
            // Changed by the edit, it stays.
            (
                "we need twenty",
                "we need thirty",
                "we need 25 boxes",
                "we need thirty boxes",
            ),
            ("it is 20", "that is 20", "it is 20%", "that is 20%"),
            (
                "we need 12500",
                "they need 12500",
                "we need 12 500 boxes",
                "they need 12 500 boxes",
            ),
            (
                "it is 5",
                "that is 5",
                "it is -5 degrees",
                "that is -5 degrees",
            ),
            (
                "we need twenty five",
                "they need twenty five",
                "we need 2.5 liters",
                "they need 2.5 liters",
            ),
            (
                "we need 5",
                "they need 5",
                "we need .5 liters",
                "they need .5 liters",
            ),
            (
                "we need five",
                "they need five",
                "we need .5 liters",
                "they need .5 liters",
            ),
            (
                "we need 5",
                "they need 5",
                "we need ,5 liters",
                "they need ,5 liters",
            ),
            // The edit has the currency already.
            (
                "we paid 500",
                "they paid \u{20AC} 500",
                "we paid $500 today",
                "they paid \u{20AC} 500 today",
            ),
            (
                "we paid \u{20AC} 5",
                "they paid \u{20AC} 5",
                "we paid \u{20AC}5.50 today",
                "they paid \u{20AC}5.50 today",
            ),
            // A number the edit made longer is another one.
            (
                "we paid 500",
                "we paid 1 500",
                "we paid $500 today",
                "we paid 1 500 today",
            ),
        ] {
            let got = edited_over(base, edited, raw, &settings);
            if got != merged {
                wrong.push(format!("{base} | {edited} | {raw} | {merged} | {got}"));
            }
        }
    }
    settings.number_format.enabled = true;
    settings.selected_language = "de".into();
    assert_eq!(
        edited_over(
            "zwanzig Prozent",
            "etwa zwanzig Prozent",
            "zwanzig Prozent mehr",
            &settings
        ),
        "etwa 20 % mehr"
    );
    // The words after the edit tell where the ones before it end.
    settings.selected_language = "en".into();
    for (base, edited, raw, merged) in [
        (
            "I think that we should",
            "I think maybe we should",
            "I think we should leave.",
            "I think maybe we should leave.",
        ),
        ("can", "I can", "cannot attend.", "I cannot attend."),
        (
            "They charge for",
            "We charge for",
            "They charge $4.50 for parking.",
            "We charge $4.50 for parking.",
        ),
        (
            "They are going to the",
            "We are going to the",
            "They are gonna go to the store.",
            "We are gonna go to the store.",
        ),
        (
            "What is 5 plus",
            "What is 5 times",
            "What is 5+3?",
            "What is 5 times 3?",
        ),
        (
            "What is five minus",
            "What is five plus",
            "What is 5-3?",
            "What is five plus 3?",
        ),
        (
            "Is it 12 divided by",
            "Is it 12 times",
            "Is it 12/3?",
            "Is it 12 times 3?",
        ),
        (
            "we want to call",
            "we need to call",
            "we wanna call home.",
            "we need to call home.",
        ),
        (
            "they work part time",
            "they work part-time",
            "they work part time on weekends.",
            "they work part-time on weekends.",
        ),
        (
            "what is 5 plus",
            "what is 5 times",
            "what is 5 + 3?",
            "what is 5 times 3?",
        ),
        (
            "it is five",
            "it is six",
            "it's five point two liters.",
            "it is six point two liters.",
        ),
        (
            "we are free at five",
            "we are free at six",
            "we're free at five PM tomorrow.",
            "we are free at six PM tomorrow.",
        ),
        (
            "we sold one for 2",
            "we sold one",
            "we sold one for 2 million yesterday.",
            "we sold one yesterday.",
        ),
        (
            "we sold two",
            "we sold three",
            "we sold 2 million tickets.",
            "we sold three million tickets.",
        ),
        (
            "you can",
            "they can",
            "you can't buy it.",
            "they can't buy it.",
        ),
    ] {
        for on in [true, false] {
            settings.number_format.enabled = on;
            let got = edited_over(base, edited, raw, &settings);
            if got != merged {
                wrong.push(format!("{base} | {edited} | {raw} | {merged} | {got}"));
            }
        }
    }
    // The rest of a number said in words isn't pasted again once it is in digits.
    for (language, base, edited, raw, merged) in [
        (
            "es",
            "Hoy tenemos cinco mil quinientos clientes",
            "Hoy tenemos cinco mil quinientos pedidos",
            "Hoy tenemos 5 mil 500 clientes nuevos.",
            "Hoy tenemos cinco mil quinientos pedidos nuevos.",
        ),
        (
            "it",
            "Oggi abbiamo cinquemila cinquecento nuovi",
            "Oggi abbiamo cinquemila cinquecento vecchi",
            "Oggi abbiamo 5 mila 500 nuovi clienti.",
            "Oggi abbiamo cinquemila cinquecento vecchi clienti.",
        ),
        (
            "fr",
            "Nous avons cinq mille cinq cents nouveaux",
            "Nous avons cinq mille cinq cents anciens",
            "Nous avons 5 mille 500 nouveaux clients.",
            "Nous avons cinq mille cinq cents anciens clients.",
        ),
    ] {
        settings.selected_language = language.into();
        for on in [true, false] {
            settings.number_format.enabled = on;
            let got = edited_over(base, edited, raw, &settings);
            if got != merged {
                wrong.push(format!("{base} | {edited} | {raw} | {merged} | {got}"));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

#[test]
fn an_edit_ending_in_a_spoken_mark_does_not_get_it_again() {
    let mut settings = crate::settings::get_default_settings();
    settings.selected_language = "en".into();
    settings.spoken_punctuation = true;
    for (base, edited, raw, merged) in [
        ("yes,", "sure,", "yes comma tomorrow", "sure, tomorrow"),
        ("yes comma", "sure,", "yes comma tomorrow", "sure, tomorrow"),
        ("yes", "sure", "yes comma tomorrow", "sure, tomorrow"),
    ] {
        assert_eq!(edited_over(base, edited, raw, &settings), merged, "{base}");
    }
}

#[test]
fn by_context_phrases_past_the_ones_handed_over_are_settled_here() {
    let mut settings = crate::settings::get_default_settings();
    settings.selected_language = "en".into();
    settings.close_match_mode = CloseMatchMode::Off;
    settings.post_process_enabled = true;
    settings.cleanup_runs_on = crate::settings::CleanupRunsOn::OwnServer;
    settings.word_aliases = (0..21u8)
        .map(|i| {
            let name = char::from(b'a' + i);
            WordAlias {
                word: format!("Z{name}mbor"),
                heard: vec![format!("{name}mber")],
                replace: Some(crate::settings::AliasReplace::ByContext),
                only_with: Vec::new(),
            }
        })
        .collect();
    let raw = "one tmber and umber";
    let unsure = spoken(&[("one", 0.99), ("tmber", 0.1), ("and", 0.99), ("umber", 0.1)]);
    let done = post_process_transcription_text(
        raw.to_string(),
        &settings,
        false,
        &unsure,
        &Evidence::UserSelected("en".into()),
        &strings(&["en"]),
    );
    assert_eq!(done.text, "one tmber and Zumbor");
}
