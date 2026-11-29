//! The discovery file through which the stdio bridge finds the running app's server:
//! `mcp.json` = `{"port": N, "token": "...", "pid": P, "started": "<unix seconds>"}` in rf's
//! per-user folder (`%LOCALAPPDATA%\rf` on Windows, the platform cache folder elsewhere; the
//! same folder as the app's log). Written atomically, owner-only on Unix (the Windows folder
//! is already private to the user), removed when the server stops.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

/// Overrides the discovery file's path (tests, or a user running several setups).
pub const ENV_OVERRIDE: &str = "RF_MCP_DISCOVERY";

/// rf's per-user folder from environment values (passed in so it can be tested). Must match
/// `rf-app`'s `logging::log_dir` (a test there checks).
pub fn rf_dir(windows: bool, local_app_data: Option<&str>, xdg_cache: Option<&str>, home: Option<&str>) -> Option<PathBuf> {
    let non_empty = |v: Option<&str>| v.filter(|s| !s.is_empty()).map(PathBuf::from);
    let base = if windows {
        non_empty(local_app_data)?
    } else if let Some(x) = non_empty(xdg_cache) {
        x
    } else if cfg!(target_os = "macos") {
        non_empty(home)?.join("Library").join("Caches")
    } else {
        non_empty(home)?.join(".cache")
    };
    Some(base.join("rf"))
}

/// The discovery file's default path for this user.
pub fn default_path() -> Option<PathBuf> {
    let var = |k: &str| std::env::var(k).ok();
    rf_dir(cfg!(windows), var("LOCALAPPDATA").as_deref(), var("XDG_CACHE_HOME").as_deref(), var("HOME").as_deref()).map(|d| d.join("mcp.json"))
}

/// `RF_MCP_DISCOVERY` if set, else the default path.
pub fn path_from_env() -> Option<PathBuf> {
    std::env::var_os(ENV_OVERRIDE).filter(|v| !v.is_empty()).map(PathBuf::from).or_else(default_path)
}

/// What the bridge needs to connect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Info {
    pub port: u16,
    pub token: String,
    pub pid: u32,
}

/// Writes the file atomically (a private temporary file renamed over it).
pub fn write(path: &Path, port: u16, token: &str, started_unix: u64) -> std::io::Result<()> {
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    create_private_dir(dir)?;
    let body = json!({"port": port, "token": token, "pid": std::process::id(), "started": started_unix.to_string()});
    let tmp = dir.join(format!(".mcp.json.{}.tmp", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    let mut f = private_file(&tmp)?;
    let written = f.write_all(body.to_string().as_bytes()).and_then(|()| f.sync_all());
    drop(f);
    if let Err(e) = written.and_then(|()| std::fs::rename(&tmp, path)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

#[cfg(unix)]
fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)
}

#[cfg(not(unix))]
fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)
}

#[cfg(unix)]
fn private_file(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)
}

#[cfg(not(unix))]
fn private_file(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new().write(true).create_new(true).open(path)
}

/// Reads and checks the file. Errors are short sentences for the user.
pub fn read(path: &Path) -> Result<Info, String> {
    let text = std::fs::read(path).map_err(|_| "no running rf with Assistant access was found".to_string())?;
    if text.len() > 4096 {
        return Err("the discovery file is not valid".into());
    }
    let v: Value = serde_json::from_slice(&text).map_err(|_| "the discovery file is not valid".to_string())?;
    let port = v["port"].as_u64().and_then(|p| u16::try_from(p).ok()).filter(|p| *p != 0);
    let token = v["token"].as_str().filter(|t| t.len() == 64 && t.bytes().all(|b| b.is_ascii_hexdigit()));
    let pid = v["pid"].as_u64().and_then(|p| u32::try_from(p).ok());
    match (port, token, pid) {
        (Some(port), Some(token), Some(pid)) => Ok(Info { port, token: token.to_string(), pid }),
        _ => Err("the discovery file is not valid".into()),
    }
}

/// Removes the file if it still describes this server (another rf may have replaced it).
pub fn remove_if_ours(path: &Path, port: u16) {
    if read(path).is_ok_and(|i| i.port == port && i.pid == std::process::id()) {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_per_platform() {
        let p = rf_dir;
        assert_eq!(p(true, Some(r"C:\Users\a\AppData\Local"), None, None), Some(PathBuf::from(r"C:\Users\a\AppData\Local").join("rf")));
        assert_eq!(p(true, None, Some("/x"), Some("/h")), None);
        assert_eq!(p(false, None, Some("/x"), Some("/h")), Some(PathBuf::from("/x/rf")));
        assert_eq!(p(false, None, None, None), None);
    }

    #[test]
    fn write_read_and_remove() {
        let dir = std::env::temp_dir().join(format!("rf-mcp-disc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("sub").join("mcp.json");
        let token = "ab".repeat(32);
        write(&path, 4242, &token, 7).unwrap();
        let info = read(&path).unwrap();
        assert_eq!(info, Info { port: 4242, token: token.clone(), pid: std::process::id() });
        let v: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(v["started"], "7");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        remove_if_ours(&path, 1);
        assert!(path.exists(), "another server's file stays");
        remove_if_ours(&path, 4242);
        assert!(!path.exists());
        std::fs::write(&path, r#"{"port":1,"token":"short","pid":1}"#).unwrap();
        assert!(read(&path).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
