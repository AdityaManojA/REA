use super::*;
use kurbo::{Affine, BezPath, Size};
use rf_model::{Color, NewNode, NodeKind, Paint, Stroke, TextAlign, TextProps};
use serde_json::Value;

fn sample() -> Document {
    let mut d = Document::new(7);
    let root = d.first_page();
    let mut f = NewNode::new(NodeKind::Frame, "frame", Size::new(200.0, 100.0));
    f.transform = Affine::translate((10.0, 20.0)) * Affine::rotate(0.5);
    f.fills.push(Paint::Solid(Color { r: 1.0, g: 0.5, b: 0.0, a: 0.8 }));
    let frame = d.insert(root, 0, f).unwrap();
    let props = [
        (NodeKind::RoundedRectangle, NodeProps::RoundedRect { radii: [1.0, 2.0, 3.0, 4.0] }),
        (NodeKind::Ellipse, NodeProps::Ellipse),
        (NodeKind::Star, NodeProps::Star { points: 6, inner_ratio: 0.4 }),
        (NodeKind::RegularPolygon, NodeProps::RegularPolygon { sides: 5 }),
        (NodeKind::Line, NodeProps::Line),
        (NodeKind::Group, NodeProps::None),
    ];
    let mut parent = frame;
    for (i, (kind, p)) in props.into_iter().enumerate() {
        let mut n = NewNode::new(kind, format!("n{i}"), Size::new(30.0, 20.0));
        n.props = p;
        n.transform = Affine::translate((i as f64, 2.0)) * Affine::rotate(0.3 * i as f64);
        n.strokes.push(Stroke { paint: Paint::Solid(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }), width: 2.0, ..Default::default() });
        parent = d.insert(parent, 0, n).unwrap();
    }
    let mut v = NewNode::new(NodeKind::Vector, "v", Size::new(5.0, 5.0));
    let mut path = BezPath::new();
    path.move_to((0.0, 0.0));
    path.curve_to((1.0, 0.0), (2.0, 3.0), (5.0, 5.0));
    path.close_path();
    v.props = NodeProps::Vector { path };
    d.insert(frame, 1, v).unwrap();
    d
}

fn tmp_path(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("rf-io-test-{}-{tag}", std::process::id()))
}

/// Serialized value of `sample()` for hand-editing.
fn sample_value() -> Value {
    serde_json::from_str(&document_to_string(&sample()).unwrap()).unwrap()
}

fn nodes_mut(v: &mut Value) -> &mut Vec<Value> {
    v["document"]["nodes"].as_array_mut().unwrap()
}

fn load_value(v: &Value) -> Result<Document, IoError> {
    document_from_str(&v.to_string())
}

fn assert_invalid(r: Result<Document, IoError>) {
    assert!(matches!(r, Err(IoError::Invalid(_))), "got {r:?}");
}

#[test]
fn round_trip_string() {
    let d = sample();
    let back = document_from_str(&document_to_string(&d).unwrap()).unwrap();
    assert_eq!(back, d);
}

