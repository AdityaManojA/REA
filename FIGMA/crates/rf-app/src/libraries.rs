//! The Libraries window (wave 11): publish this file as a library, link library files, copy
//! their components, styles and variable collections in, and pull in their changes.
//!
//! The app keeps the linked files loaded (reloaded when their modification time changes)
//! and checks them at most every `POLL` while it handles events; when a library changed
//! one of the copies, the status line says so and the window lists the changes with
//! "Update all" (one undo step).

use std::collections::HashMap;
use std::path::PathBuf;
use crate::time::{Duration, Instant};
// File modification times are the file system's.
use std::time::SystemTime;

use egui::{Color32, RichText};
use rf_editor::Editor;
use rf_model::{AssetKind, Document, NodeId, Published};

use crate::palette::PanelAction;
use crate::ui::{record_rect, Action};
use crate::App;

/// How often linked library files are checked for changes.
pub const POLL: Duration = Duration::from_secs(3);
const WEAK: Color32 = Color32::from_rgb(150, 150, 156);

/// Commands of the Libraries window.
#[derive(Debug, Clone, PartialEq)]
pub enum LibraryCmd {
    Toggle,
    /// Publish this file as a library (or stop).
    Publish(bool),
    /// The published name.
    Rename(String),
    /// Pick a library file and link it.
    Link,
    Unlink(String),
    Import { library: String, kind: AssetKind, id: NodeId },
    /// Pull every changed asset of every linked library (one undo step).
    UpdateAll,
}

/// One asset as the window lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct AssetView {
    pub kind: AssetKind,
    pub id: NodeId,
    pub name: String,
    pub imported: bool,
    pub changed: bool,
}

/// One linked library as the window lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct LibView {
    pub id: String,
    pub name: String,
    pub path: String,
    /// Empty when the file loaded; else why not.
    pub problem: String,
    pub assets: Vec<AssetView>,
}

impl LibView {
    pub fn changed(&self) -> Vec<&str> {
        self.assets.iter().filter(|a| a.changed).map(|a| a.name.as_str()).collect()
    }
}

fn state_id() -> egui::Id {
    egui::Id::unique("rf-libraries-window")
}

/// Shows the window with `libs` (or updates what it lists when it is open and `open` is
/// false).
pub fn set_view(ctx: &egui::Context, libs: Vec<LibView>, open: bool) {
    ctx.data_mut(|d| {
        if open || d.get_temp::<Vec<LibView>>(state_id()).is_some() {
            d.insert_temp(state_id(), libs);
        }
    });
}

pub fn is_open(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<Vec<LibView>>(state_id()).is_some())
}

pub fn close(ctx: &egui::Context) {
    ctx.data_mut(|d| d.remove::<Vec<LibView>>(state_id()));
}

fn act(c: LibraryCmd) -> Action {
    Action::Panel(PanelAction::Library(c))
}

/// Draws the window when it is open.
pub fn show(ctx: &egui::Context, ed: &Editor, out: &mut Vec<Action>) {
    let Some(libs) = ctx.data(|d| d.get_temp::<Vec<LibView>>(state_id())) else { return };
    let mut open = true;
    egui::Window::new("Libraries").open(&mut open).collapsible(false).resizable(true).default_size([380.0, 420.0]).show(ctx, |ui| {
        record_rect(ui, "libraries window", ui.max_rect());
        egui::ScrollArea::vertical().show(ui, |ui| body(ui, ed, &libs, out));
    });
    if !open {
        close(ctx);
    }
}

