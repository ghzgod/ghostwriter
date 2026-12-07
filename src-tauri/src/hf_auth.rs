//! Hugging Face access token handling: the bearer header attached to
//! requests for huggingface.co, and the command that checks a token.
//!
//! The token is never logged and never included in an error string.

use reqwest::header::{HeaderValue, AUTHORIZATION};
use reqwest::{RequestBuilder, StatusCode};
use std::time::Duration;
use tauri::AppHandle;

/// Endpoint that returns the account a token belongs to.
const WHOAMI_URL: &str = "https://huggingface.co/api/whoami-v2";
const VERIFY_TIMEOUT: Duration = Duration::from_secs(15);

/// True when `host` is huggingface.co or one of its subdomains.
pub(crate) fn is_huggingface_host(host: &str) -> bool {
    host == "huggingface.co" || host.ends_with(".huggingface.co")
}

/// True when `url` is an https URL on huggingface.co or one of its subdomains.
pub fn is_hf_url(url: &str) -> bool {
    reqwest::Url::parse(url)
        .ok()
        .is_some_and(|u| u.scheme() == "https" && u.host_str().is_some_and(is_huggingface_host))
}

/// The `Authorization: Bearer <token>` value for `url`, or `None` when no token
/// is set or the URL is not a Hugging Face host. Marked sensitive so it is
/// redacted from debug output.
pub fn bearer_header(url: &str, token: Option<&str>) -> Option<HeaderValue> {
    let token = token?.trim();
    if token.is_empty() || !is_hf_url(url) {
        return None;
    }
    let mut value = HeaderValue::from_str(&format!("Bearer {token}")).ok()?;
    value.set_sensitive(true);
    Some(value)
}

/// Attach the bearer header to `request` when it applies.
pub fn with_hf_auth(request: RequestBuilder, url: &str, token: Option<&str>) -> RequestBuilder {
    match bearer_header(url, token) {
        Some(value) => request.header(AUTHORIZATION, value),
        None => request,
    }
}

/// The saved token as an `Option`, `None` when empty.
pub fn saved_token(app: &AppHandle) -> Option<String> {
    let settings = crate::settings::get_settings(app);
    let token = settings.hf_token.as_str().trim().to_string();
    (!token.is_empty()).then_some(token)
}

fn account_name(body: &serde_json::Value) -> Option<String> {
    body.get("name")
        .and_then(|n| n.as_str())
        .filter(|n| !n.is_empty())
        .map(str::to_string)
}

async fn whoami(url: &str, token: &str) -> Result<String, String> {
    let token = token.trim();
    if token.is_empty() {
        return Err("Enter a token first.".to_string());
    }
    let client = reqwest::Client::builder()
        .timeout(VERIFY_TIMEOUT)
        .build()
        .map_err(|_| "Could not start the network client.".to_string())?;
    let response = with_hf_auth(client.get(url), url, Some(token))
        .send()
        .await
        .map_err(|e| {
            if e.is_timeout() {
                "Hugging Face did not respond in time.".to_string()
            } else {
                "Could not reach Hugging Face. Check your connection.".to_string()
            }
        })?;
    match response.status() {
        s if s.is_success() => {
            let body: serde_json::Value = response
                .json()
                .await
                .map_err(|_| "Unexpected response from Hugging Face.".to_string())?;
            account_name(&body).ok_or_else(|| "Unexpected response from Hugging Face.".to_string())
        }
        StatusCode::UNAUTHORIZED => Err("Invalid or expired token.".to_string()),
        s => Err(format!("Hugging Face returned an error ({}).", s.as_u16())),
    }
}

/// Check a token against Hugging Face. Returns the account name on success.
#[tauri::command]
#[specta::specta]
pub async fn verify_hf_token(token: String) -> Result<String, String> {
    whoami(WHOAMI_URL, &token).await
}

