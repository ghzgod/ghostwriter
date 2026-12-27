//! The built-in "native" request: the model's own prompt format,
//! sent to llama-server's `/completion` route, with long text split into
//! chunks that carry the end of the previous result as context.

use serde_json::json;

/// Text longer than this many characters is cleaned in chunks.
pub const CHUNK_THRESHOLD_CHARS: usize = 6000;
/// The most characters in one chunk.
pub const CHUNK_MAX_CHARS: usize = 3000;
/// How much of the previous cleaned chunk the next one sees.
pub const BEFORE_CHARS: usize = 400;

/// The most tokens to generate for `raw`.
pub fn max_new_tokens(raw: &str) -> u32 {
    (raw.chars().count() / 2 + 64).min(2048) as u32
}

/// The model's prompt. Key order comes from the model card: `before`, `text`, `out`.
pub fn build_prompt(raw: &str, before: Option<&str>) -> String {
    match before {
        Some(before) => format!("before: {before}\ntext: {raw}\nout:"),
        None => format!("text: {raw}\nout:"),
    }
}

/// The JSON body for `/completion`.
pub fn build_request(raw: &str, before: Option<&str>) -> serde_json::Value {
    json!({
        "prompt": build_prompt(raw, before),
        "n_predict": max_new_tokens(raw),
        "temperature": 0,
        "stop": ["\ntext:", "\nout:"],
        "cache_prompt": true,
    })
}

/// The last [`BEFORE_CHARS`] characters of `cleaned`.
pub fn before_context(cleaned: &str) -> String {
    let count = cleaned.chars().count();
    cleaned
        .chars()
        .skip(count.saturating_sub(BEFORE_CHARS))
        .collect()
}

fn ends_sentence(c: char) -> bool {
    matches!(c, '.' | '!' | '?' | '\u{2026}')
}

fn ends_cjk_sentence(c: char) -> bool {
    matches!(c, '\u{3002}' | '\u{FF01}' | '\u{FF1F}')
}

/// Splits at sentence ends, trailing spaces staying with their sentence.
fn sentences(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        let end = if ends_cjk_sentence(c) {
            true
        } else if ends_sentence(c) {
            chars.peek().is_none_or(|(_, n)| n.is_whitespace())
        } else {
            false
        };
        if !end {
            continue;
        }
        let mut stop = i + c.len_utf8();
        while let Some(&(j, n)) = chars.peek() {
            if n.is_whitespace() {
                stop = j + n.len_utf8();
                chars.next();
            } else {
                break;
            }
        }
        out.push(&text[start..stop]);
        start = stop;
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

/// Cuts `piece` into parts of at most `max` characters, at whitespace when
/// there is any.
fn hard_split(piece: &str, max: usize) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut count = 0;
    for word in piece.split_inclusive(char::is_whitespace) {
        let len = word.chars().count();
        if count + len > max && !current.is_empty() {
            parts.push(std::mem::take(&mut current));
            count = 0;
        }
        if len > max {
            let chars: Vec<char> = word.chars().collect();
            for slice in chars.chunks(max) {
                parts.push(slice.iter().collect());
            }
        } else {
            current.push_str(word);
            count += len;
        }
    }
    if !current.is_empty() {
        parts.push(current);
    }
    parts
}

/// The pieces of `raw` to clean in order: `raw` itself when it is short, else
/// chunks of at most [`CHUNK_MAX_CHARS`] characters that end at sentence ends.
pub fn split_into_chunks(raw: &str) -> Vec<String> {
    if raw.chars().count() <= CHUNK_THRESHOLD_CHARS {
        return vec![raw.to_string()];
    }
    let mut chunks: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut count = 0;
    for sentence in sentences(raw) {
        let len = sentence.chars().count();
        if len > CHUNK_MAX_CHARS {
            if !current.is_empty() {
                chunks.push(std::mem::take(&mut current));
                count = 0;
            }
            chunks.extend(hard_split(sentence, CHUNK_MAX_CHARS));
            continue;
        }
        if count + len > CHUNK_MAX_CHARS && !current.is_empty() {
            chunks.push(std::mem::take(&mut current));
            count = 0;
        }
        current.push_str(sentence);
        count += len;
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
        .into_iter()
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty())
        .collect()
}

/// Cleans `raw` with `clean_chunk`, which gets each chunk and the `before`
/// context (none for the first). The cleaned chunks are joined with a space.
pub async fn clean_chunked<F, Fut>(raw: &str, mut clean_chunk: F) -> Result<String, String>
where
    F: FnMut(String, Option<String>) -> Fut,
    Fut: std::future::Future<Output = Result<String, String>>,
{
    let mut cleaned: Vec<String> = Vec::new();
    for chunk in split_into_chunks(raw) {
        let before = cleaned.last().map(|c| before_context(c));
        let out = clean_chunk(chunk, before).await?;
        // A lost piece would silently drop part of the dictation.
        if out.trim().is_empty() {
            return Err("The Proofreading engine sent no text".to_string());
        }
        cleaned.push(out.trim().to_string());
    }
    Ok(cleaned.join(" "))
}

/// Cleans one piece through `/completion`.
pub async fn complete(
    base_url: &str,
    api_key: &str,
    raw: &str,
    before: Option<&str>,
) -> Result<String, String> {
    let body = build_request(raw, before);
    let reply = crate::llm_client::post_json(base_url, api_key, "/completion", &body).await?;
    completion_text(&reply)
}

