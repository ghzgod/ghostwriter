//! Whether the user's own Proofreading server is answering.
//!
//! A server that fails or runs out of time is marked down, and while it is down
//! dictations go straight to the built-in model instead of waiting on it again.
//! A check every minute marks it up as soon as it answers, so a dead server
//! costs one slow dictation, not one per dictation. A server that keeps no list
//! of its models can't be asked for one, so it is asked to proofread a word.

use super::CleanupManager;
use crate::settings::{get_settings, AppSettings, CleanupRunsOn};
use log::info;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Manager};

/// How often the server is checked while it is the one Proofreading runs on.
const CHECK_EVERY: Duration = Duration::from_secs(60);
/// How long a check waits for the model list.
const CHECK_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a check waits for the word, which can load the model first.
const WORD_TIMEOUT: Duration = Duration::from_secs(30);

/// The address of the server last found not answering, if any.
static DOWN: Mutex<Option<String>> = Mutex::new(None);

/// Held by a test that marks a server, since there is one [`DOWN`].
#[cfg(test)]
pub(crate) static ONE_TEST: Mutex<()> = Mutex::new(());

fn key(url: &str) -> String {
    url.trim().trim_end_matches('/').to_ascii_lowercase()
}

/// Whether `url` was last found not answering.
pub(crate) fn is_down(url: &str) -> bool {
    DOWN.lock()
        .is_ok_and(|down| down.as_deref() == Some(key(url).as_str()))
}

/// Records whether `url` answered. Returns whether that changed anything.
pub(crate) fn record(url: &str, answered: bool) -> bool {
    let Ok(mut down) = DOWN.lock() else {
        return false;
    };
    let url = key(url);
    let was_down = down.as_deref() == Some(url.as_str());
    if answered == was_down {
        *down = (!answered).then_some(url);
        info!(
            "Proofreading server {}",
            if answered {
                "is answering again"
            } else {
                "is not answering; proofreading on the built-in model"
            }
        );
        return true;
    }
    false
}

/// Whether Proofreading is set to run on the user's own server.
fn runs_on_own_server(settings: &AppSettings) -> bool {
    settings.post_process_enabled
        && settings.cleanup_runs_on == CleanupRunsOn::OwnServer
        && !settings.cleanup_server_url.trim().is_empty()
}

/// Whether the server answers now.
async fn answers(settings: &AppSettings) -> bool {
    let url = settings.cleanup_server_url.trim();
    let key = settings.cleanup_server_api_key.as_str();
    let list = tokio::time::timeout(CHECK_TIMEOUT, crate::llm_client::lists_models(url, key)).await;
    match list {
        Ok(Ok(true)) => true,
        // It is running, but not known to proofread again after a failure.
        Ok(Ok(false)) if is_down(url) => {
            tokio::time::timeout(WORD_TIMEOUT, super::own_server_proofreads(settings))
                .await
                .unwrap_or(false)
        }
        Ok(Ok(false)) => true,
        _ => false,
    }
}

/// Checks the server every [`CHECK_EVERY`] while Proofreading runs on it, and
/// starts or stops the built-in engine when the answer changes.
pub(crate) fn start_checks(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(CHECK_EVERY).await;
            let settings = get_settings(&app);
            if !runs_on_own_server(&settings) {
                continue;
            }
            let answered = answers(&settings).await;
            if record(&settings.cleanup_server_url, answered) {
                if let Some(manager) = app.try_state::<Arc<CleanupManager>>() {
                    manager.reconcile();
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    // One test, because the state is process-wide.
    #[test]
    fn a_server_is_down_from_a_failure_until_it_answers() {
        let _alone = ONE_TEST.lock();
        let url = "http://proofreader.test:8080/v1/";
        assert!(!is_down(url));
        assert!(record(url, false));
        assert!(is_down("HTTP://proofreader.test:8080/v1"));
        assert!(!is_down("http://other.test/v1"));
        // No change, nothing to do.
        assert!(!record(url, false));
        assert!(record(url, true));
        assert!(!is_down(url));
    }

    /// Answers every request with 404, or `reply` to a chat request when it is
    /// given. What it was asked is added to `asked`.
    async fn server_without_a_list(
        reply: Option<&'static str>,
        asked: Arc<Mutex<String>>,
    ) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut request = [0_u8; 8192];
                let mut len = stream.read(&mut request).await.unwrap_or(0);
                // The body can come in a second piece.
                if request[..len].starts_with(b"POST") && request[..len].ends_with(b"\r\n\r\n") {
                    len += stream.read(&mut request[len..]).await.unwrap_or(0);
                }
                asked
                    .lock()
                    .unwrap()
                    .push_str(&String::from_utf8_lossy(&request[..len]));
                let (status, body) = match reply {
                    Some(reply) if request[..len].starts_with(b"POST") => ("200 OK", reply),
                    _ => ("404 Not Found", ""),
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(format!("{head}{body}").as_bytes()).await;
            }
        });
        format!("http://{address}")
    }

    #[test]
    fn a_server_without_a_model_list_is_judged_by_its_proofreading() {
        let _alone = ONE_TEST.lock();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let mut settings = crate::settings::get_default_settings();
            settings.cleanup_server_model = "proofreader".into();
            settings.custom_words = vec!["Quillonix".into()];
            let asked = Arc::new(Mutex::new(String::new()));
            for (reply, back) in [
                (
                    Some(r#"{"choices":[{"message":{"role":"assistant","content":"Hello."}}]}"#),
                    true,
                ),
                (
                    Some(r#"{"choices":[{"message":{"role":"assistant","content":" \n"}}]}"#),
                    false,
                ),
                (None, false),
            ] {
                settings.cleanup_server_url = server_without_a_list(reply, asked.clone()).await;
                let url = settings.cleanup_server_url.clone();
                assert!(answers(&settings).await, "no failure is known");
                record(&url, false);
                assert_eq!(answers(&settings).await, back);
                record(&url, true);
            }
            let asked = asked.lock().unwrap();
            assert!(asked.contains("Hello."), "{asked}");
            assert!(!asked.contains("Quillonix"), "{asked}");
        });
    }
}