#[test]
fn round_trip_file_and_atomic_cleanup() {
    let dir = tmp_path("dir");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.rf");
    let d = sample();
    save_document(&d, &path).unwrap();
    save_document(&d, &path).unwrap(); // overwrite
    assert_eq!(load_document(&path).unwrap(), d);
    let names: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(names, vec![std::ffi::OsString::from("a.rf")]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[cfg(unix)]
#[test]
fn saving_keeps_links_and_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tmp_path("links");
    std::fs::create_dir_all(&dir).unwrap();
    let (real, link) = (dir.join("real.rf"), dir.join("link.rf"));
    save_document(&sample(), &real).unwrap();
    std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    atomic_write(&link, b"new").unwrap();
    assert!(link.is_symlink());
    assert_eq!(std::fs::read(&real).unwrap(), b"new");
    assert_eq!(std::fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o600);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn bad_json_and_header() {
    assert!(matches!(document_from_str("{not json"), Err(IoError::Parse(_))));
    assert!(matches!(document_from_str("{}"), Err(IoError::Parse(_))));
    let mut v = sample_value();
    v["format"] = "svg".into();
    assert_invalid(load_value(&v));
    let mut v = sample_value();
    v["version"] = 2.into();
    assert!(matches!(load_value(&v), Err(IoError::UnsupportedVersion(2))));
}

#[test]
fn dangling_child() {
    let mut v = sample_value();
    nodes_mut(&mut v)[0]["children"].as_array_mut().unwrap().push(serde_json::json!({"session": 7, "seq": 999}));
    assert_invalid(load_value(&v));
}

#[test]
fn duplicated_child() {
    let mut v = sample_value();
    let root = &mut nodes_mut(&mut v)[0];
    let first = root["children"][0].clone();
    root["children"].as_array_mut().unwrap().push(first);
    assert_invalid(load_value(&v));
}

#[test]
fn duplicated_node_entry() {
    let mut v = sample_value();
    let n = nodes_mut(&mut v)[1].clone();
    nodes_mut(&mut v).push(n);
    assert_invalid(load_value(&v));
}

#[test]
fn parent_mismatch() {
    let mut v = sample_value();
    nodes_mut(&mut v)[1]["parent"] = serde_json::json!({"session": 7, "seq": 3});
    assert_invalid(load_value(&v));
}

#[test]
fn root_with_parent_and_orphan() {
    let mut v = sample_value();
    nodes_mut(&mut v)[0]["parent"] = serde_json::json!({"session": 7, "seq": 1});
    assert_invalid(load_value(&v));
    // Orphan: remove a node from its parent's child list, leaving it unreachable.
    let mut v = sample_value();
    nodes_mut(&mut v)[0]["children"] = serde_json::json!([]);
    assert_invalid(load_value(&v));
}

#[test]
fn cycle() {
    // Make the root's first child also list the root as a child.
    let mut v = sample_value();
    let root_id = nodes_mut(&mut v)[0]["id"].clone();
    nodes_mut(&mut v)[1]["children"].as_array_mut().unwrap().push(root_id);
    assert_invalid(load_value(&v));
    // Detached two-node cycle (unreachable from root).
    let mut v = sample_value();
    let (a, b) = (serde_json::json!({"session": 7, "seq": 50}), serde_json::json!({"session": 7, "seq": 51}));
    let mut node = nodes_mut(&mut v)[1].clone();
    node["id"] = a.clone();
    node["parent"] = b.clone();
    node["children"] = serde_json::json!([b.clone()]);
    let mut node2 = node.clone();
    node2["id"] = b;
    node2["parent"] = a.clone();
    node2["children"] = serde_json::json!([a]);
    nodes_mut(&mut v).push(node);
    nodes_mut(&mut v).push(node2);
    assert_invalid(load_value(&v));
}

#[test]
fn non_finite_numbers() {
    // JSON itself cannot carry NaN/inf; serde_json must reject these as parse errors.
    let text = document_to_string(&sample()).unwrap();
    assert!(matches!(document_from_str(&text.replacen("\"width\": 200.0", "\"width\": NaN", 1)), Err(IoError::Parse(_))));
    assert!(matches!(document_from_str(&text.replacen("\"width\": 200.0", "\"width\": 1e999", 1)), Err(IoError::Parse(_))));
    // A model built in memory with bad numbers is refused on save and on validation.
    let mut d = sample();
    let id = d.children(d.first_page())[0];
    d.get_mut(id).unwrap().transform = Affine::new([f64::NAN, 0.0, 0.0, 1.0, 0.0, 0.0]);
    assert_invalid(document_to_string(&d).map(|_| d.clone()));
    d.get_mut(id).unwrap().transform = Affine::IDENTITY;
    d.get_mut(id).unwrap().size = Size::new(f64::INFINITY, 1.0);
    assert!(document_to_string(&d).is_err());
}

#[test]
fn negative_size() {
    let mut v = sample_value();
    nodes_mut(&mut v)[2]["size"]["width"] = (-1.0).into();
    assert_invalid(load_value(&v));
}

#[test]
fn oversized_file_rejected() {
    let path = tmp_path("big.rf");
    save_document(&sample(), &path).unwrap();
    let len = std::fs::metadata(&path).unwrap().len();
    assert!(load_with_limit(&path, len).is_ok());
    assert_invalid(load_with_limit(&path, len - 1));
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn missing_file_is_io_error() {
    assert!(matches!(load_document(&tmp_path("nope.rf")), Err(IoError::Io(_))));
}

#[test]
fn png_round_trip() {
    let (w, h) = (3u32, 2u32);
    let pixels: Vec<u8> = (0..w * h * 4).map(|i| (i * 7 % 256) as u8).collect();
    let path = tmp_path("img.png");
    write_png(&path, w, h, &pixels).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(&bytes[..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes)).read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    assert_eq!((info.width, info.height), (w, h));
    assert_eq!(info.color_type, png::ColorType::Rgba);
    assert_eq!(&buf[..info.buffer_size()], &pixels[..]);
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn png_rejects_bad_input() {
    let path = tmp_path("bad.png");
    assert!(matches!(write_png(&path, 2, 2, &[0; 15]), Err(IoError::Encode(_))));
    assert!(matches!(write_png(&path, 0, 2, &[]), Err(IoError::Encode(_))));
    assert!(matches!(write_png(&path, 2, 0, &[]), Err(IoError::Encode(_))));
    assert!(!path.exists());
}

#[test]
fn bounds_empty() {
    assert_eq!(export_bounds(&Document::new(1)), None);
}

#[test]
fn bounds_rotated_and_invisible() {
    let mut d = Document::new(1);
    let root = d.first_page();
    let mut a = NewNode::new(NodeKind::Frame, "a", Size::new(10.0, 10.0));
    a.transform = Affine::rotate(std::f64::consts::FRAC_PI_4);
    let a = d.insert(root, 0, a).unwrap();
    let mut b = NewNode::new(NodeKind::Frame, "b", Size::new(10.0, 10.0));
    b.transform = Affine::translate((100.0, 100.0));
    let b = d.insert(root, 1, b).unwrap();
    let r = export_bounds(&d).unwrap();
    let s = 10.0 * std::f64::consts::FRAC_1_SQRT_2;
    assert!((r.x0 + s).abs() < 1e-6 && (r.x1 - 110.0).abs() < 1e-6, "{r:?}");
    assert!((r.y0 - 0.0).abs() < 1e-6 && (r.y1 - 110.0).abs() < 1e-6, "{r:?}");
    d.get_mut(b).unwrap().visible = false;
    let r = export_bounds(&d).unwrap();
    assert!((r.x1 - s).abs() < 1e-6 && (r.y1 - 2.0 * s).abs() < 1e-6, "{r:?}");
    d.get_mut(a).unwrap().visible = false;
    assert_eq!(export_bounds(&d), None);
}

fn text_doc(props: TextProps) -> Document {
    let mut d = Document::new(3);
    let mut n = NewNode::new(NodeKind::Text, "t", Size::new(100.0, 20.0));
    n.props = NodeProps::Text(props);
    n.fills.push(Paint::Solid(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }));
    d.insert(d.first_page(), 0, n).unwrap();
    d
}

/// JSON of the text node in a saved `text_doc`, for hand-editing.
fn text_value(props: TextProps) -> Value {
    serde_json::from_str(&document_to_string(&text_doc(props)).unwrap()).unwrap()
}

#[test]
fn text_round_trips() {
    for (content, fs, align) in [("Hi\nthere \u{e9}", 1.0, TextAlign::Right), ("", 2000.0, TextAlign::Center)] {
        let d = text_doc(TextProps { content: content.into(), font_size: fs, align, ..TextProps::new("", 1.0) });
        assert_eq!(document_from_str(&document_to_string(&d).unwrap()).unwrap(), d);
    }
    let max = text_doc(TextProps::new("\u{e9}".repeat(rf_model::MAX_TEXT_CHARS), 12.0));
    assert!(document_from_str(&document_to_string(&max).unwrap()).is_ok(), "limit counts chars, not bytes");
    let styled = TextProps { family: "Source Serif 4".into(), weight: 900, italic: true, ..TextProps::new("x", 12.0) };
    let d = text_doc(styled);
    assert_eq!(document_from_str(&document_to_string(&d).unwrap()).unwrap(), d);
}

#[test]
fn text_font_fields_rejected_on_load() {
    for w in [0, 99, 901, 1000] {
        let mut v = text_value(TextProps::new("x", 12.0));
        nodes_mut(&mut v)[2]["props"]["Text"]["weight"] = w.into();
        assert_invalid(load_value(&v));
    }
    for (field, bad) in [("weight", Value::from(-1)), ("weight", Value::from(70000)), ("italic", Value::from("yes")), ("family", Value::from(3))] {
        let mut v = text_value(TextProps::new("x", 12.0));
        nodes_mut(&mut v)[2]["props"]["Text"][field] = bad;
        assert!(matches!(load_value(&v), Err(IoError::Parse(_))), "{field}");
    }
    let mut v = text_value(TextProps::new("x", 12.0));
    nodes_mut(&mut v)[2]["props"]["Text"]["family"] = "f".repeat(rf_model::MAX_FAMILY_CHARS + 1).into();
    assert_invalid(load_value(&v));
    // An unknown family name is valid data: rendering falls back to the default family.
    let mut v = text_value(TextProps::new("x", 12.0));
    nodes_mut(&mut v)[2]["props"]["Text"]["family"] = "No Such Family".into();
    assert!(load_value(&v).is_ok());
    let d = text_doc(TextProps { weight: 50, ..TextProps::new("x", 12.0) });
    assert!(matches!(document_to_string(&d), Err(IoError::Invalid(_))));
}

/// A version-1 text node saved before family/weight/italic existed loads with the defaults.
#[test]
fn v1_text_without_font_fields_loads_with_defaults() {
    let mut v = text_value(TextProps { align: TextAlign::Center, ..TextProps::new("old", 18.0) });
    let t = nodes_mut(&mut v)[2]["props"]["Text"].as_object_mut().unwrap();
    for f in ["family", "weight", "italic"] {
        assert!(t.remove(f).is_some(), "{f} is saved");
    }
    let d = load_value(&v).unwrap();
    let n = d.get(d.children(d.first_page())[0]).unwrap();
    let expect = TextProps { align: TextAlign::Center, ..TextProps::new("old", 18.0) };
    assert_eq!(n.props, NodeProps::Text(expect));
}

#[test]
fn text_rejected_on_load() {
    for fs in [0.0, 0.99, 2000.01, -5.0] {
        let mut v = text_value(TextProps::new("x", 12.0));
        nodes_mut(&mut v)[2]["props"]["Text"]["font_size"] = fs.into();
        assert_invalid(load_value(&v));
    }
    let mut v = text_value(TextProps::new("x", 12.0));
    nodes_mut(&mut v)[2]["props"]["Text"]["content"] = "a".repeat(rf_model::MAX_TEXT_CHARS + 1).into();
    assert_invalid(load_value(&v));
    let mut v = text_value(TextProps::new("x", 12.0));
    nodes_mut(&mut v)[2]["props"]["Text"]["align"] = "Diagonal".into();
    assert!(matches!(load_value(&v), Err(IoError::Parse(_))));
    let mut v = text_value(TextProps::new("x", 12.0));
    nodes_mut(&mut v)[2]["props"]["Text"].as_object_mut().unwrap().remove("font_size");
    assert!(matches!(load_value(&v), Err(IoError::Parse(_))));
    // Refused on save too.
    let d = text_doc(TextProps::new("x", f64::NAN));
    assert!(matches!(document_to_string(&d), Err(IoError::Invalid(_))));
}

/// The text fields added for line height, spacing, case, decoration, vertical alignment and
/// auto-resize modes.
const NEW_TEXT_FIELDS: [&str; 8] =
    ["line_height", "letter_spacing", "paragraph_spacing", "case", "underline", "strikethrough", "vertical_align", "auto_resize"];

/// Text saved before those fields existed loads with their defaults; its auto-resize mode is
/// inferred from its box (auto width when as wide as its unwrapped text, else auto height),
/// from a file and from a clipboard payload alike, and the box is kept.
#[test]
fn old_text_loads_with_defaults_and_an_inferred_auto_resize_mode() {
    use rf_model::TextAutoResize;
    let p = TextProps { align: TextAlign::Center, ..TextProps::new("old text", 18.0) };
    let natural = rf_render::measure_text(&p, f64::INFINITY);
    for (width, mode) in [(natural.width, TextAutoResize::WidthAndHeight), ((natural.width / 2.0).floor(), TextAutoResize::Height)] {
        let mut d = text_doc(p.clone());
        let id = d.children(d.first_page())[0];
        d.get_mut(id).unwrap().size = Size::new(width, natural.height);
        let want = NodeProps::Text(TextProps { auto_resize: mode, ..p.clone() });
        let strip = |t: &mut Value| {
            let t = t.as_object_mut().unwrap();
            for f in NEW_TEXT_FIELDS {
                assert!(t.remove(f).is_some(), "{f} is saved");
            }
        };
        let mut v: Value = serde_json::from_str(&document_to_string(&d).unwrap()).unwrap();
        strip(&mut nodes_mut(&mut v)[2]["props"]["Text"]);
        let back = load_value(&v).unwrap();
        let n = back.get(id).unwrap();
        assert_eq!((&n.props, n.size), (&want, Size::new(width, natural.height)), "file, width {width}");
        let mut c: Value = serde_json::from_str(&clipboard_to_string(&d).unwrap()).unwrap();
        strip(&mut c["nodes"][0]["props"]["Text"]);
        let clip = clipboard_from_str(&c.to_string()).unwrap().unwrap();
        assert_eq!(clip.get(id).unwrap().props, want, "clipboard, width {width}");
    }
    // A saved mode is kept as it is, even where inference would pick another.
    let fixed = TextProps { auto_resize: TextAutoResize::Fixed, ..p };
    let d = text_doc(fixed);
    assert_eq!(document_from_str(&document_to_string(&d).unwrap()).unwrap(), d);
}

#[test]
fn new_text_fields_round_trip_and_are_range_checked_on_load() {
    use rf_model::{LineHeight, TextAutoResize, TextCase, TextVerticalAlign};
    let full = TextProps {
        line_height: LineHeight::Px(1000.0),
        letter_spacing: -1000.0,
        paragraph_spacing: 1000.0,
        case: TextCase::Upper,
        underline: true,
        strikethrough: true,
        vertical_align: TextVerticalAlign::Middle,
        auto_resize: TextAutoResize::Fixed,
        align: TextAlign::Justify,
        ..TextProps::new("x", 12.0)
    };
    let d = text_doc(full);
    assert_eq!(document_from_str(&document_to_string(&d).unwrap()).unwrap(), d);
    let bad: [(&str, Value); 9] = [
        ("line_height", serde_json::json!({"Px": 0.0})),
        ("line_height", serde_json::json!({"Px": -3.0})),
        ("line_height", serde_json::json!({"Px": 1000.5})),
        ("line_height", serde_json::json!({"Percent": 0.0})),
        ("line_height", serde_json::json!({"Percent": 1000.5})),
        ("letter_spacing", Value::from(1000.5)),
        ("letter_spacing", Value::from(-1001.0)),
        ("paragraph_spacing", Value::from(-0.5)),
        ("paragraph_spacing", Value::from(1000.5)),
    ];
    for (field, value) in bad {
        let mut v = text_value(TextProps::new("x", 12.0));
        nodes_mut(&mut v)[2]["props"]["Text"][field] = value;
        assert_invalid(load_value(&v));
    }
    for (field, value) in [("case", "Shouting"), ("vertical_align", "Centre"), ("auto_resize", "Auto"), ("line_height", "Huge")] {
        let mut v = text_value(TextProps::new("x", 12.0));
        nodes_mut(&mut v)[2]["props"]["Text"][field] = value.into();
        assert!(matches!(load_value(&v), Err(IoError::Parse(_))), "{field}");
    }
    let d = text_doc(TextProps { letter_spacing: f32::NAN, ..TextProps::new("x", 12.0) });
    assert!(matches!(document_to_string(&d), Err(IoError::Invalid(_))));
}

#[test]
fn star_and_polygon_counts_are_range_checked_on_load() {
    let doc_with = |props: NodeProps, kind: NodeKind| {
        let mut d = Document::new(3);
        let mut n = NewNode::new(kind, "s", Size::new(10.0, 10.0));
        n.props = props;
        d.insert(d.first_page(), 0, n).unwrap();
        d
    };
    let star = |points, inner_ratio| doc_with(NodeProps::Star { points, inner_ratio }, NodeKind::Star);
    let poly = |sides| doc_with(NodeProps::RegularPolygon { sides }, NodeKind::RegularPolygon);
    for d in [star(3, 0.05), star(60, 0.95), poly(3), poly(60)] {
        assert_eq!(document_from_str(&document_to_string(&d).unwrap()).unwrap(), d);
    }
    for d in [star(2, 0.5), star(61, 0.5), star(0, 0.5), star(5, 0.04), star(5, 0.96), star(5, 0.0), star(5, 1.0), poly(2), poly(61), poly(0)] {
        assert!(matches!(document_to_string(&d), Err(IoError::Invalid(_))), "saved {:?}", d.get(d.children(d.first_page())[0]).unwrap().props);
        // The same values hand-written into a valid file are refused on load.
        let mut ok = if matches!(d.get(d.children(d.first_page())[0]).unwrap().props, NodeProps::Star { .. }) { star(5, 0.5) } else { poly(5) };
        let id = ok.children(ok.first_page())[0];
        let mut v: Value = serde_json::from_str(&document_to_string(&ok).unwrap()).unwrap();
        ok.get_mut(id).unwrap().props = d.get(d.children(d.first_page())[0]).unwrap().props.clone();
        nodes_mut(&mut v)[2]["props"] = serde_json::to_value(&ok.get(id).unwrap().props).unwrap();
        assert_invalid(load_value(&v));
    }
}

#[test]
fn ellipse_arcs_round_trip_and_are_range_checked_on_load() {
    let mut d = Document::new(3);
    let mut n = NewNode::new(NodeKind::Ellipse, "e", Size::new(10.0, 10.0));
    n.props = rf_model::ellipse_props(45.0, 270.0, 0.5);
    let id = d.insert(d.first_page(), 0, n).unwrap();
    let text = document_to_string(&d).unwrap();
    assert!(text.contains("EllipseArc"), "{text}");
    assert_eq!(document_from_str(&text).unwrap(), d);
    for bad in [
        NodeProps::EllipseArc { start: 0.0, sweep: 361.0, inner_ratio: 0.0 },
        NodeProps::EllipseArc { start: 0.0, sweep: -1.0, inner_ratio: 0.0 },
        NodeProps::EllipseArc { start: 400.0, sweep: 90.0, inner_ratio: 0.0 },
        NodeProps::EllipseArc { start: 0.0, sweep: 90.0, inner_ratio: 1.5 },
    ] {
        let mut v: Value = serde_json::from_str(&text).unwrap();
        nodes_mut(&mut v)[2]["props"] = serde_json::to_value(&bad).unwrap();
        assert_invalid(load_value(&v));
        let mut b = d.clone();
        b.get_mut(id).unwrap().props = bad;
        assert!(matches!(document_to_string(&b), Err(IoError::Invalid(_))));
    }
}

/// A version-1 file written before text existed (no Text props anywhere) still loads.
#[test]
fn v1_file_without_text_still_loads() {
    let text = r#"{
      "format": "rf", "version": 1,
      "document": {
        "root": {"session": 1, "seq": 0},
        "nodes": [
          {"id": {"session": 1, "seq": 0}, "kind": "Group", "name": "root", "parent": null,
           "children": [{"session": 1, "seq": 1}], "transform": [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
           "size": {"width": 0.0, "height": 0.0}, "props": "None", "fills": [], "strokes": [],
           "visible": true, "locked": true},
          {"id": {"session": 1, "seq": 1}, "kind": "RoundedRectangle", "name": "r",
           "parent": {"session": 1, "seq": 0}, "children": [],
           "transform": [1.0, 0.0, 0.0, 1.0, 5.0, 6.0], "size": {"width": 10.0, "height": 20.0},
           "props": {"RoundedRect": {"radii": [1.0, 2.0, 3.0, 4.0]}},
           "fills": [{"Solid": {"r": 1.0, "g": 0.0, "b": 0.0, "a": 1.0}}], "strokes": [],
           "visible": true, "locked": false}
        ],
        "next_seq": 2, "session": 1
      }
    }"#;
    let d = document_from_str(text).unwrap();
    assert_eq!(d.len(), 3, "the root, the page it gets on load, the rectangle");
    let r = d.get(d.children(d.first_page())[0]).unwrap();
    assert_eq!(r.props, NodeProps::RoundedRect { radii: [1.0, 2.0, 3.0, 4.0] });
    assert_eq!(r.transform, Affine::translate((5.0, 6.0)));
}

// ---- appearance: gradients, multiple paints, layer opacity and blend ----

fn gradient_doc() -> Document {
    use rf_model::{BlendMode, Gradient, GradientStop, PaintKind};
    let mut d = Document::new(1);
    let mut n = NewNode::new(NodeKind::RoundedRectangle, "g", Size::new(40.0, 20.0));
    let red = Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 };
    let blue = Color { r: 0.0, g: 0.0, b: 1.0, a: 1.0 };
    let stops = vec![GradientStop::new(0.0, red), GradientStop::new(1.0, blue)];
    n.fills = vec![
        Paint::Solid(red),
        Paint::LinearGradient(Gradient::linear_at(45.0, stops.clone())).with_style(0.5, true),
        Paint::RadialGradient(Gradient::new(PaintKind::Radial, stops.clone())).with_style(1.0, false),
    ];
    n.strokes = vec![Stroke { paint: Paint::AngularGradient(Gradient::new(PaintKind::Angular, stops)), width: 3.0, ..Default::default() }];
    let id = d.insert(d.first_page(), 0, n).unwrap();
    let node = d.get_mut(id).unwrap();
    node.opacity = 0.4;
    node.blend_mode = BlendMode::Multiply;
    d
}

#[test]
fn appearance_round_trips() {
    let d = gradient_doc();
    let back = document_from_str(&document_to_string(&d).unwrap()).unwrap();
    assert_eq!(back, d);
}

#[test]
fn appearance_rejected_on_load() {
    let base: Value = serde_json::from_str(&document_to_string(&gradient_doc()).unwrap()).unwrap();
    type Edit = Box<dyn Fn(&mut Value)>;
    let edits: Vec<(&str, Edit)> = vec![
        ("opacity > 1", Box::new(|n| n["opacity"] = 1.5.into())),
        ("opacity < 0", Box::new(|n| n["opacity"] = (-0.1).into())),
        ("paint opacity", Box::new(|n| n["fills"][1]["Styled"]["opacity"] = 2.0.into())),
        ("one stop", Box::new(|n| n["fills"][1]["Styled"]["paint"]["LinearGradient"]["stops"].as_array_mut().unwrap().truncate(1))),
        ("unsorted stops", Box::new(|n| {
            n["strokes"][0]["paint"]["AngularGradient"]["stops"][0]["offset"] = 0.9.into();
            n["strokes"][0]["paint"]["AngularGradient"]["stops"][1]["offset"] = 0.5.into();
        })),
        ("stop offset range", Box::new(|n| n["fills"][2]["Styled"]["paint"]["RadialGradient"]["stops"][1]["offset"] = 1.5.into())),
        ("colour range", Box::new(|n| n["fills"][0]["Solid"]["g"] = 3.0.into())),
        ("gradient point", Box::new(|n| n["fills"][1]["Styled"]["paint"]["LinearGradient"]["end"] = serde_json::json!([1e9, 0.0]))),
        ("nested styled", Box::new(|n| {
            let inner = n["fills"][1].clone();
            n["fills"][1] = serde_json::json!({"Styled": {"paint": inner, "opacity": 0.5, "visible": true}});
        })),
        ("too many fills", Box::new(|n| n["fills"] = Value::Array(vec![n["fills"][0].clone(); rf_model::MAX_PAINTS + 1]))),
        ("too many strokes", Box::new(|n| n["strokes"] = Value::Array(vec![n["strokes"][0].clone(); rf_model::MAX_PAINTS + 1]))),
        ("too many stops", Box::new(|n| {
            let s = n["strokes"][0]["paint"]["AngularGradient"]["stops"][0].clone();
            n["strokes"][0]["paint"]["AngularGradient"]["stops"] = Value::Array(vec![s; rf_model::MAX_GRADIENT_STOPS + 1]);
        })),
    ];
    for (what, f) in edits {
        let mut v = base.clone();
        f(&mut nodes_mut(&mut v)[2]);
        let r = load_value(&v);
        assert!(matches!(r, Err(IoError::Invalid(_))), "{what}: {r:?}");
    }
    // Exactly at the caps is fine.
    let mut v = base.clone();
    let n = &mut nodes_mut(&mut v)[2];
    n["fills"] = Value::Array(vec![n["fills"][0].clone(); rf_model::MAX_PAINTS]);
    assert!(load_value(&v).is_ok());
    // Unknown blend mode is a parse error.
    let mut v = base;
    nodes_mut(&mut v)[2]["blend_mode"] = "Plus".into();
    assert!(matches!(load_value(&v), Err(IoError::Parse(_))));
}

/// Files and clipboard payloads written before appearance fields existed load unchanged.
#[test]
fn v1_payloads_without_appearance_fields_load() {
    let d = sample();
    let text = document_to_string(&d).unwrap();
    assert!(!text.contains("opacity") && !text.contains("blend_mode"), "defaults are not written");
    let back = document_from_str(&text).unwrap();
    assert!(back.get(back.children(back.first_page())[0]).is_some_and(|n| n.opacity == 1.0));
    let clip = r#"{"format":"rf-clipboard","version":1,"nodes":[
        {"id":{"session":3,"seq":4},"kind":"Ellipse","name":"e","parent":null,"children":[],
         "transform":[1.0,0.0,0.0,1.0,0.0,0.0],"size":{"width":5.0,"height":5.0},"props":"Ellipse",
         "fills":[{"Solid":{"r":0.0,"g":1.0,"b":0.0,"a":1.0}}],"strokes":[],"visible":true,"locked":false}]}"#;
    let c = clipboard_from_str(clip).unwrap().unwrap();
    let e = c.get(c.children(c.first_page())[0]).unwrap();
    assert_eq!((e.opacity, e.blend_mode, e.fills.len()), (1.0, rf_model::BlendMode::Normal, 1));
}

