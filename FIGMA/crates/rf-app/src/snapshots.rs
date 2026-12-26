//! Local version snapshots: named copies of the document in `<stem>.rf-versions/` next to
//! its file, as `YYYYMMDD-HHMMSS <name>.rf` (UTC), plus automatic ones named `auto`.

use std::path::{Path, PathBuf};
use crate::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use egui::{Align2, Key, Modifiers, RichText};
use rf_model::Document;

use crate::palette::PanelAction;
use crate::ui::{record_rect, Action};

/// Name of automatic snapshots; at most `MAX_AUTO` are kept.
pub const AUTO_NAME: &str = "auto";
pub const MAX_AUTO: usize = 20;
/// An automatic snapshot is taken at most this often while the document is dirty.
pub const AUTO_EVERY: Duration = Duration::from_secs(10 * 60);
/// Longest version name kept, in characters.
pub const MAX_NAME_CHARS: usize = 60;

/// The folder of `doc`'s versions: `<stem>.rf-versions` beside it.
pub fn versions_dir(doc: &Path) -> Option<PathBuf> {
    let stem = doc.file_stem()?.to_string_lossy();
    Some(doc.parent()?.join(format!("{stem}.rf-versions")))
}

/// (year, month, day) of the day `days` after 1970-01-01 (proleptic Gregorian; H. Hinnant's
/// civil_from_days).
pub fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// `YYYYMMDD-HHMMSS` in UTC (times before 1970 count as 1970).
pub fn stamp(t: SystemTime) -> String {
    let secs = t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64;
    let (y, mo, d) = civil_from_days(secs.div_euclid(86_400));
    let s = secs.rem_euclid(86_400);
    format!("{y:04}{mo:02}{d:02}-{:02}{:02}{:02}", s / 3600, s / 60 % 60, s % 60)
}

/// `YYYY-MM-DD HH:MM:SS` for a `stamp`.
pub fn display_time(stamp: &str) -> String {
    let b = stamp.as_bytes();
    if b.len() != 15 {
        return stamp.to_string();
    }
    let s = |a: usize, z: usize| &stamp[a..z];
    format!("{}-{}-{} {}:{}:{}", s(0, 4), s(4, 6), s(6, 8), s(9, 11), s(11, 13), s(13, 15))
}

/// A version name safe in a file name on every system: no path separators, reserved or
/// control characters, no leading or trailing dots and spaces, at most `MAX_NAME_CHARS`;
/// "version" when nothing is left.
pub fn sanitize(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { ' ' } else { c })
        .collect();
    let words: Vec<&str> = cleaned.split_whitespace().collect();
    let joined: String = words.join(" ").chars().take(MAX_NAME_CHARS).collect();
    let trimmed = joined.trim_matches(|c: char| c == '.' || c == ' ');
    if trimmed.is_empty() { "version".into() } else { trimmed.into() }
}

/// `<stamp> <name>.rf`.
pub fn file_name(stamp: &str, name: &str) -> String {
    format!("{stamp} {}.{}", sanitize(name), rf_io::FILE_EXTENSION)
}

/// (stamp, name) of a snapshot file name, or `None` for any other file.
pub fn parse_file_name(file: &str) -> Option<(String, String)> {
    let base = file.strip_suffix(&format!(".{}", rf_io::FILE_EXTENSION))?;
    let (stamp, name) = base.split_once(' ')?;
    let ok = stamp.len() == 15
        && stamp.char_indices().all(|(i, c)| if i == 8 { c == '-' } else { c.is_ascii_digit() });
    (ok && !name.is_empty()).then(|| (stamp.to_string(), name.to_string()))
}

/// One stored snapshot.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub stamp: String,
    pub bytes: u64,
}