fn body(ui: &mut egui::Ui, ed: &Editor, libs: &[LibView], out: &mut Vec<Action>) {
    let changed: usize = libs.iter().map(|l| l.changed().len()).sum();
    if changed > 0 {
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("Updates available: {changed} changed in the libraries")).strong());
            let r = ui.button("Update all").on_hover_text("Pull every change in as one undo step");
            record_rect(ui, "libraries update all", r.rect);
            if r.clicked() {
                out.push(act(LibraryCmd::UpdateAll));
            }
        });
        ui.separator();
    }
    ui.label(RichText::new("This file").strong());
    let published = ed.library().published.clone();
    let mut on = published.is_some();
    let r = ui.checkbox(&mut on, "Publish as a library").on_hover_text("Other files can then link this one and use its components, styles and variables. Save to share changes.");
    record_rect(ui, "libraries publish", r.rect);
    if r.changed() {
        out.push(act(LibraryCmd::Publish(on)));
    }
    if let Some(Published { name, .. }) = &published {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Name").color(WEAK));
            let key = egui::Id::unique("rf-library-name");
            let mut text = ui.data(|d| d.get_temp::<String>(key)).unwrap_or_else(|| name.clone());
            let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(200.0).char_limit(rf_model::MAX_SCRIPT_NAME_CHARS));
            record_rect(ui, "libraries name", r.rect);
            if r.has_focus() {
                ui.data_mut(|d| d.insert_temp(key, text.clone()));
            }
            if r.lost_focus() {
                ui.data_mut(|d| d.remove::<String>(key));
                if !text.trim().is_empty() && text.trim() != name {
                    out.push(act(LibraryCmd::Rename(text.trim().to_string())));
                }
            }
        });
    }
    ui.separator();
    ui.horizontal(|ui| {
        ui.label(RichText::new("Linked libraries").strong());
        let r = ui.button("Link library...");
        record_rect(ui, "libraries link", r.rect);
        if r.on_hover_text("Choose a published .rf file").clicked() {
            out.push(act(LibraryCmd::Link));
        }
    });
    if libs.is_empty() {
        ui.label(RichText::new("None yet: link a published .rf file to use its assets here.").color(WEAK).small());
    }
    for lib in libs {
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(&lib.name).strong());
                ui.label(RichText::new(&lib.path).color(WEAK).small());
                let r = ui.small_button("Unlink").on_hover_text("Copies stay, without update notices");
                record_rect(ui, &format!("libraries unlink {}", lib.name), r.rect);
                if r.clicked() {
                    out.push(act(LibraryCmd::Unlink(lib.id.clone())));
                }
            });
            if !lib.problem.is_empty() {
                ui.label(RichText::new(&lib.problem).color(Color32::from_rgb(220, 120, 60)));
            }
            let changed = lib.changed();
            if !changed.is_empty() {
                ui.label(format!("Changed: {}", changed.join(", ")));
            }
            for (kind, title) in [(AssetKind::Component, "Components"), (AssetKind::Style, "Styles"), (AssetKind::Collection, "Variables")] {
                let assets: Vec<&AssetView> = lib.assets.iter().filter(|a| a.kind == kind).collect();
                if assets.is_empty() {
                    continue;
                }
                ui.label(RichText::new(title).color(WEAK).small());
                for a in assets {
                    ui.horizontal(|ui| {
                        ui.add_space(8.0);
                        ui.label(&a.name);
                        let (text, enabled) = match (a.imported, a.changed) {
                            (false, _) => ("Use", true),
                            (true, true) => ("Changed", false),
                            (true, false) => ("In this file", false),
                        };
                        let r = ui.add_enabled(enabled, egui::Button::new(text).small());
                        record_rect(ui, &format!("libraries use {}", a.name), r.rect);
                        if r.on_hover_text("Copy it into this file with a link back to the library").clicked() {
                            out.push(act(LibraryCmd::Import { library: lib.id.clone(), kind: a.kind, id: a.id }));
                        }
                    });
                }
            }
        });
    }
}

/// A linked library file as last loaded.
struct Cached {
    modified: Option<SystemTime>,
    doc: Result<Document, String>,
}

/// The app's linked library files and when they were last checked.
#[derive(Default)]
pub struct Libraries {
    cache: HashMap<PathBuf, Cached>,
    last_poll: Option<Instant>,
    /// The changes last reported in the status line (reported again only when they differ).
    reported: Vec<String>,
    /// Each linked file and its modification time at the last check.
    stamps: Vec<(PathBuf, Option<SystemTime>)>,
}

