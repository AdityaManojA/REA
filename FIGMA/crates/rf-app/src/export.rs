//! PNG export: renders the document's export bounds offscreen on a transparent background.
//! `render_offscreen` returns straight (non-premultiplied) alpha, which is what
//! `rf_io::write_png` wants, so pixels pass through unchanged (proved by the
//! `offscreen_output_is_straight_alpha` test in rf-render).
//!
//! Export settings: nodes carry `ExportSetting`s (PNG, JPG, SVG or PDF at a scale, with a file
//! name suffix); `export_nodes` writes one file per setting. A PDF is vector (its scale does
//! not apply) and reports what it leaves out as warnings.

use std::fmt;
#[cfg(not(target_arch = "wasm32"))]
use std::path::{Path, PathBuf};

use kurbo::{Rect, Vec2};
use rf_model::{Document, ExportFormat, ExportSetting, NodeId};
use rf_render::{build_page_scene, render_offscreen, BackendChoice, RenderError};
use rf_scene::Viewport;
use vello::peniko::Color;
use vello::Scene;

/// Preferred export scale.
pub const SCALE: f64 = 2.0;
/// Exports have a transparent background.
pub const CLEAR: Color = Color::from_rgba8(0, 0, 0, 0);
/// Neither side of the image may exceed this many pixels.
const MAX_SIDE: u32 = 8192;

pub struct Export {
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    /// Straight-alpha RGBA8, tightly packed.
    pub rgba: Vec<u8>,
}

#[derive(Debug)]
pub enum ExportError {
    Nothing,
    Render(RenderError),
}

impl fmt::Display for ExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExportError::Nothing => write!(f, "Nothing to export"),
            ExportError::Render(e) => write!(f, "Could not render the export: {e}"),
        }
    }
}

impl Export {
    /// One line for the success message, mentioning the scale only when it was reduced.
    pub fn describe(&self) -> String {
        let size = format!("{} × {} px", self.width, self.height);
        if self.scale < SCALE {
            format!("{size} (scale reduced to {:.2}× to fit {MAX_SIDE} px)", self.scale)
        } else {
            format!("{size} ({}× scale)", self.scale)
        }
    }
}

/// Pixel size and scale for exporting `bounds`: 2×, reduced so neither side exceeds
/// `MAX_SIDE`; each side is at least 1 px (a lone horizontal line has zero height).
#[cfg(test)]
fn export_size(bounds: Rect) -> (u32, u32, f64) {
    export_size_at(bounds, SCALE)
}

/// `export_size` at `scale` instead of 2×.
fn export_size_at(bounds: Rect, scale: f64) -> (u32, u32, f64) {
    let (w, h) = (bounds.width(), bounds.height());
    let scale = scale.min(f64::from(MAX_SIDE) / w).min(f64::from(MAX_SIDE) / h);
    let px = |len: f64| ((len * scale).round() as u32).clamp(1, MAX_SIDE);
    (px(w), px(h), scale)
}

/// Page `page` of `doc` (File > Export without export settings: the current page) at 2×.
#[cfg(not(target_arch = "wasm32"))]
pub fn render_export(doc: &Document, page: NodeId, backend: BackendChoice) -> Result<Export, ExportError> {
    render_at(doc, page, SCALE, backend)
}

/// The export bounds of `doc`'s page `page` at `scale`, reduced so neither side exceeds
/// `MAX_SIDE`.
fn render_at(doc: &Document, page: NodeId, scale: f64, backend: BackendChoice) -> Result<Export, ExportError> {
    let (scene, width, height, scale) = export_scene(doc, page, scale)?;
    let rgba = render_offscreen(backend, &scene, width, height, CLEAR).map_err(ExportError::Render)?;
    Ok(Export { width, height, scale, rgba })
}

/// What `render_at` draws: the scene and its pixel width, height and scale. Render it before
/// building another scene on this thread (its effects are kept per thread).
pub fn export_scene(doc: &Document, page: NodeId, scale: f64) -> Result<(Scene, u32, u32, f64), ExportError> {
    let bounds = rf_io::export_bounds_in(doc, page)
        .filter(|b| [b.x0, b.y0, b.x1, b.y1].iter().all(|v| v.is_finite()))
        .ok_or(ExportError::Nothing)?;
    let (width, height, scale) = export_size_at(bounds, scale);
    let view = Viewport { pan: Vec2::new(-bounds.x0 * scale, -bounds.y0 * scale), zoom: scale };
    let mut scene = Scene::new();
    build_page_scene(doc, page, &view, &mut scene);
    Ok((scene, width, height, scale))
}

