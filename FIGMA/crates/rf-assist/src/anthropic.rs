//! Claude through Anthropic's Messages API with the user's own key
//! (`POST /v1/messages`, `tools` with `input_schema`, `tool_use` / `tool_result` blocks).
//! Not streamed: Stop abandons the request (its answer is ignored).

use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;

use serde_json::{json, Value};

use crate::{base64, clip, Provider, Reply, Request, Role, ToolCall};

pub const URL: &str = "https://api.anthropic.com/v1/messages";
#[cfg(not(target_arch = "wasm32"))]
const VERSION: &str = "2023-06-01";
const MAX_TOKENS: u32 = 4096;

pub struct Anthropic {
    key: String,
    model: String,
    url: String,
}

impl Anthropic {
    pub fn new(key: &str, model: &str) -> Self {
        Anthropic {
            key: key.to_string(),
            model: model.to_string(),
            url: URL.to_string(),
        }
    }

    /// Talks to `url` instead (tests).
    pub fn with_url(mut self, url: &str) -> Self {
        self.url = url.to_string();
        self
    }

    /// The request body. Consecutive messages of one role (tool results, then the next
    /// request) are merged: the API wants user and assistant turns to alternate.
    pub fn body(&self, req: &Request) -> Value {
        let mut messages: Vec<Value> = Vec::new();
        for m in &req.messages {
            let image = |png: &Vec<u8>| json!({"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": base64(png)}});
            let (role, blocks): (&str, Vec<Value>) = match m.role {
                Role::User => {
                    let mut b: Vec<Value> = m.images.iter().map(image).collect();
                    if !m.text.is_empty() {
                        b.push(json!({"type": "text", "text": m.text}));
                    }
                    ("user", b)
                }
                Role::Assistant => {
                    let mut b = Vec::new();
                    if !m.text.trim().is_empty() {
                        b.push(json!({"type": "text", "text": m.text}));
                    }
                    for c in &m.calls {
                        let input = if c.args.is_object() {
                            c.args.clone()
                        } else {
                            json!({})
                        };
                        b.push(
                            json!({"type": "tool_use", "id": c.id, "name": c.name, "input": input}),
                        );
                    }
                    ("assistant", b)
                }
                Role::Tool => {
                    let mut content = vec![
                        json!({"type": "text", "text": if m.text.is_empty() { "(no output)" } else { &m.text }}),
                    ];
                    content.extend(m.images.iter().map(image));
                    (
                        "user",
                        vec![
                            json!({"type": "tool_result", "tool_use_id": m.call_id, "content": content, "is_error": m.is_error}),
                        ],
                    )
                }
            };
            if blocks.is_empty() {
                continue;
            }
            match messages.last_mut() {
                Some(last) if last["role"] == role => {
                    if let Some(a) = last["content"].as_array_mut() {
                        a.extend(blocks);
                    }
                }
                _ => messages.push(json!({"role": role, "content": blocks})),
            }
        }
        let tools: Vec<Value> = req
            .tools
            .iter()
            .map(
                |t| json!({"name": t.name, "description": t.description, "input_schema": t.schema}),
            )
            .collect();
        json!({"model": self.model, "max_tokens": MAX_TOKENS, "system": req.system, "messages": messages, "tools": tools})
    }
}

/// The text and tool calls of a Messages API response.
pub fn parse_reply(v: &Value) -> Reply {
    let mut reply = Reply::default();
    for b in v["content"].as_array().into_iter().flatten() {
        match b["type"].as_str() {
            Some("text") => reply.text.push_str(b["text"].as_str().unwrap_or_default()),
            Some("tool_use") => reply.calls.push(ToolCall {
                id: b["id"].as_str().unwrap_or_default().to_string(),
                name: b["name"].as_str().unwrap_or_default().to_string(),
                args: b["input"].clone(),
            }),
            _ => {}
        }
    }
    reply
}

/// Shown in the browser build, which has no HTTP client of its own (and keeps no key).
pub const NOT_IN_BROWSER: &str = "The assistant panel needs the desktop app: the browser build does not send requests to Claude.";

/// POSTs the JSON `body` to `url` with the API key; returns the status and the answer's text.
#[cfg(not(target_arch = "wasm32"))]
fn post(url: &str, key: &str, body: String) -> Result<(u16, String), String> {
    let tls = ureq::tls::TlsConfig::builder()
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(tls)
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_global(Some(Duration::from_secs(300)))
        .build()
        .into();
    let resp = agent
        .post(url)
        .header("x-api-key", key)
        .header("anthropic-version", VERSION)
        .header("content-type", "application/json")
        .send(body)
        // ureq's errors never include request headers, so the key cannot leak here.
        .map_err(|e| format!("the request to Claude failed: {e}"))?;
    let status = resp.status().as_u16();
    let text = resp
        .into_body()
        .with_config()
        .limit(32 << 20)
        .read_to_string()
        .map_err(|e| format!("Claude's answer could not be read: {e}"))?;
    Ok((status, text))
}

/// The browser build sends nothing.
#[cfg(target_arch = "wasm32")]
fn post(_: &str, _: &str, _: String) -> Result<(u16, String), String> {
    Err(NOT_IN_BROWSER.into())
}

impl Provider for Anthropic {
    fn chat(
        &self,
        req: &Request,
        cancel: &AtomicBool,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<Reply, String> {
        let (status, text) = post(&self.url, &self.key, self.body(req).to_string())?;
        if cancel.load(Ordering::Relaxed) {
            return Err("stopped".into());
        }
        let v: Value = serde_json::from_str(&text).map_err(|_| {
            format!(
                "Claude answered {status} with something that is not JSON: {}",
                clip(&text, 200)
            )
        })?;
        if status != 200 {
            let msg = v["error"]["message"].as_str().unwrap_or("unknown error");
            return Err(format!("Claude answered {status}: {msg}"));
        }
        let reply = parse_reply(&v);
        if !reply.text.is_empty() {
            on_text(&reply.text);
        }
        Ok(reply)
    }
}
