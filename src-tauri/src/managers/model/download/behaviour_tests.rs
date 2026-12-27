//! Transport behaviour pinned against scripted sockets on localhost. Nothing
//! here touches the network or an `AppHandle`.

use super::*;
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::Mutex;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

mod seam {
    use super::super::*;
    pub fn check_hash(path: &Path, want: Option<&str>, id: &str) -> Result<()> {
        check_digest(path, want, id)
    }
    pub fn hash_of(path: &Path) -> Result<String> {
        Ok(crate::utils::file_sha256(path)?)
    }
    pub fn range_start(header: &str) -> Option<u64> {
        content_range_start(header)
    }
    pub struct Meter(RateMeter);
    impl Meter {
        pub fn new(start: u64) -> Self {
            Meter(RateMeter::new(start))
        }
        pub fn sample(&mut self, bytes: u64, at: Instant) -> Option<f64> {
            self.0.sample(bytes, at)
        }
    }
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[derive(Debug, PartialEq)]
enum Seen {
    Bar {
        done: u64,
        total: u64,
        pct: String,
        rate: bool,
    },
    Verifying,
    Verified,
}

type Log = Mutex<Vec<Seen>>;

fn record(log: &Log, ev: HttpDownloadEvent<'_>) {
    let item = match ev {
        HttpDownloadEvent::Progress(p) => {
            assert_eq!(p.model_id, "pin/model");
            Seen::Bar {
                done: p.downloaded,
                total: p.total,
                pct: format!("{:.1}", p.percentage),
                rate: p.bytes_per_sec.is_some(),
            }
        }
        HttpDownloadEvent::VerificationStarted => Seen::Verifying,
        HttpDownloadEvent::VerificationCompleted => Seen::Verified,
    };
    log.lock().unwrap().push(item);
}

async fn go(
    url: &str,
    partial: &Path,
    size: Option<u64>,
    hash: Option<&str>,
    token: &CancellationToken,
    log: &Log,
) -> Result<HttpDownloadOutcome> {
    ModelManager::download_http_resumable_with_events(
        "pin/model",
        url,
        partial,
        size,
        hash,
        token,
        None,
        &|ev| record(log, ev),
    )
    .await
}

fn reply(status: &str, headers: &[&str], body: &[u8]) -> Vec<u8> {
    let mut out = format!("HTTP/1.1 {status}\r\nConnection: close\r\n").into_bytes();
    for h in headers {
        out.extend(h.as_bytes());
        out.extend(b"\r\n");
    }
    out.extend(b"\r\n");
    out.extend(body);
    out
}

async fn request_head(sock: &mut tokio::net::TcpStream) -> String {
    let mut seen = Vec::new();
    let mut one = [0u8; 1];
    while !seen.ends_with(b"\r\n\r\n") && sock.read_exact(&mut one).await.is_ok() {
        seen.push(one[0]);
    }
    String::from_utf8_lossy(&seen).to_lowercase()
}

/// Answers one request with `payload`; the join handle yields the request head.
async fn one_shot(payload: Vec<u8>) -> (String, tokio::task::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/blob", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let head = request_head(&mut sock).await;
        let _ = sock.write_all(&payload).await;
        let _ = sock.shutdown().await;
        head
    });
    (url, task)
}

fn tools() -> (TempDir, PathBuf, CancellationToken, Log) {
    let dir = TempDir::new().unwrap();
    let partial = dir.path().join("x.partial");
    (
        dir,
        partial,
        CancellationToken::new(),
        Mutex::new(Vec::new()),
    )
}

#[test]
fn hash_check_matrix() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("f");
    std::fs::write(&file, b"hello world").unwrap();
    assert!(seam::check_hash(&file, None, "m").is_ok());
    assert!(file.exists());
    let good = seam::hash_of(&file).unwrap();
    assert_eq!(good, digest(b"hello world"));
    assert!(seam::check_hash(&file, Some(&good), "m").is_ok());
    assert!(file.exists());
    let err = seam::check_hash(&file, Some(&"0".repeat(64)), "m")
        .unwrap_err()
        .to_string();
    assert_eq!(
        err,
        "Download verification failed for model m: file is corrupt. Please retry."
    );
    assert!(!file.exists());
    let err = seam::check_hash(&file, Some("abc"), "gone")
        .unwrap_err()
        .to_string();
    assert!(
        err.starts_with("Failed to verify download for model gone: "),
        "{err}"
    );
    assert!(err.ends_with(". Please retry."), "{err}");
    // Larger than one read buffer.
    let big = vec![7u8; 200_000];
    std::fs::write(&file, &big).unwrap();
    assert_eq!(seam::hash_of(&file).unwrap(), digest(&big));
}

