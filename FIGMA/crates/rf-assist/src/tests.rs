use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rf_editor::Editor;
use rf_mcp_core::{call_tool, Ctx, Headless, Mode, ToolOutput};
use rf_model::Document;
use serde_json::{json, Value};

use super::*;

struct TestRunner {
    ed: Editor,
    host: Headless,
}

impl TestRunner {
    fn new() -> Self {
        TestRunner {
            ed: Editor::new(Document::new(1)),
            host: Headless::default(),
        }
    }

    fn rect(&mut self, x: f64) -> String {
        let out = self.call(
            "create",
            json!({"kind": "rect", "x": x, "y": 0, "w": 10, "h": 10}),
        );
        assert!(!out.is_error, "{}", out.text());
        serde_json::from_str::<Value>(out.text()).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string()
    }

    fn exists(&self, id: &str) -> bool {
        self.ed
            .doc()
            .get(rf_mcp_core::parse_id(id).unwrap())
            .is_some()
    }
}

impl Runner for TestRunner {
    fn editor(&mut self) -> &mut Editor {
        &mut self.ed
    }

    fn call(&mut self, name: &str, args: Value) -> ToolOutput {
        let mut ctx = Ctx::new(&mut self.ed, None, &mut self.host).with_label_prefix(LABEL_PREFIX);
        call_tool(&mut ctx, Mode::Live, name, args)
    }
}

/// Answers from a script; `Block` waits until cancelled. Records every request.
enum Scripted {
    Reply(Reply),
    Fail(String),
    Block,
    /// Waits until the flag is set, then replies.
    Gate(Arc<AtomicBool>, Reply),
}

#[derive(Default)]
struct Mock {
    script: Mutex<VecDeque<Scripted>>,
    seen: Mutex<Vec<Request>>,
}

impl Mock {
    fn new(script: Vec<Scripted>) -> Arc<Mock> {
        Arc::new(Mock {
            script: Mutex::new(script.into()),
            seen: Mutex::default(),
        })
    }

    fn requests(&self) -> Vec<Request> {
        self.seen.lock().unwrap().clone()
    }
}

impl Provider for Mock {
    fn chat(
        &self,
        req: &Request,
        cancel: &AtomicBool,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<Reply, String> {
        self.seen.lock().unwrap().push(req.clone());
        let next = self.script.lock().unwrap().pop_front();
        match next {
            Some(Scripted::Reply(r)) => {
                if !r.text.is_empty() {
                    on_text(&r.text);
                }
                Ok(r)
            }
            Some(Scripted::Fail(e)) => Err(e),
            Some(Scripted::Block) => {
                while !cancel.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err("stopped".into())
            }
            Some(Scripted::Gate(open, r)) => {
                while !open.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(2));
                }
                Ok(r)
            }
            None => Ok(Reply {
                text: "done".into(),
                calls: Vec::new(),
            }),
        }
    }
}

fn call(name: &str, args: Value) -> Scripted {
    Scripted::Reply(Reply {
        text: String::new(),
        calls: vec![ToolCall {
            id: format!("c-{name}"),
            name: name.into(),
            args,
        }],
    })
}

fn say(text: &str) -> Scripted {
    Scripted::Reply(Reply {
        text: text.into(),
        calls: Vec::new(),
    })
}

fn agent() -> Agent {
    Agent::new(Arc::new(|| {}))
}

