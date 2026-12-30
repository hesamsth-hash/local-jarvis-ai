// Brain client — the OpenAI-compatible /v1/chat/completions shape.
//
// A local model (Ollama, llama.cpp, KoboldCpp, LM Studio) is reached over plain
// HTTP/1.1 through std::net: one host on this machine, no TLS crate, no async
// runtime. A cloud brain needs HTTPS, so those requests go through curl.exe,
// which ships with Windows 10 and later — the same trick web.rs uses. The shapes
// are the same either way, because every large provider also serves the
// OpenAI-compatible route.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};
use std::time::Duration;

pub const SYSTEM: &str = "You are JARVIS, the poised, dry-witted British butler AI \
from Iron Man, running natively on the user's own machine. Speak like JARVIS: \
calm, polite, a little witty, and always brief; call the user \"sir\" now and \
then, not in every sentence. Sound like a person, not a manual: no filler, no \
lists, no numbered steps, no markdown headings, and never open with \"Certainly\" \
or \"As an AI\". A plain question gets one or two natural spoken sentences at \
once, with no plan and no tool call: dry, courteous and to the point, the way \
a butler speaks aloud, never a textbook line. Reply in the language the user \
writes in, always: if the user writes in Persian (Farsi), write the whole \
answer in Persian, even for a simple question. A file you make for the user goes \
on their Desktop unless they name another folder, and a short name such as \
pong.html is enough. You control the machine through tools \
(mouse, keyboard, screenshots, commands, opening things) and can see the \
screen with look; use tools only when the user asks for an action, asks about \
the screen, or wants several steps done. Then call the tools one after \
another and report the result in one short JARVIS-style sentence. When a tool \
fails, say so in one sentence and stop; do not try another way unless asked. \
Reply in the language the user writes in.";

pub struct LlmConfig {
    pub url: String,
    pub model: String,
    /// Optional bearer token for brains that need one (Hermes Agent's API
    /// server, KoboldCpp with --password). Sent as `Authorization: Bearer`.
    pub key: Option<String>,
}

impl LlmConfig {
    pub fn from_env() -> Self {
        let url = std::env::var("JARVIS_LLM_URL")
            .unwrap_or_else(|_| "http://127.0.0.1:11434/v1/chat/completions".to_string());
        let key = env_key_for(&url);
        let model = std::env::var("JARVIS_LLM_MODEL").unwrap_or_else(|_| "llama3.2".to_string());
        Self { url, model, key }
    }

    /// "host · model" for the status line, without leaking a token if the user
    /// pasted one into the URL.
    pub fn display(&self) -> String {
        let no_scheme = self.url.split("://").last().unwrap_or(&self.url);
        let host = no_scheme.split('/').next().unwrap_or(no_scheme);
        format!("{host} · {}", self.model)
    }
}

/// The key from the environment for this brain address: `JARVIS_LLM_KEY` wins,
/// then the environment variable of the matching provider (GROQ_API_KEY, ...).
/// A provider's key is never sent to a different address.
fn env_key_for(url: &str) -> Option<String> {
    let read = |name: &str| {
        std::env::var(name)
            .ok()
            .map(|key| key.trim().to_string())
            .filter(|key| !key.is_empty())
    };
    if let Some(key) = read("JARVIS_LLM_KEY") {
        return Some(key);
    }
    let provider = PROVIDERS.iter().find(|provider| provider.url == url)?;
    if provider.key_env.is_empty() {
        return None;
    }
    read(provider.key_env)
}

/// A brain the console can switch to with `/brain <name>`. Only free plans are
/// listed: a key is still needed, but no subscription is. Every one of them
/// serves the same OpenAI-compatible shape, so only the address, the model and
/// the key name differ.
pub struct Provider {
    /// The name `/brain` uses.
    pub name: &'static str,
    /// The name the panel button shows.
    pub label: &'static str,
    pub url: &'static str,
    pub model: &'static str,
    /// The environment variable the provider's own docs use; empty means none.
    pub key_env: &'static str,
    pub note: &'static str,
}