#[test]
fn hash_check_ignores_case_of_expected_digest() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("f");
    std::fs::write(&file, b"hello world").unwrap();
    let upper = digest(b"hello world").to_uppercase();
    assert!(seam::check_hash(&file, Some(&upper), "m").is_ok());
    assert!(file.exists());
}

#[test]
fn content_range_parsing() {
    for (header, want) in [
        ("bytes 5-9/10", Some(5)),
        (" bytes   0-99/100 ", Some(0)),
        ("bytes 123456-/999999", Some(123456)),
        ("bytes */10", None),
        ("items 1-2/3", None),
        ("bytes x-2/3", None),
        ("", None),
    ] {
        assert_eq!(seam::range_start(header), want, "{header:?}");
    }
}

#[test]
fn rate_meter_windowing() {
    let t0 = Instant::now();
    let at = |ms: u64| t0 + Duration::from_millis(ms);
    let mut meter = seam::Meter::new(1000);
    assert_eq!(
        meter.sample(1000, at(0)),
        None,
        "resumed bytes alone are not transfer"
    );
    assert_eq!(meter.sample(1500, at(100)), None);
    assert_eq!(
        meter.sample(1700, at(600)),
        None,
        "under one second of span"
    );
    let rate = meter.sample(3100, at(1100)).unwrap();
    assert!((rate - 1600.0).abs() < 1e-6, "{rate}");
    // Far later the window has slid: the rate reflects only the recent bytes.
    meter.sample(3200, at(6000));
    let slid = meter.sample(3400, at(7000)).unwrap();
    assert!(slid < 500.0, "{slid}");
}

#[tokio::test]
async fn a_fresh_fetch_reports_progress_then_verification() {
    let body = vec![b'q'; 4096];
    let (url, head) = one_shot(reply(
        "200 OK",
        &[&format!("Content-Length: {}", body.len())],
        &body,
    ))
    .await;
    let (_dir, partial, token, log) = tools();
    let out = go(
        &url,
        &partial,
        Some(4096),
        Some(&digest(&body)),
        &token,
        &log,
    )
    .await
    .unwrap();
    assert!(matches!(out, HttpDownloadOutcome::Completed));
    assert_eq!(std::fs::read(&partial).unwrap(), body);
    assert!(!head.await.unwrap().contains("range:"));
    let seen = log.lock().unwrap();
    assert_eq!(
        seen.first(),
        Some(&Seen::Bar {
            done: 0,
            total: 4096,
            pct: "0.0".into(),
            rate: false
        })
    );
    let tail: Vec<&Seen> = seen.iter().rev().take(3).collect();
    assert_eq!(tail[0], &Seen::Verified);
    assert_eq!(tail[1], &Seen::Verifying);
    assert!(matches!(tail[2], Seen::Bar { done: 4096, total: 4096, pct, .. } if pct == "100.0"));
}

#[tokio::test]
async fn an_unknown_size_reports_zero_total_until_the_length_arrives() {
    let body = b"abcdefghij";
    let (url, _head) = one_shot(reply("200 OK", &["Content-Length: 10"], body)).await;
    let (_dir, partial, token, log) = tools();
    go(&url, &partial, None, None, &token, &log).await.unwrap();
    let seen = log.lock().unwrap();
    assert_eq!(
        seen.first(),
        Some(&Seen::Bar {
            done: 0,
            total: 10,
            pct: "0.0".into(),
            rate: false
        })
    );
    assert_eq!(seen.last(), Some(&Seen::Verified));
}

#[tokio::test]
async fn a_resumed_fetch_starts_its_bar_at_the_offset() {
    let full = b"helloworld";
    let (url, head) = one_shot(reply(
        "206 Partial Content",
        &["Content-Range: bytes 5-9/10", "Content-Length: 5"],
        &full[5..],
    ))
    .await;
    let (_dir, partial, token, log) = tools();
    std::fs::write(&partial, &full[..5]).unwrap();
    go(&url, &partial, Some(10), Some(&digest(full)), &token, &log)
        .await
        .unwrap();
    assert_eq!(std::fs::read(&partial).unwrap(), full);
    assert!(head.await.unwrap().contains("range: bytes=5-"));
    assert_eq!(
        log.lock().unwrap().first(),
        Some(&Seen::Bar {
            done: 5,
            total: 10,
            pct: "50.0".into(),
            rate: false
        })
    );
}

