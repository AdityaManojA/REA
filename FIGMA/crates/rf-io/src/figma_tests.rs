use super::*;

const SAMPLE: &str = include_str!("fixtures/figma_rest.json");

fn png() -> Vec<u8> {
    crate::encode_png(2, 2, &[255; 16]).unwrap()
}

fn sample() -> FigmaImport {
    let bytes = png();
    import_figma_json(SAMPLE, &|r: &str| (r == "abc123").then(|| bytes.clone())).unwrap()
}

fn find<'a>(doc: &'a Document, name: &str) -> &'a rf_model::Node {
    let mut stack = vec![doc.root()];
    while let Some(id) = stack.pop() {
        let n = doc.get(id).unwrap();
        if n.name == name {
            return n;
        }
        stack.extend(n.children.iter().copied());
    }
    panic!("no node named {name}");
}

fn world(doc: &Document, n: &rf_model::Node) -> Affine {
    let mut a = n.transform;
    let mut p = n.parent;
    while let Some(id) = p {
        let pn = doc.get(id).unwrap();
        a = pn.transform * a;
        p = pn.parent;
    }
    a
}

fn close(a: Affine, b: Affine) -> bool {
    a.as_coeffs().iter().zip(b.as_coeffs()).all(|(x, y)| (x - y).abs() < 1e-6)
}

#[test]
fn canvases_become_pages_with_backgrounds() {
    let imp = sample();
    let pages = imp.doc.pages();
    assert_eq!(pages.len(), 2);
    let names: Vec<&str> = pages.iter().map(|p| imp.doc.get(*p).unwrap().name.as_str()).collect();
    assert_eq!(names, ["Cover", "Components"]);
    let bg = imp.doc.get(pages[1]).unwrap().fills[0].solid_color().unwrap();
    assert!((bg.r - 0.2).abs() < 1e-6);
    assert_eq!(imp.name.as_deref(), Some("Hand-written sample"));
    // The result is a valid document that saves and loads.
    let text = crate::document_to_string(&imp.doc).unwrap();
    crate::document_from_str(&text).unwrap();
}

#[test]
fn frame_keeps_paints_radius_clip_effects_layout_and_grids() {
    let imp = sample();
    let f = find(&imp.doc, "Card");
    assert_eq!(f.kind, NodeKind::Frame);
    assert_eq!(f.size, Size::new(300.0, 200.0));
    assert!(close(f.transform, Affine::translate((100.0, 50.0))));
    assert!(f.clips_content);
    assert_eq!(f.props, NodeProps::RoundedRect { radii: [12.0; 4] });
    assert_eq!(f.effects.len(), 2);
    assert!(matches!(f.effects[0], Effect::DropShadow { blur, spread, .. } if blur == 8.0 && spread == 2.0));
    assert!(!f.effects[1].visible());
    let l = f.layout.as_ref().unwrap();
    assert_eq!(l.direction, LayoutDirection::Horizontal);
    assert_eq!((l.gap, l.padding), (10.0, [16.0, 8.0, 16.0, 8.0]));
    assert_eq!((l.main_align, l.cross_align), (MainAlign::SpaceBetween, CrossAlign::Center));
    // Counter axis (vertical) hugs.
    assert_eq!((f.item.size_h, f.item.size_v), (SizeMode::Fixed, SizeMode::Hug));
    assert_eq!(f.layout_grids.len(), 2);
    assert_eq!(f.layout_grids[0].kind, GridKind::Columns);
    assert_eq!((f.layout_grids[0].count, f.layout_grids[0].gutter, f.layout_grids[0].margin), (Some(4), 20.0, 16.0));
    assert_eq!(f.layout_grids[1].cell, 8.0);
    assert_eq!(f.constraints, Constraints { horizontal: Constraint::Stretch, vertical: Constraint::Min });
    assert_eq!(f.export_settings.len(), 1);
    assert_eq!((f.export_settings[0].scale, f.export_settings[0].suffix.as_str()), (2.0, "@2x"));
}

#[test]
fn rectangle_ellipse_and_children_in_frame_space() {
    let imp = sample();
    let r = find(&imp.doc, "Swatch");
    assert_eq!(r.props, NodeProps::RoundedRect { radii: [4.0, 8.0, 0.0, 2.0] });
    assert!(close(r.transform, Affine::translate((16.0, 20.0))));
    assert_eq!(r.item.size_h, SizeMode::Fill);
    assert_eq!(r.blend_mode, BlendMode::Multiply);
    assert!((r.opacity - 0.8).abs() < 1e-6);
    assert_eq!(r.fills[0].kind(), PaintKind::Linear);
    assert!((r.fills[0].opacity() - 0.5).abs() < 1e-6);
    let g = r.fills[0].gradient().unwrap();
    assert_eq!((g.start, g.end), (Point::new(0.0, 0.0), Point::new(1.0, 1.0)));
    assert_eq!(r.strokes.len(), 1);
    assert_eq!((r.strokes[0].width, r.strokes[0].align), (2.0, StrokeAlign::Inside));
    assert_eq!(r.strokes[0].dashes, vec![4.0, 2.0]);

    let e = find(&imp.doc, "Badge");
    assert!(e.item.absolute);
    match e.props {
        NodeProps::EllipseArc { start, sweep, inner_ratio } => {
            assert!(start.abs() < 1e-6 && (sweep - 180.0).abs() < 1e-6 && (inner_ratio - 0.5).abs() < 1e-6);
        }
        ref p => panic!("not an arc: {p:?}"),
    }
    let ip = e.fills[0].image().unwrap();
    assert!(imp.doc.image(&ip.image).is_some());
}