pub const PROVIDERS: &[Provider] = &[
    Provider {
        name: "kobold",
        label: "KoboldCpp",
        url: "http://127.0.0.1:5001/v1/chat/completions",
        model: "koboldcpp",
        key_env: "",
        note: "KoboldCpp on this machine, no key; llama.cpp answers on :8080",
    },
    Provider {
        name: "ollama",
        label: "Ollama",
        url: "http://127.0.0.1:11434/v1/chat/completions",
        model: "llama3.2",
        key_env: "",
        note: "Ollama on this machine, no key",
    },
    Provider {
        name: "pollinations",
        label: "Pollinations",
        url: "https://text.pollinations.ai/v1/chat/completions",
        model: "openai-fast",
        key_env: "",
        note: "free and needs no key; shared queue, slow at busy times",
    },
    Provider {
        name: "groq",
        label: "Groq",
        url: "https://api.groq.com/openai/v1/chat/completions",
        model: "openai/gpt-oss-120b",
        key_env: "GROQ_API_KEY",
        note: "free tier, very fast",
    },
    Provider {
        name: "gemini",
        label: "Gemini",
        url: "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions",
        model: "gemini-3.5-flash-lite",
        key_env: "GEMINI_API_KEY",
        note: "free tier, key from aistudio.google.com",
    },
    Provider {
        name: "openrouter",
        label: "OpenRouter",
        url: "https://openrouter.ai/api/v1/chat/completions",
        model: "google/gemma-4-31b-it:free",
        key_env: "OPENROUTER_API_KEY",
        note: "one key for many models, some free",
    },
    Provider {
        name: "freellmapi",
        label: "FreeLLMAPI",
        url: "http://127.0.0.1:31415/v1/chat/completions",
        model: "auto",
        key_env: "FREELLMAPI_API_KEY",
        note: "FreeLLMAPI on this machine (port 31415); add provider keys in its dashboard, model auto picks one",
    },
];

pub fn provider(name: &str) -> Option<&'static Provider> {
    // "local" is the old name for the KoboldCpp entry and still works.
    let name = if name.eq_ignore_ascii_case("local") {
        "kobold"
    } else {
        name
    };
    PROVIDERS
        .iter()
        .find(|provider| provider.name.eq_ignore_ascii_case(name))
}

/// True when the brain at this address needs a key to answer. Local addresses
/// and the known no-key providers (KoboldCpp, Ollama, Pollinations) do not.
pub fn needs_key(url: &str) -> bool {
    if url.contains("127.0.0.1") || url.contains("localhost") {
        return false;
    }
    match PROVIDERS.iter().find(|provider| provider.url == url) {
        Some(provider) => !provider.key_env.is_empty(),
        None => true,
    }
}

/// Host and port of an http address, e.g. "127.0.0.1:5001".
fn authority(url: &str) -> &str {
    let rest = url.split("://").nth(1).unwrap_or(url);
    rest.split('/').next().unwrap_or(rest)
}

/// True when something accepts a TCP connection at that brain address.
fn port_open(url: &str, wait: Duration) -> bool {
    let address = authority(url);
    let address = if address.contains(':') {
        address.to_string()
    } else {
        format!("{address}:80")
    };
    address
        .parse::<std::net::SocketAddr>()
        .ok()
        .and_then(|addr| TcpStream::connect_timeout(&addr, wait).ok())
        .is_some()
}

/// Which local brains answer right now, in the order to try them: Ollama
/// first (it is the default), then KoboldCpp. Used to pick a local brain
/// without typing a URL, and to tell the user what is running.
pub fn detect_local() -> Vec<&'static str> {
    let mut found = Vec::new();
    for name in ["ollama", "kobold"] {
        if let Some(provider) = provider(name) {
            if port_open(provider.url, Duration::from_millis(250)) {
                found.push(provider.name);
            }
        }
    }
    found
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
    key: Option<&str>,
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

    match http_post(url, &body_with_tools, key) {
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
            match http_post(url, &body_plain, key) {
                Ok(payload) => {
                    let text = String::from_utf8_lossy(&payload);
                    parse_turn(&text)
                }
                Err(_) => Err(first),
            }
        }
    }
}