/// Writes `doc` as a snapshot of the file at `doc_path` named `name`, taken at `now`
/// (a number is added if that file exists). Creates the versions folder if needed.
pub fn save(doc: &Document, doc_path: &Path, name: &str, now: SystemTime) -> Result<PathBuf, String> {
    let dir = versions_dir(doc_path).ok_or("the document has no file name")?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
    let st = stamp(now);
    let base = sanitize(name);
    let mut path = dir.join(file_name(&st, &base));
    for n in 2.. {
        if !path.exists() {
            break;
        }
        path = dir.join(file_name(&st, &format!("{base} {n}")));
    }
    rf_io::save_document(doc, &path).map_err(|e| format!("Could not save {}: {e}", path.display()))?;
    Ok(path)
}

/// The valid snapshots of the file at `doc_path`, newest first. Files that are not named
/// like snapshots or fail to load are left out.
pub fn list(doc_path: &Path) -> Vec<Entry> {
    let Some(dir) = versions_dir(doc_path) else { return Vec::new() };
    let Ok(read) = std::fs::read_dir(&dir) else { return Vec::new() };
    let mut out: Vec<Entry> = read
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| {
            let (stamp, name) = parse_file_name(&e.file_name().to_string_lossy())?;
            let path = e.path();
            rf_io::load_document(&path).ok()?;
            Some(Entry { bytes: e.metadata().map_or(0, |m| m.len()), path, name, stamp })
        })
        .collect();
    out.sort_by(|a, b| b.path.file_name().cmp(&a.path.file_name()));
    out
}

/// Deletes the oldest automatic snapshots beyond `keep`; returns how many went.
pub fn prune_autos(doc_path: &Path, keep: usize) -> usize {
    let autos: Vec<Entry> = list(doc_path).into_iter().filter(|e| e.name == AUTO_NAME).collect();
    autos.iter().skip(keep).filter(|e| std::fs::remove_file(&e.path).is_ok()).count()
}

/// Deletes snapshot `path` of the file at `doc_path`; refuses any file outside its
/// versions folder or not named like a snapshot.
pub fn delete(doc_path: &Path, path: &Path) -> Result<(), String> {
    let dir = versions_dir(doc_path).ok_or("the document has no file name")?;
    let named = path.file_name().and_then(|n| parse_file_name(&n.to_string_lossy())).is_some();
    if path.parent() != Some(dir.as_path()) || !named {
        return Err(format!("{} is not a version of this document", path.display()));
    }
    std::fs::remove_file(path).map_err(|e| format!("Could not delete {}: {e}", path.display()))
}

/// An automatic snapshot is due: the document is dirty and the last one (or the start)
/// was at least `AUTO_EVERY` ago.
pub fn auto_due(last: Instant, now: Instant, dirty: bool) -> bool {
    dirty && now.saturating_duration_since(last) >= AUTO_EVERY
}

/// "12.3 KB" style size.
pub fn size_text(bytes: u64) -> String {
    match bytes {
        b if b < 1024 => format!("{b} B"),
        b if b < 1024 * 1024 => format!("{:.1} KB", b as f64 / 1024.0),
        b => format!("{:.1} MB", b as f64 / (1024.0 * 1024.0)),
    }
}

// ---- panels ----

#[derive(Debug, Clone, Default)]
struct History {
    entries: Vec<Entry>,
    /// The entry waiting for its delete to be confirmed.
    confirm: Option<PathBuf>,
}

#[derive(Debug, Clone, Default)]
struct Naming {
    name: String,
    focus: bool,
    /// The field had the keyboard at the end of the last frame.
    typing: bool,
}

fn history_id() -> egui::Id {
    egui::Id::unique("rf-versions")
}

fn naming_id() -> egui::Id {
    egui::Id::unique("rf-version-name")
}

/// Opens (or refreshes) the version history panel with `entries`.
pub fn show_history(ctx: &egui::Context, entries: Vec<Entry>) {
    ctx.data_mut(|d| d.insert_temp(history_id(), History { entries, confirm: None }));
}

/// Refreshes the list if the panel is open.
pub fn refresh(ctx: &egui::Context, entries: Vec<Entry>) {
    if ctx.data(|d| d.get_temp::<History>(history_id()).is_some()) {
        show_history(ctx, entries);
    }
}