/// Steps the agent until it no longer waits for the model.
fn drive(a: &mut Agent, r: &mut TestRunner) {
    let start = Instant::now();
    while a.is_waiting() {
        a.step(r);
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "the agent did not finish"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn run(script: Vec<Scripted>, r: &mut TestRunner, text: &str) -> (Agent, Arc<Mock>) {
    let mock = Mock::new(script);
    let mut a = agent();
    assert!(a.send(r, mock.clone(), &Settings::default(), text));
    drive(&mut a, r);
    (a, mock)
}

#[test]
fn a_request_runs_tools_on_the_editor_and_is_one_undo_step() {
    let mut r = TestRunner::new();
    let before = r.ed.undo_len();
    let rect = |x: i32| {
        call(
            "create",
            json!({"kind": "rect", "x": x, "y": 0, "w": 20, "h": 20}),
        )
    };
    let (a, mock) = run(
        vec![rect(0), rect(40), say("Made two boxes.")],
        &mut r,
        "make two boxes",
    );
    assert!(!a.is_busy());
    assert_eq!(r.ed.doc().children(r.ed.current_page()).len(), 2);
    assert_eq!(
        r.ed.undo_len(),
        before + 1,
        "one step for the whole request"
    );
    assert_eq!(r.ed.undo_label(), Some("Assistant: make two boxes"));
    assert!(matches!(a.entries().last(), Some(Entry::Text(t)) if t == "Made two boxes."));
    assert_eq!(
        a.entries()
            .iter()
            .filter(|e| matches!(e, Entry::Tool { error: false, .. }))
            .count(),
        2
    );
    r.ed.undo();
    assert!(r.ed.doc().children(r.ed.current_page()).is_empty());

    let reqs = mock.requests();
    assert_eq!(reqs.len(), 3);
    assert!(reqs[0].messages[0]
        .text
        .starts_with("make two boxes\n\n[Document context]\nCurrent page:"));
    let names: Vec<&str> = reqs[0].tools.iter().map(|t| t.name.as_str()).collect();
    assert!(names.contains(&"batch") && names.contains(&"render"));
    assert!(!names
        .iter()
        .any(|n| ["save", "export", "export_code", "import_svg", "undo_redo"].contains(n)));
    // The second request carries the first call and its result.
    let m = &reqs[1].messages;
    assert_eq!((m[1].role, m[1].calls.len()), (Role::Assistant, 1));
    assert_eq!(
        (m[2].role, m[2].call_id.as_str(), m[2].is_error),
        (Role::Tool, "c-create", false)
    );
}

#[test]
fn edits_the_user_makes_in_between_stay_their_own_step() {
    let mut r = TestRunner::new();
    let open = Arc::new(AtomicBool::new(false));
    let second = Reply {
        text: String::new(),
        calls: vec![ToolCall {
            id: "2".into(),
            name: "create".into(),
            args: json!({"kind": "rect", "x": 9, "y": 0, "w": 5, "h": 5}),
        }],
    };
    let mock = Mock::new(vec![
        call(
            "create",
            json!({"kind": "rect", "x": 0, "y": 0, "w": 5, "h": 5}),
        ),
        Scripted::Gate(open.clone(), second),
        say("ok"),
    ]);
    let mut a = agent();
    a.send(&mut r, mock.clone(), &Settings::default(), "two");
    let start = Instant::now();
    while r.ed.undo_len() == 0 {
        a.step(&mut r);
        assert!(start.elapsed() < Duration::from_secs(10));
    }
    // The model is asked again; meanwhile the user draws an ellipse.
    let base = r.ed.undo_len();
    r.call(
        "create",
        json!({"kind": "ellipse", "x": 50, "y": 0, "w": 5, "h": 5}),
    );
    open.store(true, Ordering::Relaxed);
    drive(&mut a, &mut r);
    assert_eq!(
        r.ed.undo_len(),
        base + 2,
        "the user's step and the request's later step"
    );
}

#[test]
fn deleting_many_layers_waits_for_allow_or_deny() {
    for allow in [false, true] {
        let mut r = TestRunner::new();
        let ids: Vec<String> = (0..6).map(|i| r.rect(f64::from(i) * 20.0)).collect();
        let (mut a, mock) = run(
            vec![call("delete", json!({"ids": ids}))],
            &mut r,
            "clear it",
        );
        assert!(a.asking().unwrap().contains("6 layers"), "{:?}", a.asking());
        assert!(a.is_busy() && ids.iter().all(|i| r.exists(i)));
        a.answer(&mut r, allow);
        drive(&mut a, &mut r);
        assert_eq!(ids.iter().any(|i| r.exists(i)), !allow);
        let last = mock.requests().pop().unwrap();
        let result = last.messages.last().unwrap();
        assert_eq!(result.is_error, !allow, "{}", result.text);
        assert!(!a.is_busy());
    }
}

#[test]
fn five_layers_or_fewer_are_deleted_without_asking() {
    let mut r = TestRunner::new();
    let ids: Vec<String> = (0..5).map(|i| r.rect(f64::from(i) * 20.0)).collect();
    let (a, _) = run(
        vec![
            call(
                "batch",
                json!({"label": "x", "ops": [{"tool": "delete", "params": {"ids": ids}}]}),
            ),
            say("ok"),
        ],
        &mut r,
        "clear",
    );
    assert!(a.asking().is_none());
    assert!(!ids.iter().any(|i| r.exists(i)));
}

#[test]
fn changing_another_page_asks_first() {
    let mut r = TestRunner::new();
    let id = r.rect(0.0);
    assert!(!r.call("add_page", json!({})).is_error);
    let (a, _) = run(
        vec![call("update", json!({"id": id, "name": "x"}))],
        &mut r,
        "rename",
    );
    assert!(
        a.asking().unwrap().contains("another page"),
        "{:?}",
        a.asking()
    );
}

#[test]
fn the_same_failing_call_three_times_stops_the_request() {
    let mut r = TestRunner::new();
    let bad = || call("update", json!({"id": "9:999", "name": "x"}));
    let (a, mock) = run(vec![bad(), bad(), bad(), say("never")], &mut r, "rename it");
    assert_eq!(mock.requests().len(), 3);
    assert!(matches!(a.entries().last(), Some(Entry::Error(e)) if e.contains("same failing call")));
    // The model saw the errors with their hints.
    assert!(mock.requests()[1]
        .messages
        .last()
        .unwrap()
        .text
        .contains("hint:"));
}

#[test]
fn malformed_calls_get_one_retry() {
    let mut r = TestRunner::new();
    let (a, mock) = run(
        vec![
            call("make_box", json!({})),
            call("create", json!("rect")),
            say("never"),
        ],
        &mut r,
        "box",
    );
    assert_eq!(mock.requests().len(), 2);
    let first_result = mock.requests()[1].messages.last().unwrap().clone();
    assert!(first_result.is_error && first_result.text.contains("unknown tool"));
    assert!(matches!(a.entries().last(), Some(Entry::Error(e)) if e.contains("malformed")));
    // A good reply in between resets the retry.
    let mut r = TestRunner::new();
    let (_, mock) = run(
        vec![
            call("make_box", json!({})),
            call("get_selection", json!({})),
            call("make_box", json!({})),
            say("ok"),
        ],
        &mut r,
        "box",
    );
    assert_eq!(mock.requests().len(), 4);
}

#[test]
fn a_call_written_as_text_is_run() {
    let mut r = TestRunner::new();
    let text = "```json\n{\"name\": \"create\", \"arguments\": {\"kind\": \"ellipse\", \"x\": 0, \"y\": 0, \"w\": 9, \"h\": 9}}\n```";
    run(vec![say(text), say("ok")], &mut r, "circle");
    assert_eq!(r.ed.doc().children(r.ed.current_page()).len(), 1);
}

#[test]
fn stop_ends_the_request_and_keeps_the_changes() {
    let mut r = TestRunner::new();
    let mock = Mock::new(vec![
        call(
            "create",
            json!({"kind": "rect", "x": 0, "y": 0, "w": 5, "h": 5}),
        ),
        Scripted::Block,
    ]);
    let mut a = agent();
    a.send(&mut r, mock.clone(), &Settings::default(), "box");
    let start = Instant::now();
    while mock.requests().len() < 2 || r.ed.undo_len() == 0 {
        a.step(&mut r);
        assert!(start.elapsed() < Duration::from_secs(10));
    }
    a.stop();
    assert!(!a.is_busy());
    assert!(matches!(a.entries().last(), Some(Entry::Notice(n)) if n == "Stopped."));
    assert_eq!(r.ed.undo_len(), 1);
    // The next request works.
    assert!(a.send(&mut r, mock.clone(), &Settings::default(), "again"));
    drive(&mut a, &mut r);
    assert!(matches!(a.entries().last(), Some(Entry::Text(t)) if t == "done"));
}

#[test]
fn requests_stop_after_max_steps() {
    let mut r = TestRunner::new();
    let mock = Mock::new((0..5).map(|_| call("get_selection", json!({}))).collect());
    let mut a = agent();
    let s = Settings {
        max_steps: 2,
        ..Settings::default()
    };
    a.send(&mut r, mock.clone(), &s, "loop");
    drive(&mut a, &mut r);
    assert_eq!(mock.requests().len(), 2);
    assert!(matches!(a.entries().last(), Some(Entry::Notice(n)) if n.contains("2 model steps")));
}

#[test]
fn a_failed_request_is_shown_and_ends_the_turn() {
    let mut r = TestRunner::new();
    let (a, _) = run(vec![Scripted::Fail("model not found".into())], &mut r, "hi");
    assert!(!a.is_busy());
    assert!(matches!(a.entries().last(), Some(Entry::Error(e)) if e.contains("not found")));
}

#[test]
fn the_context_lists_selection_layers_and_names() {
    let mut r = TestRunner::new();
    let id = r.rect(0.0);
    let c = doc_context(&r.ed);
    assert!(c.contains(&format!("Selection (1):\n- {id} rect")), "{c}");
    assert!(
        c.contains("Styles: none") && c.contains("Components: none"),
        "{c}"
    );
    for i in 0..200 {
        r.rect(f64::from(i));
    }
    let c = doc_context(&r.ed);
    assert!(c.contains("more layers (call get_tree"), "{c}");
    assert!(c.len() < 5000);
}

// ---- Anthropic over a tiny local HTTP server ----

/// Serves `responses` in order (status line, body), one per connection; records each
/// request's head and body.
/// Each request's head and body.
type Seen = Arc<Mutex<Vec<(String, String)>>>;

fn serve(responses: Vec<(&'static str, String)>) -> (String, Seen) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = format!("http://{}", l.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for (status, body) in responses {
            let Ok((mut s, _)) = l.accept() else { return };
            let mut buf = Vec::new();
            let mut b = [0u8; 4096];
            let head_end = loop {
                let n = s.read(&mut b).unwrap();
                buf.extend_from_slice(&b[..n]);
                if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    break i + 4;
                }
            };
            let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
            let len = head
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .map(|v| v.trim().parse::<usize>().unwrap())
                })
                .unwrap_or(0);
            while buf.len() < head_end + len {
                let n = s.read(&mut b).unwrap();
                buf.extend_from_slice(&b[..n]);
            }
            log.lock()
                .unwrap()
                .push((head, String::from_utf8_lossy(&buf[head_end..]).to_string()));
            let reply = format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            _ = s.write_all(reply.as_bytes());
        }
    });
    (addr, seen)
}

