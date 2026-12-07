//! Behaviour of the job queue and its wire shapes, kept stable across
//! restructuring.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde_json::{json, to_value};

use super::import::{recording_name, remove_recording, source_label, store_recording};
use super::queue::{Jobs, Lane, Running};
use super::runner::crashed;
use super::{TranscriptionJob, TranscriptionJobStatus};

fn running(entry_id: i64) -> Running {
    Running {
        entry_id,
        cancelled: Arc::new(AtomicBool::new(false)),
    }
}

#[test]
fn membership_and_idleness_cover_every_place_an_entry_can_be() {
    let mut jobs = Jobs::default();
    assert!(jobs.is_idle());
    assert!(!jobs.has(1));

    jobs.files.push_back(1);
    jobs.retries.push_back(2);
    assert!(!jobs.is_idle());
    assert!(jobs.has(1) && jobs.has(2) && !jobs.has(3));

    jobs.running = Some(running(3));
    assert!(jobs.has(3));
    jobs.retries.clear();
    jobs.files.clear();
    assert!(!jobs.is_idle(), "a running job is not idle");
    jobs.running = None;
    assert!(jobs.is_idle());
}

#[test]
fn retries_are_taken_before_files() {
    let mut jobs = Jobs::default();
    jobs.enqueue(10, Lane::File);
    jobs.enqueue(11, Lane::File);
    jobs.enqueue(20, Lane::Retry);
    jobs.enqueue(21, Lane::Retry);
    let order: Vec<i64> = std::iter::from_fn(|| jobs.next_waiting()).collect();
    assert_eq!(order, [20, 21, 10, 11]);
    assert!(jobs.is_idle());
}

#[test]
fn unqueue_reports_whether_something_was_dropped() {
    let mut jobs = Jobs::default();
    jobs.files.extend([1, 2, 1]);
    jobs.retries.push_back(5);
    assert!(jobs.unqueue(1));
    assert_eq!(jobs.files, VecDeque::from([2]));
    assert!(!jobs.unqueue(1));
    assert!(jobs.unqueue(5));
    assert!(jobs.retries.is_empty());

    jobs.running = Some(running(9));
    assert!(!jobs.unqueue(9), "a running job is not in a queue");
    assert!(jobs.has(9));
}

#[test]
fn only_the_matching_running_job_is_stopped() {
    let mut jobs = Jobs::default();
    let job = running(4);
    let flag = Arc::clone(&job.cancelled);
    jobs.running = Some(job);
    jobs.stop_if_running(5);
    assert!(!flag.load(Ordering::Acquire));
    jobs.stop_if_running(4);
    assert!(flag.load(Ordering::Acquire));
}

#[test]
fn status_and_event_shapes() {
    let cases = [
        (TranscriptionJobStatus::Queued, json!({"state": "queued"})),
        (
            TranscriptionJobStatus::Running { percent: 42 },
            json!({"state": "running", "percent": 42}),
        ),
        (
            TranscriptionJobStatus::Finished,
            json!({"state": "finished"}),
        ),
        (
            TranscriptionJobStatus::Failed { error: "no".into() },
            json!({"state": "failed", "error": "no"}),
        ),
    ];
    for (status, expected) in cases {
        assert_eq!(to_value(&status).unwrap(), expected);
        let back: TranscriptionJobStatus = serde_json::from_value(expected.clone()).unwrap();
        assert_eq!(back, status);
    }
    let job = TranscriptionJob {
        entry_id: 7,
        status: TranscriptionJobStatus::Queued,
    };
    assert_eq!(
        to_value(&job).unwrap(),
        json!({"entry_id": 7, "status": {"state": "queued"}})
    );
}

#[test]
fn a_crash_message_names_the_panic() {
    let payload: Box<dyn std::any::Any + Send> = Box::new("kaput");
    assert_eq!(
        crashed(payload.as_ref()).to_string(),
        "Transcription crashed: kaput"
    );
}

#[test]
fn recordings_are_written_aside_and_removed_quietly() {
    let dir = std::env::temp_dir().join("gw_tx_jobs_contract");
    std::fs::create_dir_all(&dir).unwrap();
    let target = dir.join("clip.wav");
    let _ = std::fs::remove_file(&target);

    store_recording(&target, &[0.0, 0.25, -0.25]).unwrap();
    assert!(target.exists());
    assert!(!dir.join("clip.wav.partial").exists());
    remove_recording(&target);
    assert!(!target.exists());
    remove_recording(&target);
    let _ = std::fs::remove_dir(&dir);
}

#[test]
fn import_names_come_from_the_file() {
    assert_eq!(
        source_label(std::path::Path::new("/a/b/talk.mp3")),
        "talk.mp3"
    );
    assert_eq!(source_label(std::path::Path::new("/")), "/");
    let name = recording_name();
    assert!(name.starts_with("ghostwriter-file-") && name.ends_with(".wav"));
}