/// The subtrees of `ids` alone (top nodes in world space, with their images), as copied to
/// the clipboard: what a node export draws. `None` when none of them exists.
pub fn isolate(doc: &Document, ids: &[NodeId]) -> Option<Document> {
    let mut ed = rf_editor::Editor::new(doc.clone());
    // The layers may be on any page: select them on theirs.
    if let Some(page) = ids.first().and_then(|id| rf_scene::page_of(doc, *id)) {
        ed.set_current_page(page);
    }
    ed.select_ids(ids, false);
    ed.copy_selection()
}

/// The selection (or the first page when `ids` is empty) as PNG pixels at `scale`.
pub fn render_nodes(doc: &Document, ids: &[NodeId], scale: f64, backend: BackendChoice) -> Result<Export, ExportError> {
    if ids.is_empty() {
        return render_at(doc, doc.first_page(), scale, backend);
    }
    let clip = isolate(doc, ids).ok_or(ExportError::Nothing)?;
    render_at(&clip, clip.first_page(), scale, backend)
}

/// File contents for one export setting of `id`, and what the file leaves out (PDF only;
/// empty when it is complete).
pub fn encode_node(doc: &Document, id: NodeId, setting: &ExportSetting, backend: BackendChoice) -> Result<(Vec<u8>, Vec<String>), String> {
    match setting.format {
        ExportFormat::Svg => rf_io::export_svg(doc, &[id], setting.scale).map(|s| (s.into_bytes(), Vec::new())).map_err(|e| e.to_string()),
        ExportFormat::Pdf => rf_io::export_pdf(doc, &[id]).map(|p| (p.bytes, p.warnings)).map_err(|e| e.to_string()),
        ExportFormat::Png | ExportFormat::Jpg => {
            let img = render_nodes(doc, &[id], setting.scale, backend).map_err(|e| e.to_string())?;
            let enc = match setting.format {
                ExportFormat::Jpg => rf_io::encode_jpeg(img.width, img.height, &img.rgba, 90),
                _ => rf_io::encode_png(img.width, img.height, &img.rgba),
            };
            enc.map(|bytes| (bytes, Vec::new())).map_err(|e| e.to_string())
        }
    }
}

/// A node name usable as a file name: path separators, reserved and control characters
/// become `_`, at most 100 characters, "Untitled" when empty.
pub fn safe_file_stem(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '_' } else { c }).take(100).collect();
    let s = s.trim().trim_end_matches('.').trim();
    if s.is_empty() { "Untitled".into() } else { s.to_string() }
}

/// `<name><suffix>.<ext>`; an empty suffix at a scale other than 1 becomes `@<scale>x`.
pub fn export_file_name(name: &str, setting: &ExportSetting) -> String {
    let suffix = if setting.suffix.is_empty() && setting.scale != 1.0 {
        format!("@{}x", (setting.scale * 100.0).round() / 100.0)
    } else {
        setting.suffix.clone()
    };
    format!("{}{suffix}.{}", safe_file_stem(name), setting.format.ext())
}

/// Visible nodes that have export settings, on every page (page by page, back to front).
pub fn nodes_with_settings(doc: &Document) -> Vec<NodeId> {
    let all = doc.pages().into_iter().flat_map(|p| rf_scene::draw_order_in(doc, p));
    all.filter(|id| doc.get(*id).is_some_and(|n| !n.export_settings.is_empty())).collect()
}

/// What `export_nodes` did.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Default)]
pub struct ExportReport {
    pub written: Vec<PathBuf>,
    /// One line per file that failed.
    pub failed: Vec<String>,
    /// One line per kind of content a file leaves out ("<file>: <what>").
    pub warnings: Vec<String>,
}

/// Every export setting of every node in `ids` with its file name; names used twice get
/// " 2", " 3"…
pub fn planned_files(doc: &Document, ids: &[NodeId]) -> Vec<(NodeId, ExportSetting, String)> {
    let mut out = Vec::new();
    let mut used = std::collections::HashSet::new();
    for &id in ids {
        let Some(n) = doc.get(id) else { continue };
        for setting in &n.export_settings {
            let mut name = export_file_name(&n.name, setting);
            let mut k = 2;
            while !used.insert(name.to_lowercase()) {
                let stem = export_file_name(&format!("{} {k}", n.name), setting);
                name = stem;
                k += 1;
            }
            out.push((id, setting.clone(), name));
        }
    }
    out
}

