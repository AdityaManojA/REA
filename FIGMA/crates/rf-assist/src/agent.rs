//! The agent loop as a state machine the UI thread steps.
//!
//! `send` adds the user's request (with the document context) and starts a model request on
//! a worker thread, which wakes the UI as text streams in and when the reply is complete.
//! `step` (UI thread) picks the reply up; when it asks for tools they run right there,
//! through the [`Runner`], on the live editor; their results go back to the model in the
//! next request. The turn ends when the model answers without tools, after `max_steps`
//! requests, on Stop, or when the model is stuck (the same failing call 3 times, malformed
//! calls twice in a row).
//!
//! Undo: every tool call is its own labelled group (`rf-mcp-core`); after each one the
//! steps this request made are merged into ONE step labelled after the request, so a single
//! Ctrl+Z undoes it. If the user edits in between, the request's later edits start a new step
//! rather than swallowing the user's.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;

use rf_editor::Editor;
use rf_mcp_core::{format_id, Content, ToolOutput};
use serde_json::{json, Value};

use crate::context::{doc_context, needs_ask, tool_defs};
use crate::{clip, Message, Provider, Reply, Request, Settings, ToolCall, ToolDef, Wake};

/// Prepended to the undo label of the assistant's edits (as the live MCP server's).
pub const LABEL_PREFIX: &str = "Assistant: ";
/// The same failing call this many times stops the turn.
const SAME_FAILURE_LIMIT: u32 = 3;
/// Tool output sent back to the model, in characters.
const RESULT_CHARS: usize = 8000;

const SYSTEM: &str = "You are the assistant inside rf, a vector design editor. You change the open document only by \
calling the tools you are given; every change appears live, and the user can undo your whole request with one Ctrl+Z.\n\
- Each request ends with a [Document context]: the current page, the selection and the layers with their ids \
(like \"1:23\"). \"This\" or \"these\" means the selection.\n\
- Coordinates are world pixels, origin at the top-left, y grows downward.\n\
- Use ids from the context or from get_tree; never invent ids.\n\
- Prefer one batch call for several edits.\n\
- If a call fails, read the error and its hint, fix the arguments and try again; never repeat the same failing call.\n\
- You cannot save, export or open files.\n\
- When you are done, say in one or two short sentences what you changed. If the request is unclear, ask instead of guessing.";

/// The live document as the agent uses it (the app's editor; a test editor).
pub trait Runner {
    fn editor(&mut self) -> &mut Editor;
    /// Runs one tool (`call_tool` in `Mode::Live`, undo labels prefixed with `LABEL_PREFIX`).
    fn call(&mut self, name: &str, args: Value) -> ToolOutput;
}

/// One line of the conversation as the panel shows it.
#[derive(Debug, Clone, PartialEq)]
pub enum Entry {
    User(String),
    /// The model's text.
    Text(String),
    Tool {
        name: String,
        args: String,
        result: String,
        error: bool,
    },
    Error(String),
    Notice(String),
}

enum Msg {
    Text(String),
    Done(Result<Reply, String>),
}

enum State {
    Idle,
    Waiting {
        rx: Receiver<Msg>,
        cancel: Arc<AtomicBool>,
    },
    /// Tool calls waiting for the user's Allow / Deny (the first one needs it).
    Ask {
        calls: VecDeque<ToolCall>,
        reason: String,
    },
}

#[derive(Default)]
struct Turn {
    /// The request's undo label.
    label: String,
    steps: u32,
    max_steps: u32,
    send_images: bool,
    /// Undo history length right after the request's merged step.
    undo_len: Option<usize>,
    failures: HashMap<String, u32>,
    /// The last reply had malformed calls (one retry allowed).
    malformed: bool,
    /// The user allowed the next call.
    allowed: bool,
}

