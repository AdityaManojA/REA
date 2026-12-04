//! The live server, without a window: started in-process on a random port, driven by real
//! HTTP requests, with a fake UI loop on the test thread pumping calls into a real editor.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

use rf_editor::Editor;
use rf_mcp::http1::{self, Response};
use rf_mcp::live::{LiveConfig, LiveServer};
use rf_mcp_core::{call_tool, new_document, Ctx, Headless, Mode};
use serde_json::{json, Value};

const T: Duration = Duration::from_secs(20);

fn temp(name: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let d = std::env::temp_dir().join(format!("rf-live-{name}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn start(cfg: LiveConfig) -> LiveServer {
    LiveServer::start(cfg, Arc::new(|| {})).unwrap()
}

/// A JSON-RPC POST with the right headers, `extra` added (or replacing Host).
fn post(addr: SocketAddr, token: Option<&str>, extra: &[(&str, &str)], body: &[u8]) -> Response {
    let auth = token.map(|t| format!("Bearer {t}"));
    let mut h = vec![("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")];
    if let Some(a) = &auth {
        h.push(("Authorization", a.as_str()));
    }
    h.extend_from_slice(extra);
    http1::request(addr, "POST", "/mcp", &h, body, T).unwrap()
}

fn rpc(id: u64, method: &str, params: Value) -> Vec<u8> {
    json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}).to_string().into_bytes()
}

/// The fake UI: the editor lives here, as in the app; `drag` simulates a user drag.
struct Ui {
    ed: Editor,
}

impl Ui {
    fn pump(&mut self, s: &LiveServer) {
        let ed = &mut self.ed;
        s.pump(8, |name, args| {
            let mut host = Headless::default();
            let mut ctx = Ctx::new(ed, None, &mut host).with_label_prefix("Assistant: ");
            call_tool(&mut ctx, Mode::Live, name, args)
        });
    }

    /// Sends `body` from another thread while this (UI) thread pumps; returns the reply.
    fn request(&mut self, s: &LiveServer, body: Vec<u8>) -> Value {
        let (addr, token) = (s.addr(), s.token().to_string());
        let h = std::thread::spawn(move || post(addr, Some(&token), &[], &body));
        while !h.is_finished() {
            self.pump(s);
            std::thread::sleep(Duration::from_millis(2));
        }
        let r = h.join().unwrap();
        assert_eq!(r.status, 200, "{}", r.text());
        http1::messages(&r).into_iter().next().unwrap_or_else(|| panic!("no JSON-RPC message in {:?}", r.text()))
    }

    fn tool(&mut self, s: &LiveServer, name: &str, args: Value) -> Value {
        let r = self.request(s, rpc(9, "tools/call", json!({"name":name,"arguments":args})));
        assert!(r.get("error").is_none(), "{r}");
        r["result"].clone()
    }

    fn ok(&mut self, s: &LiveServer, name: &str, args: Value) -> Value {
        let r = self.tool(s, name, args);
        assert_eq!(r["isError"], false, "{name}: {r}");
        serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap()
    }
}

#[test]
fn edits_through_http_are_live_labelled_and_see_the_users_selection() {
    let s = start(LiveConfig::default());
    assert_eq!(s.addr().ip().to_string(), "127.0.0.1", "loopback only");
    let mut ui = Ui { ed: Editor::new(new_document()) };
    let init = ui.request(&s, rpc(1, "initialize", json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}})));
    assert_eq!(init["result"]["serverInfo"]["name"], "rf-live");
    assert!(init["result"]["instructions"].as_str().unwrap().contains("get_selection"));
    let list = ui.request(&s, rpc(2, "tools/list", json!({})));
    let names: Vec<&str> = list["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names.len(), rf_mcp_core::list_tools(rf_mcp_core::Mode::Live).len());
    assert!(names.contains(&"get_viewport") && names.contains(&"set_viewport") && names.contains(&"batch"));

    let made = ui.ok(&s, "create", json!({"kind":"rect","x":10,"y":10,"w":50,"h":20,"fill":"#1E88E5"}));
    let id = made["id"].as_str().unwrap().to_string();
    assert_eq!(ui.ed.undo_label(), Some("Assistant: create rect"));
    ui.ok(&s, "update", json!({"id":id,"x":40}));
    assert_eq!(ui.ed.undo_label(), Some(&*format!("Assistant: Update {}", ui.ed.doc().get(rf_mcp_core::parse_id(&id).unwrap()).unwrap().name)));
    let b = ui.ok(&s, "batch", json!({"label":"Add sign-in card","ops":[
        {"tool":"create","params":{"kind":"frame","x":100,"y":100,"w":200,"h":120}},
        {"tool":"create","params":{"kind":"text","x":110,"y":110,"text":{"content":"Sign in"}}}]}));
    assert_eq!(b["results"].as_array().unwrap().len(), 2);
    assert_eq!(ui.ed.undo_label(), Some("Assistant: Add sign-in card"));
    // The user selects something in the app between calls: the assistant sees it.
    let node = rf_mcp_core::parse_id(&id).unwrap();
    ui.ed.select_ids(&[node], false);
    assert_eq!(ui.ok(&s, "get_selection", json!({}))["ids"], json!([id]));
    // One undo step per call; undo in the app reverts the whole batch.
    let n = ui.ed.doc().len();
    assert!(ui.ed.undo());
    assert_eq!(ui.ed.doc().len(), n - 2);
    // Tool errors stay tool errors.
    let bad = ui.tool(&s, "update", json!({"id":"1:999","x":1}));
    assert_eq!(bad["isError"], true);
    assert_eq!(s.served(), 5);
}

