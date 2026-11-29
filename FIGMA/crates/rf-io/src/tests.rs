use super::*;
use kurbo::{Affine, BezPath, Size};
use rf_model::{Color, NewNode, NodeKind, Paint, Stroke, TextAlign, TextProps};
use serde_json::Value;

fn sample() -> Document {
    let mut d = Document::new(7);
    let root = d.root();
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
        n.strokes.push(Stroke { paint: Paint::Solid(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }), width: 2.0 });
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
    let id = d.children(d.root())[0];
    d.get_mut(id).unwrap().transform = Affine::new([f64::NAN, 0.0, 0.0, 1.0, 0.0, 0.0]);
    assert_invalid(document_to_string(&d).map(|_| d.clone()));
    d.get_mut(id).unwrap().transform = Affine::IDENTITY;
    d.get_mut(id).unwrap().size = Size::new(f64::INFINITY, 1.0);
    assert!(document_to_string(&d).is_err());
}

#[test]
fn negative_size() {
    let mut v = sample_value();
    nodes_mut(&mut v)[1]["size"]["width"] = (-1.0).into();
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
    let root = d.root();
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
    d.insert(d.root(), 0, n).unwrap();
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
        nodes_mut(&mut v)[1]["props"]["Text"]["weight"] = w.into();
        assert_invalid(load_value(&v));
    }
    for (field, bad) in [("weight", Value::from(-1)), ("weight", Value::from(70000)), ("italic", Value::from("yes")), ("family", Value::from(3))] {
        let mut v = text_value(TextProps::new("x", 12.0));
        nodes_mut(&mut v)[1]["props"]["Text"][field] = bad;
        assert!(matches!(load_value(&v), Err(IoError::Parse(_))), "{field}");
    }
    let mut v = text_value(TextProps::new("x", 12.0));
    nodes_mut(&mut v)[1]["props"]["Text"]["family"] = "f".repeat(rf_model::MAX_FAMILY_CHARS + 1).into();
    assert_invalid(load_value(&v));
    // An unknown family name is valid data: rendering falls back to the default family.
    let mut v = text_value(TextProps::new("x", 12.0));
    nodes_mut(&mut v)[1]["props"]["Text"]["family"] = "No Such Family".into();
    assert!(load_value(&v).is_ok());
    let d = text_doc(TextProps { weight: 50, ..TextProps::new("x", 12.0) });
    assert!(matches!(document_to_string(&d), Err(IoError::Invalid(_))));
}

/// A version-1 text node saved before family/weight/italic existed loads with the defaults.
#[test]
fn v1_text_without_font_fields_loads_with_defaults() {
    let mut v = text_value(TextProps { align: TextAlign::Center, ..TextProps::new("old", 18.0) });
    let t = nodes_mut(&mut v)[1]["props"]["Text"].as_object_mut().unwrap();
    for f in ["family", "weight", "italic"] {
        assert!(t.remove(f).is_some(), "{f} is saved");
    }
    let d = load_value(&v).unwrap();
    let n = d.get(d.children(d.root())[0]).unwrap();
    let expect = TextProps { align: TextAlign::Center, ..TextProps::new("old", 18.0) };
    assert_eq!(n.props, NodeProps::Text(expect));
}

#[test]
fn text_rejected_on_load() {
    for fs in [0.0, 0.99, 2000.01, -5.0] {
        let mut v = text_value(TextProps::new("x", 12.0));
        nodes_mut(&mut v)[1]["props"]["Text"]["font_size"] = fs.into();
        assert_invalid(load_value(&v));
    }
    let mut v = text_value(TextProps::new("x", 12.0));
    nodes_mut(&mut v)[1]["props"]["Text"]["content"] = "a".repeat(rf_model::MAX_TEXT_CHARS + 1).into();
    assert_invalid(load_value(&v));
    let mut v = text_value(TextProps::new("x", 12.0));
    nodes_mut(&mut v)[1]["props"]["Text"]["align"] = "Justify".into();
    assert!(matches!(load_value(&v), Err(IoError::Parse(_))));
    let mut v = text_value(TextProps::new("x", 12.0));
    nodes_mut(&mut v)[1]["props"]["Text"].as_object_mut().unwrap().remove("font_size");
    assert!(matches!(load_value(&v), Err(IoError::Parse(_))));
    // Refused on save too.
    let d = text_doc(TextProps::new("x", f64::NAN));
    assert!(matches!(document_to_string(&d), Err(IoError::Invalid(_))));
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
    assert_eq!(d.len(), 2);
    let r = d.get(d.children(d.root())[0]).unwrap();
    assert_eq!(r.props, NodeProps::RoundedRect { radii: [1.0, 2.0, 3.0, 4.0] });
    assert_eq!(r.transform, Affine::translate((5.0, 6.0)));
}
