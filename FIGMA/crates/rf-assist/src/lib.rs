//! The assistant panel's engine (no UI): a chat with a model that edits the open document
//! through rf's own tools (`rf-mcp-core`), in-process.
//!
//! - [`Provider`]: one model API. [`anthropic::Anthropic`] (Claude, the user's own key)
//!   implements it; tests use a mock.
//! - [`Agent`]: the conversation and a state machine the UI thread steps. Model requests
//!   run on a worker thread that wakes the UI; tool calls run on the UI thread through a
//!   [`Runner`] (the live editor). See `agent.rs`.
//! - [`Settings`]: what the panel remembers (never the key; see [`key`]).

mod agent;
pub mod anthropic;
mod context;
pub mod key;

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use agent::{Agent, Entry, Runner, LABEL_PREFIX};
pub use context::{doc_context, needs_ask, tool_defs};

/// Wakes the UI thread (the app's event loop) from the worker thread.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
    /// A tool result (`call_id`, `tool_name`).
    Tool,
}

/// A tool call the model asked for. `args` is whatever the model sent: the agent checks
/// that it is an object.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub args: Value,
}

/// One message of the conversation, in a provider-neutral shape.
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub role: Role,
    pub text: String,
    /// PNG images (user context or a render result), sent only to vision models.
    pub images: Vec<Vec<u8>>,
    /// Assistant: the tool calls it made.
    pub calls: Vec<ToolCall>,
    /// Tool result: the call it answers.
    pub call_id: String,
    pub tool_name: String,
    pub is_error: bool,
}

impl Message {
    pub fn user(text: impl Into<String>) -> Self {
        Message {
            role: Role::User,
            text: text.into(),
            images: Vec::new(),
            calls: Vec::new(),
            call_id: String::new(),
            tool_name: String::new(),
            is_error: false,
        }
    }

    pub fn assistant(text: impl Into<String>, calls: Vec<ToolCall>) -> Self {
        Message {
            role: Role::Assistant,
            calls,
            ..Message::user(text)
        }
    }

    pub fn tool(call: &ToolCall, text: impl Into<String>, is_error: bool) -> Self {
        Message {
            role: Role::Tool,
            call_id: call.id.clone(),
            tool_name: call.name.clone(),
            is_error,
            ..Message::user(text)
        }
    }
}

/// A tool as offered to the model (OpenAI-style function / Anthropic tool).
#[derive(Debug, Clone, PartialEq)]
pub struct ToolDef {
    pub name: String,
    pub description: String,
    /// JSON Schema of the arguments (an object schema).
    pub schema: Value,
}

/// One model request.
#[derive(Debug, Clone)]
pub struct Request {
    pub system: String,
    pub messages: Vec<Message>,
    pub tools: Arc<Vec<ToolDef>>,
}

/// The model's answer: text, and the tools it wants run (none = it is done).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Reply {
    pub text: String,
    pub calls: Vec<ToolCall>,
}

/// A model API. `chat` blocks (it runs on the worker thread); it should give up soon after
/// `cancel` is set, and passes streamed text to `on_text` as it arrives.
pub trait Provider: Send + Sync {
    fn chat(
        &self,
        req: &Request,
        cancel: &AtomicBool,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<Reply, String>;
}

/// The panel's settings, kept in rf's per-user folder as `assistant.json` (never the key).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The Claude model id.
    #[serde(alias = "hosted_model")]
    pub model: String,
    /// Offer every tool except file writes (default: a smaller set).
    pub all_tools: bool,
    /// Send a picture of the selection and render results (vision-capable models only).
    pub send_images: bool,
    /// Model requests per user request.
    pub max_steps: u32,
}

/// The models the settings offer; any other id can be typed.
pub const MODELS: [&str; 3] = ["claude-opus-5-5", "claude-sonnet-5-5", "claude-haiku-5-5"];
pub const DEFAULT_MODEL: &str = MODELS[1];
pub const DEFAULT_MAX_STEPS: u32 = 12;
pub const MAX_STEPS: u32 = 50;

impl Default for Settings {
    fn default() -> Self {
        Settings {
            model: DEFAULT_MODEL.into(),
            all_tools: false,
            send_images: false,
            max_steps: DEFAULT_MAX_STEPS,
        }
    }
}

impl Settings {
    /// The saved settings, or the defaults when there are none or they cannot be read.
    pub fn load(path: &Path) -> Settings {
        let mut s: Settings = std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        s.max_steps = s.max_steps.clamp(1, MAX_STEPS);
        s
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)?;
        }
        let text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(path, text)
    }

    /// The Claude provider these settings pick; `key` is the user's API key.
    pub fn provider(&self, key: Option<String>) -> Result<Arc<dyn Provider>, String> {
        let key = key.filter(|k| !k.trim().is_empty()).ok_or(NEEDS_KEY)?;
        if self.model.trim().is_empty() {
            return Err("Enter a model name in the assistant's Settings.".into());
        }
        Ok(Arc::new(anthropic::Anthropic::new(
            key.trim(),
            self.model.trim(),
        )))
    }
}

/// Shown when no API key is saved.
pub const NEEDS_KEY: &str = "An Anthropic API key is needed: create one at console.anthropic.com, then enter it under API key in the assistant's Settings.";

/// Standard base64 (for images in JSON bodies).
pub(crate) fn base64(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                s.push(A[(n >> (18 - 6 * i)) as usize & 63] as char);
            } else {
                s.push('=');
            }
        }
    }
    s
}

/// The first `max` characters of `s`, with "…" when cut.
pub(crate) fn clip(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    }
}

#[cfg(test)]
mod tests;