#[test]
fn mutating_calls_are_refused_during_a_user_drag() {
    let s = start(LiveConfig::default());
    let mut ui = Ui { ed: Editor::new(new_document()) };
    let made = ui.ok(&s, "create", json!({"kind":"rect","x":10,"y":10,"w":50,"h":20}));
    let id = rf_mcp_core::parse_id(made["id"].as_str().unwrap()).unwrap();
    ui.ed.select_ids(&[id], false);
    ui.ed.begin_move();
    ui.ed.update_drag(kurbo::Vec2::new(5.0, 0.0));
    let r = ui.tool(&s, "create", json!({"kind":"rect","x":0,"y":0,"w":5,"h":5}));
    assert_eq!(r["isError"], true);
    assert!(r["content"][0]["text"].as_str().unwrap().contains("dragging"), "{r}");
    assert_eq!(ui.ok(&s, "get_selection", json!({}))["ids"].as_array().unwrap().len(), 1, "reads still work");
    ui.ed.end_drag();
    assert_eq!(ui.tool(&s, "create", json!({"kind":"rect","x":0,"y":0,"w":5,"h":5}))["isError"], false);
}

#[test]
fn a_busy_ui_times_out_with_a_tool_error() {
    let s = start(LiveConfig { ui_timeout: Duration::from_millis(300), ..LiveConfig::default() });
    // Nobody pumps (a modal dialog is open).
    let r = post(s.addr(), Some(s.token()), &[], &rpc(1, "tools/call", json!({"name":"doc_summary","arguments":{}})));
    assert_eq!(r.status, 200);
    let m = &http1::messages(&r)[0];
    assert_eq!(m["result"]["isError"], true);
    assert!(m["result"]["content"][0]["text"].as_str().unwrap().contains("busy"), "{m}");
    // The abandoned call is skipped, not run late.
    let mut ui = Ui { ed: Editor::new(new_document()) };
    ui.pump(&s);
    assert_eq!(s.served(), 0);
}

#[test]
fn requests_without_the_right_token_host_or_origin_are_refused() {
    let s = start(LiveConfig::default());
    let (addr, token) = (s.addr(), s.token().to_string());
    let list = rpc(1, "tools/list", json!({}));
    let port = addr.port();
    assert_eq!(post(addr, None, &[], &list).status, 401, "no token");
    let r = post(addr, Some(&"0".repeat(64)), &[], &list);
    assert_eq!((r.status, r.text().as_str()), (401, "Unauthorized"), "wrong token, no detail");
    assert_eq!(post(addr, Some(&token[..63]), &[], &list).status, 401, "truncated token");
    let r = http1::request(addr, "POST", "/mcp", &[("Authorization", &format!("Basic {token}"))], &list, T).unwrap();
    assert_eq!(r.status, 401, "wrong scheme");
    for host in ["evil.example".to_string(), format!("evil.example:{port}"), format!("127.0.0.1:{}", port.wrapping_add(1)), format!("0.0.0.0:{port}")] {
        assert_eq!(post(addr, Some(&token), &[("Host", &host)], &list).status, 403, "Host {host}");
    }
    assert_eq!(post(addr, None, &[("Host", "evil.example")], &list).status, 403, "Host is checked before the token");
    for origin in ["https://evil.example", "http://localhost.evil.example", "null.evil"] {
        assert_eq!(post(addr, Some(&token), &[("Origin", origin)], &list).status, 403, "Origin {origin}");
    }
    let localhost = format!("localhost:{port}");
    for (k, v) in [("Origin", "null"), ("Origin", "http://localhost:3000"), ("Host", localhost.as_str())] {
        assert_eq!(post(addr, Some(&token), &[(k, v)], &list).status, 200, "{k}: {v}");
    }
    let big = vec![b' '; 3 * 1024 * 1024];
    assert_eq!(post(addr, Some(&token), &[], &big).status, 413, "body over 2 MiB");
    let r = http1::request(addr, "GET", "/other", &[("Authorization", &format!("Bearer {token}"))], b"", T).unwrap();
    assert_eq!(r.status, 404);
    assert_eq!(format!("{s:?}").matches(&token).count(), 0, "Debug never shows the token");
}

#[test]
fn the_rate_limit_answers_429() {
    let s = start(LiveConfig { burst: 3, per_second: 0.01, ..LiveConfig::default() });
    let list = rpc(1, "tools/list", json!({}));
    let codes: Vec<u16> = (0..5).map(|_| post(s.addr(), Some(s.token()), &[], &list).status).collect();
    assert_eq!(codes, [200, 200, 200, 429, 429]);
}

#[test]
fn the_discovery_file_lives_exactly_as_long_as_the_server() {
    let dir = temp("disc");
    let path = dir.join("rf").join("mcp.json");
    let mut s = start(LiveConfig { discovery: Some(path.clone()), ..LiveConfig::default() });
    let info = rf_mcp::discovery::read(&path).unwrap();
    assert_eq!((info.port, info.token.as_str(), info.pid), (s.addr().port(), s.token(), std::process::id()));
    let v: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert!(v["started"].as_str().unwrap().parse::<u64>().is_ok());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600, "owner-only");
    }
    assert_eq!(std::fs::read_dir(path.parent().unwrap()).unwrap().count(), 1, "no temporary files left");
    let addr = s.addr();
    s.stop();
    assert!(!path.exists(), "removed on stop");
    assert!(std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(500)).is_err(), "no longer listening");
    // Dropping a running server removes it too.
    let s = start(LiveConfig { discovery: Some(path.clone()), ..LiveConfig::default() });
    assert!(path.exists());
    drop(s);
    assert!(!path.exists());
    let _ = std::fs::remove_dir_all(&dir);
}
