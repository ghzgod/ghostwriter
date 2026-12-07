//! Fetching model files: Hugging Face first (retrying, then mirrors), plus the
//! language detector that some models need for Auto.

use super::download::{HttpDownloadOutcome, DOWNLOAD_STALL_TIMEOUT, PROGRESS_TICK};
use super::progress::{HubReporter, ProgressTarget};
use super::{ModelInfo, ModelManager, LANGUAGE_DETECTOR_ID};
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
            self.sync_with_disk();
            let _ = self.app_handle.emit("model-download-complete", id);
            return Ok(());
        }

        let (token, claim) = self.begin_transfer(id);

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
        let token = CancellationToken::new();
        self.tokens
            .lock()
            .unwrap()
            .insert(LANGUAGE_DETECTOR_ID.to_owned(), token.clone());
        let outcome = self
            .fetch_language_detector(ProgressTarget::own(LANGUAGE_DETECTOR_ID), &token)
            .await;
        self.tokens.lock().unwrap().remove(LANGUAGE_DETECTOR_ID);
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
        let api = ApiBuilder::from_env()
            .with_token(crate::hf_auth::saved_token(&self.app_handle))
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
        if finished.exists() {
            return Ok(true);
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
}
