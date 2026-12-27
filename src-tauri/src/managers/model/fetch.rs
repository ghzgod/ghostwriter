//! Fetching model files: Hugging Face first (retrying, then mirrors), plus the
//! language detector that some models need for Auto.

use super::download::{HttpDownloadOutcome, DOWNLOAD_STALL_TIMEOUT, PROGRESS_TICK};
use super::progress::{HubReporter, ProgressTarget};
use super::{register_token, release_token, ModelInfo, ModelManager, LANGUAGE_DETECTOR_ID};
use crate::catalog::{LanguageDetectorFile, MirrorFile};
use anyhow::{anyhow, Result};
use hf_hub::api::tokio::{ApiBuilder, ApiError, CancellationToken};
use hf_hub::{Repo, RepoType};
use log::{error, info, warn};
use std::fs;
use std::time::Duration;
use tauri::Emitter;

/// Concurrent streams per attempt: fast first, then the known-compatible
/// single stream (eight at once were all reset on one affected network).
const STREAMS_PER_ATTEMPT: [usize; 4] = [4, 1, 1, 1];

/// How long an attempt gets to unwind after a cancel before it is dropped.
const UNWIND_GRACE: Duration = Duration::from_secs(5);

/// One file to fetch from Hugging Face, with mirrors behind it.
struct FileTransfer<'a> {
    label: &'a str,
    repo_id: &'a str,
    revision: &'a str,
    filename: &'a str,
    mirrors: Vec<MirrorFile>,
    progress: ProgressTarget,
}

/// The hub client: the token goes only to Hugging Face itself, not to a
/// mirror named by `HF_ENDPOINT` or a storage host.
fn hub_api(token: Option<String>) -> ApiBuilder {
    ApiBuilder::from_env()
        .with_token(token)
        .with_token_gate(crate::hf_auth::is_hf_url)
}

/// The catalog's digest, when the transfer is of the revision it pins.
fn pinned_sha256(transfer: &FileTransfer<'_>) -> Option<String> {
    crate::catalog::pinned_sha256(transfer.repo_id, transfer.revision, transfer.filename)
}

/// How one attempt ended, short of an error that aborts the whole fetch.
enum Ending {
    Done,
    Cancelled,
    Stalled,
    Failed(anyhow::Error),
}

/// Sleep for `delay`; `true` if the user cancelled meanwhile.
async fn pause_unless_cancelled(delay: Duration, cancel: &CancellationToken) -> bool {
    tokio::select! {
        _ = tokio::time::sleep(delay) => false,
        _ = cancel.cancelled() => true,
    }
}

impl ModelManager {
    /// Download a Hugging Face model into the shared cache. A model that
    /// needs the language detector gets it first, on one progress bar.
    pub(super) async fn download_hf_model(
        &self,
        info: &ModelInfo,
        repo_id: &str,
        revision: &str,
    ) -> Result<()> {
        let id = info.id.as_str();
        let filename = info.filename.as_str();
        let have_model = self.layout.holds_complete(info);
        let detector = self.missing_detector_for(info);
        if have_model && detector.is_none() {
            self.registry.release(id);
            self.sync_with_disk();
            let _ = self.app_handle.emit("model-download-complete", id);
            return Ok(());
        }

        let Some((token, claim)) = self.begin_transfer(id) else {
            info!("{} is being downloaded already", id);
            return Ok(());
        };

        let mut skip_bytes = 0;
        if let Some(detector) = detector {
            let model_bytes = if have_model {
                0
            } else {
                crate::catalog::file_in_catalog(filename, Some(repo_id))
                    .map_or(info.size_mb * 1024 * 1024, |(_, file)| file.size_bytes)
            };
            let shared_bar = ProgressTarget {
                model_id: id.to_owned(),
                offset: 0,
                total: Some(detector.size_bytes + model_bytes),
            };
            match self.fetch_language_detector(shared_bar, &token).await {
                Ok(true) => skip_bytes = detector.size_bytes,
                Ok(false) => {
                    info!("HF download cancelled for: {}", id);
                    return Ok(());
                }
                // The model still works without it: Auto falls back to the
                // first preferred language and the picker offers the download.
                Err(e) => warn!(
                    "Language detector download failed; continuing with {}: {:#}",
                    id, e
                ),
            }
        }

        if !have_model {
            let transfer = FileTransfer {
                label: id,
                repo_id: crate::catalog::download_repository(repo_id),
                revision,
                filename,
                mirrors: crate::catalog::mirror_fallbacks(id),
                progress: ProgressTarget {
                    model_id: id.to_owned(),
                    offset: skip_bytes,
                    total: None,
                },
            };
            if !self.fetch_hf_file(&transfer, &token).await? {
                return Ok(());
            }
        }

        self.sync_with_disk();
        claim.complete(&self.app_handle);
        info!("HF model {} downloaded", id);
        Ok(())
    }

