//! End to end: spawns the built `rf-mcp` binary and speaks JSON-RPC over its stdio.

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

use serde_json::{json, Value};

struct Client {
    child: std::process::Child,
    stdin: Option<std::process::ChildStdin>,
    stdout: BufReader<std::process::ChildStdout>,
    /// Every line the server wrote to stdout.
    lines: Vec<String>,
    next_id: u64,
}

impl Client {
    fn send(&mut self, msg: &Value) {
        let stdin = self.stdin.as_mut().unwrap();
        writeln!(stdin, "{msg}").unwrap();
        stdin.flush().unwrap();
    }

    /// Sends a request and returns its response (skipping any notifications).
    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        self.send(&json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}));
        loop {
            let mut line = String::new();
            if self.stdout.read_line(&mut line).unwrap() == 0 {
                // The server exited: show why.
                let status = self.child.wait().unwrap();
                let mut err = String::new();
                std::io::Read::read_to_string(self.child.stderr.as_mut().unwrap(), &mut err).unwrap();
                panic!("server closed stdout during {method} ({status}); stderr: {err}");
            }
            self.lines.push(line.clone());
            let v: Value = serde_json::from_str(&line).unwrap_or_else(|e| panic!("stdout line is not JSON ({e}): {line:?}"));
            if v["id"] == json!(id) {
                return v;
            }
        }
    }

    fn call(&mut self, name: &str, args: Value) -> Value {
        let r = self.request("tools/call", json!({"name":name,"arguments":args}));
        assert!(r.get("error").is_none(), "protocol error: {r}");
        r["result"].clone()
    }

    /// The JSON text result of a successful call.
    fn ok(&mut self, name: &str, args: Value) -> Value {
        let r = self.call(name, args);
        assert_eq!(r["isError"], json!(false), "{name} failed: {r}");
        serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap()
    }
}

