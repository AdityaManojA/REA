//! The app's import, export and copy-as commands (`files::IoCmd`), dropped files and
//! File → Export…. Dialogs block; results are reported in dialogs or the status notice.

use std::path::PathBuf;

use kurbo::{Point, Rect};

use rf_io::Tokens;

use crate::files::{self, IoCmd};
use crate::import::Source;
use crate::{clip, export, import, App};

impl App {
    /// The visible canvas in world units.
    pub(crate) fn visible_world(&self) -> Rect {
        let v = self.input.view;
        let (a, b) = (v.screen_to_world(Point::new(self.canvas.x0, self.canvas.y0)), v.screen_to_world(Point::new(self.canvas.x1, self.canvas.y1)));
        Rect::from_points(a, b)
    }

    /// Where dropped or placed things go: the pointer when it is over the canvas, else the
    /// canvas centre (world units).
    fn drop_point(&self) -> Point {
        let cursor = self.input.cursor();
        let v = self.input.view;
        if self.canvas.contains(cursor) {
            v.screen_to_world(cursor)
        } else {
            v.screen_to_world(self.canvas.center())
        }
    }

    /// Runs an import, export or copy-as command; true when something visible changed.
    pub(crate) fn run_io(&mut self, cmd: IoCmd) -> bool {
        self.props.end(&mut self.input.editor);
        self.input.end_text_edit();
        #[cfg(target_arch = "wasm32")]
        if self.web_refuses(&cmd) {
            return true;
        }
        match cmd {
            IoCmd::PlaceImage | IoCmd::Import => {
                let w = self.dialog_parent();
                let paths = if cmd == IoCmd::PlaceImage { files::pick_images(w.as_deref()) } else { files::pick_import(w.as_deref()) };
                let centre = self.input.view.screen_to_world(self.canvas.center());
                self.import(paths.into_iter().map(Source::Path).collect(), centre)
            }
            IoCmd::CopyAsPng => clip::copy_as(&mut self.input, &mut self.clipboard, false, self.backend),
            IoCmd::CopyAsSvg => clip::copy_as(&mut self.input, &mut self.clipboard, true, self.backend),
            IoCmd::SetExport(id, settings) => self.input.editor.set_export_settings(id, settings),
            IoCmd::ImageMode(index, mode) => {
                let before = self.input.editor.doc().clone();
                self.input.editor.edit_fills(|fills| {
                    let mut f = fills.to_vec();
                    if let Some(ip) = f.get(index).and_then(|p| p.image().cloned()) {
                        f[index] = f[index].with_base(rf_model::Paint::Image(rf_model::ImagePaint { mode, ..ip }));
                    }
                    f
                });
                self.input.editor.doc() != &before
            }
            IoCmd::ExportNode(id) => {
                self.export_to_folder(&[id]);
                false
            }
            IoCmd::ExportPenpot => {
                self.export_penpot();
                false
            }
            IoCmd::ExportTokens(c) => {
                self.export_tokens(c);
                false
            }
            IoCmd::ImportTokens => self.import_tokens(),
            IoCmd::Print => self.print(),
            IoCmd::RecordGif(flow) => {
                self.record_gif(flow);
                false
            }
        }
    }

    /// Prints the selection or the current page (`print`).
    #[cfg(not(target_arch = "wasm32"))]
    fn print(&mut self) -> bool {
        let ed = &self.input.editor;
        let sent = crate::print::write_print_pdf(ed.doc(), ed.current_page(), ed.selection()).and_then(|(pdf, _)| crate::print::send(&pdf));
        match sent {
            Ok(note) => self.input.notice = Some(note.into()),
            Err(e) => self.error_dialog(e),
        }
        true
    }

    /// Writes every page as a Penpot file the user picks.
    fn export_penpot(&mut self) {
        let name = files::default_file_name(self.path.as_deref(), "penpot");
        let w = self.dialog_parent();
        let Some(path) = files::pick_penpot(w.as_deref(), &name) else { return };
        let title = path.file_stem().map_or_else(|| "Untitled".into(), |s| s.to_string_lossy().into_owned());
        let written = rf_io::export_penpot(self.input.editor.doc(), &title)
            .map_err(|e| e.to_string())
            .and_then(|out| files::write(&path, &out.bytes).map(|()| out.warnings).map_err(|e| e.to_string()));
        match written {
            Ok(warnings) if warnings.is_empty() => self.input.notice = Some(format!("Exported {}", path.display())),
            Ok(warnings) => self.input.notice = Some(format!("Exported {}; left out: {}", path.display(), warnings.join(", "))),
            Err(e) => self.error_dialog(format!("Could not export {}:\n\n{e}", path.display())),
        }
    }