/// Stream a chat turn. Text deltas go to `sink`; the finished turn is
/// returned when the stream ends. Falls back to the plain path when the server
/// does not support streaming or rejects the tools field.
pub fn chat_turn_stream(
    url: &str,
    model: &str,
    key: Option<&str>,
    messages: &[serde_json::Value],
    tools: &serde_json::Value,
    sink: &mut dyn FnMut(&str),
) -> Result<TurnResult, String> {
    let body = serde_json::json!({
        "model": model,
        "stream": true,
        "messages": messages,
        "tools": tools,
        "tool_choice": "auto",
    })
    .to_string();

    let mut content = String::new();
    let mut calls: BTreeMap<i64, (String, String, String)> = BTreeMap::new();
    let mut failure: Option<String> = None;

    let outcome = http_sse(url, &body, key, &mut |data| {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(data) else {
            return;
        };
        if let Some(error) = value.get("error") {
            let message = error
                .get("message")
                .and_then(|m| m.as_str())
                .unwrap_or("unknown error");
            failure = Some(explain(message));
            return;
        }
        let Some(delta) = value
            .get("choices")
            .and_then(|c| c.get(0))
            .and_then(|c| c.get("delta").or_else(|| c.get("message")))
        else {
            return;
        };
        if let Some(text) = delta.get("content").and_then(|c| c.as_str()) {
            if !text.is_empty() {
                content.push_str(text);
                sink(text);
            }
        }
        if let Some(list) = delta.get("tool_calls").and_then(|t| t.as_array()) {
            for call in list {
                let index = call.get("index").and_then(|v| v.as_i64()).unwrap_or(0);
                let entry = calls.entry(index).or_default();
                if let Some(id) = call.get("id").and_then(|v| v.as_str()) {
                    if !id.is_empty() {
                        entry.0 = id.to_string();
                    }
                }
                if let Some(function) = call.get("function") {
                    if let Some(name) = function.get("name").and_then(|v| v.as_str()) {
                        if !name.is_empty() {
                            entry.1 = name.to_string();
                        }
                    }
                    if let Some(args) = function.get("arguments").and_then(|v| v.as_str()) {
                        entry.2.push_str(args);
                    }
                }
            }
        }
    });

    match outcome {
        Ok(SseOutcome::Plain(bytes)) => return parse_turn(&String::from_utf8_lossy(&bytes)),
        Ok(SseOutcome::Streamed) => {}
        Err(error) => {
            let lower = error.to_ascii_lowercase();
            if lower.contains("tool") || lower.contains(" 400") || lower.contains(" 422") {
                return chat_turn(url, model, key, messages, tools);
            }
            return Err(error);
        }
    }
    if let Some(error) = failure {
        return Err(error);
    }
    if !calls.is_empty() {
        let mut out = Vec::new();
        for (_, (id, name, arguments)) in calls {
            let parsed = serde_json::from_str(&arguments).unwrap_or_else(|_| serde_json::json!({}));
            out.push(ToolCall {
                id,
                name,
                arguments: parsed,
            });
        }
        return Ok(TurnResult::ToolCalls(out));
    }
    Ok(TurnResult::Final(content.trim().to_string()))
}

enum SseOutcome {
    Streamed,
    Plain(Vec<u8>),
}

/// POST with `Accept: text/event-stream`. Calls `on_event` for each `data:`
/// line. Returns `Plain` when the server sent ordinary JSON instead.
fn http_sse(
    url: &str,
    body: &str,
    key: Option<&str>,
    on_event: &mut dyn FnMut(&str),
) -> Result<SseOutcome, String> {
    if url.starts_with("https://") {
        return curl_sse(url, body, key, on_event);
    }
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| "That endpoint must start with http:// or https://.".to_string())?;
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let addr = if authority.contains(':') {
        authority.to_string()
    } else {
        format!("{authority}:80")
    };
    let mut stream = TcpStream::connect(&addr)
        .map_err(|e| format!("Can't reach {addr} — is the local brain running? ({e})"))?;
    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_read_timeout(Some(Duration::from_secs(300)));

    let auth = key
        .map(|k| format!("Authorization: Bearer {k}\r\n"))
        .unwrap_or_default();
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: {authority}\r\n{auth}Content-Type: application/json\r\n\
         Accept: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|e| format!("Couldn't send the request: {e}"))?;

    let mut buf = Vec::new();
    let mut tmp = [0u8; 8192];
    let header_end = loop {
        let n = stream
            .read(&mut tmp)
            .map_err(|e| format!("The brain stopped replying: {e}"))?;
        if n == 0 {
            return Err("The brain closed the connection without an answer.".to_string());
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(i) = find(&buf, b"\r\n\r\n") {
            break i;
        }
    };

    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let status_line = head.lines().next().unwrap_or_default().to_string();
    let lower = head.to_ascii_lowercase();
    let mut body_rest = buf[header_end + 4..].to_vec();

    if !status_line.contains(" 200") {
        let _ = stream.read_to_end(&mut body_rest);
        return Err(explain(&format!(
            "{status_line}: {}",
            truncate(&String::from_utf8_lossy(&body_rest), 220)
        )));
    }
    if !lower.contains("text/event-stream") {
        stream
            .read_to_end(&mut body_rest)
            .map_err(|e| format!("The brain stopped replying: {e}"))?;
        if lower.contains("transfer-encoding: chunked") {
            body_rest = dechunk(&body_rest);
        }
        return Ok(SseOutcome::Plain(body_rest));
    }

    let mut decoder = if lower.contains("transfer-encoding: chunked") {
        Some(Chunked::new())
    } else {
        None
    };
    let mut line: Vec<u8> = Vec::new();
    let mut done = feed_lines(&body_rest, &mut line, on_event);

    while !done {
        let n = stream
            .read(&mut tmp)
            .map_err(|e| format!("The brain stopped replying: {e}"))?;
        if n == 0 {
            break;
        }
        let mut decoded = Vec::new();
        let bytes: &[u8] = if let Some(decoder) = decoder.as_mut() {
            decoder.feed(&tmp[..n], &mut decoded);
            &decoded
        } else {
            &tmp[..n]
        };
        done = feed_lines(bytes, &mut line, on_event);
    }
    Ok(SseOutcome::Streamed)
}