pub struct Agent {
    wake: Wake,
    provider: Option<Arc<dyn Provider>>,
    tools: Arc<Vec<ToolDef>>,
    history: Vec<Message>,
    entries: Vec<Entry>,
    /// The reply streaming in.
    streaming: String,
    state: State,
    turn: Turn,
}

impl Agent {
    pub fn new(wake: Wake) -> Self {
        Agent {
            wake,
            provider: None,
            tools: Arc::new(Vec::new()),
            history: Vec::new(),
            entries: Vec::new(),
            streaming: String::new(),
            state: State::Idle,
            turn: Turn::default(),
        }
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The model's text so far while a reply streams in.
    pub fn streaming(&self) -> &str {
        &self.streaming
    }

    /// A request is in progress (waiting for the model, or for the user's answer).
    pub fn is_busy(&self) -> bool {
        !matches!(self.state, State::Idle)
    }

    pub fn is_waiting(&self) -> bool {
        matches!(self.state, State::Waiting { .. })
    }

    /// Why the agent waits for Allow / Deny.
    pub fn asking(&self) -> Option<&str> {
        match &self.state {
            State::Ask { reason, .. } => Some(reason),
            _ => None,
        }
    }

    /// Shows an error that is not from a request (no model picked, no key).
    pub fn note_error(&mut self, msg: impl Into<String>) {
        self.entries.push(Entry::Error(msg.into()));
    }

    /// Starts a request. False when busy or `text` is empty.
    pub fn send(
        &mut self,
        runner: &mut dyn Runner,
        provider: Arc<dyn Provider>,
        settings: &Settings,
        text: &str,
    ) -> bool {
        let text = text.trim();
        if self.is_busy() || text.is_empty() {
            return false;
        }
        self.provider = Some(provider);
        self.tools = Arc::new(tool_defs(settings.all_tools));
        self.turn = Turn {
            label: format!("{LABEL_PREFIX}{}", clip(text, 40)),
            max_steps: settings.max_steps.max(1),
            send_images: settings.send_images,
            ..Turn::default()
        };
        self.entries.push(Entry::User(text.to_string()));
        let mut msg = Message::user(format!(
            "{text}\n\n[Document context]\n{}",
            doc_context(runner.editor())
        ));
        if settings.send_images {
            if let Some(id) = runner.editor().selection().first().copied() {
                msg.images = pngs(&runner.call("render", json!({"node": format_id(id)})));
            }
        }
        self.history.push(msg);
        self.request();
        true
    }

    /// Picks up the worker's progress and runs tool calls. True when something changed.
    pub fn step(&mut self, runner: &mut dyn Runner) -> bool {
        let State::Waiting { rx, .. } = &self.state else {
            return false;
        };
        let mut changed = false;
        let done = loop {
            match rx.try_recv() {
                Ok(Msg::Text(t)) => {
                    self.streaming.push_str(&t);
                    changed = true;
                }
                Ok(Msg::Done(r)) => break r,
                Err(TryRecvError::Empty) => return changed,
                Err(TryRecvError::Disconnected) => {
                    break Err("the request ended without an answer".into())
                }
            }
        };
        self.state = State::Idle;
        self.streaming.clear();
        self.reply(runner, done);
        true
    }

    /// The user's answer to `asking`: run the call, or tell the model it was not allowed.
    pub fn answer(&mut self, runner: &mut dyn Runner, allow: bool) {
        let State::Ask { mut calls, reason } = std::mem::replace(&mut self.state, State::Idle)
        else {
            return;
        };
        if allow {
            self.turn.allowed = true;
        } else if let Some(call) = calls.pop_front() {
            self.entries
                .push(Entry::Notice(format!("Not allowed: {reason}")));
            self.result(&call, &format!("error: the user did not allow this call ({reason})\nhint: do something else or ask the user"), Vec::new(), true);
        }
        self.run_calls(runner, calls);
    }

    /// Ends the request now; what it changed so far stays (one undo step).
    pub fn stop(&mut self) {
        match std::mem::replace(&mut self.state, State::Idle) {
            State::Idle => return,
            State::Waiting { cancel, .. } => cancel.store(true, Ordering::Relaxed),
            State::Ask { calls, .. } => {
                for c in calls {
                    self.result(
                        &c,
                        "error: stopped by the user before this ran",
                        Vec::new(),
                        true,
                    );
                }
            }
        }
        self.streaming.clear();
        self.entries.push(Entry::Notice("Stopped.".into()));
    }

    /// Forgets the conversation.
    pub fn new_chat(&mut self) {
        self.stop();
        self.history.clear();
        self.entries.clear();
    }

    fn request(&mut self) {
        if self.turn.steps >= self.turn.max_steps {
            self.entries.push(Entry::Notice(format!(
                "Stopped after {} model steps. Say \"continue\" to go on.",
                self.turn.max_steps
            )));
            return;
        }
        let Some(provider) = self.provider.clone() else {
            return;
        };
        self.turn.steps += 1;
        let req = Request {
            system: SYSTEM.to_string(),
            messages: self.history.clone(),
            tools: self.tools.clone(),
        };
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let (stop, wake) = (cancel.clone(), self.wake.clone());
        let work = move || {
            let r = provider.chat(&req, &stop, &mut |t| {
                _ = tx.send(Msg::Text(t.to_string()));
                wake();
            });
            _ = tx.send(Msg::Done(r));
            wake();
        };
        // The browser has no threads; its provider answers at once (`NOT_IN_BROWSER`).
        #[cfg(not(target_arch = "wasm32"))]
        std::thread::spawn(work);
        #[cfg(target_arch = "wasm32")]
        work();
        self.state = State::Waiting { rx, cancel };
    }

    fn reply(&mut self, runner: &mut dyn Runner, r: Result<Reply, String>) {
        let mut reply = match r {
            Ok(r) => r,
            Err(e) => {
                self.entries.push(Entry::Error(e));
                return;
            }
        };
        // Some local models write the call as JSON text instead of a tool call.
        if reply.calls.is_empty() {
            if let Some(c) = text_call(&reply.text, &self.tools) {
                reply = Reply {
                    text: String::new(),
                    calls: vec![c],
                };
            }
        }
        if !reply.text.trim().is_empty() {
            self.entries
                .push(Entry::Text(reply.text.trim().to_string()));
        }
        self.history
            .push(Message::assistant(reply.text, reply.calls.clone()));
        if !reply.calls.is_empty() {
            self.run_calls(runner, reply.calls.into());
        }
    }

    /// Runs `calls` in order, then asks the model again; pauses for the user when a call
    /// needs it, and ends the turn when the model is stuck.
    fn run_calls(&mut self, runner: &mut dyn Runner, mut calls: VecDeque<ToolCall>) {
        let mut malformed = false;
        while let Some(call) = calls.pop_front() {
            let problem = if !self.tools.iter().any(|t| t.name == call.name) {
                let names: Vec<&str> = self.tools.iter().map(|t| t.name.as_str()).collect();
                Some(format!(
                    "error: unknown tool {:?}\nhint: use one of {}",
                    clip(&call.name, 40),
                    names.join(", ")
                ))
            } else if !(call.args.is_object() || call.args.is_null()) {
                Some(format!("error: the arguments of {} are not a JSON object\nhint: pass an object that matches the tool's input schema", call.name))
            } else {
                None
            };
            if let Some(p) = problem {
                malformed = true;
                self.result(&call, &p, Vec::new(), true);
                continue;
            }
            let args = if call.args.is_null() {
                json!({})
            } else {
                call.args.clone()
            };
            if !std::mem::take(&mut self.turn.allowed) {
                if let Some(reason) = needs_ask(runner.editor(), &call.name, &args) {
                    calls.push_front(call);
                    self.state = State::Ask { calls, reason };
                    return;
                }
            }
            let out = self.run_one(runner, &call.name, args);
            let text: Vec<&str> = out
                .content
                .iter()
                .filter_map(|c| {
                    if let Content::Text(t) = c {
                        Some(t.as_str())
                    } else {
                        None
                    }
                })
                .collect();
            self.result(&call, &text.join("\n"), pngs(&out), out.is_error);
            if out.is_error {
                let n = self
                    .turn
                    .failures
                    .entry(format!("{} {}", call.name, call.args))
                    .or_default();
                *n += 1;
                if *n >= SAME_FAILURE_LIMIT {
                    for c in calls {
                        self.result(
                            &c,
                            "error: not run (the request was stopped)",
                            Vec::new(),
                            true,
                        );
                    }
                    self.entries.push(Entry::Error(format!(
                        "The model repeated the same failing call ({}) {SAME_FAILURE_LIMIT} times, so the request was stopped. Try rephrasing it, or pick a stronger model.",
                        call.name
                    )));
                    return;
                }
            }
        }
        if malformed && std::mem::replace(&mut self.turn.malformed, true) {
            self.entries.push(Entry::Error(
                "The model keeps sending malformed tool calls, so the request was stopped. Pick a model that supports tool calling (for example qwen2.5 or llama3.1).".into(),
            ));
            return;
        }
        self.turn.malformed = malformed;
        self.request();
    }

    /// Runs one tool and folds its undo step into the request's step.
    fn run_one(&mut self, runner: &mut dyn Runner, name: &str, args: Value) -> ToolOutput {
        let ed = runner.editor();
        let before = ed.undo_len();
        let joins =
            self.turn.undo_len == Some(before) && ed.undo_label() == Some(self.turn.label.as_str());
        let out = runner.call(name, args);
        let ed = runner.editor();
        if ed.undo_len() == before + 1
            && ed.merge_last_steps(if joins { 2 } else { 1 }, &self.turn.label)
        {
            self.turn.undo_len = Some(ed.undo_len());
        }
        out
    }

    /// Records a tool result for the panel and for the model.
    fn result(&mut self, call: &ToolCall, text: &str, images: Vec<Vec<u8>>, error: bool) {
        let shown = if images.is_empty() {
            clip(text, 4000)
        } else {
            format!("[image] {}", clip(text, 4000))
        };
        self.entries.push(Entry::Tool {
            name: call.name.clone(),
            args: clip(&call.args.to_string(), 2000),
            result: shown,
            error,
        });
        let mut m = Message::tool(call, clip(text, RESULT_CHARS), error);
        if !images.is_empty() {
            if self.turn.send_images {
                m.images = images;
            } else {
                m.text.push_str(
                    "\n(the image was not sent: images are off in the assistant's settings)",
                );
            }
        }
        self.history.push(m);
    }
}

fn pngs(out: &ToolOutput) -> Vec<Vec<u8>> {
    if out.is_error {
        return Vec::new();
    }
    out.content
        .iter()
        .filter_map(|c| {
            if let Content::Png(p) = c {
                Some(p.clone())
            } else {
                None
            }
        })
        .collect()
}

/// A tool call written as text: `{"name": ..., "arguments": {...}}` (or `parameters`),
/// possibly in a code fence, naming an offered tool.
fn text_call(text: &str, tools: &[ToolDef]) -> Option<ToolCall> {
    let t = text
        .trim()
        .trim_start_matches("```json")
        .trim_start_matches("```")
        .trim_end_matches("```")
        .trim();
    let v: Value = serde_json::from_str(t).ok()?;
    let name = v["name"]
        .as_str()
        .filter(|n| tools.iter().any(|t| t.name == *n))?;
    let args = v
        .get("arguments")
        .or_else(|| v.get("parameters"))
        .cloned()
        .unwrap_or_else(|| json!({}));
    Some(ToolCall {
        id: "call_text".into(),
        name: name.to_string(),
        args,
    })
}