/// Save the Hugging Face token used for model downloads.
#[tauri::command]
#[specta::specta]
pub fn change_hf_token_setting(app: AppHandle, token: String) -> Result<(), String> {
    let mut settings = crate::settings::get_settings(&app);
    settings.hf_token = crate::settings::HfToken::new(token.trim().to_string());
    crate::settings::write_settings(&app, settings);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn bearer_header_is_set_for_hf_hosts_only() {
        let hf = bearer_header(
            "https://huggingface.co/org/repo/resolve/main/f.gguf",
            Some("abc"),
        )
        .expect("header for hf url");
        assert_eq!(hf.to_str().unwrap(), "Bearer abc");
        assert!(hf.is_sensitive());
        assert!(bearer_header("https://cdn-lfs.huggingface.co/x", Some("abc")).is_some());
        assert!(bearer_header("https://example.org/f.gguf", Some("abc")).is_none());
        assert!(bearer_header("https://evilhuggingface.co/f", Some("abc")).is_none());
        assert!(bearer_header("not a url", Some("abc")).is_none());
    }

    #[test]
    fn bearer_header_is_withheld_over_plain_http() {
        assert!(bearer_header("http://huggingface.co/org/repo/f.gguf", Some("abc")).is_none());
        assert!(bearer_header("http://cdn-lfs.huggingface.co/x", Some("abc")).is_none());
    }

    #[test]
    fn bearer_header_is_absent_without_a_token() {
        let url = "https://huggingface.co/api/whoami-v2";
        assert!(bearer_header(url, None).is_none());
        assert!(bearer_header(url, Some("")).is_none());
        assert!(bearer_header(url, Some("   ")).is_none());
    }

    #[test]
    fn with_hf_auth_attaches_the_header_to_the_request() {
        let client = reqwest::Client::new();
        let url = "https://huggingface.co/x";
        let req = with_hf_auth(client.get(url), url, Some("tok"))
            .build()
            .unwrap();
        assert_eq!(
            req.headers().get(AUTHORIZATION).unwrap().to_str().unwrap(),
            "Bearer tok"
        );
        let other = "https://example.org/x";
        let req = with_hf_auth(client.get(other), other, Some("tok"))
            .build()
            .unwrap();
        assert!(req.headers().get(AUTHORIZATION).is_none());
    }

    #[test]
    fn account_name_reads_the_name_field() {
        assert_eq!(
            account_name(&serde_json::json!({"name": "someone", "type": "user"})),
            Some("someone".to_string())
        );
        assert_eq!(account_name(&serde_json::json!({"name": ""})), None);
        assert_eq!(account_name(&serde_json::json!({})), None);
    }

    async fn serve_once(
        status_line: &'static str,
        body: &'static str,
    ) -> (String, tokio::task::JoinHandle<String>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/api/whoami-v2", listener.local_addr().unwrap());
        let handle = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let n = sock.read(&mut buf).await.unwrap();
            let request = String::from_utf8_lossy(&buf[..n]).to_string();
            let reply = format!(
                "HTTP/1.1 {status_line}\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            sock.write_all(reply.as_bytes()).await.unwrap();
            request
        });
        (url, handle)
    }

    #[tokio::test]
    async fn whoami_maps_unauthorized_to_a_clear_error() {
        let (url, server) = serve_once("401 Unauthorized", "{}").await;
        // Non-HF host: no header is sent, and the 401 still maps to the message.
        let err = whoami(&url, "tok").await.unwrap_err();
        assert_eq!(err, "Invalid or expired token.");
        assert!(!server
            .await
            .unwrap()
            .to_lowercase()
            .contains("authorization"));
    }

    #[tokio::test]
    async fn whoami_returns_the_account_name() {
        let (url, _server) = serve_once("200 OK", "{\"name\":\"someone\"}").await;
        assert_eq!(whoami(&url, "tok").await.unwrap(), "someone");
    }

    #[tokio::test]
    async fn whoami_rejects_an_empty_token_without_a_request() {
        assert!(whoami("http://127.0.0.1:1/", "  ").await.is_err());
    }
}