// ---- pages ----

/// `sample()` saved the way files were written before pages: layers straight under the
/// root and document-wide guides.
fn pre_pages_value() -> Value {
    let mut v = sample_value();
    let nodes = nodes_mut(&mut v);
    let page = nodes.iter().position(|n| n["kind"] == "Page").unwrap();
    let page = nodes.remove(page);
    let root_id = nodes[0]["id"].clone();
    nodes[0]["children"] = page["children"].clone();
    for n in nodes.iter_mut().filter(|n| n["parent"] == page["id"]) {
        n["parent"] = root_id.clone();
    }
    v["document"]["guides"] = serde_json::json!([{"axis": "Y", "position": 12.0}]);
    v
}

#[test]
fn files_from_before_pages_load_into_one_page_and_save_in_the_new_shape() {
    let v = pre_pages_value();
    let old_ids: Vec<NodeId> = nodes_mut(&mut v.clone()).iter().map(|n| serde_json::from_value(n["id"].clone()).unwrap()).collect();
    let d = load_value(&v).unwrap();
    assert_eq!(d.pages().len(), 1);
    let page = d.first_page();
    assert_eq!(d.get(page).unwrap().name, "Page 1");
    assert!(old_ids.iter().all(|id| d.get(*id).is_some()), "every id kept");
    assert_eq!(d.len(), old_ids.len() + 1);
    assert_eq!(d.page_guides(page), &[rf_model::Guide { axis: rf_model::GuideAxis::Y, position: 12.0 }]);
    // Always saved in the new shape: a page under the root, no document-wide guides.
    let text = document_to_string(&d).unwrap();
    let saved: Value = serde_json::from_str(&text).unwrap();
    assert!(saved["document"].get("guides").is_none());
    assert!(saved["document"]["nodes"].as_array().unwrap().iter().any(|n| n["kind"] == "Page"));
    assert_eq!(document_from_str(&text).unwrap(), d, "the new shape round-trips");
}

