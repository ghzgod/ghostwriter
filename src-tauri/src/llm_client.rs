//! The chat client AI cleanup uses to talk to a server: the built-in engine on
//! this machine, the user's own OpenAI-compatible server, or a provider preset
//! (OpenAI-compatible or the Anthropic Messages format).

use crate::settings::{PostProcessApiFormat, PostProcessProvider};
use log::{debug, error, info};
use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION, CONTENT_TYPE, USER_AGENT};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::error::Error as StdError;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

#[derive(Debug, Serialize)]
struct ChatMessage {
    role: String,
    content: String,
}

#[derive(Debug, Serialize)]
struct JsonSchema {
    name: String,
    strict: bool,
    schema: Value,
}

#[derive(Debug, Serialize)]
struct ResponseFormat {
    #[serde(rename = "type")]
    format_type: String,
    json_schema: JsonSchema,
}

#[derive(Debug, Serialize, Clone, Default, PartialEq)]
struct ReasoningConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    exclude: Option<bool>,
}

/// Request fields used to ask an endpoint to skip reasoning/thinking.
/// Providers disagree on the field name and accepted values, so at most one of
/// these is set per request (see `reasoning_disable_params`).
#[derive(Debug, Serialize, Clone, Default, PartialEq)]
struct ReasoningParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning_effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning: Option<ReasoningConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    thinking: Option<Value>,
}

impl ReasoningParams {
    fn is_empty(&self) -> bool {
        self.reasoning_effort.is_none() && self.reasoning.is_none() && self.thinking.is_none()
    }

    fn disabled() -> Self {
        Self {
            reasoning_effort: Some("none".to_string()),
            ..Default::default()
        }
    }
}

/// Pick the reasoning-disable request fields a provider understands. Unknown
/// endpoints get the common OpenAI-style field; if they reject it, the request
/// is retried without it (see `chat_request`).
fn reasoning_disable_params(provider: &PostProcessProvider) -> ReasoningParams {
    let base_url = provider.base_url.to_lowercase();
    if base_url.contains("api.deepseek.com") {
        // DeepSeek rejects reasoning_effort "none" and uses its own field.
        ReasoningParams {
            thinking: Some(serde_json::json!({ "type": "disabled" })),
            ..Default::default()
        }
    } else if provider.id == "openrouter" {
        // OpenRouter nested object; exclude:true also keeps reasoning text out
        // of the response so it can't pollute structured-output JSON parsing.
        ReasoningParams {
            reasoning: Some(ReasoningConfig {
                effort: Some("none".to_string()),
                exclude: Some(true),
            }),
            ..Default::default()
        }
    } else {
        ReasoningParams::disabled()
    }
}

/// Endpoints (base_url|model) that rejected the reasoning-disable field with a
/// 4xx. Remembered for the lifetime of the process so every dictation after the
/// first skips the doomed attempt and goes straight to a plain request.
fn reasoning_rejections() -> &'static Mutex<HashSet<String>> {
    static REJECTED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    REJECTED.get_or_init(|| Mutex::new(HashSet::new()))
}

fn endpoint_key(base_url: &str, model: &str) -> String {
    format!("{}|{}", base_url.trim_end_matches('/'), model)
}

fn is_known_rejected(key: &str) -> bool {
    reasoning_rejections()
        .lock()
        .map(|set| set.contains(key))
        .unwrap_or(false)
}

fn remember_rejection(key: String) {
    if let Ok(mut set) = reasoning_rejections().lock() {
        set.insert(key);
    }
}

#[derive(Debug, Serialize)]
struct ChatCompletionRequest {
    model: String,
    messages: Vec<ChatMessage>,
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    temperature: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    response_format: Option<ResponseFormat>,
    #[serde(flatten)]
    reasoning: ReasoningParams,
}

#[derive(Debug, Deserialize)]
struct ChatCompletionResponse {
    choices: Vec<ChatChoice>,
}

#[derive(Debug, Deserialize)]
struct ChatChoice {
    message: ChatMessageResponse,
    finish_reason: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ChatMessageResponse {
    content: Option<String>,
}

/// What a chat request asks of the server beyond the messages.
#[derive(Debug, Clone, Default)]
pub struct ChatOptions {
    pub temperature: Option<f32>,
    pub max_tokens: Option<u32>,
    /// Ask the server to skip reasoning. Not every server accepts the field, so
    /// a 400/422 triggers one retry without it (see [`send_chat_completion`]).
    pub disable_reasoning: bool,
}

/// Build headers for API requests.
fn build_headers(api_key: &str) -> Result<HeaderMap, String> {
    let mut headers = HeaderMap::new();

    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    headers.insert(USER_AGENT, HeaderValue::from_static("Ghostwriter/1.0"));

    if !api_key.is_empty() {
        let mut value = HeaderValue::from_str(&format!("Bearer {}", api_key))
            .map_err(|_| "Invalid authorization header value".to_string())?;
        value.set_sensitive(true);
        headers.insert(AUTHORIZATION, value);
    }

    Ok(headers)
}

/// HTTP client with per-request headers. The headers are set per request, so
/// every instance can share one connection pool and consecutive requests
/// reuse an open connection instead of a new TCP + TLS handshake.
struct ServerClient {
    client: &'static reqwest::Client,
    headers: HeaderMap,
}

impl ServerClient {
    fn post(&self, url: &str) -> reqwest::RequestBuilder {
        self.client.post(url).headers(self.headers.clone())
    }