#[tokio::test]
async fn failure_paths_report_and_clean_up() {
    struct Case {
        name: &'static str,
        status: &'static str,
        headers: Vec<String>,
        body: &'static [u8],
        existing: &'static [u8],
        size: Option<u64>,
        hash: Option<String>,
        message: &'static str,
        keeps_partial: bool,
    }
    let cases = vec![
        Case {
            name: "wrong range start",
            status: "206 Partial Content",
            headers: vec![
                "Content-Range: bytes 0-9/10".into(),
                "Content-Length: 10".into(),
            ],
            body: b"helloworld",
            existing: b"hello",
            size: Some(10),
            hash: Some(digest(b"helloworld")),
            message: "server returned Content-Range starting at Some(0), expected 5",
            keeps_partial: false,
        },
        Case {
            name: "missing range header",
            status: "206 Partial Content",
            headers: vec!["Content-Length: 5".into()],
            body: b"world",
            existing: b"hello",
            size: Some(10),
            hash: None,
            message: "server returned Content-Range starting at None, expected 5",
            keeps_partial: false,
        },
        Case {
            name: "416 with size",
            status: "416 Range Not Satisfiable",
            headers: vec![],
            body: b"",
            existing: b"12345",
            size: Some(10),
            hash: Some(digest(b"1234567890")),
            message: "server object ends before the expected size (HTTP 416)",
            keeps_partial: false,
        },
        Case {
            name: "416 no signals",
            status: "416 Range Not Satisfiable",
            headers: vec![],
            body: b"",
            existing: b"whatever",
            size: None,
            hash: None,
            message: "server object ends before the expected size (HTTP 416)",
            keeps_partial: false,
        },
        Case {
            name: "416 bad hash",
            status: "416 Range Not Satisfiable",
            headers: vec![],
            body: b"",
            existing: b"corrupt",
            size: None,
            hash: Some(digest(b"real")),
            message:
                "Download verification failed for model pin/model: file is corrupt. Please retry.",
            keeps_partial: false,
        },
        Case {
            name: "length conflict",
            status: "200 OK",
            headers: vec!["Content-Length: 10".into()],
            body: b"0123456789",
            existing: b"",
            size: Some(5),
            hash: None,
            message: "server advertises 10 bytes, expected 5",
            keeps_partial: false,
        },
        Case {
            name: "overrun",
            status: "200 OK",
            headers: vec!["Transfer-Encoding: chunked".into()],
            body: b"3\r\nabc\r\n5\r\ndefgh\r\n0\r\n\r\n",
            existing: b"",
            size: Some(5),
            hash: None,
            message: "server sent more than the expected 5 bytes",
            keeps_partial: false,
        },
        Case {
            name: "wrong hash",
            status: "200 OK",
            headers: vec!["Content-Length: 5".into()],
            body: b"abcde",
            existing: b"",
            size: Some(5),
            hash: Some(digest(b"zzzzz")),
            message:
                "Download verification failed for model pin/model: file is corrupt. Please retry.",
            keeps_partial: false,
        },
        Case {
            name: "server error",
            status: "503 Service Unavailable",
            headers: vec![],
            body: b"",
            existing: b"",
            size: Some(5),
            hash: None,
            message: "server returned HTTP 503 Service Unavailable",
            keeps_partial: false,
        },
        Case {
            name: "error keeps resumable bytes",
            status: "500 Internal Server Error",
            headers: vec![],
            body: b"",
            existing: b"abc",
            size: Some(9),
            hash: None,
            message: "server returned HTTP 500 Internal Server Error",
            keeps_partial: true,
        },
        Case {
            name: "short body",
            status: "200 OK",
            headers: vec!["Content-Length: 5".into()],
            body: b"ab",
            existing: b"",
            size: None,
            hash: None,
            message: "",
            keeps_partial: true,
        },
    ];
    for c in cases {
        let headers: Vec<&str> = c.headers.iter().map(String::as_str).collect();
        let (url, _head) = one_shot(reply(c.status, &headers, c.body)).await;
        let (_dir, partial, token, log) = tools();
        if !c.existing.is_empty() {
            std::fs::write(&partial, c.existing).unwrap();
        }
        let res = go(&url, &partial, c.size, c.hash.as_deref(), &token, &log).await;
        let err = res.expect_err(c.name).to_string();
        assert!(err.contains(c.message), "{}: {err}", c.name);
        assert_eq!(partial.exists(), c.keeps_partial, "{} partial kept", c.name);
    }
}

#[tokio::test]
async fn a_200_to_a_range_request_restarts_from_zero() {
    let body = b"helloworld!";
    let (url, _head) = one_shot(reply(
        "200 OK",
        &[&format!("Content-Length: {}", body.len())],
        body,
    ))
    .await;
    let (_dir, partial, token, log) = tools();
    std::fs::write(&partial, b"XXXXX").unwrap();
    go(&url, &partial, Some(11), Some(&digest(body)), &token, &log)
        .await
        .unwrap();
    assert_eq!(std::fs::read(&partial).unwrap(), body);
}