#[test]
fn several_pages_round_trip() {
    let mut d = sample();
    let mut p = NewNode::new(NodeKind::Page, "Icons", Size::ZERO);
    p.fills.push(Paint::Solid(Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 }));
    let p2 = d.insert(d.root(), 1, p).unwrap();
    d.insert(p2, 0, NewNode::new(NodeKind::Ellipse, "e", Size::new(4.0, 4.0))).unwrap();
    d.set_page_guides(p2, vec![rf_model::Guide { axis: rf_model::GuideAxis::X, position: 3.0 }]);
    let back = document_from_str(&document_to_string(&d).unwrap()).unwrap();
    assert_eq!(back, d);
    assert_eq!(back.pages(), vec![d.first_page(), p2]);
}

#[test]
fn page_structure_is_validated() {
    // A page inside a page.
    let mut d = sample();
    let p2 = d.insert(d.first_page(), 0, NewNode::new(NodeKind::Page, "nested", Size::ZERO)).unwrap();
    assert!(matches!(document_to_string(&d), Err(IoError::Invalid(m)) if m.contains("nested")));
    // A page inside a layer.
    d.remove(p2).unwrap();
    let frame = d.children(d.first_page())[0];
    d.insert(frame, 0, NewNode::new(NodeKind::Page, "deep", Size::ZERO)).unwrap();
    assert!(matches!(document_to_string(&d), Err(IoError::Invalid(_))));
    // No page at all.
    let mut d = sample();
    d.remove(d.first_page()).unwrap();
    assert!(matches!(document_to_string(&d), Err(IoError::Invalid(m)) if m.contains("no page")));
    // A layer next to the pages under the root (a file in the new shape is not migrated).
    let mut v = sample_value();
    let nodes = nodes_mut(&mut v);
    let (root_id, page_id) = (nodes[0]["id"].clone(), nodes[1]["id"].clone());
    let layer = nodes.iter().position(|n| n["parent"] == page_id).unwrap();
    let layer_id = nodes[layer]["id"].clone();
    nodes[layer]["parent"] = root_id;
    nodes[1]["children"].as_array_mut().unwrap().retain(|c| *c != layer_id);
    nodes[0]["children"].as_array_mut().unwrap().push(layer_id);
    assert!(matches!(load_value(&v), Err(IoError::Invalid(m)) if m.contains("only pages")));
    // A page with geometry, guides on a layer.
    let mut v = sample_value();
    nodes_mut(&mut v)[1]["transform"] = serde_json::json!([1.0, 0.0, 0.0, 1.0, 5.0, 0.0]);
    assert_invalid(load_value(&v));
    let mut v = sample_value();
    nodes_mut(&mut v)[2]["guides"] = serde_json::json!([{"axis": "X", "position": 1.0}]);
    assert!(matches!(load_value(&v), Err(IoError::Invalid(m)) if m.contains("only pages have guides")));
    // At most MAX_PAGES pages.
    let mut d = Document::new(1);
    for i in 1..rf_model::MAX_PAGES {
        d.insert(d.root(), i, NewNode::new(NodeKind::Page, format!("P{i}"), Size::ZERO)).unwrap();
    }
    assert!(document_to_string(&d).is_ok(), "exactly the cap");
    d.insert(d.root(), rf_model::MAX_PAGES, NewNode::new(NodeKind::Page, "one more", Size::ZERO)).unwrap();
    assert!(matches!(document_to_string(&d), Err(IoError::Invalid(m)) if m.contains("at most")));
}

