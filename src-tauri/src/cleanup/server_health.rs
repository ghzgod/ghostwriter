//! Whether the user's own Proofreading server is answering.
//!
//! A server that fails or runs out of time is marked down, and while it is down
//! dictations go straight to the built-in model instead of waiting on it again.
//! A check every minute marks it up as soon as it answers, so a dead server
//! costs one slow dictation, not one per dictation.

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

/// The address of the server last found not answering, if any.
static DOWN: Mutex<Option<String>> = Mutex::new(None);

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

/// Marks the server down unless [`Self::answered`] is called first, so a
/// request the time limit gives up on counts as no answer.
pub(crate) struct Attempt<'a> {
    url: &'a str,
    answered: bool,
}

impl<'a> Attempt<'a> {
    pub(crate) fn new(url: &'a str) -> Self {
        Self {
            url,
            answered: false,
        }
    }

    pub(crate) fn answered(mut self) {
        self.answered = true;
    }
}

impl Drop for Attempt<'_> {
    fn drop(&mut self) {
        if !self.answered {
            record(self.url, false);
        }
    }
}

/// Whether Proofreading is set to run on the user's own server.
fn runs_on_own_server(settings: &AppSettings) -> bool {
    settings.post_process_enabled
        && settings.cleanup_runs_on == CleanupRunsOn::OwnServer
        && !settings.cleanup_server_url.trim().is_empty()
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
            let url = settings.cleanup_server_url.trim();
            let answered = tokio::time::timeout(
                CHECK_TIMEOUT,
                crate::llm_client::fetch_models(url, settings.cleanup_server_api_key.as_str()),
            )
            .await
            .is_ok_and(|reply| reply.is_ok());
            if record(url, answered) {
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
        let url = "http://proofreader.test:8080/v1/";
        assert!(!is_down(url));
        assert!(record(url, false));
        assert!(is_down("HTTP://proofreader.test:8080/v1"));
        assert!(!is_down("http://other.test/v1"));
        // No change, nothing to do.
        assert!(!record(url, false));
        assert!(record(url, true));
        assert!(!is_down(url));

        // A request dropped before it answered counts as down.
        drop(Attempt::new(url));
        assert!(is_down(url));
        Attempt::new(url).answered();
        assert!(is_down(url), "answering a request alone doesn't mark it up");
        record(url, true);
        assert!(!is_down(url));
    }
}
