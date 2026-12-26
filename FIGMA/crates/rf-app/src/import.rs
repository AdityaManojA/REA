//! Placing images and importing SVG: from files (Place image…, Import…, drag and drop) and
//! from the clipboard. Each import batch is one undo step; what is placed lands on the
//! artboard under the drop point (see `Editor::paste`) and is selected.

use std::io::Read;
use std::path::{Path, PathBuf};

use kurbo::{Affine, Point, Rect, Size, Vec2};
use rf_model::{Document, ImageBlob, ImagePaint, ImageScaleMode, NewNode, NodeId, NodeKind, Paint};

use crate::input::Input;

/// Placed images fit inside this fraction of the visible canvas.
const FIT_FRACTION: f64 = 0.8;
/// Each further item of a batch is offset by this much.
const CASCADE: f64 = 20.0;

/// What an import did: the number of top-level layers added and messages for the user.
#[derive(Debug, Default, PartialEq)]
pub struct Report {
    pub placed: usize,
    pub notes: Vec<String>,
}

impl Report {
    /// One notice line, or `None` when there is nothing to say.
    pub fn notice(&self) -> Option<String> {
        (!self.notes.is_empty()).then(|| self.notes.join("; "))
    }
}

/// The size of an image placed at 1 unit per pixel, scaled down to fit `FIT_FRACTION` of
/// `view` (world units) when larger.
pub fn placed_size(width: u32, height: u32, view: Rect) -> Size {
    let (w, h) = (f64::from(width), f64::from(height));
    let s = (view.width() * FIT_FRACTION / w).min(view.height() * FIT_FRACTION / h).min(1.0);
    let s = if s.is_finite() && s > 0.0 { s } else { 1.0 };
    Size::new((w * s).max(1.0), (h * s).max(1.0))
}

/// Adds to `clip`'s page a rectangle named `name`, sized by `placed_size`, with `blob` as
/// its one image fill, at `at`.
fn add_image_node(clip: &mut Document, name: String, blob: ImageBlob, at: Vec2, view: Rect) -> Result<NodeId, String> {
    let size = placed_size(blob.width, blob.height, view);
    let id = clip.add_image(blob).map_err(|e| format!("{name}: {e}"))?;
    let mut n = NewNode::new(NodeKind::RoundedRectangle, name, size);
    n.transform = Affine::translate(at);
    n.fills = vec![Paint::Image(ImagePaint::new(id, ImageScaleMode::Fill))];
    let root = clip.first_page();
    clip.insert(root, clip.children(root).len(), n).map_err(|e| e.to_string())
}

/// A clipboard-style document holding one image rectangle per item, cascaded from the
/// origin.
pub fn image_clip(items: Vec<(String, ImageBlob)>, view: Rect) -> Result<Document, String> {
    let mut clip = Document::new(0);
    for (i, (name, blob)) in items.into_iter().enumerate() {
        add_image_node(&mut clip, name, blob, Vec2::new(CASCADE, CASCADE) * i as f64, view)?;
    }
    Ok(clip)
}

/// Pastes `clip`'s layers centred on `at`; returns the new top-level ids.
fn place(input: &mut Input, clip: &Document, at: Point) -> Vec<NodeId> {
    let centre = clip
        .children(clip.first_page())
        .iter()
        .filter_map(|id| rf_scene::node_bounds(clip, *id))
        .reduce(|a, b| a.union(b))
        .map(|b| b.center());
    let Some(centre) = centre else { return Vec::new() };
    input.editor.paste(clip, at - centre)
}

/// Reads at most `limit` bytes of `path`; an error when it is larger.
fn read_limited(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    let f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut buf = Vec::new();
    f.take(limit as u64 + 1).read_to_end(&mut buf).map_err(|e| e.to_string())?;
    if buf.len() > limit {
        return Err(format!("larger than {} MB", limit / (1024 * 1024)));
    }
    Ok(buf)
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(|| "Image".into(), |n| n.to_string_lossy().into_owned())
}