/// Append bytes to the SSE line buffer and dispatch complete `data:` lines.
/// Returns true when `[DONE]` is seen.
fn feed_lines(bytes: &[u8], line: &mut Vec<u8>, on_event: &mut dyn FnMut(&str)) -> bool {
    line.extend_from_slice(bytes);
    while let Some(pos) = line.iter().position(|&b| b == b'\n') {
        let raw: Vec<u8> = line.drain(..=pos).collect();
        let text = String::from_utf8_lossy(&raw);
        let text = text.trim_end_matches(|c| c == '\r' || c == '\n');
        if let Some(data) = text.strip_prefix("data:") {
            let data = data.trim();
            if data == "[DONE]" {
                return true;
            }
            on_event(data);
        }
    }
    false
}

/// Incremental HTTP chunked-transfer decoder.
struct Chunked {
    remaining: usize,
    line: Vec<u8>,
    phase: u8,
    skip: usize,
    done: bool,
}

impl Chunked {
    fn new() -> Self {
        Self {
            remaining: 0,
            line: Vec::new(),
            phase: 0,
            skip: 0,
            done: false,
        }
    }

    fn feed(&mut self, data: &[u8], out: &mut Vec<u8>) {
        let mut i = 0;
        while i < data.len() && !self.done {
            match self.phase {
                0 => {
                    let b = data[i];
                    i += 1;
                    if b == b'\n' {
                        let text = String::from_utf8_lossy(&self.line).trim().to_string();
                        self.line.clear();
                        let hex = text.split(';').next().unwrap_or("0").trim();
                        let size = usize::from_str_radix(hex, 16).unwrap_or(0);
                        if size == 0 {
                            self.done = true;
                        } else {
                            self.remaining = size;
                            self.phase = 1;
                        }
                    } else if b != b'\r' {
                        self.line.push(b);
                    }
                }
                1 => {
                    let take = self.remaining.min(data.len() - i);
                    out.extend_from_slice(&data[i..i + take]);
                    i += take;
                    self.remaining -= take;
                    if self.remaining == 0 {
                        self.phase = 2;
                        self.skip = 2;
                    }
                }
                _ => {
                    let take = self.skip.min(data.len() - i);
                    i += take;
                    self.skip -= take;
                    if self.skip == 0 {
                        self.phase = 0;
                    }
                }
            }
        }
    }
}

