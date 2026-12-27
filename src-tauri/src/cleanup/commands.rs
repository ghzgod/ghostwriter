//! Tauri commands for AI cleanup.

use super::{run_cleanup, CleanupManager, CleanupModelInfo};
use crate::settings::{
    clamp_cleanup_time_limit, get_settings, update_settings, CleanupFallback, CleanupPower,
    CleanupRunsOn, ServerApiKey,
};
use serde::{Deserialize, Serialize};
use specta::Type;
use std::sync::Arc;
use std::time::Instant;
use tauri::{AppHandle, State};

#[tauri::command]
#[specta::specta]
pub fn get_cleanup_models(manager: State<'_, Arc<CleanupManager>>) -> Vec<CleanupModelInfo> {
    manager.get_models()
}

#[tauri::command]
#[specta::specta]
pub async fn download_cleanup_model(
    manager: State<'_, Arc<CleanupManager>>,
    model_id: String,
) -> Result<(), String> {
    let manager = Arc::clone(manager.inner());
    manager.download_model(&model_id).await
}

#[tauri::command]
#[specta::specta]
pub fn cancel_cleanup_download(manager: State<'_, Arc<CleanupManager>>, model_id: String) {
    manager.cancel_download(&model_id);
}

#[tauri::command]
#[specta::specta]
pub fn delete_cleanup_model(
    manager: State<'_, Arc<CleanupManager>>,
    model_id: String,
) -> Result<(), String> {
    manager.delete_model(&model_id)
}

#[tauri::command]
#[specta::specta]
pub fn set_cleanup_model(
    manager: State<'_, Arc<CleanupManager>>,
    model_id: String,
) -> Result<(), String> {
    manager.set_model(&model_id)
}

/// Why a cleanup test failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum TestFailureKind {
    /// The built-in engine or model is not downloaded.
    NoModel,
    /// The built-in model is still downloading.
    Downloading,
    /// The built-in engine did not start, or the request to it failed.
    EngineFailed,
    /// The model answered with no text.
    NoText,
    /// The time limit ran out.
    TimedOut,
    /// The own server or provider returned an error.
    RequestFailed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct TestFailure {
    pub kind: TestFailureKind,
    /// The raw error, for the kinds that carry one.
    pub message: String,
    /// Percent downloaded, for `downloading`.
    pub percent: Option<u32>,
}

/// The outcome of one test run. `output` is the cleaned sample when `ok`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct TestCleanupResult {
    pub ok: bool,
    pub output: String,
    pub failure: Option<TestFailure>,
    pub ms: u64,
}

impl TestCleanupResult {
    fn passed(output: String, ms: u64) -> Self {
        Self {
            ok: true,
            output,
            failure: None,
            ms,
        }
    }

    fn failed(kind: TestFailureKind, message: String, percent: Option<u32>, ms: u64) -> Self {
        Self {
            ok: false,
            output: String::new(),
            failure: Some(TestFailure {
                kind,
                message,
                percent,
            }),
            ms,
        }
    }
}

/// The result when the built-in cleanup has nothing to run on: still
/// downloading (with its percent) or not downloaded.
fn not_ready(download_percent: Option<u32>) -> TestCleanupResult {
    match download_percent {
        Some(percent) => TestCleanupResult::failed(
            TestFailureKind::Downloading,
            String::new(),
            Some(percent),
            0,
        ),
        None => TestCleanupResult::failed(TestFailureKind::NoModel, String::new(), None, 0),
    }
}

/// Turns a finished run into a result. `run` is `None` when the time limit ran out.
fn test_outcome(
    runs_on: CleanupRunsOn,
    run: Option<Result<String, String>>,
    ms: u64,
) -> TestCleanupResult {
    match run {
        None => TestCleanupResult::failed(TestFailureKind::TimedOut, String::new(), None, ms),
        Some(Ok(text)) if text.trim().is_empty() => {
            TestCleanupResult::failed(TestFailureKind::NoText, String::new(), None, ms)
        }
        Some(Ok(text)) => TestCleanupResult::passed(text.trim().to_string(), ms),
        Some(Err(e)) if e.contains("sent no text") => {
            TestCleanupResult::failed(TestFailureKind::NoText, e, None, ms)
        }
        Some(Err(e)) => {
            let kind = if runs_on == CleanupRunsOn::BuiltIn {
                TestFailureKind::EngineFailed
            } else {
                TestFailureKind::RequestFailed
            };
            TestCleanupResult::failed(kind, e, None, ms)
        }
    }
}

/// The result for a test with nothing to send. The model is never called.
fn no_text_to_send() -> TestCleanupResult {
    TestCleanupResult::failed(TestFailureKind::NoText, String::new(), None, 0)
}

/// Runs the given text through the current setup, built-in, own server or provider.
#[tauri::command]
#[specta::specta]
pub async fn test_cleanup(
    app: AppHandle,
    manager: State<'_, Arc<CleanupManager>>,
    text: String,
) -> Result<TestCleanupResult, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(no_text_to_send());
    }
    let settings = get_settings(&app);
    if settings.cleanup_runs_on == CleanupRunsOn::BuiltIn
        && manager.builtin_not_installed(&settings)
    {
        return Ok(not_ready(manager.download_percent()));
    }
    let started = Instant::now();
    let run = tokio::time::timeout(
        settings.cleanup_time_limit(),
        run_cleanup(&settings, Some(manager.inner()), text),
    )
    .await
    .ok();
    if run.is_none() {
        super::ran_out_of_time(&settings, Some(manager.inner()));
    }
    Ok(test_outcome(
        settings.cleanup_runs_on,
        run,
        started.elapsed().as_millis() as u64,
    ))
}