    fn get(&self, url: &str) -> reqwest::RequestBuilder {
        self.client.get(url).headers(self.headers.clone())
    }
}

/// Whether the URL points at this machine. reqwest has no built-in proxy
/// bypass for loopback, so a system proxy would otherwise capture requests to
/// a local server.
fn is_loopback(url: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(url) else {
        return false;
    };
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.to_ascii_lowercase();
    host == "localhost"
        || host.ends_with(".localhost")
        || host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// Process-wide clients, one that follows the system proxy and one that
/// connects directly for loopback servers. A short idle timeout and TCP
/// keepalive keep the pool from handing out connections that died during sleep
/// or a network change.
fn shared_client(base_url: &str) -> Result<&'static reqwest::Client, String> {
    static PROXIED: OnceLock<reqwest::Client> = OnceLock::new();
    static DIRECT: OnceLock<reqwest::Client> = OnceLock::new();
    let direct = is_loopback(base_url);
    let cell = if direct { &DIRECT } else { &PROXIED };
    if let Some(client) = cell.get() {
        return Ok(client);
    }
    let mut builder = reqwest::Client::builder()
        .pool_idle_timeout(Duration::from_secs(30))
        .tcp_keepalive(Duration::from_secs(15))
        .connect_timeout(Duration::from_secs(10));
    if direct {
        builder = builder.no_proxy();
    }
    let client = builder
        .build()
        .map_err(|e| report_reqwest_error("Failed to build HTTP client", &e))?;
    Ok(cell.get_or_init(|| client))
}

/// Create an HTTP client for `base_url` with the auth header for `api_key`.
fn create_client(base_url: &str, api_key: &str) -> Result<ServerClient, String> {
    Ok(ServerClient {
        client: shared_client(base_url)?,
        headers: build_headers(api_key)?,
    })
}

/// Format a bounded error source chain.
///
/// `reqwest::Error`'s Display implementation intentionally gives only a short
/// summary. Nested causes contain the useful transport details, such as a
/// certificate validation failure, an HTTP/2 error, or a connection reset.
/// Callers must skip source types whose Display text can quote payload data.
fn error_source_chain(error: &(dyn StdError + 'static)) -> Vec<String> {
    let mut causes = Vec::new();
    let mut source = error.source();

    // Defensive cap in case a third-party error exposes a cyclic source chain.
    for _ in 0..16 {
        let Some(cause) = source else {
            break;
        };
        causes.push(cause.to_string());
        source = cause.source();
    }

    causes
}

fn reqwest_error_kinds(error: &reqwest::Error) -> String {
    let mut kinds = Vec::new();

    if error.is_builder() {
        kinds.push("builder");
    }
    if error.is_connect() {
        kinds.push("connect");
    }
    if error.is_request() {
        kinds.push("request");
    }
    if error.is_redirect() {
        kinds.push("redirect");
    }
    if error.is_timeout() {
        kinds.push("timeout");
    }
    if error.is_status() {
        kinds.push("status");
    }
    if error.is_body() {
        kinds.push("body");
    }
    if error.is_decode() {
        kinds.push("decode");
    }
    if error.is_upgrade() {
        kinds.push("upgrade");
    }

    if kinds.is_empty() {
        "unknown".to_string()
    } else {
        kinds.join(", ")
    }
}

fn sanitized_url(url: &reqwest::Url) -> String {
    let mut url = url.clone();

    // Custom endpoints should not contain credentials or query-string tokens,
    // but omit them from diagnostics in case one does.
    let _ = url.set_username("");
    let _ = url.set_password(None);
    url.set_query(None);
    url.set_fragment(None);

    url.to_string()
}

fn sanitized_url_for_log(url: &str) -> String {
    reqwest::Url::parse(url)
        .map(|url| sanitized_url(&url))
        // Do not echo an invalid URL: the parse failure might have been caused
        // by sensitive data entered in the custom endpoint field.
        .unwrap_or_else(|_| "<invalid URL>".to_string())
}

fn report_reqwest_error(context: &str, error: &reqwest::Error) -> String {
    let kinds = reqwest_error_kinds(error);
    let url = error
        .url()
        .map(sanitized_url)
        .map(|url| format!(", url: {url}"))
        .unwrap_or_default();

    // serde_json's error text can quote values from a malformed response. That
    // response may contain transcription content, so retain the useful decode
    // classification but never put its nested source in logs or UI errors.
    let causes = if error.is_decode() {
        Vec::new()
    } else {
        error_source_chain(error)
    };
    let cause_details = if !causes.is_empty() {
        format!(": caused by: {}", causes.join(" -> "))
    } else if error.url().is_none() {
        // Reqwest's short Display text is safe when it cannot append a raw URL.
        format!(": {error}")
    } else {
        // The sanitized URL is already included above. Avoid formatting the
        // original error because its Display implementation includes the raw URL.
        String::new()
    };

    let details = format!("{context} (kind: {kinds}{url}){cause_details}");
    error!("{details}");
    details
}

/// Send a chat completion request to an OpenAI-compatible server.
/// Returns Ok(Some(content)) on success, Ok(None) if the response has no
/// content, or Err on actual errors (HTTP, parsing, etc.).
///
/// When `options.disable_reasoning` is set, the request carries the
/// reasoning-disable field. Not every server accepts it, so a 400/422 answer
/// to such a request triggers one retry without it, and the rejection is
/// remembered per (base_url, model) so later requests skip the failing attempt.
pub async fn send_chat_completion(
    base_url: &str,
    api_key: &str,
    model: &str,
    system_prompt: Option<String>,
    user_content: String,
    options: ChatOptions,
) -> Result<Option<String>, String> {
    let client = create_client(base_url, api_key)?;
    let reasoning = options.disable_reasoning.then(ReasoningParams::disabled);
    chat_request(
        &client,
        base_url,
        model,
        system_prompt,
        user_content,
        options.temperature,
        options.max_tokens,
        None,
        reasoning,
    )
    .await
}

/// The shared Chat Completions request. `reasoning` carries the fields that
/// ask the server to skip reasoning; they are dropped for an endpoint that
/// already rejected them.
#[allow(clippy::too_many_arguments)]
async fn chat_request(
    client: &ServerClient,
    base_url: &str,
    model: &str,
    system_prompt: Option<String>,
    user_content: String,
    temperature: Option<f32>,
    max_tokens: Option<u32>,
    response_format: Option<ResponseFormat>,
    reasoning: Option<ReasoningParams>,
) -> Result<Option<String>, String> {
    let base_url = base_url.trim_end_matches('/');
    let url = format!("{}/chat/completions", base_url);

    debug!(
        "Sending chat completion request to: {}",
        sanitized_url_for_log(&url)
    );

    let mut messages = Vec::new();
    if let Some(system) = system_prompt {
        messages.push(ChatMessage {
            role: "system".to_string(),
            content: system,
        });
    }
    messages.push(ChatMessage {
        role: "user".to_string(),
        content: user_content,
    });

    let key = endpoint_key(base_url, model);
    let reasoning = match reasoning {
        Some(fields) if !is_known_rejected(&key) => fields,
        _ => ReasoningParams::default(),
    };

    let mut request_body = ChatCompletionRequest {
        model: model.to_string(),
        messages,
        stream: false,
        temperature,
        max_tokens,
        response_format,
        reasoning,
    };

    let mut response = client
        .post(&url)
        .json(&request_body)
        .send()
        .await
        .map_err(|e| report_reqwest_error("HTTP request failed", &e))?;
    let mut status = response.status();
    debug!(
        "Chat completion response received with status {} over {:?} from {}",
        status,
        response.version(),
        sanitized_url(response.url())
    );

    // A 400/422 on a request carrying the reasoning-disable field is almost
    // always the server rejecting it, retry once without it.
    if !status.is_success()
        && matches!(status.as_u16(), 400 | 422)
        && !request_body.reasoning.is_empty()
    {
        // The reply is not logged: it can quote the request, which holds the
        // dictation.
        info!(
            "Endpoint rejected request with reasoning disabled (status {}). Retrying without the reasoning field",
            status
        );

        request_body.reasoning = ReasoningParams::default();
        response = client
            .post(&url)
            .json(&request_body)
            .send()
            .await
            .map_err(|e| report_reqwest_error("HTTP retry failed", &e))?;
        status = response.status();
        debug!(
            "Chat completion retry response received with status {} over {:?} from {}",
            status,
            response.version(),
            sanitized_url(response.url())
        );

        if status.is_success() {
            info!(
                "Retry without the reasoning field succeeded; '{}' (model '{}') will skip it from now on",
                sanitized_url_for_log(base_url),
                model
            );
            remember_rejection(key);
        }
    }

    if !status.is_success() {
        let error_text = response
            .text()
            .await
            .unwrap_or_else(|e| report_reqwest_error("Failed to read API error response", &e));
        return Err(format!(
            "API request failed with status {}: {}",
            status, error_text
        ));
    }

    let completion: ChatCompletionResponse = response
        .json()
        .await
        .map_err(|e| report_reqwest_error("Failed to parse API response", &e))?;

    let Some(choice) = completion.choices.into_iter().next() else {
        return Ok(None);
    };

    // A response cut off at the server's output limit is incomplete; pasting
    // it would silently drop the end of the dictation.
    if choice.finish_reason.as_deref() == Some("length") {
        return Err("Response was truncated at the server's output token limit".to_string());
    }

    Ok(choice.message.content)
}

/// `error` as it may be logged: without the server's reply to a failed
/// request, which can quote the dictation that was sent.
pub(crate) fn without_server_reply(error: &str) -> &str {
    const FAILED: &str = "API request failed with status ";
    error
        .find(FAILED)
        .and_then(|at| {
            let status = at + FAILED.len();
            error[status..].find(": ").map(|end| &error[..status + end])
        })
        .unwrap_or(error)
}

/// POST a JSON body to `{base_url}{path}` and return the JSON reply. Used for
/// the built-in engine's native `/completion` route.
pub async fn post_json(
    base_url: &str,
    api_key: &str,
    path: &str,
    body: &Value,
) -> Result<Value, String> {
    let base_url = base_url.trim_end_matches('/');
    let url = format!("{}{}", base_url, path);
    let client = create_client(base_url, api_key)?;
    let response = client
        .post(&url)
        .json(body)
        .send()
        .await
        .map_err(|e| report_reqwest_error("HTTP request failed", &e))?;
    let status = response.status();
    if !status.is_success() {
        let error_text = response
            .text()
            .await
            .unwrap_or_else(|e| report_reqwest_error("Failed to read API error response", &e));
        return Err(format!(
            "API request failed with status {}: {}",
            status, error_text
        ));
    }
    response
        .json()
        .await
        .map_err(|e| report_reqwest_error("Failed to parse API response", &e))
}

/// The HTTP status of a GET to `{base_url}{path}`, for the engine's health check.
pub async fn get_status(base_url: &str, path: &str, timeout: Duration) -> Result<u16, String> {
    let url = format!("{}{}", base_url.trim_end_matches('/'), path);
    let client = create_client(base_url, "")?;
    client
        .get(&url)
        .timeout(timeout)
        .send()
        .await
        .map(|r| r.status().as_u16())
        .map_err(|e| format!("Health check failed ({})", reqwest_error_kinds(&e)))
}

/// Build headers for a provider preset: the Anthropic format authenticates with
/// `x-api-key`, everything else with a bearer token.
fn build_provider_headers(
    provider: &PostProcessProvider,
    api_key: &str,
) -> Result<HeaderMap, String> {
    if provider.api_format != PostProcessApiFormat::Anthropic {
        return build_headers(api_key);
    }
    let mut headers = build_headers("")?;
    if !api_key.is_empty() {
        let mut value = HeaderValue::from_str(api_key)
            .map_err(|_| "Invalid API key header value".to_string())?;
        value.set_sensitive(true);
        headers.insert("x-api-key", value);
        headers.insert("anthropic-version", HeaderValue::from_static("2023-06-01"));
    }
    Ok(headers)
}

fn create_provider_client(
    provider: &PostProcessProvider,
    api_key: &str,
) -> Result<ServerClient, String> {
    Ok(ServerClient {
        client: shared_client(&provider.base_url)?,
        headers: build_provider_headers(provider, api_key)?,
    })
}

/// Send a single-prompt request to a provider preset. A provider with the
/// Anthropic format goes to its Messages API; every other one gets a Chat
/// Completions request. When `disable_reasoning` is set the request carries the
/// reasoning-disable fields the endpoint is expected to understand, and a
/// 400/422 answer triggers one retry without them.
pub async fn send_provider_chat(
    provider: &PostProcessProvider,
    api_key: String,
    model: &str,
    prompt: String,
    disable_reasoning: bool,
) -> Result<Option<String>, String> {
    if provider.api_format == PostProcessApiFormat::Anthropic {
        return send_anthropic_message(provider, api_key, model, prompt).await;
    }
    send_provider_chat_with_schema(
        provider,
        api_key,
        model,
        prompt,
        None,
        None,
        disable_reasoning,
    )
    .await
}

/// A provider Chat Completions request with an optional system prompt and, when
/// `json_schema` is given, structured output.
pub async fn send_provider_chat_with_schema(
    provider: &PostProcessProvider,
    api_key: String,
    model: &str,
    user_content: String,
    system_prompt: Option<String>,
    json_schema: Option<Value>,
    disable_reasoning: bool,
) -> Result<Option<String>, String> {
    let client = create_provider_client(provider, &api_key)?;
    let response_format = json_schema.map(|schema| ResponseFormat {
        format_type: "json_schema".to_string(),
        json_schema: JsonSchema {
            name: "transcription_output".to_string(),
            strict: true,
            schema,
        },
    });
    let reasoning = disable_reasoning.then(|| reasoning_disable_params(provider));
    chat_request(
        &client,
        &provider.base_url,
        model,
        system_prompt,
        user_content,
        None,
        None,
        response_format,
        reasoning,
    )
    .await
}

/// Output budget for Anthropic Messages requests, where `max_tokens` is
/// required. Ample for a cleaned-up dictation.
const ANTHROPIC_MAX_TOKENS: u32 = 4096;

#[derive(Debug, Serialize)]
struct AnthropicMessagesRequest {
    model: String,
    max_tokens: u32,
    messages: Vec<ChatMessage>,
}

#[derive(Debug, Deserialize)]
struct AnthropicMessagesResponse {
    content: Vec<AnthropicContentBlock>,
    stop_reason: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum AnthropicContentBlock {
    Text {
        text: String,
    },
    /// Thinking and any other non-text blocks
    #[serde(other)]
    Other,
}

impl AnthropicMessagesResponse {
    fn into_text(self) -> Option<String> {
        let text: String = self
            .content
            .into_iter()
            .filter_map(|block| match block {
                AnthropicContentBlock::Text { text } => Some(text),
                AnthropicContentBlock::Other => None,
            })
            .collect();
        (!text.is_empty()).then_some(text)
    }
}

/// Send a single-prompt request to an Anthropic Messages API (`/messages`).
/// Used by every provider with the Anthropic format (the built-in Anthropic
/// provider and a custom provider set to it). None of them use structured
/// output, and thinking is off unless requested, so no reasoning fields are
/// needed.
async fn send_anthropic_message(
    provider: &PostProcessProvider,
    api_key: String,
    model: &str,
    prompt: String,
) -> Result<Option<String>, String> {
    let url = format!("{}/messages", provider.base_url.trim_end_matches('/'));

    debug!(
        "Sending Anthropic Messages request to: {}",
        sanitized_url_for_log(&url)
    );

    let request_body = AnthropicMessagesRequest {
        model: model.to_string(),
        max_tokens: ANTHROPIC_MAX_TOKENS,
        messages: vec![ChatMessage {
            role: "user".to_string(),
            content: prompt,
        }],
    };

    let response = create_provider_client(provider, &api_key)?
        .post(&url)
        .json(&request_body)
        .send()
        .await
        .map_err(|e| report_reqwest_error("HTTP request failed", &e))?;
    let status = response.status();
    debug!(
        "Anthropic Messages response received with status {} over {:?} from {}",
        status,
        response.version(),
        sanitized_url(response.url())
    );

    if !status.is_success() {
        let error_text = response
            .text()
            .await
            .unwrap_or_else(|e| report_reqwest_error("Failed to read API error response", &e));
        return Err(format!(
            "API request failed with status {}: {}",
            status, error_text
        ));
    }

    let message: AnthropicMessagesResponse = response
        .json()
        .await
        .map_err(|e| report_reqwest_error("Failed to parse API response", &e))?;

    // A response cut off at the token budget is incomplete; pasting it would
    // silently drop the end of the dictation.
    if message.stop_reason.as_deref() == Some("max_tokens") {
        return Err(format!(
            "Response was truncated at the {} token limit",
            ANTHROPIC_MAX_TOKENS
        ));
    }

    Ok(message.into_text())
}

/// The model ids a provider preset offers.
pub async fn fetch_provider_models(
    provider: &PostProcessProvider,
    api_key: String,
) -> Result<Vec<String>, String> {
    fetch_models_with(
        create_provider_client(provider, &api_key)?,
        &provider.base_url,
    )
    .await
}

/// Whether changing a server's address from `old` to `new` leaves the server a
/// saved key was entered for (its scheme, host and port). A key typed before
/// there was any address belongs to the first one.
pub fn is_another_server(old: &str, new: &str) -> bool {
    let (old, new) = (old.trim(), new.trim());
    if old.is_empty() || old == new {
        return false;
    }
    match (reqwest::Url::parse(old), reqwest::Url::parse(new)) {
        (Ok(old), Ok(new)) => old.origin() != new.origin(),
        _ => true,
    }
}

/// Fetch available models from an OpenAI-compatible API
/// Returns a list of model IDs
pub async fn fetch_models(base_url: &str, api_key: &str) -> Result<Vec<String>, String> {
    fetch_models_with(create_client(base_url, api_key)?, base_url).await
}

/// Whether the server at `base_url` gives a list of its models: `false` for one
/// that answers without having one.
pub async fn lists_models(base_url: &str, api_key: &str) -> Result<bool, String> {
    let client = create_client(base_url, api_key)?;
    let response = request_models(&client, base_url).await?;
    if matches!(response.status().as_u16(), 404 | 405 | 501) {
        return Ok(false);
    }
    read_models(response).await.map(|_| true)
}

async fn fetch_models_with(client: ServerClient, base_url: &str) -> Result<Vec<String>, String> {
    read_models(request_models(&client, base_url).await?).await
}

async fn request_models(
    client: &ServerClient,
    base_url: &str,
) -> Result<reqwest::Response, String> {
    let base_url = base_url.trim_end_matches('/');
    let url = format!("{}/models", base_url);

    debug!("Fetching models from: {}", sanitized_url_for_log(&url));

    let response = client
        .get(&url)
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .map_err(|e| report_reqwest_error("Failed to fetch models", &e))?;
    debug!(
        "Model list response received with status {} over {:?} from {}",
        response.status(),
        response.version(),
        sanitized_url(response.url())
    );
    Ok(response)
}

async fn read_models(response: reqwest::Response) -> Result<Vec<String>, String> {
    let status = response.status();
    if !status.is_success() {
        let error_text = response
            .text()
            .await
            .unwrap_or_else(|e| report_reqwest_error("Failed to read model list error", &e));
        return Err(format!(
            "Model list request failed ({}): {}",
            status, error_text
        ));
    }

    let parsed: serde_json::Value = response
        .json()
        .await
        .map_err(|e| report_reqwest_error("Failed to parse model list response", &e))?;

    let mut models = Vec::new();

    // Handle OpenAI format: { data: [ { id: "..." }, ... ] }
    if let Some(data) = parsed.get("data").and_then(|d| d.as_array()) {
        for entry in data {
            if let Some(id) = entry.get("id").and_then(|i| i.as_str()) {
                models.push(id.to_string());
            } else if let Some(name) = entry.get("name").and_then(|n| n.as_str()) {
                models.push(name.to_string());
            }
        }
    }
    // Handle array format: [ "model1", "model2", ... ]
    else if let Some(array) = parsed.as_array() {
        for entry in array {
            if let Some(model) = entry.as_str() {
                models.push(model.to_string());
            }
        }
    }

    Ok(models)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[derive(Debug)]
    struct TestError {
        message: &'static str,
        source: Option<Box<TestError>>,
    }

    impl fmt::Display for TestError {
        fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str(self.message)
        }
    }

    impl StdError for TestError {
        fn source(&self) -> Option<&(dyn StdError + 'static)> {
            self.source
                .as_deref()
                .map(|source| source as &(dyn StdError + 'static))
        }
    }

    fn request_json(reasoning: ReasoningParams) -> Value {
        let request = ChatCompletionRequest {
            model: "test-model".to_string(),
            messages: vec![ChatMessage {
                role: "user".to_string(),
                content: "hi".to_string(),
            }],
            stream: false,
            temperature: None,
            max_tokens: None,
            response_format: None,
            reasoning,
        };
        serde_json::to_value(&request).unwrap()
    }

    async fn serve_one_response(status: &str, body: &str) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );

        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = [0_u8; 2048];
            let _ = stream.read(&mut request).await.unwrap();
            stream.write_all(response.as_bytes()).await.unwrap();
        });

        format!("http://{address}")
    }

