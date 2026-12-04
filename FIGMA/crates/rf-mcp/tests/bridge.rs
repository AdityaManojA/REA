//! `rf-mcp --connect` end to end: the in-process live server (a thread pumps calls into a
//! real editor, as the app's UI thread does), found through `RF_MCP_DISCOVERY`, driven over
//! the bridge binary's stdio.

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rf_editor::Editor;
use rf_mcp::live::{LiveConfig, LiveServer};
use rf_mcp_core::{call_tool, new_document, Ctx, Headless, Mode};
use serde_json::{json, Value};

fn temp(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("rf-bridge-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn bridge_relays_stdio_to_the_live_server() {
    let dir = temp("ok");
    let disc = dir.join("mcp.json");
    let server = Arc::new(Mutex::new(LiveServer::start(LiveConfig { discovery: Some(disc.clone()), ..LiveConfig::default() }, Arc::new(|| {})).unwrap()));
    let done = Arc::new(AtomicBool::new(false));
    let ui = {
        let (server, done) = (server.clone(), done.clone());
        std::thread::spawn(move || {
            let mut ed = Editor::new(new_document());
            while !done.load(Ordering::Relaxed) {
                server.lock().unwrap().pump(8, |name, args| {
                    let mut host = Headless::default();
                    call_tool(&mut Ctx::new(&mut ed, None, &mut host).with_label_prefix("Assistant: "), Mode::Live, name, args)
                });
                std::thread::sleep(Duration::from_millis(2));
            }
            ed
        })
    };
    let mut child = Command::new(env!("CARGO_BIN_EXE_rf-mcp"))
        .arg("--connect")
        .env("RF_MCP_DISCOVERY", &disc)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut next = 0;
    let mut request = |method: &str, params: Value| -> Value {
        next += 1;
        writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":next,"method":method,"params":params})).unwrap();
        stdin.flush().unwrap();
        let mut line = String::new();
        assert!(stdout.read_line(&mut line).unwrap() > 0, "bridge closed stdout during {method}");
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["id"], json!(next), "{v}");
        v
    };
    let init = request("initialize", json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"e2e","version":"1"}}));
    assert_eq!(init["result"]["serverInfo"]["name"], "rf-live");
    let tools = request("tools/list", json!({}));
    assert_eq!(tools["result"]["tools"].as_array().unwrap().len(), rf_mcp_core::list_tools(rf_mcp_core::Mode::Live).len());
    let made = request("tools/call", json!({"name":"create","arguments":{"kind":"rect","x":0,"y":0,"w":100,"h":50,"fill":"#FF0000"}}));
    assert_eq!(made["result"]["isError"], false, "{made}");
    let r = request("tools/call", json!({"name":"render","arguments":{}}));
    let content = &r["result"]["content"];
    if r["result"]["isError"] == true {
        let t = content[0]["text"].as_str().unwrap();
        assert!(t.contains("no GPU adapter"), "{t}");
        eprintln!("SKIPPED render image check: no GPU adapter");
    } else {
        assert_eq!(content[0]["type"], "image");
        assert_eq!(content[0]["mimeType"], "image/png");
        assert!(content[0]["data"].as_str().unwrap().starts_with("iVBORw0KGgo"));
    }
    drop(stdin);
    let status = child.wait().unwrap();
    assert!(status.success(), "{status}");
    done.store(true, Ordering::Relaxed);
    let ed = ui.join().unwrap();
    assert_eq!(ed.undo_label(), Some("Assistant: create rect"), "the edit happened in the 'app'");
    drop(server);
    assert!(!disc.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bridge_explains_when_the_app_is_not_running() {
    let dir = temp("down");
    let missing = dir.join("mcp.json");
    let run = |path: &std::path::Path| Command::new(env!("CARGO_BIN_EXE_rf-mcp")).arg("--connect").env("RF_MCP_DISCOVERY", path).output().unwrap();
    let out = run(&missing);
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("start rf and turn on Assistant access"), "{}", String::from_utf8_lossy(&out.stderr));
    // A stale file left by a crash: nobody listens on its port.
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    std::fs::write(&missing, json!({"port":port,"token":"ab".repeat(32),"pid":1,"started":"0"}).to_string()).unwrap();
    let out = run(&missing);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("start rf and turn on Assistant access"));
    let _ = std::fs::remove_dir_all(&dir);
}
