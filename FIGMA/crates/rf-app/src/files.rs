//! Native dialogs (rfd) and small helpers for file commands. Dialogs block the event loop.
//! In the browser (`web.rs`) the pickers to read files start the browser's picker and return
//! nothing (the files arrive later), and those to save return the name to download as.

use std::path::Path;
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;

use kurbo::{Affine, Size};
use rf_model::{Color, Document, NewNode, NodeKind, Paint};
#[cfg(not(target_arch = "wasm32"))]
use rfd::FileDialog;
use rfd::{MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};
use winit::window::Window;

const TITLE: &str = "rf";

/// A new document: one page with one white 800x600 artboard.
pub fn new_document() -> Document {
    let mut doc = Document::new(1);
    let root = doc.first_page();
    let mut frame = NewNode::new(NodeKind::Frame, "Artboard", Size::new(800.0, 600.0));
    frame.transform = Affine::IDENTITY;
    frame.fills = vec![Paint::Solid(Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 })];
    doc.insert(root, 0, frame).expect("the page exists and index 0 is in range");
    doc
}

/// File name for the window title and dialogs.
pub fn display_name(path: Option<&Path>) -> String {
    path.and_then(Path::file_name)
        .map_or_else(|| "Untitled".to_string(), |n| n.to_string_lossy().into_owned())
}