    #[test]
    fn a_key_stays_only_with_the_server_it_was_entered_for() {
        let moved = is_another_server;
        assert!(!moved("", "http://localhost:8080/v1"));
        assert!(!moved(
            "http://localhost:8080/v1",
            "http://localhost:8080/api/v1/"
        ));
        assert!(moved(
            "http://localhost:8080/v1",
            "http://localhost:9090/v1"
        ));
        assert!(moved("http://api.example.com", "https://api.example.com"));
        assert!(moved(
            "https://api.example.com",
            "https://other.example.com"
        ));
        // Emptied first, then filled in: the key is gone at the first step.
        assert!(moved("https://api.example.com", ""));
    }

    #[test]
    fn error_source_chain_includes_all_nested_causes() {
        let error = TestError {
            message: "request failed",
            source: Some(Box::new(TestError {
                message: "TLS handshake failed",
                source: Some(Box::new(TestError {
                    message: "unknown certificate authority",
                    source: None,
                })),
            })),
        };

        assert_eq!(
            error_source_chain(&error),
            vec!["TLS handshake failed", "unknown certificate authority"]
        );
    }

    #[test]
    fn log_url_sanitization_removes_credentials_and_tokens() {
        let url = "https://user:password@example.com/v1/models?api_key=secret#private";
        assert_eq!(sanitized_url_for_log(url), "https://example.com/v1/models");
    }