/// Writes every export setting of every node in `ids` into `folder` (`planned_files`).
#[cfg(not(target_arch = "wasm32"))]
pub fn export_nodes(doc: &Document, ids: &[NodeId], folder: &Path, backend: BackendChoice) -> ExportReport {
    let mut report = ExportReport::default();
    for (id, setting, name) in planned_files(doc, ids) {
        let path = folder.join(&name);
        let written = encode_node(doc, id, &setting, backend)
            .and_then(|(bytes, warnings)| std::fs::write(&path, bytes).map(|()| warnings).map_err(|e| e.to_string()));
        match written {
            Ok(warnings) => {
                report.written.push(path);
                report.warnings.extend(warnings.into_iter().map(|w| format!("{name}: {w}")));
            }
            Err(e) => report.failed.push(format!("{name}: {e}")),
        }
    }
    report
}

#[cfg(test)]
#[path = "export_tests.rs"]
mod settings_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::{Affine, Size};
    use rf_model::{Color as RfColor, NewNode, NodeKind, Paint};

    fn rect(w: f64, h: f64) -> Rect {
        Rect::new(10.0, 20.0, 10.0 + w, 20.0 + h)
    }

    #[test]
    fn size_is_double_scale_when_it_fits() {
        assert_eq!(export_size(rect(800.0, 600.0)), (1600, 1200, 2.0));
        assert_eq!(export_size(rect(4096.0, 10.0)), (8192, 20, 2.0));
    }

    #[test]
    fn size_is_clamped_to_8192_on_the_long_side() {
        let (w, h, s) = export_size(rect(5000.0, 100.0));
        assert_eq!((w, h), (8192, 164));
        assert!((s - 8192.0 / 5000.0).abs() < 1e-12);
        let (w, h, s) = export_size(rect(10.0, 40000.0));
        assert_eq!((w, h), (2, 8192));
        assert!(s < 1.0, "scale may drop below 1 for huge documents");
    }

    #[test]
    fn degenerate_sides_get_one_pixel() {
        assert_eq!(export_size(rect(100.0, 0.0)), (200, 1, 2.0));
        assert_eq!(export_size(rect(0.0, 0.0)), (1, 1, 2.0));
    }

    #[test]
    fn describe_mentions_scale_only_when_reduced() {
        let img = |w, h, scale| Export { width: w, height: h, scale, rgba: Vec::new() };
        assert_eq!(img(1600, 1200, 2.0).describe(), "1600 × 1200 px (2× scale)");
        assert!(img(8192, 164, 1.6384).describe().contains("reduced to 1.64×"));
    }

    #[test]
    fn empty_document_is_nothing_to_export() {
        let err = render_export(&Document::new(1), Document::new(1).first_page(), BackendChoice::Auto).err().unwrap();
        assert_eq!(err.to_string(), "Nothing to export");
    }

    /// Real render: two 50%-alpha red 4x4 squares at (100,50) and (106,56) export as 20x20 px
    /// (the 10x10 union at 2x), straight alpha, fully transparent where nothing is drawn.
    #[test]
    fn exports_the_bounds_region_with_straight_alpha() {
        let mut doc = Document::new(1);
        let root = doc.first_page();
        for (i, (x, y)) in [(100.0, 50.0), (106.0, 56.0)].into_iter().enumerate() {
            let mut n = NewNode::new(NodeKind::RoundedRectangle, "half", Size::new(4.0, 4.0));
            n.transform = Affine::translate((x, y));
            n.fills = vec![Paint::Solid(RfColor { r: 1.0, g: 0.0, b: 0.0, a: 0.5 })];
            doc.insert(root, i, n).unwrap();
        }
        let img = match render_export(&doc, doc.first_page(), BackendChoice::Auto) {
            Ok(i) => i,
            Err(ExportError::Render(RenderError::NoAdapter(_))) => {
                println!("SKIPPED: no GPU adapter");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        assert_eq!((img.width, img.height), (20, 20));
        assert_eq!(img.rgba.len(), 20 * 20 * 4);
        let px = |x: usize, y: usize| &img.rgba[(y * 20 + x) * 4..][..4];
        let inside = px(4, 4);
        assert!(inside[0] >= 254 && inside[1] == 0 && inside[2] == 0, "{inside:?}");
        assert!((i32::from(inside[3]) - 128).abs() <= 1, "{inside:?}");
        assert_eq!(px(16, 4), [0, 0, 0, 0], "empty corner is transparent");
    }
}