/// `rf — name` (`rf — name — page` when `page` is given), with `*` when dirty.
pub fn window_title(name: &str, page: Option<&str>, dirty: bool) -> String {
    let page = page.map_or_else(String::new, |p| format!(" — {p}"));
    format!("rf — {name}{page}{}", if dirty { "*" } else { "" })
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

#[cfg(not(target_arch = "wasm32"))]
fn with_default_extension(mut path: PathBuf, ext: &str) -> PathBuf {
    if path.extension().is_none() {
        path.set_extension(ext);
    }
    path
}

#[cfg(not(target_arch = "wasm32"))]
pub fn pick_open(parent: Option<&Window>) -> Option<PathBuf> {
    let mut d = FileDialog::new().set_title("Open").add_filter("rf document", &[rf_io::FILE_EXTENSION]);
    if let Some(w) = parent {
        d = d.set_parent(w);
    }
    d.pick_file()
}

#[cfg(not(target_arch = "wasm32"))]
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

#[cfg(not(target_arch = "wasm32"))]
pub fn pick_png(parent: Option<&Window>, file_name: &str) -> Option<PathBuf> {
    let mut d = FileDialog::new().set_title("Export PNG").set_file_name(file_name).add_filter("PNG image", &["png"]);
    if let Some(w) = parent {
        d = d.set_parent(w);
    }
    d.save_file().map(|p| with_default_extension(p, "png"))
}

/// Images to place (several may be chosen).
#[cfg(not(target_arch = "wasm32"))]
pub fn pick_images(parent: Option<&Window>) -> Vec<PathBuf> {
    let mut d = FileDialog::new().set_title("Place image").add_filter("Images (GIF: first frame)", &rf_io::IMAGE_EXTENSIONS);
    if let Some(w) = parent {
        d = d.set_parent(w);
    }
    d.pick_files().unwrap_or_default()
}

/// SVG, image, web page, Figma file JSON, design or drawing files to import.
#[cfg(not(target_arch = "wasm32"))]
pub fn pick_import(parent: Option<&Window>) -> Vec<PathBuf> {
    let mut exts = vec!["svg", "json"];
    exts.extend(rf_io::IMAGE_EXTENSIONS);
    exts.extend(rf_io::HTML_EXTENSIONS);
    exts.extend(rf_io::FOREIGN_EXTENSIONS);
    let mut d = FileDialog::new()
        .set_title("Import")
        .add_filter("SVG, image, web page, Figma JSON, design or drawing", &exts)
        .add_filter("SVG", &["svg"])
        .add_filter("Web page or React component (HTML, JSX)", &rf_io::HTML_EXTENSIONS)
        .add_filter("Figma file JSON (REST API)", &["json"])
        .add_filter("Design or drawing", &rf_io::FOREIGN_EXTENSIONS);
    if let Some(w) = parent {
        d = d.set_parent(w);
    }
    d.pick_files().unwrap_or_default()
}

/// A JSON file to read (`save: false`) or write.
#[cfg(not(target_arch = "wasm32"))]
pub fn pick_json(parent: Option<&Window>, save: bool, file_name: &str) -> Option<PathBuf> {
    let mut d = FileDialog::new().set_title(if save { "Export tokens" } else { "Import tokens" }).set_file_name(file_name).add_filter("JSON", &["json"]);
    if let Some(w) = parent {
        d = d.set_parent(w);
    }
    if save {
        d.save_file().map(|p| with_default_extension(p, "json"))
    } else {
        d.pick_file()
    }
}

/// Where to save a Penpot file.
#[cfg(not(target_arch = "wasm32"))]
pub fn pick_penpot(parent: Option<&Window>, file_name: &str) -> Option<PathBuf> {
    let mut d = FileDialog::new().set_title("Export Penpot file").set_file_name(file_name).add_filter("Penpot file", &["penpot"]);
    if let Some(w) = parent {
        d = d.set_parent(w);
    }
    d.save_file().map(|p| with_default_extension(p, "penpot"))
}

/// Where to save a prototype recording.
#[cfg(not(target_arch = "wasm32"))]
pub fn pick_gif(parent: Option<&Window>, file_name: &str) -> Option<PathBuf> {
    let mut d = FileDialog::new().set_title("Save recording").set_file_name(file_name).add_filter("Animated GIF", &["gif"]);
    if let Some(w) = parent {
        d = d.set_parent(w);
    }
    d.save_file().map(|p| with_default_extension(p, "gif"))
}

/// A folder to export into.
#[cfg(not(target_arch = "wasm32"))]
pub fn pick_folder(parent: Option<&Window>, title: &str) -> Option<PathBuf> {
    let mut d = FileDialog::new().set_title(title);
    if let Some(w) = parent {
        d = d.set_parent(w);
    }
    d.pick_folder()
}

/// The browser's pickers (see the module comment).
#[cfg(target_arch = "wasm32")]
mod browser {
    use std::path::PathBuf;

    use crate::web::{ask_name, pick, Pick};
    use winit::window::Window;

    pub fn pick_open(_: Option<&Window>) -> Option<PathBuf> {
        pick(Pick::Open);
        None
    }

    pub fn pick_save(_: Option<&Window>, file_name: &str) -> Option<PathBuf> {
        ask_name("Save As", file_name, rf_io::FILE_EXTENSION)
    }

    pub fn pick_png(_: Option<&Window>, file_name: &str) -> Option<PathBuf> {
        ask_name("Export PNG", file_name, "png")
    }

    pub fn pick_images(_: Option<&Window>) -> Vec<PathBuf> {
        pick(Pick::Place);
        Vec::new()
    }

    pub fn pick_import(_: Option<&Window>) -> Vec<PathBuf> {
        pick(Pick::Import);
        Vec::new()
    }

    pub fn pick_json(_: Option<&Window>, save: bool, file_name: &str) -> Option<PathBuf> {
        if save {
            return ask_name("Export tokens", file_name, "json");
        }
        pick(Pick::Tokens);
        None
    }

    pub fn pick_penpot(_: Option<&Window>, file_name: &str) -> Option<PathBuf> {
        ask_name("Export Penpot file", file_name, "penpot")
    }

    pub fn pick_gif(_: Option<&Window>, file_name: &str) -> Option<PathBuf> {
        ask_name("Save recording", file_name, "gif")
    }

    /// Files "in" this folder are downloads.
    pub fn pick_folder(_: Option<&Window>, _: &str) -> Option<PathBuf> {
        Some(PathBuf::new())
    }
}

#[cfg(target_arch = "wasm32")]
pub use browser::*;

/// Writes `bytes` to `path`; in the browser, downloads them under the path's file name.
pub fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    #[cfg(target_arch = "wasm32")]
    return crate::web::download(&display_name(Some(path)), bytes);
    #[cfg(not(target_arch = "wasm32"))]
    std::fs::write(path, bytes)
}