#[tokio::test]
async fn a_416_with_only_a_hash_blesses_a_verified_partial() {
    let body = b"the whole file";
    let (url, _head) = one_shot(reply("416 Range Not Satisfiable", &[], b"")).await;
    let (_dir, partial, token, log) = tools();
    std::fs::write(&partial, body).unwrap();
    let out = go(&url, &partial, None, Some(&digest(body)), &token, &log)
        .await
        .unwrap();
    assert!(matches!(out, HttpDownloadOutcome::Completed));
    assert_eq!(
        log.lock().unwrap().as_slice(),
        [Seen::Verifying, Seen::Verified]
    );
}

#[tokio::test]
async fn partials_at_or_beyond_the_expected_size_never_touch_the_network() {
    let body = b"complete content";
    let (_dir, partial, token, log) = tools();
    std::fs::write(&partial, body).unwrap();
    let out = go(
        "http://127.0.0.1:9/dead",
        &partial,
        Some(16),
        Some(&digest(body)),
        &token,
        &log,
    )
    .await
    .unwrap();
    assert!(matches!(out, HttpDownloadOutcome::Completed));
    assert_eq!(
        log.lock().unwrap().as_slice(),
        [Seen::Verifying, Seen::Verified]
    );

    let (url, head) = one_shot(reply("200 OK", &["Content-Length: 5"], b"12345")).await;
    std::fs::write(&partial, b"garbage-beyond-expected").unwrap();
    let out = go(
        &url,
        &partial,
        Some(5),
        Some(&digest(b"12345")),
        &token,
        &log,
    )
    .await
    .unwrap();
    assert!(matches!(out, HttpDownloadOutcome::Completed));
    assert_eq!(std::fs::read(&partial).unwrap(), b"12345");
    assert!(!head.await.unwrap().contains("range:"));
}

#[tokio::test]
async fn stopped_during_the_check_the_file_is_kept_but_not_used() {
    let (_dir, partial, token, log) = tools();
    std::fs::write(&partial, b"whole").unwrap();
    let hash = digest(b"whole");
    let stop = |ev: HttpDownloadEvent<'_>| {
        if matches!(ev, HttpDownloadEvent::VerificationStarted) {
            token.cancel();
        }
    };
    let out = ModelManager::download_http_resumable_with_events(
        "pin/model",
        "http://127.0.0.1:1/x",
        &partial,
        Some(5),
        Some(&hash),
        &token,
        None,
        &stop,
    )
    .await
    .unwrap();
    assert!(matches!(out, HttpDownloadOutcome::Cancelled));

    // The next try only checks it.
    let again = CancellationToken::new();
    let out = go(
        "http://127.0.0.1:1/x",
        &partial,
        Some(5),
        Some(&hash),
        &again,
        &log,
    )
    .await
    .unwrap();
    assert!(matches!(out, HttpDownloadOutcome::Completed));
}

#[tokio::test]
async fn a_zero_size_catalog_entry_with_an_empty_partial_still_fetches() {
    let (url, _head) = one_shot(reply("200 OK", &["Content-Length: 0"], b"")).await;
    let (_dir, partial, token, log) = tools();
    std::fs::write(&partial, b"").unwrap();
    let out = go(&url, &partial, Some(0), None, &token, &log)
        .await
        .unwrap();
    assert!(matches!(out, HttpDownloadOutcome::Completed));
    assert_eq!(std::fs::metadata(&partial).unwrap().len(), 0);
}

#[tokio::test]
async fn cancelling_before_headers_returns_promptly_and_mid_body_keeps_bytes() {
    let silent = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let silent_url = format!("http://{}/x", silent.local_addr().unwrap());
    tokio::spawn(async move {
        let (mut s, _) = silent.accept().await.unwrap();
        request_head(&mut s).await;
        tokio::time::sleep(Duration::from_secs(300)).await;
    });
    let (_dir, partial, token, log) = tools();
    let trigger = token.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        trigger.cancel();
    });
    let started = Instant::now();
    let out = go(&silent_url, &partial, Some(10), None, &token, &log)
        .await
        .unwrap();
    assert!(matches!(out, HttpDownloadOutcome::Cancelled));
    assert!(started.elapsed() < Duration::from_secs(20));
    assert!(!partial.exists());

    let drip = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let drip_url = format!("http://{}/y", drip.local_addr().unwrap());
    tokio::spawn(async move {
        let (mut s, _) = drip.accept().await.unwrap();
        request_head(&mut s).await;
        let _ = s
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nabc")
            .await;
        tokio::time::sleep(Duration::from_secs(300)).await;
    });
    let token = CancellationToken::new();
    let trigger = token.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        trigger.cancel();
    });
    let out = go(&drip_url, &partial, Some(100), None, &token, &log)
        .await
        .unwrap();
    assert!(matches!(out, HttpDownloadOutcome::Cancelled));
    assert_eq!(std::fs::read(&partial).unwrap(), b"abc");
}
