//! Native dialogs (rfd) and small helpers for file commands. Dialogs block the event loop.

use std::path::{Path, PathBuf};

use kurbo::{Affine, Size};
use rf_model::{Color, Document, NewNode, NodeKind, Paint};
use rfd::{FileDialog, MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};
use winit::window::Window;

const TITLE: &str = "rf";

/// A new document: one white 800x600 artboard.
pub fn new_document() -> Document {
    let mut doc = Document::new(1);
    let root = doc.root();
    let mut frame = NewNode::new(NodeKind::Frame, "Artboard", Size::new(800.0, 600.0));
    frame.transform = Affine::IDENTITY;
    frame.fills = vec![Paint::Solid(Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 })];
    doc.insert(root, 0, frame).expect("the root exists and index 0 is in range");
    doc
}

/// File name for the window title and dialogs.
pub fn display_name(path: Option<&Path>) -> String {
    path.and_then(Path::file_name)
        .map_or_else(|| "Untitled".to_string(), |n| n.to_string_lossy().into_owned())
}

/// `name`, `name*` when dirty, then the tool/zoom text.
pub fn window_title(path: Option<&Path>, dirty: bool, tool_text: &str) -> String {
    format!("{}{} — {tool_text}", display_name(path), if dirty { "*" } else { "" })
}

/// The document's file name with `ext` in place of its extension ("Untitled" without a file).
pub fn default_file_name(path: Option<&Path>, ext: &str) -> String {
    let stem = path.and_then(Path::file_stem).map_or_else(|| "Untitled".into(), |s| s.to_string_lossy());
    format!("{stem}.{ext}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unsaved {
    Save,
    Discard,
    Cancel,
}

fn with_default_extension(mut path: PathBuf, ext: &str) -> PathBuf {
    if path.extension().is_none() {
        path.set_extension(ext);
    }
    path
}

pub fn pick_open(parent: Option<&Window>) -> Option<PathBuf> {
    let mut d = FileDialog::new().set_title("Open").add_filter("rf document", &[rf_io::FILE_EXTENSION]);
    if let Some(w) = parent {
        d = d.set_parent(w);
    }
    d.pick_file()
}

pub fn pick_save(parent: Option<&Window>, file_name: &str) -> Option<PathBuf> {
    let mut d = FileDialog::new()
        .set_title("Save As")
        .set_file_name(file_name)
        .add_filter("rf document", &[rf_io::FILE_EXTENSION]);
    if let Some(w) = parent {
        d = d.set_parent(w);
    }
    d.save_file().map(|p| with_default_extension(p, rf_io::FILE_EXTENSION))
}

pub fn pick_png(parent: Option<&Window>, file_name: &str) -> Option<PathBuf> {
    let mut d = FileDialog::new().set_title("Export PNG").set_file_name(file_name).add_filter("PNG image", &["png"]);
    if let Some(w) = parent {
        d = d.set_parent(w);
    }
    d.save_file().map(|p| with_default_extension(p, "png"))
}

fn message(parent: Option<&Window>, level: MessageLevel, text: &str, buttons: MessageButtons) -> MessageDialogResult {
    let mut d = MessageDialog::new().set_title(TITLE).set_level(level).set_description(text).set_buttons(buttons);
    if let Some(w) = parent {
        d = d.set_parent(w);
    }
    d.show()
}

pub fn show_error(parent: Option<&Window>, text: &str) {
    message(parent, MessageLevel::Error, text, MessageButtons::Ok);
}

pub fn show_info(parent: Option<&Window>, text: &str) {
    message(parent, MessageLevel::Info, text, MessageButtons::Ok);
}

/// Stock Yes/No/Cancel (custom button text needs a Windows manifest); the text says what each does.
pub fn confirm_unsaved(parent: Option<&Window>, name: &str) -> Unsaved {
    let text = format!(
        "{name} has unsaved changes.\n\nYes: save them first\nNo: discard them\nCancel: go back"
    );
    match message(parent, MessageLevel::Warning, &text, MessageButtons::YesNoCancel) {
        MessageDialogResult::Yes => Unsaved::Save,
        MessageDialogResult::No => Unsaved::Discard,
        _ => Unsaved::Cancel,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rf_scene::{is_top_level_frame, world_bounds};

    #[test]
    fn new_document_is_one_white_800_by_600_artboard_and_saves() {
        let doc = new_document();
        let kids = doc.children(doc.root());
        assert_eq!(kids.len(), 1);
        let id = kids[0];
        assert!(is_top_level_frame(&doc, id));
        let b = world_bounds(&doc, id).unwrap();
        assert_eq!((b.x0, b.y0, b.width(), b.height()), (0.0, 0.0, 800.0, 600.0));
        let n = doc.get(id).unwrap();
        assert_eq!(n.fills, vec![Paint::Solid(Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 })]);
        let text = rf_io::document_to_string(&doc).unwrap();
        assert_eq!(rf_io::document_from_str(&text).unwrap().len(), doc.len());
    }

    #[test]
    fn title_shows_name_and_dirty_star() {
        let p = Path::new("/tmp/work/logo.rf");
        assert_eq!(window_title(None, false, "rf — Select"), "Untitled — rf — Select");
        assert_eq!(window_title(Some(p), true, "rf — Select"), "logo.rf* — rf — Select");
        assert_eq!(window_title(Some(p), false, "x"), "logo.rf — x");
    }

    #[test]
    fn default_names_follow_the_document() {
        assert_eq!(default_file_name(None, "png"), "Untitled.png");
        assert_eq!(default_file_name(Some(Path::new("a/b/logo.rf")), "png"), "logo.png");
        assert_eq!(default_file_name(Some(Path::new("logo.rf")), "rf"), "logo.rf");
    }

    #[test]
    fn extension_is_added_only_when_missing() {
        assert_eq!(with_default_extension(PathBuf::from("a/logo"), "rf"), PathBuf::from("a/logo.rf"));
        assert_eq!(with_default_extension(PathBuf::from("a/logo.txt"), "rf"), PathBuf::from("a/logo.txt"));
    }
}
