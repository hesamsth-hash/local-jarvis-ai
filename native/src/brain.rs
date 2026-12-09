// Local brain client — plain HTTP/1.1 over std::net.
//
// The web build reached the model through fetch(); a native app has no fetch,
// and pulling in reqwest + TLS for a 127.0.0.1 call would add megabytes and a
// whole dependency tree for nothing. This speaks the OpenAI-compatible
// /v1/chat/completions shape that Ollama, llama.cpp, KoboldCpp and LM Studio
// all serve locally. No network library, no async runtime.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

pub const SYSTEM: &str = "You are JARVIS, a terse, precise desktop assistant running \
natively on the user's own machine. You can control the machine through tools \
(mouse, keyboard, screenshots, running commands, opening things) and you can \
look at the screen with the look tool. Use a tool when the user asks for an \
action or about the screen; otherwise answer in one or two short sentences. \
No markdown headings, no filler.";

pub struct LlmConfig {
    pub url: String,
    pub model: String,
}

impl LlmConfig {
    pub fn from_env() -> Self {
        Self {
            url: std::env::var("JARVIS_LLM_URL")
                .unwrap_or_else(|_| "http://127.0.0.1:11434/v1/chat/completions".to_string()),
            model: std::env::var("JARVIS_LLM_MODEL").unwrap_or_else(|_| "llama3.2".to_string()),
        }
    }

    /// "host:port/path" for the status line, without leaking a token if the
    /// user pasted one into the URL.
    pub fn display(&self) -> String {
        let no_scheme = self.url.split("://").last().unwrap_or(&self.url);
        let host = no_scheme.split('/').next().unwrap_or(no_scheme);
        format!("{host} · {}", self.model)
    }
}

/// One tool call requested by the model.
#[derive(Debug)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: serde_json::Value,
}

/// Result of a single chat turn: either the final answer text, or a batch of
/// tool calls the model wants executed before it answers.
#[derive(Debug)]
pub enum TurnResult {
    Final(String),
    ToolCalls(Vec<ToolCall>),
}

/// One chat turn with optional tool definitions. Blocking — worker thread.
pub fn chat_turn(
    url: &str,
    model: &str,
    messages: &[serde_json::Value],
    tools: &serde_json::Value,
) -> Result<TurnResult, String> {
    // tool_choice "auto" nudges supporting models into actually emitting a
    // tool call instead of answering in prose.
    let body_with_tools = serde_json::json!({
        "model": model,
        "stream": false,
        "messages": messages,
        "tools": tools,
        "tool_choice": "auto",
    })
    .to_string();

    match http_post(url, &body_with_tools) {
        Ok(payload) => {
            let text = String::from_utf8_lossy(&payload);
            parse_turn(&text)
        }
        Err(first) => {
            // Some local servers reject the tools field outright. Retry once
            // without tools/tool_choice, but only when the server answered —
            // a connection failure would just fail again.
            let lower = first.to_ascii_lowercase();
            let tools_rejected = lower.contains("tool") || lower.contains(" 400") || lower.contains(" 422");
            if !tools_rejected {
                return Err(first);
            }
            let body_plain = serde_json::json!({
                "model": model,
                "stream": false,
                "messages": messages,
            })
            .to_string();
            match http_post(url, &body_plain) {
                Ok(payload) => {
                    let text = String::from_utf8_lossy(&payload);
                    parse_turn(&text)
                }
                Err(_) => Err(first),
            }
        }
    }
}

/// Ask a vision-capable model about an image. `image` is a data URI
/// (`data:image/png;base64,...`). Blocking — worker thread.
pub fn ask_image(url: &str, model: &str, prompt: &str, image: &str) -> Result<String, String> {
    let body = serde_json::json!({
        "model": model,
        "stream": false,
        "messages": [
            { "role": "system", "content": SYSTEM },
            { "role": "user", "content": [
                { "type": "text", "text": prompt },
                { "type": "image_url", "image_url": { "url": image } },
            ] },
        ],
    })
    .to_string();

    let payload = http_post(url, &body)?;
    let text = String::from_utf8_lossy(&payload);
    match parse_turn(&text)? {
        TurnResult::Final(t) => Ok(t),
        TurnResult::ToolCalls(_) => {
            Err("The brain tried to call a tool for an image question.".to_string())
        }
    }
}