#[test]
fn clipboard_payloads_hold_layers_only() {
    let mut d = Document::new(0);
    let r = d.insert(d.first_page(), 0, NewNode::new(NodeKind::Ellipse, "e", Size::new(4.0, 4.0))).unwrap();
    let text = clipboard_to_string(&d).unwrap();
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["nodes"].as_array().unwrap().len(), 1, "the layer only, as before pages");
    assert_eq!(v["nodes"][0]["parent"], Value::Null);
    let back = clipboard_from_str(&text).unwrap().unwrap();
    assert_eq!(back.pages().len(), 1);
    assert_eq!(back.children(back.first_page()), &[r]);
    let mut bad = v.clone();
    bad["nodes"][0]["kind"] = "Page".into();
    assert!(matches!(clipboard_from_str(&bad.to_string()), Err(IoError::Invalid(m)) if m.contains("page")));
    // A payload whose ids would collide with the page made for it still works.
    let mut odd = v;
    odd["nodes"][0]["id"] = serde_json::json!({"session": u32::MAX, "seq": 0});
    let c = clipboard_from_str(&odd.to_string()).unwrap().unwrap();
    assert_eq!(c.children(c.first_page()).len(), 1);
}

#[test]
fn effects_round_trip_and_old_files_load_without_them() {
    use rf_model::{Effect, EffectKind, MAX_EFFECTS};
    let mut doc = Document::new(1);
    let page = doc.first_page();
    let id = doc.insert(page, 0, rf_model::NewNode::new(rf_model::NodeKind::Ellipse, "e", kurbo::Size::new(10.0, 10.0))).unwrap();
    let all: Vec<Effect> = EffectKind::ALL.into_iter().map(Effect::new).collect();
    doc.get_mut(id).unwrap().effects = all.clone();
    let text = document_to_string(&doc).unwrap();
    assert_eq!(document_from_str(&text).unwrap().get(id).unwrap().effects, all);
    // Out-of-range effects in a file are refused on load.
    let edit = |f: &dyn Fn(&mut serde_json::Value)| {
        let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
        let nodes = v.pointer_mut("/document/nodes").unwrap().as_array_mut().unwrap();
        let node = nodes.iter_mut().find(|n| n.get("effects").is_some()).unwrap();
        f(node.get_mut("effects").unwrap());
        document_from_str(&v.to_string())
    };
    assert!(edit(&|e| e[2]["LayerBlur"]["radius"] = 251.0.into()).is_err());
    assert!(edit(&|e| e[0]["DropShadow"]["offset"]["x"] = 1e9.into()).is_err());
    assert!(edit(&|e| e[1]["InnerShadow"]["color"]["a"] = 1.5.into()).is_err());
    assert!(edit(&|e| {
        let first = e[0].clone();
        e.as_array_mut().unwrap().extend(std::iter::repeat_n(first, MAX_EFFECTS));
    })
    .is_err());
    assert!(edit(&|_| {}).is_ok());
    // A node without effects writes no field, so files from before effects load unchanged.
    doc.get_mut(id).unwrap().effects.clear();
    let text = document_to_string(&doc).unwrap();
    assert!(!text.contains("effects"));
    assert!(document_from_str(&text).unwrap().get(id).unwrap().effects.is_empty());
}

