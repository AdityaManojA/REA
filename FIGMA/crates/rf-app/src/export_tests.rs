//! Export settings: file names, formats, isolation and the size clamp.

use super::*;
use kurbo::{Affine, Size};
use rf_model::{Color as RfColor, NewNode, NodeKind, Paint};

fn setting(format: ExportFormat, scale: f64, suffix: &str) -> ExportSetting {
    ExportSetting { suffix: suffix.into(), ..ExportSetting::new(format, scale) }
}

/// A white artboard with a half-transparent red 10×10 square at (20, 20) and a blue one
/// beside it.
fn doc() -> (Document, NodeId, NodeId) {
    let mut d = Document::new(1);
    let root = d.first_page();
    let mut a = NewNode::new(NodeKind::Frame, "Board", Size::new(100.0, 100.0));
    a.fills = vec![Paint::Solid(RfColor { r: 1.0, g: 1.0, b: 1.0, a: 1.0 })];
    let board = d.insert(root, 0, a).unwrap();
    let mut sq = |name: &str, x: f64, c: RfColor| {
        let mut n = NewNode::new(NodeKind::RoundedRectangle, name, Size::new(10.0, 10.0));
        n.transform = Affine::translate((x, 20.0));
        n.fills = vec![Paint::Solid(c)];
        let i = d.children(board).len();
        d.insert(board, i, n).unwrap()
    };
    let red = sq("Icon/red", 20.0, RfColor { r: 1.0, g: 0.0, b: 0.0, a: 0.5 });
    sq("blue", 30.0, RfColor { r: 0.0, g: 0.0, b: 1.0, a: 1.0 });
    (d, board, red)
}

#[test]
fn file_names_use_the_suffix_or_the_scale() {
    assert_eq!(export_file_name("Logo", &setting(ExportFormat::Png, 1.0, "")), "Logo.png");
    assert_eq!(export_file_name("Logo", &setting(ExportFormat::Png, 2.0, "")), "Logo@2x.png");
    assert_eq!(export_file_name("Logo", &setting(ExportFormat::Jpg, 0.5, "")), "Logo@0.5x.jpg");
    assert_eq!(export_file_name("Logo", &setting(ExportFormat::Png, 3.0, "-large")), "Logo-large.png");
    assert_eq!(export_file_name("Icon/red: v2?", &setting(ExportFormat::Svg, 1.0, "")), "Icon_red_ v2_.svg");
    assert_eq!(export_file_name("  ..", &setting(ExportFormat::Svg, 1.0, "")), "Untitled.svg");
}