#[test]
fn anthropic_requests_alternate_roles_and_parse_tool_use() {
    let reply = json!({"content": [{"type": "text", "text": "Renaming."}, {"type": "tool_use", "id": "toolu_1", "name": "update", "input": {"id": "1:5"}}], "stop_reason": "tool_use"});
    let (url, seen) = serve(vec![("200 OK", reply.to_string()), ("401 Unauthorized", json!({"type": "error", "error": {"type": "authentication_error", "message": "invalid x-api-key"}}).to_string())]);
    let p =
        anthropic::Anthropic::new("sk-test", "claude-test").with_url(&format!("{url}/v1/messages"));
    let call = ToolCall {
        id: "toolu_0".into(),
        name: "get_selection".into(),
        args: json!({}),
    };
    let req = Request {
        system: "sys".into(),
        messages: vec![
            Message::user("hi"),
            Message::assistant("", vec![call.clone()]),
            Message::tool(&call, "{}", false),
            Message::user("next"),
        ],
        tools: Arc::new(tool_defs(false)),
    };
    let r = p.chat(&req, &AtomicBool::new(false), &mut |_| {}).unwrap();
    assert_eq!(r.text, "Renaming.");
    assert_eq!(
        r.calls,
        [ToolCall {
            id: "toolu_1".into(),
            name: "update".into(),
            args: json!({"id": "1:5"})
        }]
    );
    let e = p
        .chat(&req, &AtomicBool::new(false), &mut |_| {})
        .unwrap_err();
    assert!(
        e.contains("401") && e.contains("invalid x-api-key") && !e.contains("sk-test"),
        "{e}"
    );

    let seen = seen.lock().unwrap();
    let head = seen[0].0.to_ascii_lowercase();
    assert!(
        head.starts_with("post /v1/messages ")
            && head.contains("x-api-key: sk-test")
            && head.contains("anthropic-version: 2023-06-01")
    );
    let b: Value = serde_json::from_str(&seen[0].1).unwrap();
    let m = b["messages"].as_array().unwrap();
    let roles: Vec<&str> = m.iter().map(|x| x["role"].as_str().unwrap()).collect();
    assert_eq!(roles, ["user", "assistant", "user"]);
    assert_eq!(m[1]["content"][0]["type"], "tool_use");
    assert_eq!(
        (
            m[2]["content"][0]["type"].as_str(),
            m[2]["content"][0]["tool_use_id"].as_str()
        ),
        (Some("tool_result"), Some("toolu_0"))
    );
    assert_eq!(m[2]["content"][1]["text"], "next");
    assert!(b["tools"][0]["input_schema"].is_object() && b["tools"][0].get("$schema").is_none());
}

