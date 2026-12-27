//! Resumable HTTP transport shared by URL models, catalog mirrors and the
//! cleanup models. It leaves verified bytes in the caller's `.partial` file;
//! renaming or unpacking them is the caller's business.

#![allow(clippy::too_many_arguments)]

use super::{DownloadProgress, ModelManager, ProgressTarget};
use anyhow::{anyhow, Result};
use futures_util::StreamExt;
use hf_hub::api::tokio::CancellationToken;
use log::{info, warn};
use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};
use tauri::Emitter;
use tokio::time::{interval_at, timeout, timeout_at, Instant as TokioInstant, MissedTickBehavior};

const CONNECT_LIMIT: Duration = Duration::from_secs(15);

/// Gap after which an idle transfer re-reports so its rate can decay.
pub(super) const PROGRESS_TICK: Duration = Duration::from_secs(1);

/// Minimum gap between progress events while bytes are arriving.
pub(super) const PROGRESS_THROTTLE: Duration = Duration::from_millis(100);

const RATE_MIN_SPAN: Duration = Duration::from_secs(1);
const RATE_WINDOW: Duration = Duration::from_secs(5);

/// How long a transfer may go without any sign of life before it is treated as
/// wedged (direct downloads error out and keep their partial; hf-hub attempts
/// are cancelled by a watchdog).
pub(super) const DOWNLOAD_STALL_TIMEOUT: Duration = Duration::from_secs(60);

/// Throughput over a sliding window. Bytes that were already on disk when the
/// transfer began are ignored, and the clock starts at the first new byte.
pub(super) struct RateMeter {
    origin: u64,
    trail: VecDeque<(Instant, u64)>,
}

impl RateMeter {
    pub(super) fn new(origin: u64) -> Self {
        Self {
            origin,
            trail: VecDeque::new(),
        }
    }

    /// Record the running byte total at `now`; yields bytes per second once at
    /// least [`RATE_MIN_SPAN`] of flow has been seen.
    pub(super) fn sample(&mut self, total: u64, now: Instant) -> Option<f64> {
        if self.trail.is_empty() && total <= self.origin {
            return None;
        }
        self.trail.push_back((now, total));
        let stale = (1..self.trail.len().saturating_sub(1))
            .take_while(|&i| now.saturating_duration_since(self.trail[i].0) >= RATE_WINDOW)
            .count();
        self.trail.drain(..stale);

        let &(since, base) = self.trail.front()?;
        let span = now.saturating_duration_since(since);
        (span >= RATE_MIN_SPAN).then(|| total.saturating_sub(base) as f64 / span.as_secs_f64())
    }
}

/// First number of a `Content-Range: bytes <from>-<to>/<size>` value.
fn content_range_start(header: &str) -> Option<u64> {
    let span = header.trim().strip_prefix("bytes")?;
    span.trim_start().split('-').next()?.trim().parse().ok()
}

/// How a resumable download ended. Cancelling is an outcome: the partial stays
/// for next time and nothing is reported as an error.
#[derive(Debug)]
pub(crate) enum HttpDownloadOutcome {
    Completed,
    Cancelled,
}

/// What the downloader reports while it works. Kept independent of Tauri so
/// the transport can be exercised against a plain socket.
pub(crate) enum HttpDownloadEvent<'a> {
    VerificationCompleted,
    VerificationStarted,
    Progress(&'a DownloadProgress),
}