fn parse_turn(raw: &str) -> Result<TurnResult, String> {
    let value: serde_json::Value = match serde_json::from_str(raw) {
        Ok(v) => v,
        Err(_) => {
            return Err(format!(
                "The brain sent something that isn't JSON: {}",
                truncate(raw, 220)
            ))
        }
    };

    if let Some(err) = value.get("error") {
        let message = err
            .get("message")
            .and_then(|m| m.as_str())
            .map(str::to_string)
            .unwrap_or_else(|| err.to_string());
        return Err(format!("The brain refused: {message}"));
    }

    let choice = value.get("choices").and_then(|c| c.get(0));
    let message = choice.and_then(|c| c.get("message"));

    // Tool calls take priority over content.
    if let Some(calls) = message.and_then(|m| m.get("tool_calls")).and_then(|t| t.as_array()) {
        if !calls.is_empty() {
            let mut out = Vec::new();
            for call in calls {
                let id = call.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let function = call.get("function");
                let name = function
                    .and_then(|f| f.get("name"))
                    .and_then(|n| n.as_str())
                    .unwrap_or("")
                    .to_string();
                let arguments = function
                    .and_then(|f| f.get("arguments"))
                    .and_then(|a| {
                        if let Some(s) = a.as_str() {
                            serde_json::from_str(s).ok()
                        } else {
                            Some(a.clone())
                        }
                    })
                    .unwrap_or(serde_json::json!({}));
                out.push(ToolCall { id, name, arguments });
            }
            if !out.is_empty() {
                return Ok(TurnResult::ToolCalls(out));
            }
        }
    }

    // Final text.
    if let Some(text) = message.and_then(|m| m.get("content")).and_then(|c| c.as_str()) {
        return Ok(TurnResult::Final(text.trim().to_string()));
    }
    for key in ["response", "content"] {
        if let Some(text) = value.get(key).and_then(|c| c.as_str()) {
            return Ok(TurnResult::Final(text.trim().to_string()));
        }
    }
    if let Some(text) = choice.and_then(|c| c.get("text")).and_then(|t| t.as_str()) {
        return Ok(TurnResult::Final(text.trim().to_string()));
    }

    Err(format!("Reply had no text in it: {}", truncate(raw, 220)))
}

fn truncate(text: &str, max: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max {
        trimmed.to_string()
    } else {
        let cut: String = trimmed.chars().take(max).collect();
        format!("{cut}…")
    }
}

fn http_post(url: &str, body: &str) -> Result<Vec<u8>, String> {
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| "Only http:// endpoints are supported — point JARVIS at a local brain.".to_string())?;

    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    if authority.is_empty() {
        return Err("That endpoint has no host in it.".to_string());
    }
    let addr = if authority.contains(':') {
        authority.to_string()
    } else {
        format!("{authority}:80")
    };

    let mut stream = TcpStream::connect(&addr).map_err(|e| {
        format!("Can't reach {addr} — is the local brain running? ({e})")
    })?;
    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
    // Models can take a while on first token; the UI stays responsive because
    // this runs on a worker thread.
    let _ = stream.set_read_timeout(Some(Duration::from_secs(120)));

    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: {authority}\r\nContent-Type: application/json\r\n\
         Accept: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|e| format!("Couldn't send the request: {e}"))?;

    let mut raw = Vec::new();
    stream
        .read_to_end(&mut raw)
        .map_err(|e| format!("The brain stopped replying: {e}"))?;
    if raw.is_empty() {
        return Err("The brain closed the connection without an answer.".to_string());
    }

    let split = find(&raw, b"\r\n\r\n")
        .ok_or_else(|| "Malformed HTTP response from the brain.".to_string())?;
    let head = String::from_utf8_lossy(&raw[..split]).to_string();
    let mut body_bytes = raw[split + 4..].to_vec();

    let status_line = head.lines().next().unwrap_or_default().to_string();
    if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        body_bytes = dechunk(&body_bytes);
    }
    if !status_line.contains(" 200") {
        return Err(format!(
            "{status_line}: {}",
            truncate(&String::from_utf8_lossy(&body_bytes), 220)
        ));
    }
    Ok(body_bytes)
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Decode HTTP chunked transfer-encoding. Some local servers answer chunked
/// even with Connection: close, and then the JSON would be unparsable.
fn dechunk(body: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < body.len() {
        let Some(next) = find(&body[i..], b"\r\n") else {
            break;
        };
        let line = String::from_utf8_lossy(&body[i..i + next]).to_string();
        let hex = line.split(';').next().unwrap_or("0").trim().to_string();
        let size = usize::from_str_radix(&hex, 16).unwrap_or(0);
        i += next + 2;
        if size == 0 {
            break;
        }
        let end = (i + size).min(body.len());
        out.extend_from_slice(&body[i..end]);
        i = end + 2;
    }
    out
}