#[test]
fn settings_round_trip_and_fall_back_to_defaults() {
    let dir = std::env::temp_dir().join(format!("rf-assist-{}", std::process::id()));
    let path = dir.join("assistant.json");
    assert_eq!(Settings::load(&path), Settings::default());
    let s = Settings {
        model: "claude-haiku-5-5".into(),
        max_steps: 99,
        ..Settings::default()
    };
    s.save(&path).unwrap();
    assert_eq!(
        Settings::load(&path),
        Settings {
            max_steps: MAX_STEPS,
            ..s
        }
    );
    std::fs::write(&path, "{\"provider\": \"local\"}").unwrap();
    assert_eq!(Settings::load(&path), Settings::default());
    _ = std::fs::remove_dir_all(dir);
    for key in [None, Some(" ".into())] {
        assert!(Settings::default()
            .provider(key)
            .err()
            .unwrap()
            .contains("console.anthropic.com"));
    }
}

#[test]
fn settings_saved_by_the_earlier_build_still_load() {
    let dir = std::env::temp_dir().join(format!("rf-assist-old-{}", std::process::id()));
    let path = dir.join("assistant.json");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(&path, r#"{"provider": "hosted", "ollama_url": "http://x:1", "ollama_model": "m", "hosted_model": "claude-opus-5-5", "all_tools": true}"#).unwrap();
    let s = Settings::load(&path);
    assert_eq!((s.model.as_str(), s.all_tools), ("claude-opus-5-5", true));
    std::fs::write(&path, r#"{"provider": "local", "ollama_model": "m"}"#).unwrap();
    assert_eq!(Settings::load(&path), Settings::default());
    _ = std::fs::remove_dir_all(dir);
}

#[test]
fn base64_matches_the_standard() {
    assert_eq!(base64(b""), "");
    assert_eq!(base64(b"f"), "Zg==");
    assert_eq!(base64(b"fo"), "Zm8=");
    assert_eq!(base64(b"foobar"), "Zm9vYmFy");
}