type Emit<'a> = &'a (dyn Fn(HttpDownloadEvent<'_>) + Send + Sync);

/// Compare a file against its expected SHA-256 (`None` skips the check). Any
/// failure removes the file so the next attempt starts from nothing.
fn check_digest(path: &Path, expected: Option<&str>, model_id: &str) -> Result<()> {
    let Some(expected) = expected else {
        return Ok(());
    };
    let outcome = match crate::utils::file_sha256(path) {
        Ok(found) if found.eq_ignore_ascii_case(expected) => {
            info!("SHA256 verified for model {model_id}");
            return Ok(());
        }
        Ok(found) => {
            warn!("SHA256 mismatch for model {model_id}: expected {expected}, got {found}");
            anyhow!(
                "Download verification failed for model {model_id}: file is corrupt. Please retry."
            )
        }
        Err(cause) => {
            anyhow!("Failed to verify download for model {model_id}: {cause}. Please retry.")
        }
    };
    let _ = fs::remove_file(path);
    Err(outcome)
}

/// Run [`check_digest`] on a blocking thread, announcing it on either side.
async fn verify_announced(
    model_id: &str,
    path: &Path,
    expected: Option<&str>,
    emit: Emit<'_>,
) -> Result<()> {
    emit(HttpDownloadEvent::VerificationStarted);
    let (path, expected, id) = (
        path.to_path_buf(),
        expected.map(str::to_owned),
        model_id.to_owned(),
    );
    tokio::task::spawn_blocking(move || check_digest(&path, expected.as_deref(), &id))
        .await
        .map_err(|e| anyhow!("SHA256 task panicked: {e}"))??;
    emit(HttpDownloadEvent::VerificationCompleted);
    Ok(())
}

/// Everything one download needs, borrowed from the caller.
struct Job<'a> {
    model_id: &'a str,
    url: &'a str,
    partial: &'a Path,
    size: Option<u64>,
    sha256: Option<&'a str>,
    hf_token: Option<&'a str>,
    cancel: &'a CancellationToken,
    emit: Emit<'a>,
}

/// Where the transfer starts from, judged from what is already on disk.
enum Resume {
    At(u64),
    AlreadyWhole,
}

impl Job<'_> {
    fn inspect_partial(&self) -> Resume {
        let have = self.partial.metadata().map_or(0, |m| m.len());
        match self.size {
            Some(want) if have > want => {
                self.discard_partial();
                Resume::At(0)
            }
            Some(want) if want > 0 && have == want => Resume::AlreadyWhole,
            _ => Resume::At(have),
        }
    }

    fn discard_partial(&self) {
        let _ = fs::remove_file(self.partial);
    }

    async fn confirm(&self) -> Result<HttpDownloadOutcome> {
        verify_announced(self.model_id, self.partial, self.sha256, self.emit).await?;
        // Stopped during the check: the whole file stays for the next try.
        Ok(if self.cancel.is_cancelled() {
            HttpDownloadOutcome::Cancelled
        } else {
            HttpDownloadOutcome::Completed
        })
    }

    /// Issue the GET; `None` means the caller cancelled while it was pending.
    async fn request(&self, offset: u64) -> Result<Option<reqwest::Response>> {
        let client = reqwest::Client::builder()
            .connect_timeout(CONNECT_LIMIT)
            .build()?;
        let mut req = crate::hf_auth::with_hf_auth(client.get(self.url), self.url, self.hf_token);
        if offset > 0 {
            req = req.header("Range", format!("bytes={offset}-"));
        }
        tokio::select! {
            sent = timeout(DOWNLOAD_STALL_TIMEOUT, req.send()) => {
                let reply = sent.map_err(|_| {
                    anyhow!(
                        "no response within {}s from {}",
                        DOWNLOAD_STALL_TIMEOUT.as_secs(),
                        self.url
                    )
                })??;
                Ok(Some(reply))
            }
            _ = self.cancel.cancelled() => Ok(None),
        }
    }
}

/// What to do with a response once its status and headers are known.
enum Verdict {
    /// Stream the body, appending after this many bytes.
    Stream(u64),
    /// The server says we already hold everything; verify what is on disk.
    PartialIsWhole,
}

fn judge(job: &Job<'_>, reply: &reqwest::Response, mut offset: u64) -> Result<Verdict> {
    use reqwest::StatusCode as Code;
    let status = reply.status();

    if offset > 0 && status == Code::RANGE_NOT_SATISFIABLE {
        // Only a hash can vouch for a partial the server calls complete; with a
        // catalog size the server's object is simply smaller than promised.
        if job.size.is_some() || job.sha256.is_none() {
            job.discard_partial();
            return Err(anyhow!(
                "server object ends before the expected size (HTTP 416)"
            ));
        }
        return Ok(Verdict::PartialIsWhole);
    }
    if offset > 0 && status == Code::OK {
        // The Range header was ignored: this is the whole file, not its tail.
        job.discard_partial();
        offset = 0;
    }
    if !status.is_success() {
        return Err(anyhow!("server returned HTTP {status}"));
    }
    if offset > 0 && status == Code::PARTIAL_CONTENT {
        let begins = reply
            .headers()
            .get(reqwest::header::CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(content_range_start);
        if begins != Some(offset) {
            job.discard_partial();
            return Err(anyhow!(
                "server returned Content-Range starting at {begins:?}, expected {offset}"
            ));
        }
    }
    if let (Some(want), Some(len)) = (job.size, reply.content_length()) {
        if offset + len != want {
            return Err(anyhow!(
                "server advertises {} bytes, expected {}",
                offset + len,
                want
            ));
        }
    }
    Ok(Verdict::Stream(offset))
}

/// Progress bookkeeping while the body streams in.
struct Pump<'a> {
    job: &'a Job<'a>,
    total: u64,
    done: u64,
    meter: RateMeter,
    last_report: Instant,
}

impl Pump<'_> {
    fn report(&mut self, now: Instant, measure: bool) {
        let rate = measure.then(|| self.meter.sample(self.done, now)).flatten();
        (self.job.emit)(HttpDownloadEvent::Progress(&DownloadProgress::new(
            self.job.model_id,
            self.done,
            self.total,
            rate,
        )));
        self.last_report = now;
    }
}

