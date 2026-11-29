//! `rf-mcp --connect`: relays MCP between this process's stdio and the running app's live
//! server, for clients that only launch stdio servers. Each JSON-RPC message from stdin is
//! POSTed to the app as is; each JSON-RPC message in the answer is written to stdout as one
//! line. Nothing is interpreted beyond remembering the negotiated protocol version.

use std::io::{BufRead, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use serde_json::Value;

use crate::{discovery, http1};

/// Longest stdin line accepted (the server caps bodies at 2 MiB).
const MAX_LINE: usize = 4 * 1024 * 1024;
/// A request waits at most this long (the server gives up after 30 s).
const TIMEOUT: Duration = Duration::from_secs(60);

pub const NOT_RUNNING: &str = "rf-mcp: start rf and turn on Assistant access (View menu), then restart this MCP server";

/// Relays until stdin closes (success) or the app goes away (failure).
pub fn run(discovery_path: Option<&Path>) -> ExitCode {
    let Some(path) = discovery_path else {
        eprintln!("rf-mcp: cannot tell where rf keeps its files (no LOCALAPPDATA/HOME); set {}", discovery::ENV_OVERRIDE);
        return ExitCode::FAILURE;
    };
    let info = match discovery::read(path) {
        Ok(i) => i,
        Err(e) => {
            eprintln!("rf-mcp: {e} ({})", path.display());
            eprintln!("{NOT_RUNNING}");
            return ExitCode::FAILURE;
        }
    };
    let addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, info.port));
    // Fail fast when the app is not there (a stale file after a crash).
    if std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(2)).is_err() {
        eprintln!("rf-mcp: rf is not answering on {addr}");
        eprintln!("{NOT_RUNNING}");
        return ExitCode::FAILURE;
    }
    eprintln!("rf-mcp: connected to rf (pid {}) at {addr}", info.pid);
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    let mut version: Option<String> = None;
    let mut line = String::new();
    let mut input = stdin.lock();
    loop {
        line.clear();
        match input.by_ref().take(MAX_LINE as u64 + 1).read_line(&mut line) {
            Ok(0) => return ExitCode::SUCCESS,
            Ok(_) if line.len() > MAX_LINE => {
                eprintln!("rf-mcp: a message larger than {MAX_LINE} bytes was dropped");
                continue;
            }
            Ok(_) => {}
            Err(e) => {
                eprintln!("rf-mcp: reading stdin failed: {e}");
                return ExitCode::FAILURE;
            }
        }
        let msg = line.trim();
        if msg.is_empty() {
            continue;
        }
        let parsed: Option<Value> = serde_json::from_str(msg).ok();
        let auth = format!("Bearer {}", info.token);
        let mut headers = vec![
            ("Authorization", auth.as_str()),
            ("Content-Type", "application/json"),
            ("Accept", "application/json, text/event-stream"),
        ];
        if let Some(v) = &version {
            headers.push(("MCP-Protocol-Version", v.as_str()));
        }
        let r = match http1::request(addr, "POST", "/mcp", &headers, msg.as_bytes(), TIMEOUT) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("rf-mcp: lost the connection to rf ({e}); rf was closed or Assistant access was turned off");
                return ExitCode::FAILURE;
            }
        };
        match r.status {
            401 | 403 => {
                eprintln!("rf-mcp: rf refused the connection (HTTP {}); rf may have restarted", r.status);
                eprintln!("{NOT_RUNNING}");
                return ExitCode::FAILURE;
            }
            202 | 204 => continue,
            _ => {}
        }
        let replies = http1::messages(&r);
        if replies.is_empty() {
            // Not MCP (429, 413, 503...): answer the request with a JSON-RPC error.
            if let Some(id) = parsed.as_ref().and_then(|v| v.get("id")).filter(|id| !id.is_null()) {
                let err = serde_json::json!({"jsonrpc":"2.0","id":id,"error":{"code":-32603,"message":format!("rf answered HTTP {}: {}", r.status, r.text().trim())}});
                if writeln!(stdout, "{err}").and_then(|()| stdout.flush()).is_err() {
                    return ExitCode::SUCCESS;
                }
            }
            continue;
        }
        for reply in replies {
            if let Some(v) = reply.pointer("/result/protocolVersion").and_then(Value::as_str) {
                if v.len() <= 32 && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
                    version = Some(v.to_string());
                }
            }
            if writeln!(stdout, "{reply}").and_then(|()| stdout.flush()).is_err() {
                return ExitCode::SUCCESS;
            }
        }
    }
}