/// `rf_io::write_code_export` into `folder`; in the browser, downloads the files as
/// `<name>.zip` instead. What was written, for the user.
pub fn write_code_export(e: &rf_io::CodeExport, folder: &Path, name: &str) -> Result<String, String> {
    if cfg!(target_arch = "wasm32") {
        let zip = format!("{}.zip", crate::export::safe_file_stem(name));
        let bytes = e.to_zip().map_err(|e| e.to_string())?;
        write(Path::new(&zip), &bytes).map_err(|e| e.to_string())?;
        return Ok(format!("Downloaded {zip} with {} files", e.files().len()));
    }
    let written = rf_io::write_code_export(e, folder).map_err(|e| e.to_string())?;
    Ok(format!("Exported {} files to {}", written.len(), folder.display()))
}

/// `rf_io::save_document`; in the browser, downloads the document under the path's name.
pub fn save_document(doc: &Document, path: &Path) -> Result<(), rf_io::IoError> {
    #[cfg(target_arch = "wasm32")]
    return rf_io::document_to_string(doc).and_then(|text| write(path, text.as_bytes()).map_err(rf_io::IoError::Io));
    #[cfg(not(target_arch = "wasm32"))]
    rf_io::save_document(doc, path)
}

/// Why a command does nothing in the browser build.
pub fn desktop_only(what: &str) -> String {
    format!("{what} needs the desktop app")
}

/// Import, export and clipboard-format commands (File menu, Export section, Edit menu).
#[derive(Debug, Clone, PartialEq)]
pub enum IoCmd {
    /// Ctrl+Shift+K.
    PlaceImage,
    Import,
    CopyAsPng,
    CopyAsSvg,
    /// Save every page as a `.penpot` file.
    ExportPenpot,
    /// Replace a node's export settings (one undo step).
    SetExport(rf_model::NodeId, Vec<rf_model::ExportSetting>),
    /// Export one node's settings into a folder the user picks.
    ExportNode(rf_model::NodeId),
    /// Set how the selected layer's image fill `fill` (index) fits its box.
    ImageMode(usize, rf_model::ImageScaleMode),
    /// Save a variable collection as JSON design tokens.
    ExportTokens(rf_model::CollectionId),
    /// Read JSON design tokens into a collection.
    ImportTokens,
    /// Print the selection, or else the current page (`print`).
    Print,
    /// Record the current page's prototype (from this flow, else the default start) as a GIF.
    RecordGif(Option<String>),
}

fn message(parent: Option<&Window>, level: MessageLevel, text: &str, buttons: MessageButtons) -> MessageDialogResult {
    let mut d = MessageDialog::new().set_title(TITLE).set_level(level).set_description(text).set_buttons(buttons);
    if let Some(w) = parent {
        d = d.set_parent(w);
    }
    d.show()
}

/// True for an address safe to hand to the system: an http(s) link (as `rf_model::valid_url`)
/// or a `mailto:` address, without spaces or control characters.
pub fn openable_url(url: &str) -> bool {
    if let Some(rest) = url.strip_prefix("mailto:") {
        return !rest.is_empty()
            && url.chars().count() <= rf_model::MAX_URL_CHARS
            && !url.chars().any(|c| c.is_whitespace() || c.is_control());
    }
    rf_model::valid_url(url)
}

/// Opens `url` in the default browser or mail app (http, https or mailto only; false when
/// refused). The URL is passed as one argument to the system opener, never through a shell.
pub fn open_url(url: &str) -> bool {
    if !openable_url(url) {
        return false;
    }
    #[cfg(target_arch = "wasm32")]
    return crate::web::open_url(url);
    #[cfg(not(target_arch = "wasm32"))]
    {
        let url = url.to_string();
        std::thread::spawn(move || {
            let mut cmd = if cfg!(target_os = "windows") {
                let mut c = std::process::Command::new("rundll32");
                c.arg("url.dll,FileProtocolHandler");
                c
            } else if cfg!(target_os = "macos") {
                std::process::Command::new("open")
            } else {
                std::process::Command::new("xdg-open")
            };
            let _ = cmd.arg(url).status();
        });
        true
    }
}

pub fn show_error(parent: Option<&Window>, text: &str) {
    message(parent, MessageLevel::Error, text, MessageButtons::Ok);
}

pub fn show_info(parent: Option<&Window>, text: &str) {
    message(parent, MessageLevel::Info, text, MessageButtons::Ok);
}