    #[test]
    fn loopback_base_urls_bypass_the_proxy() {
        for url in [
            "http://localhost:8080/v1",
            "http://LOCALHOST:8080/v1",
            "http://llm.localhost/v1",
            "http://127.0.0.1:8080/v1",
            "http://127.1.2.3/v1",
            "http://[::1]:8080/v1",
        ] {
            assert!(is_loopback(url), "{url} should be loopback");
        }
        for url in [
            "https://api.openai.com/v1",
            "http://10.0.0.5:8080/v1",
            "http://localhost.example.com/v1",
            "not a URL",
        ] {
            assert!(!is_loopback(url), "{url} should not be loopback");
        }
    }

    #[test]
    fn invalid_log_urls_are_not_echoed() {
        assert_eq!(
            sanitized_url_for_log("not a URL containing secret"),
            "<invalid URL>"
        );
    }

    #[tokio::test]
    async fn decode_error_does_not_echo_response_values() {
        let base_url =
            serve_one_response("200 OK", r#"{"choices":"PRIVATE TRANSCRIPTION CONTENT"}"#).await;
        let error = reqwest::get(base_url)
            .await
            .unwrap()
            .json::<ChatCompletionResponse>()
            .await
            .unwrap_err();

        let details = report_reqwest_error("Failed to parse API response", &error);
        assert!(details.contains("kind: decode"));
        assert!(!details.contains("PRIVATE TRANSCRIPTION CONTENT"));
    }

    #[tokio::test]
    async fn raw_error_url_is_not_reintroduced_without_a_source() {
        let base_url = serve_one_response("400 Bad Request", "bad request").await;
        let error = reqwest::get(format!(
            "{base_url}/private?api_key=SECRET_QUERY_TOKEN#private"
        ))
        .await
        .unwrap()
        .error_for_status()
        .unwrap_err();

        let details = report_reqwest_error("Request failed", &error);
        assert!(details.contains(&format!("url: {base_url}/private")));
        assert!(!details.contains("SECRET_QUERY_TOKEN"));
        assert!(!details.contains("#private"));
    }

    #[test]
    fn requests_explicitly_disable_streaming() {
        let json = request_json(ReasoningParams::default());
        assert_eq!(json["stream"], false);
    }

    #[test]
    fn default_reasoning_params_serialize_to_no_fields() {
        let json = request_json(ReasoningParams::default());
        assert!(json.get("reasoning_effort").is_none());
        assert!(json.get("reasoning").is_none());
        assert!(json.get("thinking").is_none());
    }

    #[test]
    fn disabled_reasoning_uses_top_level_reasoning_effort() {
        let json = request_json(ReasoningParams::disabled());
        assert_eq!(json["reasoning_effort"], "none");
    }

    #[test]
    fn reasoning_params_is_empty_tracks_the_field() {
        assert!(ReasoningParams::default().is_empty());
        assert!(!ReasoningParams::disabled().is_empty());
    }

    #[test]
    fn rejection_memo_is_keyed_by_base_url_and_model() {
        let key = endpoint_key("http://10.0.0.5:8080/v1/", "model-a");
        assert_eq!(key, "http://10.0.0.5:8080/v1|model-a");
        assert!(!is_known_rejected(&key));
        remember_rejection(key.clone());
        assert!(is_known_rejected(&key));
        // A different model on the same endpoint is tracked separately
        assert!(!is_known_rejected(&endpoint_key(
            "http://10.0.0.5:8080/v1",
            "other-model"
        )));
    }

    #[test]
    fn the_api_key_goes_out_as_a_bearer_header_and_only_when_set() {
        let headers = build_headers("key").unwrap();
        assert_eq!(headers[AUTHORIZATION], "Bearer key");
        assert!(headers[AUTHORIZATION].is_sensitive());
        assert!(headers.get("x-api-key").is_none());
        assert!(build_headers("").unwrap().get(AUTHORIZATION).is_none());
    }

    #[test]
    fn temperature_and_max_tokens_are_sent_only_when_set() {
        let request = ChatCompletionRequest {
            model: "m".to_string(),
            messages: vec![],
            stream: false,
            temperature: Some(0.0),
            max_tokens: Some(64),
            response_format: None,
            reasoning: ReasoningParams::default(),
        };
        let json = serde_json::to_value(&request).unwrap();
        assert_eq!(json["temperature"], 0.0);
        assert_eq!(json["max_tokens"], 64);
        assert!(request_json(ReasoningParams::default())
            .get("temperature")
            .is_none());
    }

    #[tokio::test]
    async fn chat_completion_rejects_truncated_response() {
        let base_url = serve_one_response(
            "200 OK",
            r#"{"choices":[{"message":{"content":"Cut off"},"finish_reason":"length"}]}"#,
        )
        .await;
        let result = send_chat_completion(
            &base_url,
            "key",
            "test-model",
            None,
            "raw text".to_string(),
            ChatOptions::default(),
        )
        .await;
        assert!(result.unwrap_err().contains("truncated"));
    }

    #[tokio::test]
    async fn chat_completion_returns_the_message_content() {
        let base_url = serve_one_response(
            "200 OK",
            r#"{"choices":[{"message":{"content":"Cleaned."},"finish_reason":"stop"}]}"#,
        )
        .await;
        let result = send_chat_completion(
            &base_url,
            "",
            "test-model",
            Some("system".to_string()),
            "raw text".to_string(),
            ChatOptions {
                temperature: Some(0.0),
                ..ChatOptions::default()
            },
        )
        .await;
        assert_eq!(result, Ok(Some("Cleaned.".to_string())));
    }

    fn provider(id: &str, base_url: &str) -> PostProcessProvider {
        PostProcessProvider {
            id: id.to_string(),
            label: id.to_string(),
            base_url: base_url.to_string(),
            allow_base_url_edit: true,
            models_endpoint: None,
            supports_structured_output: false,
            api_format: PostProcessApiFormat::OpenAi,
        }
    }

    fn anthropic_format_provider(base_url: &str) -> PostProcessProvider {
        PostProcessProvider {
            api_format: PostProcessApiFormat::Anthropic,
            ..provider("custom", base_url)
        }
    }

    #[test]
    fn provider_reasoning_fields_follow_the_endpoint() {
        let json = request_json(reasoning_disable_params(&provider(
            "custom",
            "http://localhost:11434/v1",
        )));
        assert_eq!(json["reasoning_effort"], "none");
        assert!(json.get("reasoning").is_none() && json.get("thinking").is_none());

        let json = request_json(reasoning_disable_params(&provider(
            "openrouter",
            "https://openrouter.ai/api/v1",
        )));
        assert!(json.get("reasoning_effort").is_none());
        assert_eq!(json["reasoning"]["effort"], "none");
        assert_eq!(json["reasoning"]["exclude"], true);

        let json = request_json(reasoning_disable_params(&provider(
            "custom",
            "https://api.deepseek.com",
        )));
        assert_eq!(json["thinking"]["type"], "disabled");
        assert!(json.get("reasoning_effort").is_none());
    }

    #[test]
    fn structured_output_request_carries_a_json_schema() {
        let request = ChatCompletionRequest {
            model: "m".to_string(),
            messages: vec![],
            stream: false,
            temperature: None,
            max_tokens: None,
            response_format: Some(ResponseFormat {
                format_type: "json_schema".to_string(),
                json_schema: JsonSchema {
                    name: "transcription_output".to_string(),
                    strict: true,
                    schema: serde_json::json!({ "type": "object" }),
                },
            }),
            reasoning: ReasoningParams::default(),
        };
        let json = serde_json::to_value(&request).unwrap();
        assert_eq!(json["response_format"]["type"], "json_schema");
        assert_eq!(json["response_format"]["json_schema"]["strict"], true);
        assert!(request_json(ReasoningParams::default())
            .get("response_format")
            .is_none());
    }

    #[test]
    fn anthropic_format_uses_api_key_headers() {
        let headers = build_provider_headers(
            &anthropic_format_provider("https://example.com/anthropic/v1"),
            "key",
        )
        .unwrap();
        assert_eq!(headers["x-api-key"], "key");
        assert_eq!(headers["anthropic-version"], "2023-06-01");
        assert!(headers.get(AUTHORIZATION).is_none());

        let headers =
            build_provider_headers(&provider("custom", "http://localhost:11434/v1"), "key")
                .unwrap();
        assert_eq!(headers[AUTHORIZATION], "Bearer key");
        assert!(headers.get("x-api-key").is_none());
    }

    #[test]
    fn anthropic_request_carries_required_max_tokens() {
        let request = AnthropicMessagesRequest {
            model: "example-model".to_string(),
            max_tokens: ANTHROPIC_MAX_TOKENS,
            messages: vec![ChatMessage {
                role: "user".to_string(),
                content: "hi".to_string(),
            }],
        };
        let json = serde_json::to_value(&request).unwrap();
        assert_eq!(json["max_tokens"], ANTHROPIC_MAX_TOKENS);
        assert_eq!(json["messages"][0]["role"], "user");
        assert!(json.get("stream").is_none());
    }

    #[test]
    fn anthropic_response_keeps_only_text_blocks() {
        let response: AnthropicMessagesResponse = serde_json::from_str(
            r#"{"content":[{"type":"thinking","thinking":"hmm"},{"type":"text","text":"Hello"},{"type":"text","text":" world"}]}"#,
        )
        .unwrap();
        assert_eq!(response.into_text().as_deref(), Some("Hello world"));
        let empty: AnthropicMessagesResponse = serde_json::from_str(r#"{"content":[]}"#).unwrap();
        assert_eq!(empty.into_text(), None);
    }

    #[tokio::test]
    async fn anthropic_format_parses_messages_response() {
        let base_url = serve_one_response(
            "200 OK",
            r#"{"type":"message","role":"assistant","content":[{"type":"text","text":"Cleaned text"}]}"#,
        )
        .await;
        let result = send_provider_chat(
            &anthropic_format_provider(&base_url),
            "key".to_string(),
            "example-model",
            "raw text".to_string(),
            true,
        )
        .await;
        assert_eq!(result, Ok(Some("Cleaned text".to_string())));
    }

    #[tokio::test]
    async fn anthropic_format_rejects_truncated_response() {
        let base_url = serve_one_response(
            "200 OK",
            r#"{"type":"message","stop_reason":"max_tokens","content":[{"type":"text","text":"Cut off"}]}"#,
        )
        .await;
        let result = send_provider_chat(
            &anthropic_format_provider(&base_url),
            "key".to_string(),
            "example-model",
            "raw text".to_string(),
            true,
        )
        .await;
        assert!(result.unwrap_err().contains("truncated"));
    }

    #[tokio::test]
    async fn provider_structured_output_returns_the_message_content() {
        let base_url = serve_one_response(
            "200 OK",
            r#"{"choices":[{"message":{"content":"{\"transcription\":\"Hi\"}"},"finish_reason":"stop"}]}"#,
        )
        .await;
        let result = send_provider_chat_with_schema(
            &provider("openai", &base_url),
            "key".to_string(),
            "m",
            "raw".to_string(),
            Some("system".to_string()),
            Some(serde_json::json!({ "type": "object" })),
            false,
        )
        .await;
        assert_eq!(result, Ok(Some("{\"transcription\":\"Hi\"}".to_string())));
    }

    #[test]
    fn a_logged_error_drops_the_server_reply() {
        let error = "API request failed with status 400 Bad Request: invented echoed words";
        assert_eq!(
            without_server_reply(error),
            "API request failed with status 400 Bad Request"
        );
        assert_eq!(without_server_reply("timed out"), "timed out");
    }
}
