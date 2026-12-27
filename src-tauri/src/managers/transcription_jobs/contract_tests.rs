//! Behaviour of the job queue and its wire shapes, kept stable across
//! restructuring.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde_json::{json, to_value};

use super::import::{import_audio, job_samples, read_samples, source_label, Source};
use super::queue::{Jobs, Lane, Running};
use super::runner::crashed;
use super::types::FileImportFailure;
use super::types::NO_STORED_AUDIO;
use super::{TranscriptionJob, TranscriptionJobStatus};
use crate::recordings::StoredAudio;

fn running(entry_id: i64) -> Running {
    Running {
        entry_id,
        cancelled: Arc::new(AtomicBool::new(false)),
        committing: false,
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

/// A short invented clip to import, and the bytes it was written with.
fn source_file(dir: &std::path::Path) -> (std::path::PathBuf, Vec<u8>) {
    let path = dir.join("talk.wav");
    let samples: Vec<f32> = (0..1600).map(|i| (i as f32 / 1600.0) - 0.5).collect();
    crate::audio_toolkit::save_wav_file(&path, &samples).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    (path, bytes)
}

#[test]
fn a_kept_import_is_only_ciphertext_on_disk() {
    let from = tempfile::tempdir().unwrap();
    let to = tempfile::tempdir().unwrap();
    let (source, original) = source_file(from.path());

    let (audio, _) = import_audio(&source, to.path(), || true).unwrap();
    assert!(audio.file_name.starts_with("ghostwriter-file-"));
    assert!(audio.file_name.ends_with(".gwa"));
    assert!(audio.key.is_some());
    let written: Vec<_> = std::fs::read_dir(to.path())
        .unwrap()
        .map(|item| item.unwrap().path())
        .collect();
    assert_eq!(written, [to.path().join(&audio.file_name)]);
    assert!(!std::fs::read(&written[0]).unwrap().starts_with(b"RIFF"));
    assert_eq!(std::fs::read(&source).unwrap(), original);
}

#[test]
fn an_import_without_recordings_writes_no_audio() {
    let from = tempfile::tempdir().unwrap();
    let to = tempfile::tempdir().unwrap();
    let (source, original) = source_file(from.path());

    let (audio, _) = import_audio(&source, to.path(), || false).unwrap();
    assert_eq!(audio, StoredAudio::none());
    assert_eq!(std::fs::read_dir(to.path()).unwrap().count(), 0);
    assert_eq!(std::fs::read(&source).unwrap(), original);

    // Turned off while the file was being read.
    let asked = std::cell::Cell::new(0);
    let keep = || asked.replace(asked.get() + 1) == 0;
    let (audio, _) = import_audio(&source, to.path(), keep).unwrap();
    assert_eq!(audio, StoredAudio::none());
    assert_eq!(std::fs::read_dir(to.path()).unwrap().count(), 0);

    let garbage = from.path().join("notes.wav");
    std::fs::write(&garbage, b"not audio").unwrap();
    assert_eq!(
        import_audio(&garbage, to.path(), || false).unwrap_err(),
        FileImportFailure::Unreadable
    );
    // Read, but the copy has nowhere to go.
    assert_eq!(
        import_audio(&source, &to.path().join("missing"), || true).unwrap_err(),
        FileImportFailure::NotAdded
    );
}

#[test]
fn a_job_reads_the_source_only_while_it_is_known() {
    let from = tempfile::tempdir().unwrap();
    let (path, _) = source_file(from.path());
    let unused = || panic!("there is no stored recording");
    let source = Source {
        fingerprint: read_samples(&path).unwrap().1,
        path: path.clone(),
    };

    let samples = job_samples("", Some(&source), unused).unwrap();
    assert_eq!(samples.len(), 1600);
    // The stored copy comes first, and may be erased just before it is read.
    let kept = job_samples("a.gwa", Some(&source), || Ok(vec![0.5])).unwrap();
    assert_eq!(kept, [0.5]);
    let erased = job_samples("a.gwa", Some(&source), || Err(anyhow::anyhow!("gone"))).unwrap();
    assert_eq!(erased.len(), 1600);
    assert!(job_samples("a.gwa", None, || Err(anyhow::anyhow!("gone"))).is_err());
    // After a restart, or once the file is changed or gone.
    let after_restart = job_samples("", None, unused).unwrap_err();
    assert_eq!(after_restart.to_string(), NO_STORED_AUDIO);
    crate::audio_toolkit::save_wav_file(&path, &[0.25; 1600]).unwrap();
    let changed = job_samples("", Some(&source), unused).unwrap_err();
    assert_eq!(changed.to_string(), NO_STORED_AUDIO);
    std::fs::remove_file(&path).unwrap();
    let gone = job_samples("", Some(&source), unused).unwrap_err();
    assert_eq!(gone.to_string(), NO_STORED_AUDIO);
    // A stored copy that is there and can't be read is another failure than
    // one that was erased.
    let missing = || Err(std::io::Error::from(std::io::ErrorKind::NotFound).into());
    let erased = job_samples("a.gwa", Some(&source), missing).unwrap_err();
    assert_eq!(erased.to_string(), NO_STORED_AUDIO);
    let damaged = || Err(anyhow::anyhow!("damaged"));
    let unread = job_samples("a.gwa", Some(&source), damaged).unwrap_err();
    assert_eq!(unread.to_string(), "Failed to load audio: damaged");
    std::fs::write(&path, b"no audio").unwrap();
    let both = job_samples("a.gwa", Some(&source), damaged).unwrap_err();
    assert_eq!(both.to_string(), "Failed to load audio: damaged");

    let stored = job_samples("a.gwa", None, || Ok(vec![0.5])).unwrap();
    assert_eq!(stored, [0.5]);
}

#[test]
fn import_names_come_from_the_file() {
    assert_eq!(
        source_label(std::path::Path::new("/a/b/talk.mp3")),
        "talk.mp3"
    );
    assert_eq!(source_label(std::path::Path::new("/")), "/");
}
