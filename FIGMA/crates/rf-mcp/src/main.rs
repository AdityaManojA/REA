//! `rf-mcp`: a stdio MCP server that lets an MCP client read and edit one `.rf` document.
//! Only protocol messages go to stdout; logs go to stderr.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use rf_mcp::shell::{Exec, RfServer};
use rf_mcp_core::{call_tool, Mode, Session};
use rmcp::ServiceExt;

/// Runs every call on the session, one at a time.
fn exec(session: Arc<Mutex<Session>>) -> Exec {
    Arc::new(move |name, args| {
        // A panic while holding the lock cannot leave a half-applied edit visible: every
        // edit is grouped and validated, so keep serving.
        let mut s = session.lock().unwrap_or_else(|e| e.into_inner());
        let out = call_tool(&mut s.ctx(), Mode::Headless, &name, args);
        if name == "save" && !out.is_error {
            eprintln!("rf-mcp: saved {}", s.path().display());
        }
        Box::pin(std::future::ready(out))
    })
}

const USAGE: &str = "usage: rf-mcp --file <path.rf> [--create]\n\
       rf-mcp --connect\n\
--file serves the document over MCP on stdin/stdout. --create makes a new document (one\n\
white 800x600 artboard) when the file does not exist. Edits are saved only by the save\n\
tool; unsaved changes are written to <file>.unsaved when the server stops.\n\
--connect relays MCP on stdin/stdout to the running rf app (turn on Assistant access in\n\
rf first): edits appear live and can be undone in the app.";

enum Run {
    File(PathBuf, bool),
    Connect,
}

fn parse_args() -> Result<Run, String> {
    let mut file = None;
    let mut create = false;
    let mut connect = false;
    let mut args = std::env::args_os().skip(1);
    while let Some(a) = args.next() {
        match a.to_str() {
            Some("--file") => file = Some(PathBuf::from(args.next().ok_or("--file needs a path")?)),
            Some("--create") => create = true,
            Some("--connect") => connect = true,
            Some("--help" | "-h") => return Err(USAGE.into()),
            Some("--version" | "-V") => return Err(format!("rf-mcp {}", env!("CARGO_PKG_VERSION"))),
            _ => return Err(format!("unknown argument {a:?}\n{USAGE}")),
        }
    }
    if connect {
        return if file.is_some() || create { Err(format!("--connect takes no other arguments\n{USAGE}")) } else { Ok(Run::Connect) };
    }
    let file = file.ok_or(USAGE)?;
    if !file.extension().is_some_and(|e| e.eq_ignore_ascii_case("rf")) {
        return Err(format!("{} is not a .rf file", file.display()));
    }
    Ok(Run::File(file, create))
}

fn main() -> std::process::ExitCode {
    let (file, create) = match parse_args() {
        Ok(Run::File(f, c)) => (f, c),
        Ok(Run::Connect) => return rf_mcp::bridge::run(rf_mcp::discovery::path_from_env().as_deref()),
        Err(msg) => {
            eprintln!("{msg}");
            return std::process::ExitCode::from(2);
        }
    };
    let session = match Session::open(&file, create) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("rf-mcp: {e}");
            return std::process::ExitCode::FAILURE;
        }
    };
    eprintln!("rf-mcp: serving {}", session.path().display());
    let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("rf-mcp: could not start the runtime: {e}");
            return std::process::ExitCode::FAILURE;
        }
    };
    let shared = Arc::new(Mutex::new(session));
    let server = RfServer::new(Mode::Headless, exec(shared.clone()));
    let result = runtime.block_on(async move {
        let service = server.serve(rmcp::transport::stdio()).await.map_err(|e| e.to_string())?;
        let cancel = service.cancellation_token();
        tokio::select! {
            r = service.waiting() => r.map(|_| ()).map_err(|e| e.to_string()),
            _ = tokio::signal::ctrl_c() => {
                eprintln!("rf-mcp: interrupted");
                cancel.cancel();
                Ok(())
            }
        }
    });
    if let Err(e) = &result {
        eprintln!("rf-mcp: server error: {e}");
    }
    let session = shared.lock().unwrap_or_else(|e| e.into_inner());
    match session.write_recovery() {
        Ok(Some(p)) => eprintln!("rf-mcp: unsaved changes written to {}", p.display()),
        Ok(None) => {}
        Err(e) => eprintln!("rf-mcp: could not write the recovery file: {e}"),
    }
    eprintln!("rf-mcp: stopped");
    // The stdin reader may still block on a pending read; do not wait for it.
    runtime.shutdown_background();
    if result.is_ok() { std::process::ExitCode::SUCCESS } else { std::process::ExitCode::FAILURE }
}