#[test]
fn nodes_with_settings_are_found_and_exported_with_unique_names() {
    let (mut d, board, red) = doc();
    assert!(nodes_with_settings(&d).is_empty());
    d.get_mut(red).unwrap().export_settings = vec![setting(ExportFormat::Svg, 1.0, ""), setting(ExportFormat::Svg, 1.0, "")];
    d.get_mut(board).unwrap().export_settings = vec![setting(ExportFormat::Svg, 2.0, "")];
    let ids = nodes_with_settings(&d);
    assert_eq!(ids, vec![board, red]);
    let dir = std::env::temp_dir().join(format!("rf-export-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let ExportReport { written, failed, warnings } = export_nodes(&d, &ids, &dir, BackendChoice::Auto);
    assert!(failed.is_empty() && warnings.is_empty(), "{failed:?} {warnings:?}");
    let names: Vec<String> = written.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
    assert_eq!(names, ["Board@2x.svg", "Icon_red.svg", "Icon_red 2.svg"]);
    let svg = std::fs::read_to_string(dir.join("Icon_red.svg")).unwrap();
    assert!(svg.contains(r#"viewBox="20 20 10 10""#) && !svg.contains("#0000ff"), "only the node: {svg}");
    let _ = std::fs::remove_dir_all(dir);
}

fn rendered(r: Result<Export, ExportError>) -> Option<Export> {
    match r {
        Ok(i) => Some(i),
        Err(ExportError::Render(RenderError::NoAdapter(_))) => {
            println!("SKIPPED: no GPU adapter");
            None
        }
        Err(e) => panic!("{e}"),
    }
}

#[test]
fn a_node_exports_alone_without_its_artboard_or_siblings() {
    let (d, _, red) = doc();
    assert!(isolate(&d, &[]).is_none());
    let Some(img) = rendered(render_nodes(&d, &[red], 3.0, BackendChoice::Auto)) else { return };
    assert_eq!((img.width, img.height), (30, 30));
    let p = &img.rgba[(15 * 30 + 15) * 4..][..4];
    assert!(p[0] >= 254 && p[1] == 0 && (i32::from(p[3]) - 128).abs() <= 1, "half-transparent red, no white artboard: {p:?}");
}

#[test]
fn jpg_export_has_no_alpha_and_a_white_background() {
    let (d, _, red) = doc();
    let bytes = match encode_node(&d, red, &setting(ExportFormat::Jpg, 2.0, ""), BackendChoice::Auto) {
        Ok((b, _)) => b,
        Err(e) if e.contains("adapter") => return println!("SKIPPED: {e}"),
        Err(e) => panic!("{e}"),
    };
    let img = image::load_from_memory(&bytes).unwrap();
    assert_eq!((img.width(), img.height(), img.color()), (20, 20, image::ColorType::Rgb8));
    let p = img.to_rgb8().get_pixel(10, 10).0;
    // 50% red over white.
    assert!(p[0] >= 240 && (110..150).contains(&p[1]) && (110..150).contains(&p[2]), "{p:?}");
}

#[test]
fn settings_scale_is_clamped_to_8192_px() {
    assert_eq!(export_size_at(Rect::new(0.0, 0.0, 2000.0, 1000.0), 8.0), (8192, 4096, 4.096));
    assert_eq!(export_size_at(Rect::new(0.0, 0.0, 100.0, 50.0), 0.5), (50, 25, 0.5));
}

/// A PNG export reaches out to a node's drop shadow and draws it (straight alpha).
#[test]
fn png_export_includes_shadows() {
    let mut d = Document::new(1);
    let mut n = NewNode::new(NodeKind::Ellipse, "dot", Size::new(10.0, 10.0));
    n.fills = vec![Paint::Solid(RfColor { r: 0.0, g: 0.0, b: 1.0, a: 1.0 })];
    let id = d.insert(d.first_page(), 0, n).unwrap();
    let black = RfColor { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };
    d.get_mut(id).unwrap().effects =
        vec![rf_model::Effect::DropShadow { color: black, offset: kurbo::Vec2::new(10.0, 0.0), blur: 0.0, spread: 0.0, visible: true, show_behind: false }];
    let Some(img) = rendered(render_export(&d, d.first_page(), BackendChoice::Auto)) else { return };
    // 20 × 10 units at 2×.
    assert_eq!((img.width, img.height), (40, 20));
    let px = |x: usize, y: usize| &img.rgba[(y * 40 + x) * 4..][..4];
    assert_eq!(px(10, 10), [0, 0, 255, 255], "the dot");
    assert_eq!(px(30, 10), [0, 0, 0, 255], "its shadow");
    assert_eq!(px(1, 1)[3], 0, "transparent corner");
}

#[test]
fn pdf_settings_write_a_pdf_and_report_what_it_leaves_out() {
    let (mut d, board, red) = doc();
    assert_eq!(export_file_name("Logo", &setting(ExportFormat::Pdf, 1.0, "")), "Logo.pdf");
    d.get_mut(red).unwrap().export_settings = vec![setting(ExportFormat::Pdf, 1.0, "")];
    d.get_mut(board).unwrap().export_settings = vec![setting(ExportFormat::Pdf, 1.0, "")];
    d.get_mut(board).unwrap().effects = vec![rf_model::Effect::new(rf_model::EffectKind::DropShadow)];
    let dir = std::env::temp_dir().join(format!("rf-export-pdf-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let report = export_nodes(&d, &[board, red], &dir, BackendChoice::Auto);
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    assert!(std::fs::read(dir.join("Icon_red.pdf")).unwrap().starts_with(b"%PDF"));
    assert!(std::fs::read(dir.join("Board.pdf")).unwrap().starts_with(b"%PDF"));
    // The shadow is an image; only without a graphics adapter is it left out, and said so.
    match report.warnings.as_slice() {
        [] => {}
        [w] => assert!(w.starts_with("Board.pdf: Drop shadow") && w.contains("no graphics adapter"), "{w}"),
        other => panic!("{other:?}"),
    }
    let _ = std::fs::remove_dir_all(dir);
}