async fn run(job: &Job<'_>) -> Result<HttpDownloadOutcome> {
    let mut offset = match job.inspect_partial() {
        Resume::AlreadyWhole => {
            info!(
                "Partial download of {} is already full-size; verifying",
                job.model_id
            );
            return job.confirm().await;
        }
        Resume::At(n) => n,
    };
    if offset > 0 {
        info!("Resuming download of {} from byte {}", job.model_id, offset);
    } else {
        info!(
            "Starting fresh download of {} from {}",
            job.model_id, job.url
        );
    }

    let Some(reply) = job.request(offset).await? else {
        return Ok(HttpDownloadOutcome::Cancelled);
    };
    offset = match judge(job, &reply, offset)? {
        Verdict::PartialIsWhole => return job.confirm().await,
        Verdict::Stream(n) => n,
    };

    let known_total = job
        .size
        .or_else(|| reply.content_length().map(|len| offset + len));
    let mut sink = if offset > 0 {
        OpenOptions::new().append(true).open(job.partial)?
    } else {
        File::create(job.partial)?
    };

    let mut pump = Pump {
        job,
        total: known_total.unwrap_or(0),
        done: offset,
        meter: RateMeter::new(offset),
        last_report: Instant::now(),
    };
    pump.report(Instant::now(), false);

    let mut ticker = interval_at(TokioInstant::now() + PROGRESS_TICK, PROGRESS_TICK);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut deadline = TokioInstant::now() + DOWNLOAD_STALL_TIMEOUT;
    let mut body = reply.bytes_stream();

    loop {
        let piece = tokio::select! {
            next = timeout_at(deadline, body.next()) => match next {
                Err(_) => {
                    return Err(anyhow!(
                        "transfer stalled: no data for {}s",
                        DOWNLOAD_STALL_TIMEOUT.as_secs()
                    ))
                }
                Ok(None) => break,
                Ok(Some(piece)) => piece?,
            },
            _ = job.cancel.cancelled() => return Ok(HttpDownloadOutcome::Cancelled),
            _ = ticker.tick() => {
                if pump.last_report.elapsed() >= PROGRESS_TICK {
                    pump.report(Instant::now(), true);
                }
                continue;
            }
        };
        deadline = TokioInstant::now() + DOWNLOAD_STALL_TIMEOUT;

        let after = pump.done + piece.len() as u64;
        if let Some(cap) = known_total.filter(|&cap| after > cap) {
            drop(sink);
            job.discard_partial();
            return Err(anyhow!("server sent more than the expected {cap} bytes"));
        }
        sink.write_all(&piece)?;
        pump.done = after;
        if pump.last_report.elapsed() >= PROGRESS_THROTTLE {
            pump.report(Instant::now(), true);
        }
    }

    sink.flush()?;
    drop(sink);
    pump.report(Instant::now(), true);

    if let Some(want) = known_total {
        let got = job.partial.metadata()?.len();
        if got != want {
            job.discard_partial();
            return Err(anyhow!(
                "download incomplete: expected {want} bytes, got {got}"
            ));
        }
    }
    job.confirm().await
}

impl ModelManager {
    /// [`Self::download_http_resumable_with_events`] bound to the app's event
    /// bus: progress goes out as `model-download-progress`, verification as
    /// `model-verification-started` / `model-verification-completed`.
    pub(super) async fn download_http_resumable(
        &self,
        bar: &ProgressTarget,
        url: &str,
        dest: &Path,
        size: Option<u64>,
        sha: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<HttpDownloadOutcome> {
        let token = crate::hf_auth::saved_token(&self.app_handle);
        let app = self.app_handle.clone();
        let id = bar.model_id.clone();
        let relay = move |event: HttpDownloadEvent<'_>| {
            let _ = match event {
                HttpDownloadEvent::Progress(p) => app.emit(
                    "model-download-progress",
                    bar.progress(p.downloaded, p.total, p.bytes_per_sec),
                ),
                HttpDownloadEvent::VerificationStarted => {
                    app.emit("model-verification-started", &id)
                }
                HttpDownloadEvent::VerificationCompleted => {
                    app.emit("model-verification-completed", &id)
                }
            };
        };
        Self::download_http_resumable_with_events(
            &bar.model_id,
            url,
            dest,
            size,
            sha,
            cancel,
            token.as_deref(),
            &relay,
        )
        .await
    }

    /// Fetch `url` into `partial_path`, continuing whatever is already there.
    ///
    /// Success means the bytes in `partial_path` match `expected_size` (or the
    /// advertised length) and `expected_sha256`; any evidence of a misbehaving
    /// server (wrong range, too many bytes, bad hash) deletes the partial.
    /// Cancellation, stalls and network errors keep it for the next try.
    pub(crate) async fn download_http_resumable_with_events(
        id: &str,
        url: &str,
        dest: &Path,
        size: Option<u64>,
        sha: Option<&str>,
        cancel: &CancellationToken,
        token: Option<&str>,
        sink: &(dyn Fn(HttpDownloadEvent<'_>) + Send + Sync),
    ) -> Result<HttpDownloadOutcome> {
        run(&Job {
            model_id: id,
            url,
            partial: dest,
            size,
            sha256: sha,
            hf_token: token,
            cancel,
            emit: sink,
        })
        .await
    }
}

#[cfg(test)]
mod behaviour_tests;
