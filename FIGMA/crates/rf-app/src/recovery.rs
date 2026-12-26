//! Auto-save and crash recovery. While the document has unsaved changes a copy of it is
//! written every two minutes, on a background thread, to `recovery/<id>.rf` in rf's per-user
//! folder (never over the user's file). Saving, closing or replacing the document removes the
//! copy, so one that is still there at start was left by a crash.
//!
//! Each running rf holds an OS lock on its `<id>.lock`, so a second instance leaves the
//! first one's copy alone; the lock goes away with the process, however it ends.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
// File times are the file system's (std); the browser build never opens a recovery folder.
use crate::time::{Duration, Instant};
use std::time::{SystemTime, UNIX_EPOCH};

use rf_model::Document;

pub const EVERY: Duration = Duration::from_secs(120);

/// This instance's recovery copy. `Default` does nothing (tests, or no per-user folder).
#[derive(Default)]
pub struct Recovery {
    own: Option<Own>,
}

struct Own {
    base: PathBuf,
    _lock: File,
    /// When the next copy is measured from: the last copy, or the last time it was clean.
    since: Instant,
    worker: Option<JoinHandle<()>>,
}

/// A copy left behind by an instance that did not close cleanly. Holds its lock, so no other
/// instance offers it meanwhile.
pub struct Orphan {
    base: PathBuf,
    /// The file the document had, if it had one.
    pub path: Option<PathBuf>,
    pub written: SystemTime,
    _lock: File,
}

fn with_ext(base: &Path, ext: &str) -> PathBuf {
    base.with_extension(ext)
}

/// The exclusive lock of the instance `base`; `None` while another process holds it.
fn lock(base: &Path) -> Option<File> {
    let f = std::fs::OpenOptions::new().create(true).write(true).truncate(false).open(with_ext(base, "lock")).ok()?;
    f.try_lock().ok()?;
    Some(f)
}

fn remove_copy(base: &Path) {
    for ext in ["rf", "path"] {
        let _ = std::fs::remove_file(with_ext(base, ext));
    }
}

/// Writes the copy of `doc` (first the file it belongs to, then the document).
fn write(base: &Path, doc: &Document, path: Option<&Path>) {
    let meta = serde_json::to_string(&path).unwrap_or_else(|_| "null".into());
    let done = rf_io::atomic_write(&with_ext(base, "path"), meta.as_bytes())
        .and_then(|()| rf_io::save_document(doc, &with_ext(base, "rf")));
    if let Err(e) = done {
        rlog!("rf: auto-save failed: {e}");
    }
}

impl Recovery {
    /// Starts an instance's recovery copy in `dir` (made if missing).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open(dir: &Path) -> Self {
        let made = std::fs::create_dir_all(dir);
        let millis = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
        let base = dir.join(format!("{}-{millis}", std::process::id()));
        let own = made.ok().and_then(|()| lock(&base)).map(|l| Own { base, _lock: l, since: Instant::now(), worker: None });
        if own.is_none() {
            rlog!("rf: auto-save is off: cannot write in {}", dir.display());
        }
        Recovery { own }
    }

    /// When the next copy is due, if the document has unsaved changes.
    pub fn deadline(&self, dirty: bool) -> Option<Instant> {
        self.own.as_ref().filter(|_| dirty).map(|o| o.since + EVERY)
    }

    /// Called from the event loop: starts a copy when one is due, and removes it once the
    /// document is clean again.
    pub fn tick(&mut self, doc: &Document, path: Option<&Path>, dirty: bool, now: Instant) {
        if !dirty {
            self.clear(now);
            return;
        }
        let Some(o) = &mut self.own else { return };
        if now.saturating_duration_since(o.since) < EVERY || o.worker.as_ref().is_some_and(|w| !w.is_finished()) {
            return;
        }
        o.since = now;
        let (doc, path, base) = (doc.clone(), path.map(Path::to_path_buf), o.base.clone());
        o.worker = Some(std::thread::spawn(move || write(&base, &doc, path.as_deref())));
    }

    /// A copy right now, before giving up after an error.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn write_now(&mut self, doc: &Document, path: Option<&Path>) {
        if let Some(o) = &mut self.own {
            _ = o.worker.take().map(JoinHandle::join);
            write(&o.base, doc, path);
        }
    }

    /// Removes the copy: the document was saved, or is being replaced or closed.
    pub fn clear(&mut self, now: Instant) {
        if let Some(o) = &mut self.own {
            _ = o.worker.take().map(JoinHandle::join);
            o.since = now;
            remove_copy(&o.base);
        }
    }

    /// A clean exit: nothing is left behind.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn close(&mut self) {
        self.clear(Instant::now());
        if let Some(o) = self.own.take() {
            let _ = std::fs::remove_file(with_ext(&o.base, "lock"));
        }
    }

    /// Takes over `orphan`'s copy as this instance's, so it stays until the restored
    /// document is saved or closed.
    pub fn adopt(&mut self, orphan: Orphan) {
        let Some(o) = &self.own else { return };
        for ext in ["rf", "path"] {
            let _ = std::fs::rename(with_ext(&orphan.base, ext), with_ext(&o.base, ext));
        }
        orphan.discard();
    }
}

