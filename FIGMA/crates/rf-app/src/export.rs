//! PNG export: renders the document's export bounds offscreen on a transparent background.
//! `render_offscreen` returns straight (non-premultiplied) alpha, which is what
//! `rf_io::write_png` wants, so pixels pass through unchanged (proved by the
//! `offscreen_output_is_straight_alpha` test in rf-render).

use std::fmt;

use kurbo::{Rect, Vec2};
use rf_model::Document;
use rf_render::{build_scene, render_offscreen, BackendChoice, RenderError};
use rf_scene::Viewport;
use vello::peniko::Color;
use vello::Scene;

/// Preferred export scale.
const SCALE: f64 = 2.0;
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
fn export_size(bounds: Rect) -> (u32, u32, f64) {
    let (w, h) = (bounds.width(), bounds.height());
    let scale = SCALE.min(f64::from(MAX_SIDE) / w).min(f64::from(MAX_SIDE) / h);
    let px = |len: f64| ((len * scale).round() as u32).clamp(1, MAX_SIDE);
    (px(w), px(h), scale)
}

pub fn render_export(doc: &Document, backend: BackendChoice) -> Result<Export, ExportError> {
    let bounds = rf_io::export_bounds(doc)
        .filter(|b| [b.x0, b.y0, b.x1, b.y1].iter().all(|v| v.is_finite()))
        .ok_or(ExportError::Nothing)?;
    let (width, height, scale) = export_size(bounds);
    let view = Viewport { pan: Vec2::new(-bounds.x0 * scale, -bounds.y0 * scale), zoom: scale };
    let mut scene = Scene::new();
    build_scene(doc, &view, &mut scene);
    let clear = Color::from_rgba8(0, 0, 0, 0);
    let rgba = render_offscreen(backend, &scene, width, height, clear).map_err(ExportError::Render)?;
    Ok(Export { width, height, scale, rgba })
}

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
        let err = render_export(&Document::new(1), BackendChoice::Auto).err().unwrap();
        assert_eq!(err.to_string(), "Nothing to export");
    }

    /// Real render: two 50%-alpha red 4x4 squares at (100,50) and (106,56) export as 20x20 px
    /// (the 10x10 union at 2x), straight alpha, fully transparent where nothing is drawn.
    #[test]
    fn exports_the_bounds_region_with_straight_alpha() {
        let mut doc = Document::new(1);
        let root = doc.root();
        for (i, (x, y)) in [(100.0, 50.0), (106.0, 56.0)].into_iter().enumerate() {
            let mut n = NewNode::new(NodeKind::RoundedRectangle, "half", Size::new(4.0, 4.0));
            n.transform = Affine::translate((x, y));
            n.fills = vec![Paint::Solid(RfColor { r: 1.0, g: 0.0, b: 0.0, a: 0.5 })];
            doc.insert(root, i, n).unwrap();
        }
        let img = match render_export(&doc, BackendChoice::Auto) {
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