/// The text of a `/completion` reply, unless it is empty or was cut off.
fn completion_text(reply: &serde_json::Value) -> Result<String, String> {
    let flag = |key| reply.get(key).and_then(|v| v.as_bool()) == Some(true);
    let at_limit = reply.get("stop_type").and_then(|v| v.as_str()) == Some("limit");
    if at_limit || flag("stopped_limit") || flag("truncated") {
        return Err("The Proofreading engine cut the text off".to_string());
    }
    reply
        .get("content")
        .and_then(|c| c.as_str())
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty())
        .ok_or_else(|| "The Proofreading engine sent no text".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_prompt_follows_the_model_card() {
        assert_eq!(build_prompt("um hi", None), "text: um hi\nout:");
        assert_eq!(
            build_prompt("next", Some("prev")),
            "before: prev\ntext: next\nout:"
        );
    }

    #[test]
    fn the_request_body_has_the_pinned_fields() {
        let body = build_request("hello world", None);
        assert_eq!(body["prompt"], "text: hello world\nout:");
        assert_eq!(body["n_predict"], 11 / 2 + 64);
        assert_eq!(body["temperature"], 0);
        assert_eq!(body["stop"], json!(["\ntext:", "\nout:"]));
        assert_eq!(body["cache_prompt"], true);
    }

    #[test]
    fn n_predict_is_capped_at_2048() {
        assert_eq!(max_new_tokens(&"a".repeat(10_000)), 2048);
        assert_eq!(max_new_tokens(""), 64);
    }

    #[test]
    fn short_text_is_one_chunk() {
        let text = "a. ".repeat(2000);
        assert!(text.chars().count() <= CHUNK_THRESHOLD_CHARS);
        assert_eq!(split_into_chunks(&text), vec![text]);
    }

    #[test]
    fn long_text_splits_at_sentence_ends_within_the_limit() {
        let sentence = "This is a sentence of moderate length. ";
        let text = sentence.repeat(300);
        assert!(text.chars().count() > CHUNK_THRESHOLD_CHARS);
        let chunks = split_into_chunks(&text);
        assert!(chunks.len() >= 4);
        for chunk in &chunks {
            assert!(chunk.chars().count() <= CHUNK_MAX_CHARS);
            assert!(chunk.ends_with('.'), "chunk ends mid-sentence: {chunk:?}");
        }
        let rejoined = chunks.join(" ");
        assert_eq!(rejoined, text.trim());
    }

    #[test]
    fn one_endless_sentence_is_cut_at_whitespace() {
        let text = "word ".repeat(2000);
        let chunks = split_into_chunks(&text);
        assert!(chunks.len() >= 4);
        for chunk in &chunks {
            assert!(chunk.chars().count() <= CHUNK_MAX_CHARS);
        }
    }

    #[test]
    fn before_context_is_the_last_400_chars() {
        let cleaned = "x".repeat(1000);
        assert_eq!(before_context(&cleaned).chars().count(), 400);
        assert_eq!(before_context("short"), "short");
        let multi = format!("{}{}", "a".repeat(500), "\u{00e9}".repeat(400));
        assert_eq!(before_context(&multi), "\u{00e9}".repeat(400));
    }

    #[test]
    fn later_chunks_carry_the_before_line_and_results_join_with_a_space() {
        let text = "Another fine sentence goes right here. ".repeat(400);
        let seen = std::sync::Mutex::new(Vec::<(String, Option<String>)>::new());
        let result = tauri::async_runtime::block_on(clean_chunked(&text, |chunk, before| {
            let n = seen.lock().unwrap().len();
            seen.lock().unwrap().push((chunk, before));
            async move { Ok(format!("clean{n}")) }
        }))
        .unwrap();
        let seen = seen.into_inner().unwrap();
        assert!(seen.len() >= 5);
        assert_eq!(seen[0].1, None);
        for (i, (_, before)) in seen.iter().enumerate().skip(1) {
            assert_eq!(before.as_deref(), Some(format!("clean{}", i - 1).as_str()));
        }
        let expected: Vec<String> = (0..seen.len()).map(|n| format!("clean{n}")).collect();
        assert_eq!(result, expected.join(" "));
        // The wire prompt for the second chunk has the before line first.
        let prompt = build_prompt(&seen[1].0, seen[1].1.as_deref());
        assert!(prompt.starts_with("before: clean0\ntext: "));
        assert!(prompt.ends_with("\nout:"));
    }

    #[test]
    fn an_empty_or_cut_off_piece_fails_the_whole_clean() {
        let text = "Sentence number one is here. ".repeat(400);
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let result = tauri::async_runtime::block_on(clean_chunked(&text, |_, _| {
            let first = calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 0;
            async move {
                Ok(if first {
                    String::new()
                } else {
                    "ok".to_string()
                })
            }
        }));
        assert!(result.is_err());

        assert_eq!(
            completion_text(&json!({"content": " hi "})),
            Ok("hi".into())
        );
        for bad in [
            json!({"content": ""}),
            json!({"content": "hi", "stop_type": "limit"}),
            json!({"content": "hi", "stopped_limit": true}),
            json!({"content": "hi", "truncated": true}),
        ] {
            assert!(completion_text(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_failed_chunk_fails_the_whole_clean() {
        let text = "Sentence number one is here. ".repeat(400);
        let result = tauri::async_runtime::block_on(clean_chunked(&text, |_, _| async {
            Err("boom".to_string())
        }));
        assert_eq!(result, Err("boom".to_string()));
    }
}