#[test]
fn mixed_style_runs_round_trip_and_are_checked_on_load() {
    use rf_model::StyleEdit;
    let mut p = TextProps::new("Hello w\u{f6}rld", 12.0);
    p.apply_style(0..5, &StyleEdit::Weight(700));
    p.apply_style(6..9, &StyleEdit::Fill(Some(Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 })));
    p.apply_style(6..12, &StyleEdit::Family("Roboto".into()));
    assert_eq!(p.runs.len(), 3);
    let d = text_doc(p.clone());
    assert_eq!(document_from_str(&document_to_string(&d).unwrap()).unwrap(), d);
    // A single-style text writes no runs, and files without them load with none.
    let mut plain = text_value(TextProps::new("x", 12.0));
    assert!(nodes_mut(&mut plain)[2]["props"]["Text"].get("runs").is_none());
    assert_eq!(load_value(&plain).unwrap(), text_doc(TextProps::new("x", 12.0)));
    let run = |start: usize, end: usize, weight: u16| serde_json::json!({"start": start, "end": end, "style": {"weight": weight}});
    let bad = [
        serde_json::json!([run(0, 8, 700)]),                // inside the \u{f6}
        serde_json::json!([run(0, 99, 700)]),               // past the end
        serde_json::json!([run(0, 5, 700), run(3, 6, 600)]), // overlapping
        serde_json::json!([run(3, 6, 600), run(0, 2, 700)]), // unsorted
        serde_json::json!([run(0, 2, 700), run(2, 4, 700)]), // not merged
        serde_json::json!([run(0, 2, 50)]),                  // weight out of range
        serde_json::json!([run(2, 2, 700)]),                 // empty
        serde_json::json!([{"start": 0, "end": 2, "style": {}}]),
        serde_json::json!([{"start": 0, "end": 2, "style": {"font_size": 0.5}}]),
    ];
    for runs in bad {
        let mut v = text_value(p.clone());
        nodes_mut(&mut v)[2]["props"]["Text"]["runs"] = runs.clone();
        assert_invalid(load_value(&v));
    }
    let mut v = text_value(p);
    nodes_mut(&mut v)[2]["props"]["Text"]["runs"] = serde_json::json!([{"start": "a", "end": 2, "style": {}}]);
    assert!(matches!(load_value(&v), Err(IoError::Parse(_))));
}

