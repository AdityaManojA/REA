//! A tiny file logger. Release builds on Windows have no console, and an app started from the
//! macOS Finder or a Linux desktop has nowhere visible for stderr either: everything worth
//! knowing after a crash is also appended to `rf.log`
//! (`%LOCALAPPDATA%\rf\rf.log` on Windows, the platform cache folder elsewhere).
//! Use `rlog!` like `eprintln!`; it prints to stderr as well.

use std::fs::{File, OpenOptions};
use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use crate::time::{SystemTime, UNIX_EPOCH};

/// A log larger than this is started afresh at startup.
const MAX_LOG_BYTES: u64 = 1_000_000;

/// True when errors must be shown in a dialog because nobody sees stderr: release builds on
/// Windows (no console), and elsewhere release builds whose stderr is not a terminal (started
/// from the Finder, a desktop menu or an AppImage). Never in the browser (its page shows them).
pub fn windowed() -> bool {
    cfg!(all(not(debug_assertions), not(target_arch = "wasm32"))) && (cfg!(windows) || !std::io::stderr().is_terminal())
}

static LOG: OnceLock<Mutex<File>> = OnceLock::new();

macro_rules! rlog {
    ($($arg:tt)*) => { $crate::logging::line(&format!($($arg)*)) };
}

/// Folder of the log file from environment values (passed in so it can be tested).
fn log_dir(windows: bool, local_app_data: Option<&str>, xdg_cache: Option<&str>, home: Option<&str>) -> Option<PathBuf> {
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

pub fn log_path() -> Option<PathBuf> {
    let var = |k: &str| std::env::var(k).ok();
    let dir = log_dir(
        cfg!(windows),
        var("LOCALAPPDATA").as_deref(),
        var("XDG_CACHE_HOME").as_deref(),
        var("HOME").as_deref(),
    )?;
    Some(dir.join("rf.log"))
}

/// Opens the log file (best effort: without one, lines still go to stderr).
pub fn init() {
    let Some(path) = log_path() else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > MAX_LOG_BYTES) {
        let _ = File::create(&path); // truncates
    }
    let opened = OpenOptions::new().create(true).append(true).open(&path);
    if let Ok(file) = opened {
        let _ = LOG.set(Mutex::new(file));
    }
}

/// `YYYY-MM-DD HH:MM:SSZ` (UTC) for seconds since the Unix epoch.
fn timestamp(secs: u64) -> String {
    let (days, rem) = (secs / 86_400, secs % 86_400);
    // Civil date from day count (Howard Hinnant's algorithm).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// Prints `text` to stderr and appends it, time-stamped, to the log file.
pub fn line(text: &str) {
    eprintln!("{text}");
    #[cfg(target_arch = "wasm32")]
    crate::web::console(text);
    if let Some(log) = LOG.get() {
        let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let mut file = log.lock().unwrap_or_else(|e| e.into_inner());
        let _ = writeln!(file, "{} {text}", timestamp(secs));
        let _ = file.flush();
    }
}

/// Modal error dialog without a parent window.
pub fn show_dialog(text: &str) {
    rfd::MessageDialog::new()
        .set_title("rf")
        .set_level(rfd::MessageLevel::Error)
        .set_description(text)
        .set_buttons(rfd::MessageButtons::Ok)
        .show();
}

/// Logs an error and, in a build without a console, shows it in a dialog too.
pub fn fatal(text: &str) {
    rlog!("rf: error: {text}");
    if windowed() {
        let at = log_path().map_or_else(String::new, |p| format!("\n\nDetails: {}", p.display()));
        show_dialog(&format!("{text}{at}"));
    }
}

/// Logs panics (message and location) and, without a console, shows the main thread's in a
/// dialog (a worker thread's panic does not end rf, and on macOS a dialog from another thread
/// would wait for the main thread).
pub fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let msg = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| (*s).to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "unknown panic".to_string());
        let at = info.location().map_or_else(String::new, |l| format!(" at {}:{}", l.file(), l.line()));
        rlog!("rf: panic: {msg}{at}");
        #[cfg(target_arch = "wasm32")]
        crate::web::show_message(&format!("rf stopped: {msg}{at}"));
        if windowed() && std::thread::current().name() == Some("main") {
            let log = log_path().map_or_else(String::new, |p| format!("\n\nDetails: {}", p.display()));
            show_dialog(&format!("rf crashed: {msg}{at}{log}"));
        }
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_are_utc_civil_dates() {
        assert_eq!(timestamp(0), "1970-01-01 00:00:00Z");
        assert_eq!(timestamp(951_782_400), "2000-02-29 00:00:00Z");
        assert_eq!(timestamp(1_795_945_923), "2026-11-29 09:52:03Z");
    }

    #[test]
    fn log_folder_per_platform() {
        let p = |w, l, x, h| log_dir(w, l, x, h);
        assert_eq!(p(true, Some(r"C:\Users\a\AppData\Local"), None, None), Some(PathBuf::from(r"C:\Users\a\AppData\Local").join("rf")));
        assert_eq!(p(true, None, Some("/x"), Some("/h")), None);
        assert_eq!(p(true, Some(""), None, None), None);
        assert_eq!(p(false, None, Some("/x"), Some("/h")), Some(PathBuf::from("/x/rf")));
        if !cfg!(target_os = "macos") {
            assert_eq!(p(false, None, None, Some("/h")), Some(PathBuf::from("/h/.cache/rf")));
        }
        assert_eq!(p(false, None, None, None), None);
    }
}