impl Orphan {
    pub fn load(&self) -> Result<Document, rf_io::IoError> {
        rf_io::load_document(&with_ext(&self.base, "rf"))
    }

    pub fn discard(self) {
        remove_copy(&self.base);
        let _ = std::fs::remove_file(with_ext(&self.base, "lock"));
    }
}

/// The copies left in `dir` that are worth offering, newest first. One whose document was
/// saved after it is deleted, as are locks left without a copy.
pub fn orphans(dir: &Path) -> Vec<Orphan> {
    let Ok(read) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out = Vec::new();
    for file in read.filter_map(Result::ok).map(|e| e.path()) {
        if file.extension().is_none_or(|e| e != "lock") {
            continue;
        }
        let base = file.with_extension("");
        let Some(held) = lock(&base) else { continue };
        let path: Option<PathBuf> = std::fs::read_to_string(with_ext(&base, "path")).ok().and_then(|t| serde_json::from_str(&t).ok()).flatten();
        let modified = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
        let written = modified(&with_ext(&base, "rf"));
        let saved_since = path.as_deref().and_then(modified).zip(written).is_some_and(|(saved, copy)| saved >= copy);
        let orphan = Orphan { base, path, written: written.unwrap_or(UNIX_EPOCH), _lock: held };
        match written {
            Some(_) if !saved_since => out.push(orphan),
            _ => orphan.discard(),
        }
    }
    out.sort_by_key(|o| std::cmp::Reverse(o.written));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::new_document;

    fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rf-recovery-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn wait(r: &mut Recovery) {
        _ = r.own.as_mut().unwrap().worker.take().map(JoinHandle::join);
    }

    #[test]
    fn a_dirty_document_is_copied_after_two_minutes_and_only_then() {
        let d = dir("due");
        let mut r = Recovery::open(&d);
        let start = Instant::now();
        r.tick(&new_document(), None, false, start);
        assert_eq!(r.deadline(false), None);
        assert_eq!(r.deadline(true), Some(start + EVERY));
        r.tick(&new_document(), None, true, start + EVERY / 2);
        assert!(r.own.as_ref().unwrap().worker.is_none(), "not due yet");
        r.tick(&new_document(), None, true, start + EVERY);
        wait(&mut r);
        let copy = r.own.as_ref().unwrap().base.with_extension("rf");
        assert!(rf_io::load_document(&copy).is_ok());
        assert!(orphans(&d).is_empty(), "a running instance keeps its copy");
        r.tick(&new_document(), None, false, start + EVERY);
        assert!(!copy.exists(), "saved: the copy goes");
        r.close();
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 0);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_crashed_instances_copy_is_offered_until_its_file_is_saved_later() {
        let d = dir("orphan");
        std::fs::create_dir_all(&d).unwrap();
        let file = d.join("doc.saved");
        std::fs::write(&file, "old").unwrap();
        std::thread::sleep(Duration::from_millis(20));
        let mut crashed = Recovery::open(&d);
        crashed.write_now(&new_document(), Some(&file));
        drop(crashed); // the lock goes, the files stay
        let found = orphans(&d);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].path.as_deref(), Some(file.as_path()));
        assert_eq!(found[0].load().unwrap().len(), new_document().len());
        // Adopted: it is this instance's copy now.
        std::thread::sleep(Duration::from_millis(5));
        let mut next = Recovery::open(&d);
        next.adopt(found.into_iter().next().unwrap());
        assert!(next.own.as_ref().unwrap().base.with_extension("rf").exists());
        drop(next);
        // The document was saved after the copy was made: the copy is stale.
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(&file, "new").unwrap();
        assert!(orphans(&d).is_empty());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