    /// Writes a variable collection as JSON design tokens to a file the user picks.
    fn export_tokens(&mut self, c: rf_model::CollectionId) {
        let data = self.input.editor.doc().data();
        let Some(col) = data.collection(c) else { return };
        let (cname, name) = (col.name.clone(), format!("{}.tokens.json", col.name.replace(['/', '\\'], "-")));
        let text = match rf_io::export_tokens(col, data) {
            Ok(t) => t,
            Err(e) => return self.error_dialog(format!("Could not export the variables:\n\n{e}")),
        };
        let w = self.dialog_parent();
        let Some(path) = files::pick_json(w.as_deref(), true, &name) else { return };
        match files::write(&path, text.as_bytes()) {
            Ok(()) => self.input.notice = Some(format!("Exported {cname} to {}", path.display())),
            Err(e) => self.error_dialog(format!("Could not write {}:\n\n{e}", path.display())),
        }
    }

    /// Reads a JSON design token file into the collection it names (or one named after the
    /// file); one undo step. True when the document changed.
    fn import_tokens(&mut self) -> bool {
        let w = self.dialog_parent();
        let Some(path) = files::pick_json(w.as_deref(), false, "") else { return false };
        let text = std::fs::read_to_string(&path).map_err(|e| e.to_string());
        self.import_tokens_from(&path, text)
    }

    /// `import_tokens` of the file `path`, read as `text`.
    pub(crate) fn import_tokens_from(&mut self, path: &std::path::Path, text: Result<String, String>) -> bool {
        let parsed = text.and_then(|t| rf_io::parse_tokens(&t).map_err(|e| e.to_string()));
        let Tokens { collection: name, modes, variables: vars } = match parsed {
            Ok(p) => p,
            Err(e) => {
                self.error_dialog(format!("Could not read {}:\n\n{e}", path.display()));
                return false;
            }
        };
        let stem = path.file_name().and_then(|n| n.to_str()).map(|n| n.split('.').next().unwrap_or(n)).unwrap_or("Tokens");
        let name = name.unwrap_or_else(|| stem.to_string());
        match self.input.editor.import_variables(&name, &modes, &vars) {
            Ok(_) => {
                self.input.notice = Some(format!("Imported {} variables into {name}", vars.len()));
                true
            }
            Err(e) => {
                self.error_dialog(format!("Could not import the variables:\n\n{e}"));
                false
            }
        }
    }

    /// Imports `files` at `at` as one undo step and reports problems.
    pub(crate) fn import(&mut self, files: Vec<Source>, at: Point) -> bool {
        if files.is_empty() {
            return false;
        }
        let view = self.visible_world();
        // A .json file is a Figma file: its pages are added; everything else is placed.
        let (figma, files): (Vec<Source>, Vec<Source>) = files.into_iter().partition(|f| crate::import_figma::is_json(f.path()));
        let mut report = import::import_files(&mut self.input, &files, at, view);
        for p in &figma {
            let r = crate::import_figma::import_figma(&mut self.input, p);
            report.placed += r.placed;
            report.notes.extend(r.notes);
        }
        if let Some(note) = report.notice() {
            if report.placed == 0 {
                self.error_dialog(format!("Nothing was imported:\n\n{}", note.replace("; ", "\n")));
            } else {
                self.input.notice = Some(note);
            }
        }
        true
    }

    /// Files dropped on the window arrive one event each: they are collected and imported
    /// together (one undo step) once the event batch is over.
    pub(crate) fn drop_file(&mut self, path: PathBuf) {
        self.dropped.push(path);
    }

    /// Imports the collected dropped files at the pointer; true when there were any.
    pub(crate) fn flush_drops(&mut self) -> bool {
        if self.dropped.is_empty() {
            return false;
        }
        let paths = std::mem::take(&mut self.dropped);
        self.input.cancel();
        let at = self.drop_point();
        self.import(paths.into_iter().map(Source::Path).collect(), at)
    }

    /// File → Export… (Ctrl+Shift+E): every layer with export settings into a folder, or the
    /// whole document as a 2× PNG when no layer has any.
    pub(crate) fn export_settings_or_png(&mut self) {
        let ids = export::nodes_with_settings(self.input.editor.doc());
        if ids.is_empty() {
            self.export_png();
        } else {
            self.export_to_folder(&ids);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn export_to_folder(&mut self, ids: &[rf_model::NodeId]) {
        let w = self.dialog_parent();
        let Some(folder) = files::pick_folder(w.as_deref(), "Export to folder") else { return };
        let export::ExportReport { written, failed, warnings } = export::export_nodes(self.input.editor.doc(), ids, &folder, self.backend);
        if !warnings.is_empty() {
            self.input.notice = Some(format!("Not exported: {}", warnings.join("; ")));
        }
        if failed.is_empty() {
            let n = written.len();
            files::show_info(w.as_deref(), &format!("Exported {n} file{} to {}", if n == 1 { "" } else { "s" }, folder.display()));
        } else {
            self.error_dialog(format!("Exported {} files; these failed:\n\n{}", written.len(), failed.join("\n")));
        }
    }
}