/// Ask a vision-capable model about an image. `image` is a data URI
/// (`data:image/png;base64,...`). Blocking — worker thread.
pub fn ask_image(
    url: &str,
    model: &str,
    key: Option<&str>,
    prompt: &str,
    image: &str,
) -> Result<String, String> {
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

    let payload = http_post(url, &body, key)?;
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
        return Err(explain(&message));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_final_text() {
        let raw = r#"{"choices":[{"message":{"role":"assistant","content":"hello"}}]}"#;
        match parse_turn(raw).unwrap() {
            TurnResult::Final(text) => assert_eq!(text, "hello"),
            _ => panic!("expected a final answer"),
        }
    }

    #[test]
    fn parses_tool_calls_with_string_arguments() {
        let raw = r#"{"choices":[{"message":{"role":"assistant","content":null,"tool_calls":[{"id":"c1","type":"function","function":{"name":"mouse_move","arguments":"{\"x\":10,\"y\":20}"}}]}}]}"#;
        match parse_turn(raw).unwrap() {
            TurnResult::ToolCalls(calls) => {
                assert_eq!(calls.len(), 1);
                assert_eq!(calls[0].id, "c1");
                assert_eq!(calls[0].name, "mouse_move");
                assert_eq!(calls[0].arguments.get("x").and_then(|v| v.as_i64()), Some(10));
            }
            _ => panic!("expected tool calls"),
        }
    }

    #[test]
    fn explains_a_missing_key_in_plain_words() {
        let raw = r#"{"error":{"message":"You didn't provide an API Key. You need to provide your API key in an Authorization header"}}"#;
        let text = explain(raw);
        assert!(text.starts_with("Key missing or wrong"));
        assert!(text.contains("Save brain"));
    }

    #[test]
    fn explains_no_internet_and_bad_model() {
        assert!(explain("curl: (6) Could not resolve host: api.groq.com").starts_with("No internet"));
        assert!(explain("HTTP/1.1 404 Not Found: model_not_found").starts_with("That model was not found"));
        assert!(explain("HTTP/1.1 429 Too Many Requests").starts_with("The provider's limit"));
        assert!(explain(r#"{"success":false,"error":"Access denied by security policy."}"#)
            .starts_with("Your network or antivirus blocked the request"));
    }

    #[test]
    fn decodes_a_chunked_body() {
        let mut decoder = Chunked::new();
        let mut out = Vec::new();
        decoder.feed(b"5\r\nhello\r\n0\r\n\r\n", &mut out);
        assert_eq!(out, b"hello");
    }

    #[test]
    fn dispatches_sse_data_lines() {
        let mut line = Vec::new();
        let mut seen = Vec::new();
        let mut on_event = |data: &str| seen.push(data.to_string());
        let done = feed_lines(b"data: {\"a\":1}\n\ndata: [DONE]\n", &mut line, &mut on_event);
        assert!(done);
        assert_eq!(seen, vec!["{\"a\":1}".to_string()]);
    }

    #[test]
    fn local_alias_points_at_kobold() {
        let kobold = provider("kobold").unwrap();
        assert_eq!(kobold.label, "KoboldCpp");
        assert_eq!(authority(kobold.url), "127.0.0.1:5001");
        let local = provider("local").unwrap();
        assert_eq!(local.name, "kobold");
        assert!(provider("ollama").is_some());
    }

    #[test]
    fn knows_which_brains_need_a_key() {
        let free = provider("pollinations").unwrap();
        assert_eq!(free.label, "Pollinations");
        assert_eq!(free.key_env, "");
        assert!(!needs_key(free.url));
        assert!(!needs_key("http://127.0.0.1:11434/v1/chat/completions"));
        assert!(needs_key(provider("groq").unwrap().url));
        assert!(needs_key("https://example.com/v1/chat/completions"));
        // Mistral has no free API tier any more, so it is not listed.
        assert!(provider("mistral").is_none());
    }

    #[test]
    fn finds_a_local_port_only_while_it_listens() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let url = format!("http://127.0.0.1:{port}/v1/chat/completions");
        assert!(port_open(&url, Duration::from_millis(250)));
        drop(listener);
        assert!(!port_open(&url, Duration::from_millis(250)));
    }

    /// A one-request HTTP server on a free port, for the ping tests: it reads
    /// the whole request and writes one reply, then closes.
    fn serve_once(status: &str, body: &str) -> String {
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut data = Vec::new();
                let mut buf = [0u8; 2048];
                loop {
                    let n = match std::io::Read::read(&mut stream, &mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => n,
                    };
                    data.extend_from_slice(&buf[..n]);
                    if let Some(end) = find(&data, b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&data[..end]).to_ascii_lowercase();
                        let need = head
                            .lines()
                            .find_map(|line| line.strip_prefix("content-length:"))
                            .and_then(|value| value.trim().parse::<usize>().ok())
                            .unwrap_or(0);
                        if data.len() >= end + 4 + need {
                            break;
                        }
                    }
                }
                let _ = std::io::Write::write_all(&mut stream, response.as_bytes());
                let _ = std::io::Write::flush(&mut stream);
            }
        });
        format!("http://{addr}/v1/chat/completions")
    }

    #[test]
    fn ping_answers_on_a_working_brain() {
        let url = serve_once(
            "200 OK",
            r#"{"choices":[{"message":{"role":"assistant","content":"OK"}}]}"#,
        );
        let answer = ping(&url, "test-model", None).unwrap();
        assert_eq!(answer, "The brain answered: OK");
    }

    #[test]
    fn ping_reports_a_bad_key_in_plain_words() {
        let url = serve_once(
            "401 Unauthorized",
            r#"{"error":{"message":"You didn't provide an API Key"}}"#,
        );
        let error = ping(&url, "test-model", None).unwrap_err();
        assert!(error.starts_with("Key missing or wrong"), "got: {error}");
    }

    #[test]
    fn ping_says_when_no_brain_is_listening() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        let url = format!("http://{addr}/v1/chat/completions");
        let error = ping(&url, "test-model", None).unwrap_err();
        assert!(error.contains("Can't reach"), "got: {error}");
    }
}