/// The model ids the user's own server offers.
#[tauri::command]
#[specta::specta]
pub async fn fetch_cleanup_server_models(app: AppHandle) -> Result<Vec<String>, String> {
    let settings = get_settings(&app);
    let url = settings.cleanup_server_url.trim().to_string();
    if url.is_empty() {
        return Err("No server address is set".to_string());
    }
    crate::llm_client::fetch_models(&url, settings.cleanup_server_api_key.as_str()).await
}

fn reconcile(app: &AppHandle) {
    if let Some(manager) = tauri::Manager::try_state::<Arc<CleanupManager>>(app) {
        manager.reconcile();
    }
}

#[tauri::command]
#[specta::specta]
pub fn change_cleanup_runs_on_setting(
    app: AppHandle,
    runs_on: CleanupRunsOn,
) -> Result<(), String> {
    update_settings(&app, |settings| settings.cleanup_runs_on = runs_on);
    reconcile(&app);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_cleanup_server_url_setting(app: AppHandle, url: String) -> Result<(), String> {
    let url = url.trim().to_string();
    update_settings(&app, |settings| {
        // The key belongs to the server it was entered for; a new one never sees it.
        if crate::llm_client::is_another_server(&settings.cleanup_server_url, &url) {
            settings.cleanup_server_api_key = ServerApiKey::default();
        }
        settings.cleanup_server_url = url;
    });
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_cleanup_server_api_key_setting(
    app: AppHandle,
    api_key: String,
) -> Result<(), String> {
    update_settings(&app, |settings| {
        settings.cleanup_server_api_key = ServerApiKey::new(api_key.trim().to_string())
    });
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_cleanup_server_model_setting(app: AppHandle, model: String) -> Result<(), String> {
    update_settings(&app, |settings| {
        settings.cleanup_server_model = model.trim().to_string()
    });
    Ok(())
}

/// `None` (or blank) goes back to the default prompt.
#[tauri::command]
#[specta::specta]
pub fn change_cleanup_prompt_setting(app: AppHandle, prompt: Option<String>) -> Result<(), String> {
    update_settings(&app, |settings| {
        settings.cleanup_prompt = prompt.filter(|p| !p.trim().is_empty())
    });
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_cleanup_time_limit_setting(app: AppHandle, seconds: u32) -> Result<(), String> {
    update_settings(&app, |settings| {
        settings.cleanup_time_limit_secs = clamp_cleanup_time_limit(seconds)
    });
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_cleanup_dynamic_wait_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    update_settings(&app, |settings| settings.cleanup_dynamic_wait = enabled);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_cleanup_fallback_setting(
    app: AppHandle,
    fallback: CleanupFallback,
) -> Result<(), String> {
    update_settings(&app, |settings| settings.cleanup_fallback = fallback);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_cleanup_power_setting(app: AppHandle, power: CleanupPower) -> Result<(), String> {
    update_settings(&app, |settings| settings.cleanup_power = power);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cleaned_sample_passes_with_its_output() {
        let r = test_outcome(
            CleanupRunsOn::BuiltIn,
            Some(Ok(" So the meeting is on Monday at 3. ".to_string())),
            420,
        );
        assert!(r.ok);
        assert_eq!(r.output, "So the meeting is on Monday at 3.");
        assert_eq!(r.failure, None);
        assert_eq!(r.ms, 420);
    }

    #[test]
    fn blank_text_fails_as_no_text() {
        let r = test_outcome(CleanupRunsOn::BuiltIn, Some(Ok("  ".to_string())), 5);
        assert!(!r.ok);
        assert_eq!(r.failure.map(|f| f.kind), Some(TestFailureKind::NoText));

        let r = test_outcome(
            CleanupRunsOn::OwnServer,
            Some(Err("The server sent no text".to_string())),
            5,
        );
        assert_eq!(r.failure.map(|f| f.kind), Some(TestFailureKind::NoText));
    }

    #[test]
    fn empty_input_fails_as_no_text_without_a_run() {
        let r = no_text_to_send();
        assert!(!r.ok);
        assert_eq!(r.ms, 0);
        assert_eq!(r.failure.map(|f| f.kind), Some(TestFailureKind::NoText));
    }

    #[test]
    fn errors_are_sorted_by_where_the_run_happened() {
        let err = || Some(Err("HTTP 500".to_string()));
        let built_in = test_outcome(CleanupRunsOn::BuiltIn, err(), 5);
        assert_eq!(
            built_in.failure.map(|f| f.kind),
            Some(TestFailureKind::EngineFailed)
        );
        let server = test_outcome(CleanupRunsOn::OwnServer, err(), 5);
        let failure = server.failure.unwrap();
        assert_eq!(failure.kind, TestFailureKind::RequestFailed);
        assert_eq!(failure.message, "HTTP 500");
        let late = test_outcome(CleanupRunsOn::BuiltIn, None, 9000);
        assert_eq!(
            late.failure.map(|f| f.kind),
            Some(TestFailureKind::TimedOut)
        );
    }

    #[test]
    fn not_downloaded_and_downloading_are_told_apart() {
        let none = not_ready(None);
        assert!(!none.ok);
        assert_eq!(none.failure.unwrap().kind, TestFailureKind::NoModel);
        let busy = not_ready(Some(42)).failure.unwrap();
        assert_eq!(busy.kind, TestFailureKind::Downloading);
        assert_eq!(busy.percent, Some(42));
    }
}