impl Libraries {
    /// `link`'s library (reloaded when its file changed), or why it could not be loaded.
    fn load(&mut self, path: PathBuf, id: &str) -> Result<&Document, String> {
        let modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        let stale = self.cache.get(&path).is_none_or(|c| c.modified != modified || modified.is_none());
        if stale {
            let doc = match rf_mcp_core::load_library(&path, Some(id)) {
                rf_mcp_core::Loaded::Ok(d) => Ok(*d),
                rf_mcp_core::Loaded::Missing => Err("The file was not found.".into()),
                rf_mcp_core::Loaded::Unreadable(e) => Err(format!("The file could not be read: {e}")),
                rf_mcp_core::Loaded::NotALibrary => Err("The file is no longer published as this library.".into()),
            };
            self.cache.insert(path.clone(), Cached { modified, doc });
        }
        self.cache[&path].doc.as_ref().map_err(Clone::clone)
    }
}

impl App {
    fn library_docs(&mut self) -> Vec<(rf_model::LibraryLink, Result<Document, String>)> {
        let links = self.input.editor.library().links.clone();
        let doc_path = self.path.clone();
        links
            .into_iter()
            .map(|l| {
                let path = rf_io::resolve_library_path(doc_path.as_deref(), &l.path);
                let doc = self.libraries.load(path, &l.id).cloned();
                (l, doc)
            })
            .collect()
    }

    /// What the window lists, from the files as they are now.
    fn library_views(&mut self) -> Vec<LibView> {
        let docs = self.library_docs();
        let ed = &self.input.editor;
        docs.into_iter()
            .map(|(link, doc)| {
                let (problem, assets) = match &doc {
                    Ok(lib) => {
                        let changed: Vec<NodeId> = ed.library_changes(lib).into_iter().map(|c| c.source).collect();
                        let assets = rf_editor::library_assets(lib)
                            .into_iter()
                            .map(|a| AssetView { kind: a.kind, imported: ed.library().import_of(&link.id, a.id).is_some(), changed: changed.contains(&a.id), id: a.id, name: a.name })
                            .collect();
                        (String::new(), assets)
                    }
                    Err(e) => (e.clone(), Vec::new()),
                };
                LibView { id: link.id, name: link.name, path: link.path, problem, assets }
            })
            .collect()
    }

    fn refresh_library_window(&mut self, open: bool) {
        let views = self.library_views();
        let changed: Vec<String> = views.iter().flat_map(|l| l.changed().into_iter().map(|n| format!("{n} ({})", l.name))).collect();
        if changed != self.libraries.reported {
            if !changed.is_empty() {
                self.input.notice = Some(format!("Library updates: {} changed. Open Libraries to update.", changed.join(", ")));
            }
            self.libraries.reported = changed;
        }
        if let Some(ctx) = self.gui.as_ref().map(|g| g.ctx().clone()) {
            set_view(&ctx, views, open);
        }
    }

    /// Checks the linked library files (at most every `POLL`). True when the window or the
    /// status line may have changed.
    pub(crate) fn poll_libraries(&mut self) -> bool {
        if self.input.editor.library().links.is_empty() || self.libraries.last_poll.is_some_and(|t| t.elapsed() < POLL) {
            return false;
        }
        self.libraries.last_poll = Some(Instant::now());
        let doc_path = self.path.clone();
        let stamps: Vec<(PathBuf, Option<SystemTime>)> = self
            .input
            .editor
            .library()
            .links
            .iter()
            .map(|l| {
                let p = rf_io::resolve_library_path(doc_path.as_deref(), &l.path);
                let m = std::fs::metadata(&p).and_then(|m| m.modified()).ok();
                (p, m)
            })
            .collect();
        if stamps == self.libraries.stamps {
            return false;
        }
        self.libraries.stamps = stamps;
        self.refresh_library_window(false);
        true
    }