fn node_named<'a>(v: &'a mut Value, name: &str) -> &'a mut Value {
    nodes_mut(v).iter_mut().find(|n| n["name"] == name).unwrap()
}

#[test]
fn layout_grids_round_trip_load_old_files_and_validate() {
    use rf_model::{GridKind, LayoutGrid};
    let mut d = sample();
    let frame = d.children(d.first_page())[0];
    let grids = vec![LayoutGrid { cell: 8.0, ..Default::default() }, LayoutGrid::tracks_of(GridKind::Columns)];
    d.get_mut(frame).unwrap().layout_grids = grids.clone();
    assert_eq!(document_from_str(&document_to_string(&d).unwrap()).unwrap(), d);
    // Files from before column and row grids hold one grid object, and save it unchanged.
    let mut v = serde_json::from_str::<Value>(&document_to_string(&d).unwrap()).unwrap();
    let first = node_named(&mut v, "frame")["layout_grid"][0].clone();
    node_named(&mut v, "frame")["layout_grid"] = first;
    let old = load_value(&v).unwrap();
    assert_eq!(old.get(frame).unwrap().layout_grids, grids[..1]);
    assert_eq!(serde_json::from_str::<Value>(&document_to_string(&old).unwrap()).unwrap(), v);
    // Out of range, too many, or on something that is not a frame.
    let mut v = sample_value();
    node_named(&mut v, "frame")["layout_grid"] = serde_json::json!([{"kind": "Columns", "count": 0, "color": {"r": 1.0, "g": 0.0, "b": 0.0, "a": 0.1}}]);
    assert_invalid(load_value(&v));
    node_named(&mut v, "frame")["layout_grid"] = serde_json::to_value(vec![LayoutGrid::default(); 9]).unwrap();
    assert_invalid(load_value(&v));
    let mut v = sample_value();
    node_named(&mut v, "n0")["layout_grid"] = serde_json::to_value(vec![LayoutGrid::default()]).unwrap();
    assert_invalid(load_value(&v));
}

#[test]
fn sections_round_trip_and_sit_only_on_a_page() {
    let mut d = Document::new(1);
    let mut s = NewNode::new(NodeKind::Section, "Section 1", Size::new(300.0, 200.0));
    s.fills.push(Paint::Solid(Color { r: 0.9, g: 0.9, b: 0.9, a: 1.0 }));
    let s = d.insert(d.first_page(), 0, s).unwrap();
    d.insert(s, 0, NewNode::new(NodeKind::Frame, "inside", Size::new(50.0, 50.0))).unwrap();
    let back = document_from_str(&document_to_string(&d).unwrap()).unwrap();
    assert_eq!(back, d);
    assert!(!back.get(s).unwrap().clips_content);
    // A section inside another section is refused on save.
    let mut d2 = d.clone();
    d2.insert(s, 1, NewNode::new(NodeKind::Section, "nested", Size::new(10.0, 10.0))).unwrap();
    assert!(matches!(document_to_string(&d2), Err(IoError::Invalid(_))));
}