    /// The detector file, when `model` needs it for Auto and it is not on disk.
    fn missing_detector_for(&self, model: &ModelInfo) -> Option<&'static LanguageDetectorFile> {
        use crate::language_detection::policy::{requires_language_detector, ModelLanguages};
        let needs = requires_language_detector(&ModelLanguages {
            languages: &model.supported_languages,
            detects: model.supports_language_detection,
            streaming: model.supports_streaming,
        });
        if !needs || self.language_detector_path().is_some() {
            return None;
        }
        crate::catalog::LANGUAGE_DETECTOR.as_ref()
    }

    /// Download the language detector alone, tracked and cancelled under
    /// [`LANGUAGE_DETECTOR_ID`] like a model.
    pub async fn download_language_detector(&self) -> Result<()> {
        let Some((serial, token)) = register_token(&self.tokens, LANGUAGE_DETECTOR_ID) else {
            return Ok(());
        };
        let outcome = self
            .fetch_language_detector(ProgressTarget::own(LANGUAGE_DETECTOR_ID), &token)
            .await;
        release_token(&self.tokens, LANGUAGE_DETECTOR_ID, serial);
        if outcome? {
            let _ = self
                .app_handle
                .emit("model-download-complete", LANGUAGE_DETECTOR_ID);
        }
        Ok(())
    }

    /// Fetch the detector unless it is on disk; one transfer at a time, so a
    /// second caller waits and then finds the file. `Ok(false)` if cancelled.
    async fn fetch_language_detector(
        &self,
        progress: ProgressTarget,
        cancel: &CancellationToken,
    ) -> Result<bool> {
        let det = crate::catalog::LANGUAGE_DETECTOR
            .as_ref()
            .ok_or_else(|| anyhow!("The catalog names no language detector"))?;
        let _turn = tokio::select! {
            turn = self.detector_lock.lock() => turn,
            _ = cancel.cancelled() => return Ok(false),
        };
        if self.language_detector_path().is_some() {
            return Ok(true);
        }
        self.fetch_hf_file(
            &FileTransfer {
                label: "the language detector",
                repo_id: crate::catalog::download_repository(&det.repo_id),
                revision: &det.revision,
                filename: &det.filename,
                mirrors: crate::catalog::language_detector_mirrors(),
                progress,
            },
            cancel,
        )
        .await
    }

    /// One try at the file with `streams` concurrent streams.
    async fn attempt_hf_file(
        &self,
        transfer: &FileTransfer<'_>,
        streams: usize,
        cancel: &CancellationToken,
    ) -> Result<Ending> {
        // A fresh client per attempt, so a wedged connection cannot poison the
        // retry. Only the token saved in settings is ever used.
        let api = hub_api(crate::hf_auth::saved_token(&self.app_handle))
            .with_sha256(pinned_sha256(transfer))
            .with_progress(false)
            .with_max_files(streams)
            .build()
            .map_err(|e| anyhow!("Failed to init Hugging Face API: {}", e))?;
        let repo = api.repo(Repo::with_revision(
            transfer.repo_id.to_owned(),
            RepoType::Model,
            transfer.revision.to_owned(),
        ));
        let reporter = HubReporter::new(self.app_handle.clone(), transfer.progress.clone());

        // hf-hub has no timeouts of its own. The watchdog cancels this
        // attempt's child token when activity goes stale (a user cancel on the
        // parent propagates through it) and re-emits progress on each wake so
        // the rate decays through a lull.
        let attempt_cancel = cancel.child_token();
        let watchdog = tokio::spawn({
            let reporter = reporter.clone();
            let attempt_cancel = attempt_cancel.clone();
            async move {
                loop {
                    tokio::time::sleep(PROGRESS_TICK).await;
                    if attempt_cancel.is_cancelled() {
                        return;
                    }
                    reporter.tick();
                    if reporter.alive_at().elapsed() > DOWNLOAD_STALL_TIMEOUT {
                        attempt_cancel.cancel();
                        return;
                    }
                }
            }
        });

        // hf-hub only looks at its token inside the chunk loop, so a hang in
        // the resolve request would ignore a cancel. Race the whole future: on
        // cancel, give a chunk loop a moment to commit its resume offset, then
        // drop the future, which aborts whatever it was stuck in.
        let mut download = std::pin::pin!(repo.download_with_progress_cancellable(
            transfer.filename,
            reporter,
            attempt_cancel.clone()
        ));
        let result = tokio::select! {
            done = &mut download => done,
            _ = attempt_cancel.cancelled() => {
                tokio::time::timeout(UNWIND_GRACE, &mut download)
                    .await
                    .unwrap_or(Err(ApiError::Cancelled))
            }
        };
        watchdog.abort();

        Ok(match result {
            Ok(_) => Ending::Done,
            // The partial `.sync.part` stays in the cache, so a later attempt
            // resumes. `cancel_download` already announced the cancellation.
            Err(ApiError::Cancelled) if cancel.is_cancelled() => Ending::Cancelled,
            Err(ApiError::Cancelled) => Ending::Stalled,
            // `{:?}` keeps the source chain (reset vs TLS vs timeout).
            Err(other) => Ending::Failed(anyhow!("{:?}", other)),
        })
    }

    /// Fetch one file from Hugging Face into the shared cache, retrying with
    /// backoff, then falling back to mirrors into the models directory.
    /// `Ok(false)` if cancelled (the partial is kept for resume).
    async fn fetch_hf_file(
        &self,
        transfer: &FileTransfer<'_>,
        cancel: &CancellationToken,
    ) -> Result<bool> {
        let label = transfer.label;
        info!(
            "Downloading {} from {}@{} ({})",
            label, transfer.repo_id, transfer.revision, transfer.filename
        );

        let attempts = STREAMS_PER_ATTEMPT.len();
        let mut attempt = 1;
        let hf_error = loop {
            let streams = STREAMS_PER_ATTEMPT[attempt - 1];
            info!(
                "HF download attempt {}/{} for {} using {} concurrent stream(s)",
                attempt, attempts, label, streams
            );
            let (reason, give_up_now) =
                match self.attempt_hf_file(transfer, streams, cancel).await? {
                    Ending::Done => return Ok(true),
                    Ending::Cancelled => {
                        info!("HF download cancelled for: {}", label);
                        return Ok(false);
                    }
                    // A sequential stall already cost the full timeout; retrying
                    // would likely repeat it, so go to the mirrors.
                    Ending::Stalled => (
                        anyhow!(
                            "transfer stalled: no progress for {}s",
                            DOWNLOAD_STALL_TIMEOUT.as_secs()
                        ),
                        streams == 1,
                    ),
                    Ending::Failed(e) => (e, false),
                };
            if give_up_now || attempt >= attempts {
                break reason;
            }
            let delay = Duration::from_secs(1 << attempt);
            warn!(
                "HF download attempt {}/{} did not finish for {} using {} concurrent stream(s): {}; retrying with {} stream(s) in {}s",
                attempt,
                attempts,
                label,
                streams,
                reason,
                STREAMS_PER_ATTEMPT[attempt],
                delay.as_secs()
            );
            if pause_unless_cancelled(delay, cancel).await {
                info!("HF download cancelled for: {}", label);
                return Ok(false);
            }
            attempt += 1;
        };

        // `attempt`, not the schedule length: a sequential stall ends early.
        error!(
            "HF download failed for {} after {} attempt(s): {:?}",
            label, attempt, hf_error
        );
        if transfer.mirrors.is_empty() {
            return Err(anyhow!(
                "Hugging Face download failed after {} attempt(s): {}",
                attempt,
                hf_error
            ));
        }
        for mirror in &transfer.mirrors {
            info!("Falling back to mirror for {}: {}", label, mirror.url);
            match self
                .download_from_mirror(
                    &transfer.progress,
                    transfer.filename,
                    mirror,
                    cancel.clone(),
                )
                .await
            {
                Ok(true) => return Ok(true),
                Ok(false) => {
                    info!("Mirror download cancelled for: {}", label);
                    return Ok(false);
                }
                Err(e) => warn!(
                    "Mirror download failed for {} from {}: {:?}",
                    label, mirror.url, e
                ),
            }
        }
        Err(anyhow!(
            "Download failed from Hugging Face ({}) and {} mirror(s)",
            hf_error,
            transfer.mirrors.len()
        ))
    }

    /// Direct HTTP download of a catalog file from a mirror into the models
    /// directory. `Ok(false)` if cancelled (the partial is kept).
    async fn download_from_mirror(
        &self,
        progress: &ProgressTarget,
        filename: &str,
        mirror: &MirrorFile,
        cancel: CancellationToken,
    ) -> Result<bool> {
        fs::create_dir_all(self.layout.models_dir())?;
        let finished = self.layout.local(filename);
        let partial = self.layout.partial(filename);
        if let Ok(there) = finished.metadata() {
            // Another model's file of this name stays.
            return match there.len() == mirror.size_bytes {
                true => Ok(true),
                false => Err(anyhow!("{filename} is another model's file")),
            };
        }
        let outcome = self
            .download_http_resumable(
                progress,
                &mirror.url,
                &partial,
                Some(mirror.size_bytes),
                Some(&mirror.sha256),
                &cancel,
            )
            .await?;
        if matches!(outcome, HttpDownloadOutcome::Cancelled) {
            return Ok(false);
        }
        fs::rename(&partial, &finished)?;
        info!(
            "Mirror download of {} completed and verified ({:?})",
            filename, finished
        );
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clock() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap()
    }

    #[test]
    fn the_first_attempt_is_parallel_and_the_rest_are_not() {
        assert!(STREAMS_PER_ATTEMPT[0] > 1);
        assert!(STREAMS_PER_ATTEMPT[1..].iter().all(|&n| n == 1));
    }

    #[test]
    fn a_pause_runs_out_unless_cancelled_first() {
        clock().block_on(async {
            let idle = CancellationToken::new();
            assert!(!pause_unless_cancelled(Duration::from_millis(5), &idle).await);

            let stopped = CancellationToken::new();
            stopped.cancel();
            assert!(pause_unless_cancelled(Duration::from_secs(30), &stopped).await);
        });
    }

    use hf_hub::api::tokio::{ApiBuilder, ApiError};
    use hf_hub::Cache;
    use sha2::{Digest, Sha256};
    use std::io::{Read, Write};
    use std::sync::{Arc, Mutex};

    const BODY: &[u8] = b"0123456789abcdef";

    #[derive(Clone, Copy, PartialEq)]
    enum Served {
        Whole,
        Short,
        WrongRange,
        WrongBytes,
    }

    /// A local hub serving `BODY`; records the head of every request.
    fn hub(served: Served) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    if !matches!(stream.read(&mut byte), Ok(1)) {
                        break;
                    }
                    head.push(byte[0]);
                }
                let head = String::from_utf8_lossy(&head).to_lowercase();
                let asked = head
                    .lines()
                    .find_map(|line| line.strip_prefix("range: bytes="))
                    .and_then(|range| range.trim().split_once('-'))
                    .map(|(a, b)| (a.parse().unwrap_or(0), b.parse().unwrap_or(0)));
                log.lock().unwrap().push(head);
                let (start, stop): (usize, usize) = asked.unwrap_or((0, BODY.len() - 1));
                let probe = stop == 0;
                let mut body = BODY[start..=stop.min(BODY.len() - 1)].to_vec();
                let mut said = start;
                if !probe {
                    match served {
                        Served::Short => drop(body.pop()),
                        Served::WrongRange => said += 1,
                        Served::WrongBytes => body[0] ^= 1,
                        Served::Whole => {}
                    }
                }
                let digest = format!("{:x}", Sha256::digest(BODY));
                let response = format!(
                    "HTTP/1.1 206 Partial Content\r\nx-repo-commit: abc123\r\n\
                     etag: \"{digest}\"\r\ncontent-range: bytes {said}-{stop}/{}\r\n\
                     content-length: {}\r\nconnection: close\r\n\r\n",
                    BODY.len(),
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.write_all(&body);
            }
        });
        (endpoint, seen)
    }

    fn fetch(served: Served) -> (Result<Vec<u8>, ApiError>, bool) {
        let (endpoint, _) = hub(served);
        let dir = tempfile::TempDir::new().unwrap();
        let api = ApiBuilder::from_cache(Cache::new(dir.path().to_path_buf()))
            .with_endpoint(endpoint)
            .with_progress(false)
            .build()
            .unwrap();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let fetched = runtime
            .block_on(api.model("a/b".to_string()).download("m.gguf"))
            .map(|path| std::fs::read(path).unwrap());
        let published = Cache::new(dir.path().to_path_buf())
            .model("a/b".to_string())
            .get("m.gguf")
            .is_some();
        (fetched, published)
    }

    #[test]
    fn only_a_whole_and_matching_file_is_published() {
        let (whole, published) = fetch(Served::Whole);
        assert_eq!(whole.unwrap(), BODY);
        assert!(published);
        for served in [Served::Short, Served::WrongRange, Served::WrongBytes] {
            let (failed, published) = fetch(served);
            assert!(failed.is_err());
            assert!(!published);
        }
    }

    #[test]
    fn the_token_stays_off_requests_to_other_hosts() {
        let authorized = |gate: fn(&str) -> bool| {
            let (endpoint, seen) = hub(Served::Whole);
            let dir = tempfile::TempDir::new().unwrap();
            let api = ApiBuilder::from_cache(Cache::new(dir.path().to_path_buf()))
                .with_endpoint(endpoint.clone())
                .with_token(Some("invented-token".to_string()))
                .with_token_gate(gate)
                .with_progress(false)
                .build()
                .unwrap();
            tokio::runtime::Runtime::new()
                .unwrap()
                .block_on(api.metadata(&format!("{endpoint}/a/b/resolve/main/m.gguf")))
                .unwrap();
            let sent = seen.lock().unwrap().join("");
            sent.contains("authorization:")
        };
        assert!(!authorized(crate::hf_auth::is_hf_url));
        assert!(authorized(|_| true));
    }

    #[test]
    fn the_catalog_digest_is_pinned_with_no_mirror() {
        let (model, quant) = crate::catalog::CATALOG
            .iter()
            .find_map(|d| Some((d, d.default_file()?)))
            .unwrap();
        let crate::managers::model::ModelSource::HuggingFace { repo_id, revision } = &model.source
        else {
            panic!("not HF sourced");
        };
        let transfer = super::FileTransfer {
            label: "test",
            repo_id: crate::catalog::download_repository(repo_id),
            revision,
            filename: &quant.filename,
            mirrors: Vec::new(),
            progress: super::ProgressTarget::own("test"),
        };
        let (sha256, _) = crate::catalog::file_record(repo_id, &quant.filename).unwrap();
        assert_eq!(super::pinned_sha256(&transfer).as_deref(), Some(sha256));
    }
}