/// Asks for a version name (the "Save version" prompt).
pub fn ask_name(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(naming_id(), Naming { name: String::new(), focus: true, typing: false }));
}

/// Draws the name prompt and the history panel when they are open.
pub fn show(ctx: &egui::Context, out: &mut Vec<Action>) {
    if let Some(mut n) = ctx.data(|d| d.get_temp::<Naming>(naming_id())) {
        let mut done = false;
        egui::Window::new("Save version").collapsible(false).resizable(false).anchor(Align2::CENTER_TOP, [0.0, 96.0]).show(ctx, |ui| {
            let field = egui::Id::unique("rf-version-name-field");
            if ui.memory(|m| m.has_focus(field)) && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)) {
                out.push(Action::Panel(PanelAction::SaveVersionNamed(n.name.clone())));
                done = true;
            }
            done |= n.typing && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
            ui.label("Name of this version");
            let r = ui.add(egui::TextEdit::singleline(&mut n.name).id(field).hint_text("e.g. Before colour changes").desired_width(240.0));
            record_rect(ui, "version name", r.rect);
            if std::mem::take(&mut n.focus) {
                r.request_focus();
            }
            n.typing = r.has_focus();
            ui.horizontal(|ui| {
                let r = ui.button("Save");
                record_rect(ui, "version save", r.rect);
                if r.clicked() {
                    out.push(Action::Panel(PanelAction::SaveVersionNamed(n.name.clone())));
                    done = true;
                }
                done |= ui.button("Cancel").clicked();
            });
        });
        ctx.data_mut(|d| {
            if done {
                d.remove::<Naming>(naming_id());
            } else {
                d.insert_temp(naming_id(), n);
            }
        });
    }
    let Some(mut h) = ctx.data(|d| d.get_temp::<History>(history_id())) else { return };
    let mut open = true;
    egui::Window::new("Version history").open(&mut open).collapsible(false).default_width(340.0).anchor(Align2::CENTER_TOP, [0.0, 72.0]).show(ctx, |ui| {
        ui.label(RichText::new("Times are UTC. Stored next to the file in <name>.rf-versions.").weak().small());
        if h.entries.is_empty() {
            ui.label(RichText::new("No versions yet: Save version (Ctrl+Alt+S) makes one.").weak());
        }
        egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
            for (i, e) in h.entries.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&e.name).strong());
                    ui.label(RichText::new(format!("{} · {}", display_time(&e.stamp), size_text(e.bytes))).weak());
                });
                ui.horizontal(|ui| {
                    if h.confirm.as_ref() == Some(&e.path) {
                        ui.label("Delete this version?");
                        let r = ui.button("Delete");
                        record_rect(ui, &format!("version {i} confirm"), r.rect);
                        if r.clicked() {
                            out.push(Action::Panel(PanelAction::VersionDelete(e.path.clone())));
                            h.confirm = None;
                        }
                        if ui.button("Keep").clicked() {
                            h.confirm = None;
                        }
                        return;
                    }
                    let r = ui.button("Preview").on_hover_text("Open it as an untitled copy (the current document is kept or saved first)");
                    record_rect(ui, &format!("version {i} preview"), r.rect);
                    if r.clicked() {
                        out.push(Action::Panel(PanelAction::VersionPreview(e.path.clone())));
                    }
                    let r = ui.button("Restore").on_hover_text("Replace the current document with it (Undo brings it back)");
                    record_rect(ui, &format!("version {i} restore"), r.rect);
                    if r.clicked() {
                        out.push(Action::Panel(PanelAction::VersionRestore(e.path.clone())));
                    }
                    let r = ui.button("Delete…");
                    record_rect(ui, &format!("version {i} delete"), r.rect);
                    if r.clicked() {
                        h.confirm = Some(e.path.clone());
                    }
                });
                ui.separator();
            }
        });
    });
    ctx.data_mut(|d| {
        if open {
            d.insert_temp(history_id(), h);
        } else {
            d.remove::<History>(history_id());
        }
    });
}

#[cfg(test)]
#[path = "snapshots_tests.rs"]
mod tests;