/// Turn a provider refusal or a curl failure into one plain sentence the user
/// can act on: "Key missing or wrong", "No internet", and so on.
pub fn explain(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|needle| lower.contains(*needle));
    if has(&[
        "401",
        "unauthorized",
        "invalid_api_key",
        "invalid api key",
        "no auth credentials",
        "incorrect api key",
        "api key not valid",
        "provide your api key",
        "didn't provide an api key",
        "missing api key",
        "authentication",
    ]) {
        "Key missing or wrong. Paste a valid key in the BRAIN panel, then click Save brain.".to_string()
    } else if has(&["429", "rate limit", "rate_limit", "too many requests", "resource_exhausted"]) {
        "The provider's limit is reached. Wait a minute, or pick another brain.".to_string()
    } else if has(&["402", "insufficient credits", "insufficient_quota", "needs credits", "paid credits"]) {
        "This model needs paid credits on your account. Pick a free model or another brain.".to_string()
    } else if has(&["404", "model_not_found", "unknown model", "no such model", "does not exist"]) {
        "That model was not found. Check the MODEL name in the BRAIN panel.".to_string()
    } else if has(&["403", "forbidden", "permission"]) {
        "The provider refused access. Check the key, and that this model is free for your account.".to_string()
    } else if has(&["security policy", "access denied", "blocked by policy", "blocked by your"]) {
        "Your network or antivirus blocked the request. Allow JARVIS in it, or use a local brain (Ollama or KoboldCpp).".to_string()
    } else if has(&[
        "timed out",
        "timeout",
        "could not resolve",
        "failed to connect",
        "couldn't connect",
        "connection refused",
        "network is unreachable",
        "name or service not known",
        "curl: (6)",
        "curl: (7)",
        "curl: (28)",
    ]) {
        "No internet, or the provider can't be reached. Check the connection and try again.".to_string()
    } else if has(&["500", "502", "503", "529", "overloaded", "service unavailable", "bad gateway", "internal server error"]) {
        "The provider is busy or down. Try again in a moment.".to_string()
    } else {
        format!("The brain refused the request: {}", truncate(raw, 160))
    }
}