#[test]
fn speaks_mcp_over_stdio() {
    let dir = std::env::temp_dir().join(format!("rf-mcp-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("design.rf");

    // Without --create a missing file is an error.
    let out = Command::new(env!("CARGO_BIN_EXE_rf-mcp")).arg("--file").arg(&file).output().unwrap();
    assert!(!out.status.success());
    assert!(out.stdout.is_empty(), "nothing on stdout but protocol messages");
    assert!(String::from_utf8_lossy(&out.stderr).contains("--create"));

    let mut child = Command::new(env!("CARGO_BIN_EXE_rf-mcp"))
        .arg("--file")
        .arg(&file)
        .arg("--create")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stdin = child.stdin.take();
    let stdout = BufReader::new(child.stdout.take().unwrap());
    let mut c = Client { child, stdin, stdout, lines: Vec::new(), next_id: 0 };

    let init = c.request(
        "initialize",
        json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"e2e","version":"1"}}),
    );
    assert_eq!(init["result"]["serverInfo"]["name"], "rf-mcp");
    assert!(init["result"]["instructions"].as_str().unwrap().contains("save"));
    c.send(&json!({"jsonrpc":"2.0","method":"notifications/initialized"}));

    let list = c.request("tools/list", json!({}));
    let tools = list["result"]["tools"].as_array().unwrap();
    let mut names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    names.sort();
    let mut expected: Vec<&str> = rf_mcp_core::list_tools(rf_mcp_core::Mode::Headless).iter().map(|t| t.name).collect();
    expected.sort_unstable();
    assert_eq!(names, expected);
    let core = [
        "add_page", "arrange", "batch", "boolean", "create", "delete", "doc_summary", "duplicate", "export", "export_png",
        "get_nodes", "get_selection", "get_tree", "import_svg", "list_pages", "render", "repeat", "save", "set_page",
        "set_selection", "undo_redo", "update",
    ];
    assert!(core.iter().all(|n| names.contains(n)), "every core tool is offered");
    let tool = |n: &str| tools.iter().find(|t| t["name"] == n).unwrap().clone();
    assert_eq!(tool("get_tree")["annotations"]["readOnlyHint"], true);
    assert_eq!(tool("delete")["annotations"]["destructiveHint"], true);
    assert_eq!(tool("update")["annotations"]["idempotentHint"], true);
    assert_eq!(tool("create")["inputSchema"]["properties"]["kind"]["$ref"], "#/$defs/CreateKind");
    assert!(tool("create")["description"].as_str().unwrap().contains("y grows downward"));

    let summary = c.ok("doc_summary", json!({}));
    assert_eq!(summary["artboards"][0]["w"], 800.0);
    assert_eq!(summary["dirty"], false);

    let made = c.ok(
        "batch",
        json!({"label":"Card","ops":[
            {"tool":"create","params":{"kind":"rect","x":100,"y":100,"w":200,"h":120,"fill":"#1E88E5"}},
            {"tool":"create","params":{"kind":"text","x":110,"y":110,"text":{"content":"Hello"}}},
            {"tool":"arrange","params":{"ids":["$1","$2"],"dx":20}}
        ]}),
    );
    let card = made["results"][0]["id"].as_str().unwrap().to_string();
    let nodes = c.ok("get_nodes", json!({"ids":[card]}));
    assert_eq!(nodes["nodes"][0]["x"], 120.0);
    assert_eq!(nodes["nodes"][0]["fills"][0], "#1E88E5");

    // Error cases: tool-level errors with a hint, never protocol failures.
    let bad = c.call("update", json!({"id":"1:999","x":5}));
    assert_eq!(bad["isError"], true);
    let text = bad["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("unknown id") && text.contains("get_tree"), "{text}");
    let bad = c.call("export_png", json!({"path":"../escape.png"}));
    assert_eq!(bad["isError"], true);
    let bad = c.call("create", json!({"kind":"rect","x":0,"y":0,"w":10,"h":10,"fill":"blue"}));
    assert_eq!(bad["isError"], true);
    assert!(bad["content"][0]["text"].as_str().unwrap().contains("#RRGGBB"));

    let r = c.call("render", json!({"scale":0.5}));
    if r["isError"] == true {
        let t = r["content"][0]["text"].as_str().unwrap();
        assert!(t.contains("no GPU adapter"), "{t}");
        eprintln!("SKIPPED render image check: no GPU adapter");
    } else {
        let img = &r["content"][0];
        assert_eq!(img["type"], "image");
        assert_eq!(img["mimeType"], "image/png");
        assert!(img["data"].as_str().unwrap().starts_with("iVBORw0KGgo"), "base64 PNG signature");
        assert!(r["content"][1]["text"].as_str().unwrap().starts_with("rendered 400×300 px"));
    }

    let saved = c.ok("save", json!({}));
    assert!(saved["path"].as_str().unwrap().ends_with("design.rf"));
    assert_eq!(c.ok("doc_summary", json!({}))["dirty"], false);
    let undone = c.ok("undo_redo", json!({"action":"undo"}));
    assert_eq!(undone["labels"], json!(["Card"]));

    // Clean shutdown (stdin closed) with unsaved changes writes a recovery file.
    drop(c.stdin.take());
    let mut rest = String::new();
    std::io::Read::read_to_string(&mut c.stdout, &mut rest).unwrap();
    c.lines.extend(rest.lines().map(str::to_string));
    let status = c.child.wait().unwrap();
    let mut err = String::new();
    std::io::Read::read_to_string(c.child.stderr.as_mut().unwrap(), &mut err).unwrap();
    assert!(status.success(), "exit status {status}; stderr: {err}");
    assert!(err.contains("unsaved changes written"), "{err}");
    let recovery = dir.join("design.rf.unsaved");
    assert!(recovery.exists());

    for line in &c.lines {
        let v: Value = serde_json::from_str(line).unwrap_or_else(|e| panic!("non-JSON stdout line ({e}): {line:?}"));
        assert_eq!(v["jsonrpc"], "2.0", "{line}");
    }
    assert!(!dir.parent().unwrap().join("escape.png").exists());
    let _ = std::fs::remove_dir_all(&dir);
}