/// Stock Yes/No/Cancel (custom button text needs a Windows manifest); the text says what each does.
pub fn confirm_unsaved(parent: Option<&Window>, name: &str) -> Unsaved {
    // The browser's confirmation has two buttons: OK discards (Ctrl+S downloads a copy first).
    if cfg!(target_arch = "wasm32") {
        let text = format!("{name} has unsaved changes.\n\nOK: discard them\nCancel: go back");
        return match message(parent, MessageLevel::Warning, &text, MessageButtons::OkCancel) {
            MessageDialogResult::Ok => Unsaved::Discard,
            _ => Unsaved::Cancel,
        };
    }
    let text = format!(
        "{name} has unsaved changes.\n\nYes: save them first\nNo: discard them\nCancel: go back"
    );
    match message(parent, MessageLevel::Warning, &text, MessageButtons::YesNoCancel) {
        MessageDialogResult::Yes => Unsaved::Save,
        MessageDialogResult::No => Unsaved::Discard,
        _ => Unsaved::Cancel,
    }
}

/// Asks about unsaved work left by a crash: restore it (`true`), delete it (`false`) or
/// decide at the next start (`None`).
pub fn confirm_recover(parent: Option<&Window>, name: &str, minutes: u64) -> Option<bool> {
    let age = match minutes {
        0 => "less than a minute".to_string(),
        m if m < 120 => format!("{m} minutes"),
        m if m < 48 * 60 => format!("{} hours", m / 60),
        m => format!("{} days", m / (24 * 60)),
    };
    let text = format!(
        "rf did not close properly and has unsaved changes to {name}, saved automatically {age} ago.\n\nYes: restore them\nNo: delete them\nCancel: ask again next time"
    );
    match message(parent, MessageLevel::Warning, &text, MessageButtons::YesNoCancel) {
        MessageDialogResult::Yes => Some(true),
        MessageDialogResult::No => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rf_scene::{is_artboard, world_bounds};

    #[test]
    fn only_http_https_and_mailto_addresses_are_opened() {
        for ok in ["https://example.com/a?b=1", "http://localhost:3000", "mailto:dev@example.com"] {
            assert!(openable_url(ok), "{ok}");
        }
        for bad in ["file:///etc/passwd", "javascript:alert(1)", "ftp://x.org", "https://", "mailto:", "https://a b.com", "-oProxy", ""] {
            assert!(!openable_url(bad), "{bad}");
            assert!(!open_url(bad));
        }
    }

    #[test]
    fn new_document_is_one_white_800_by_600_artboard_and_saves() {
        let doc = new_document();
        let kids = doc.children(doc.first_page());
        assert_eq!(kids.len(), 1);
        let id = kids[0];
        assert!(is_artboard(&doc, id));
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
        assert_eq!(window_title(&display_name(None), None, false), "rf — Untitled");
        assert_eq!(window_title(&display_name(Some(p)), None, true), "rf — logo.rf*");
        assert_eq!(window_title(&display_name(Some(p)), Some("Icons"), false), "rf — logo.rf — Icons");
    }

    #[test]
    fn default_names_follow_the_document() {
        assert_eq!(default_file_name(None, "png"), "Untitled.png");
        assert_eq!(default_file_name(Some(Path::new("a/b/logo.rf")), "png"), "logo.png");
        assert_eq!(default_file_name(Some(Path::new("logo.rf")), "rf"), "logo.rf");
    }

    #[test]
    fn ctrl_shift_k_places_an_image() {
        use crate::input::{KeyIn, Mods};
        let m = |ctrl, shift, alt| Mods { ctrl, shift, alt };
        let io = |k, mods| match crate::commands::app_key(k, mods) {
            Some(crate::ui::Action::Io(c)) => Some(c),
            _ => None,
        };
        assert_eq!(io(KeyIn::Char('k'), m(true, true, false)), Some(IoCmd::PlaceImage));
        assert_eq!(io(KeyIn::Char('k'), m(true, false, false)), None);
        assert_eq!(io(KeyIn::Char('j'), m(true, true, false)), None);
    }

    #[test]
    fn extension_is_added_only_when_missing() {
        assert_eq!(with_default_extension(PathBuf::from("a/logo"), "rf"), PathBuf::from("a/logo.rf"));
        assert_eq!(with_default_extension(PathBuf::from("a/logo.txt"), "rf"), PathBuf::from("a/logo.txt"));
    }
}