fn is_svg(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg"))
}

fn is_image(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| rf_io::IMAGE_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// For an HTML page `Some(false)`, for a React component (`.jsx`) `Some(true)`.
fn html_kind(path: &Path) -> Option<bool> {
    let ext = path.extension().and_then(|e| e.to_str())?.to_ascii_lowercase();
    rf_io::HTML_EXTENSIONS.contains(&ext.as_str()).then_some(ext == "jsx")
}

/// A page (or component) as one frame with auto layout; the files it links are read from its
/// folder and the folder above (none for a file picked in the browser).
fn import_html(clip: &mut Document, file: &Source, name: &str, jsx: bool) -> Result<rf_io::HtmlImport, String> {
    let text = file.read(rf_io::MAX_HTML_BYTES).and_then(|b| String::from_utf8(b).map_err(|_| "not UTF-8 text".into()))?;
    let base = file.path().parent().unwrap_or(Path::new("."));
    let files = rf_io::html_files_in(base, base.parent().unwrap_or(base));
    let src = rf_io::HtmlSource { name, width: rf_io::DEFAULT_VIEWPORT, jsx, files: &files };
    rf_io::import_html_into(clip, &text, &src).map_err(|e| e.to_string())
}

/// The path's extension when `rf_io::import_foreign_into` reads it.
fn foreign_ext(path: &Path) -> Option<&str> {
    path.extension().and_then(|e| e.to_str()).filter(|e| rf_io::FOREIGN_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// A file to import: on disk, or in the browser a picked file's name and contents.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    Path(PathBuf),
    #[cfg(target_arch = "wasm32")]
    Picked(String, Vec<u8>),
}

impl Source {
    /// The path, or the picked file's name (as a path: its extension says what it is).
    pub fn path(&self) -> &Path {
        match self {
            Source::Path(p) => p,
            #[cfg(target_arch = "wasm32")]
            Source::Picked(name, _) => Path::new(name),
        }
    }

    /// The contents, at most `limit` bytes (an error when there are more).
    pub fn read(&self, limit: usize) -> Result<Vec<u8>, String> {
        match self {
            Source::Path(p) => read_limited(p, limit),
            #[cfg(target_arch = "wasm32")]
            Source::Picked(_, b) if b.len() > limit => Err(format!("larger than {} MB", limit / (1024 * 1024))),
            #[cfg(target_arch = "wasm32")]
            Source::Picked(_, b) => Ok(b.clone()),
        }
    }

    fn image(&self) -> Result<rf_model::ImageBlob, rf_io::IoError> {
        match self {
            Source::Path(p) => rf_io::read_image_file(p),
            #[cfg(target_arch = "wasm32")]
            Source::Picked(_, b) => rf_io::image_blob_from_bytes(b),
        }
    }
}

/// Imports `files` (SVG, PNG/JPEG/WebP/GIF, HTML / JSX and `rf_io::FOREIGN_EXTENSIONS` files;
/// others are reported and skipped) centred on `at` as one undo step. Images become image-filled rectangles named after
/// their files; each SVG becomes one group named after its file; they cascade by 20 units.
pub fn import_files(input: &mut Input, files: &[Source], at: Point, view: Rect) -> Report {
    input.end_text_edit();
    let mut report = Report::default();
    let mut clip = Document::new(0);
    let mut k = 0.0;
    for file in files {
        let path = file.path();
        let name = file_name(path);
        let offset = Vec2::new(CASCADE, CASCADE) * k;
        let added = if is_svg(path) {
            file.read(rf_io::MAX_SVG_BYTES)
                .and_then(|b| String::from_utf8(b).map_err(|_| "not UTF-8 text".into()))
                .and_then(|text| rf_io::import_svg_into(&mut clip, &text, &name).map_err(|e| e.to_string()))
                .map(|(group, skipped)| {
                    if let Some(n) = clip.get_mut(group) {
                        n.transform = Affine::translate(offset) * n.transform;
                    }
                    report.notes.extend(rf_io::unsupported_summary(&skipped).map(|s| format!("{name}: {s}")));
                })
        } else if is_image(path) {
            file.image().map_err(|e| e.to_string()).and_then(|blob| add_image_node(&mut clip, name.clone(), blob, offset, view).map(|_| ()))
        } else if let Some(ext) = foreign_ext(path) {
            file.read(rf_io::MAX_FOREIGN_BYTES)
                .and_then(|bytes| rf_io::import_foreign_into(&mut clip, &bytes, &name, ext).map_err(|e| e.to_string()))
                .map(|imp| {
                    for id in imp.nodes {
                        if let Some(n) = clip.get_mut(id) {
                            n.transform = Affine::translate(offset) * n.transform;
                        }
                    }
                    report.notes.extend(rf_io::unsupported_summary(&imp.unsupported).map(|s| format!("{name}: {s}")));
                })
        } else if let Some(jsx) = html_kind(path) {
            import_html(&mut clip, file, &name, jsx).map(|imp| {
                if let Some(n) = clip.get_mut(imp.frame) {
                    n.transform = Affine::translate(offset) * n.transform;
                }
                report.notes.extend(rf_io::unsupported_summary(&imp.unsupported).map(|s| format!("{name}: {s}")));
            })
        } else {
            Err("not an SVG, image, web page, design or drawing file rf can import".into())
        };
        match added {
            Ok(()) => k += 1.0,
            Err(e) => report.notes.push(format!("{name}: {}", e.trim_start_matches(&format!("{name}: ")))),
        }
    }
    if clip.children(clip.first_page()).is_empty() {
        return report;
    }
    let placed = place(input, &clip, at);
    if placed.is_empty() {
        report.notes.push(rf_model::ImageError::DocumentFull.to_string());
    } else {
        input.tool = crate::input::Tool::Select;
    }
    report.placed = placed.len();
    report
}

/// Pastes SVG markup centred on `at` (one undo step). `None` when it is not SVG at all.
pub fn paste_svg(input: &mut Input, text: &str, at: Point) -> Option<Report> {
    if !rf_io::looks_like_svg(text) {
        return None;
    }
    Some(place_svg(input, text, "Pasted SVG", at))
}

/// Places SVG markup as one group named `name`, centred on `at` (one undo step; selected).
pub fn place_svg(input: &mut Input, text: &str, name: &str, at: Point) -> Report {
    input.end_text_edit();
    let mut report = Report::default();
    match rf_io::import_svg(text, name) {
        Ok(imp) => {
            report.placed = place(input, &imp.doc, at).len();
            report.notes.extend(imp.summary());
        }
        Err(e) => report.notes.push(format!("SVG not pasted: {e}")),
    }
    report
}

/// Pastes RGBA pixels from the clipboard as a PNG image named "Pasted image" (one undo
/// step), centred on `at`.
pub fn paste_pixels(input: &mut Input, width: u32, height: u32, rgba: &[u8], at: Point, view: Rect) -> Report {
    let mut report = Report::default();
    let blob = rf_io::encode_png(width, height, rgba).map_err(|e| e.to_string()).and_then(|png| rf_io::image_blob_from_bytes(&png).map_err(|e| e.to_string()));
    match blob.and_then(|b| image_clip(vec![("Pasted image".into(), b)], view)) {
        Ok(clip) => {
            report.placed = place(input, &clip, at).len();
            if report.placed == 0 {
                report.notes.push(format!("Image not pasted: {}", rf_model::ImageError::DocumentFull));
            }
        }
        Err(e) => report.notes.push(format!("Image not pasted: {e}")),
    }
    report
}

#[cfg(test)]
#[path = "import_tests.rs"]
mod tests;