#[test]
fn text_keeps_style_and_override_runs() {
    let imp = sample();
    let t = find(&imp.doc, "Title");
    let NodeProps::Text(p) = &t.props else { panic!("not text") };
    assert_eq!(p.content, "Hello bold world");
    assert_eq!((p.family.as_str(), p.weight, p.font_size), ("Inter", 400, 18.0));
    assert_eq!((p.align, p.case, p.auto_resize), (TextAlign::Center, TextCase::Upper, TextAutoResize::WidthAndHeight));
    assert_eq!(p.line_height, LineHeight::Px(24.0));
    assert_eq!(p.runs.len(), 2);
    assert_eq!((p.runs[0].start, p.runs[0].end, p.runs[0].style.weight), (6, 10, Some(700)));
    assert_eq!((p.runs[1].start, p.runs[1].end, p.runs[1].style.italic), (11, 13, Some(true)));
    assert_eq!(p.runs[1].style.fill, Some(Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }));
    assert_eq!(p.runs[1].style.weight, None);
}

#[test]
fn groups_vectors_booleans_lines_and_stars() {
    let imp = sample();
    let doc = &imp.doc;
    let g = find(doc, "Icons");
    assert_eq!(g.kind, NodeKind::Group);
    assert_eq!(g.children.len(), 2);
    // Group children keep their positions relative to the page.
    let check = find(doc, "Check");
    assert!(close(world(doc, check), Affine::translate((510.0, 110.0))));
    // Stroke-only vector: drawn as its outlined stroke.
    assert!(check.strokes.is_empty());
    assert_eq!(check.fills[0].solid_color().unwrap().g, 0.5);
    assert!(matches!(&check.props, NodeProps::Vector { path } if !path.elements().is_empty()));
    let u = find(doc, "Union");
    assert_eq!(u.kind, NodeKind::Vector);
    assert!(u.children.is_empty());
    assert!(close(world(doc, u), Affine::new([0.0, -1.0, 1.0, 0.0, 540.0, 120.0])));
    let line = find(doc, "Divider");
    assert_eq!((line.kind, line.size), (NodeKind::Line, Size::new(120.0, 0.0)));
    let star = find(doc, "Rating");
    assert_eq!(star.kind, NodeKind::Star);
    assert!(close(star.transform, Affine::translate((700.0, 40.0))));
    assert_eq!(star.size, Size::new(30.0, 30.0));
    for k in ["STICKY layer", "even-odd fill rule (filled as non-zero)", "star without geometry (default points)"] {
        assert_eq!(imp.skipped.get(k), Some(&1), "{k}: {:?}", imp.skipped);
    }
    assert!(imp.summary().unwrap().contains("STICKY layer (1)"));
}

#[test]
fn sections_components_and_instances() {
    let imp = sample();
    let s = find(&imp.doc, "Buttons");
    assert_eq!(s.kind, NodeKind::Section);
    let c = find(&imp.doc, "Button");
    assert_eq!(c.link, Some(ComponentLink::Main));
    assert!(close(c.transform, Affine::translate((20.0, 30.0))));
    let i = find(&imp.doc, "Button instance");
    assert_eq!((i.kind, i.link), (NodeKind::Frame, None));
    assert_eq!(imp.skipped.get("instance (imported as a plain frame)"), Some(&1));
}

#[test]
fn missing_images_are_reported_and_left_out() {
    let imp = import_figma_json(SAMPLE, &|_| None).unwrap();
    assert!(find(&imp.doc, "Badge").fills.is_empty());
    assert_eq!(imp.skipped.get("image fill without its image file"), Some(&1));
}

#[test]
fn image_folder_lookup_reads_plain_names_only() {
    let dir = std::env::temp_dir().join(format!("rf-figma-images-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("abc123.png"), png()).unwrap();
    let look = figma_image_dir(dir.clone());
    assert!(look("abc123").is_some());
    assert!(look("../abc123").is_none());
    assert!(look("nothing").is_none());
    let json = dir.join("file.json");
    std::fs::write(&json, "{}").unwrap();
    assert_eq!(figma_images_beside(&json), None);
    std::fs::create_dir_all(dir.join("file_images")).unwrap();
    assert_eq!(figma_images_beside(&json), Some(dir.join("file_images")));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn rejects_what_is_not_a_figma_file() {
    assert!(import_figma_json("[]", &|_| None).is_err());
    assert!(import_figma_json("{\"document\":{\"type\":\"DOCUMENT\",\"children\":[]}}", &|_| None).is_err());
    assert!(import_figma_json("not json", &|_| None).is_err());
    assert!(looks_like_figma_json(SAMPLE));
    assert!(!looks_like_figma_json("{\"format\":\"rf\"}"));
}

#[test]
fn absolute_boxes_place_nodes_without_relative_transforms() {
    let json = r#"{"document":{"type":"DOCUMENT","children":[{"type":"CANVAS","name":"P","children":[
        {"type":"FRAME","name":"F","absoluteBoundingBox":{"x":10,"y":20,"width":100,"height":100},"children":[
          {"type":"RECTANGLE","name":"R","absoluteBoundingBox":{"x":30,"y":50,"width":5,"height":6},"cornerRadius":2}]}]}]}}"#;
    let imp = import_figma_json(json, &|_| None).unwrap();
    let r = find(&imp.doc, "R");
    assert!(close(r.transform, Affine::translate((20.0, 30.0))));
    assert_eq!(r.size, Size::new(5.0, 6.0));
    assert_eq!(r.props, NodeProps::RoundedRect { radii: [2.0; 4] });
    // A frame without a radius stays square.
    assert_eq!(find(&imp.doc, "F").props, NodeProps::None);
}