    /// Runs a Libraries window command; true when something visible changed.
    pub(crate) fn library_cmd(&mut self, cmd: LibraryCmd) -> bool {
        // The browser cannot link files on disk, nor make a library id (that needs the clock
        // and process id `rf_io::new_library_id` reads).
        if cfg!(target_arch = "wasm32") && matches!(cmd, LibraryCmd::Publish(_) | LibraryCmd::Link) {
            self.input.notice = Some(crate::files::desktop_only("Publishing and linking libraries"));
            return true;
        }
        self.props.end(&mut self.input.editor);
        self.input.end_text_edit();
        let ed = &mut self.input.editor;
        match cmd {
            LibraryCmd::Toggle => {
                if let Some(ctx) = self.gui.as_ref().map(|g| g.ctx().clone()) {
                    if is_open(&ctx) {
                        close(&ctx);
                        return true;
                    }
                }
                self.refresh_library_window(true);
                return true;
            }
            LibraryCmd::Publish(on) => {
                let mut l = ed.library().clone();
                l.published = on.then(|| {
                    let name = self.path.as_deref().and_then(|p| p.file_stem()).map_or_else(|| "Library".to_string(), |s| s.to_string_lossy().into_owned());
                    let seed = self.path.as_deref().map(|p| p.display().to_string()).unwrap_or_default();
                    l.published.clone().unwrap_or(Published { id: rf_io::new_library_id(&seed), name })
                });
                ed.set_library(l);
            }
            LibraryCmd::Rename(name) => {
                let mut l = ed.library().clone();
                if let Some(p) = &mut l.published {
                    p.name = name;
                }
                ed.set_library(l);
            }
            LibraryCmd::Link => {
                let w = self.dialog_parent();
                let Some(path) = crate::files::pick_open(w.as_deref()) else { return false };
                let lib = match rf_mcp_core::load_library(&path, None) {
                    rf_mcp_core::Loaded::Ok(d) => *d,
                    rf_mcp_core::Loaded::NotALibrary => {
                        self.error_dialog(format!("{} is not published as a library.\n\nOpen it, then use Libraries > Publish as a library, and save it.", path.display()));
                        return false;
                    }
                    rf_mcp_core::Loaded::Missing | rf_mcp_core::Loaded::Unreadable(_) => {
                        self.error_dialog(format!("Could not read {}.", path.display()));
                        return false;
                    }
                };
                if self.path.as_deref().and_then(|p| std::fs::canonicalize(p).ok()) == std::fs::canonicalize(&path).ok() {
                    self.error_dialog("A file cannot link itself.".into());
                    return false;
                }
                let p = lib.data().library.published.clone().expect("checked by load_library");
                let mut l = self.input.editor.library().clone();
                let link = rf_model::LibraryLink { id: p.id.clone(), name: p.name, path: rf_io::library_link_path(self.path.as_deref(), &path) };
                match l.links.iter_mut().find(|x| x.id == link.id) {
                    Some(x) => *x = link,
                    None => l.links.push(link),
                }
                if !self.input.editor.set_library(l) && self.input.editor.library().link(&p.id).is_none() {
                    self.error_dialog("The library could not be linked (too many libraries?).".into());
                }
            }
            LibraryCmd::Unlink(id) => {
                let mut l = ed.library().clone();
                l.links.retain(|x| x.id != id);
                l.imports.retain(|i| i.library != id);
                ed.set_library(l);
            }
            LibraryCmd::Import { library, kind, id } => {
                let docs = self.library_docs();
                let Some((_, Ok(lib))) = docs.into_iter().find(|(l, _)| l.id == library) else {
                    self.error_dialog("The library file could not be read.".into());
                    return false;
                };
                if let Err(e) = self.input.editor.import_library_asset(&lib, kind, id) {
                    self.error_dialog(format!("Could not use the {}:\n\n{e}", kind.name()));
                }
            }
            LibraryCmd::UpdateAll => {
                let docs: Vec<Document> = self.library_docs().into_iter().filter_map(|(_, d)| d.ok()).collect();
                let refs: Vec<&Document> = docs.iter().collect();
                match self.input.editor.update_from_libraries(&refs) {
                    Ok(done) if !done.is_empty() => self.input.notice = Some(format!("Updated {} from the libraries", done.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", "))),
                    Ok(_) => {}
                    Err(e) => self.error_dialog(format!("Could not update from the libraries:\n\n{e}")),
                }
            }
        }
        self.refresh_library_window(false);
        true
    }
}