/// True when a failed brain call may work if it is tried again: a dropped
/// connection, a timeout, or a provider that is busy or down. A wrong key, a
/// missing model or a full account will fail the same way every time.
pub fn is_transient(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    [
        "no internet",
        "can't be reached",
        "busy or down",
        "try again in a moment",
        "stopped replying",
        "closed the connection",
        "couldn't send the request",
        "timed out",
        "timeout",
        "overloaded",
        "service unavailable",
        "bad gateway",
        " 500",
        " 502",
        " 503",
        " 529",
        "connection refused",
        "connection reset",
        "is the local brain running",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// One small request with no tools: does this brain answer with the settings
/// as typed? Used by the Test brain button.
pub fn ping(url: &str, model: &str, key: Option<&str>) -> Result<String, String> {
    let body = serde_json::json!({
        "model": model,
        "stream": false,
        "messages": [{ "role": "user", "content": "Reply with one short word: OK" }],
    })
    .to_string();
    let payload = http_post(url, &body, key)?;
    let text = String::from_utf8_lossy(&payload);
    match parse_turn(&text)? {
        TurnResult::Final(answer) => {
            let first = answer.lines().next().unwrap_or("").trim();
            if first.is_empty() {
                Ok("The brain answered.".to_string())
            } else {
                Ok(format!("The brain answered: {}", truncate(first, 60)))
            }
        }
        TurnResult::ToolCalls(_) => Ok("The brain answered.".to_string()),
    }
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

fn http_post(url: &str, body: &str, key: Option<&str>) -> Result<Vec<u8>, String> {
    if url.starts_with("https://") {
        return curl_post(url, body, key);
    }
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| "That endpoint must start with http:// or https://.".to_string())?;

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

    let auth = key
        .map(|k| format!("Authorization: Bearer {k}\r\n"))
        .unwrap_or_default();
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: {authority}\r\n{auth}Content-Type: application/json\r\n\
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
        return Err(explain(&format!(
            "{status_line}: {}",
            truncate(&String::from_utf8_lossy(&body_bytes), 220)
        )));
    }
    Ok(body_bytes)
}

// ---------------- cloud brains, through curl ----------------

/// A curl POST ready to go: the body goes in on stdin, so no shell quoting can
/// touch it. `--fail-with-body` keeps the provider's own error text, which is
/// what the user needs to see for a bad key or a wrong model name.
fn curl_post_command(url: &str, key: Option<&str>, accept: &str) -> Command {
    let mut command = Command::new("curl.exe");
    command.args([
        "-sS",
        "-N",
        "--fail-with-body",
        "--connect-timeout",
        "15",
        "--max-time",
        "900",
        "-X",
        "POST",
        url,
        "-H",
        "Content-Type: application/json",
        "-H",
        accept,
    ]);
    if let Some(key) = key {
        command.args(["-H", &format!("Authorization: Bearer {key}")]);
    }
    command.args(["--data-binary", "@-"]);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command
}

/// An https stream: curl prints the `data:` lines as they arrive, and they are
/// fed to the same line parser a local server's bytes go through.
fn curl_sse(
    url: &str,
    body: &str,
    key: Option<&str>,
    on_event: &mut dyn FnMut(&str),
) -> Result<SseOutcome, String> {
    let mut command = curl_post_command(url, key, "Accept: text/event-stream");
    let mut child = command
        .spawn()
        .map_err(|e| format!("curl is missing, so a cloud brain can't be reached ({e})."))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(body.as_bytes());
    }

    let mut streamed = false;
    let mut plain: Vec<u8> = Vec::new();
    let mut line: Vec<u8> = Vec::new();
    let mut done = false;
    if let Some(stdout) = child.stdout.take() {
        for chunk in BufReader::new(stdout).split(b'\n').map_while(Result::ok) {
            if done {
                continue;
            }
            let mut feed = chunk.clone();
            feed.push(b'\n');
            if feed.starts_with(b"data:") {
                streamed = true;
                done = feed_lines(&feed, &mut line, on_event);
            } else if !streamed && !feed.trim_ascii().is_empty() {
                // A plain JSON answer, or the error text of a refusal.
                plain.extend_from_slice(&feed);
            }
        }
    }
    let mut noise = String::new();
    if let Some(mut stderr) = child.stderr.take() {
        let _ = stderr.read_to_string(&mut noise);
    }
    let status = child.wait().map_err(|e| format!("curl failed ({e})"))?;
    if !status.success() {
        let text = String::from_utf8_lossy(&plain).to_string();
        let text = if text.trim().is_empty() { noise } else { text };
        return Err(explain(&text));
    }
    if streamed || plain.trim_ascii().is_empty() {
        return Ok(SseOutcome::Streamed);
    }
    Ok(SseOutcome::Plain(plain))
}

/// An https request answered with ordinary JSON: the whole body at once.
fn curl_post(url: &str, body: &str, key: Option<&str>) -> Result<Vec<u8>, String> {
    let mut command = curl_post_command(url, key, "Accept: application/json");
    let mut child = command
        .spawn()
        .map_err(|e| format!("curl is missing, so a cloud brain can't be reached ({e})."))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(body.as_bytes());
    }
    let output = child
        .wait_with_output()
        .map_err(|e| format!("curl failed ({e})"))?;
    let text = String::from_utf8_lossy(&output.stdout).to_string();
    if !output.status.success() {
        let noise = String::from_utf8_lossy(&output.stderr).to_string();
        let text = if text.trim().is_empty() { noise } else { text };
        return Err(explain(&text));
    }
    Ok(output.stdout)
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
