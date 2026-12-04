//! The app's import, export and copy-as commands (`files::IoCmd`), dropped files and
//! File → Export…. Dialogs block; results are reported in dialogs or the status notice.

use std::path::PathBuf;

use kurbo::{Point, Rect};

use crate::files::{self, IoCmd};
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
        match cmd {
            IoCmd::PlaceImage | IoCmd::Import => {
                let w = self.dialog_parent();
                let paths = if cmd == IoCmd::PlaceImage { files::pick_images(w.as_deref()) } else { files::pick_import(w.as_deref()) };
                let centre = self.input.view.screen_to_world(self.canvas.center());
                self.import(&paths, centre)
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
        }
    }

    /// Imports `paths` at `at` as one undo step and reports problems.
    fn import(&mut self, paths: &[PathBuf], at: Point) -> bool {
        if paths.is_empty() {
            return false;
        }
        let view = self.visible_world();
        let report = import::import_paths(&mut self.input, paths, at, view);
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
        self.import(&paths, at)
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
