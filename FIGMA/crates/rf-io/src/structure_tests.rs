//! Clip content, constraints and frame corner radii in files and SVG export.

use super::*;
use kurbo::{Affine, Size};
use rf_model::{Color, Constraint, Constraints, NewNode, NodeKind, Paint};
use serde_json::Value;

fn doc() -> (Document, NodeId, NodeId) {
    let mut d = Document::new(3);
    let mut f = NewNode::new(NodeKind::Frame, "f", Size::new(100.0, 80.0));
    f.fills.push(Paint::Solid(Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 }));
    let f = d.insert(d.first_page(), 0, f).unwrap();
    let mut r = NewNode::new(NodeKind::RoundedRectangle, "r", Size::new(50.0, 50.0));
    r.transform = Affine::translate((70.0, 10.0));
    r.fills.push(Paint::Solid(Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }));
    let r = d.insert(f, 0, r).unwrap();
    (d, f, r)
}

fn node_value<'a>(v: &'a mut Value, name: &str) -> &'a mut Value {
    v["document"]["nodes"].as_array_mut().unwrap().iter_mut().find(|n| n["name"] == name).unwrap()
}

#[test]
fn clip_constraints_and_frame_radii_round_trip() {
    let (mut d, f, r) = doc();
    d.get_mut(f).unwrap().props = NodeProps::RoundedRect { radii: [4.0, 5.0, 6.0, 7.0] };
    d.get_mut(r).unwrap().constraints = Constraints { horizontal: Constraint::Stretch, vertical: Constraint::Center };
    let text = document_to_string(&d).unwrap();
    let back = document_from_str(&text).unwrap();
    assert_eq!(back, d);
    assert!(back.get(f).unwrap().clips_content);
    assert_eq!(back.get(r).unwrap().constraints.horizontal, Constraint::Stretch);
    // Clip off and default constraints are not written.
    d.get_mut(f).unwrap().clips_content = false;
    d.get_mut(r).unwrap().constraints = Constraints::default();
    let text = document_to_string(&d).unwrap();
    assert!(!text.contains("clips_content") && !text.contains("constraints"), "{text}");
}

#[test]
fn files_without_the_new_fields_load_unclipped_with_left_top_constraints() {
    let (d, f, r) = doc();
    let mut v: Value = serde_json::from_str(&document_to_string(&d).unwrap()).unwrap();
    for n in v["document"]["nodes"].as_array_mut().unwrap() {
        n.as_object_mut().unwrap().remove("clips_content");
        n.as_object_mut().unwrap().remove("constraints");
    }
    let old = v.to_string();
    let back = document_from_str(&old).unwrap();
    assert!(!back.get(f).unwrap().clips_content, "an old frame looks as it did");
    assert!(back.get(r).unwrap().constraints.is_default());
    assert_eq!(back.get(f).unwrap().props, NodeProps::None, "an old frame keeps square corners");
    // Saved again: nothing new is written.
    let again: Value = serde_json::from_str(&document_to_string(&back).unwrap()).unwrap();
    assert_eq!(again, v);
}

#[test]
fn bad_structure_values_are_rejected_on_load() {
    let (d, ..) = doc();
    let good: Value = serde_json::from_str(&document_to_string(&d).unwrap()).unwrap();
    let mut v = good.clone();
    node_value(&mut v, "r")["clips_content"] = Value::Bool(true);
    assert!(matches!(document_from_str(&v.to_string()), Err(IoError::Invalid(m)) if m.contains("only frames clip")));
    let mut v = good.clone();
    node_value(&mut v, "r")["constraints"] = serde_json::json!({"horizontal": "Sideways"});
    assert!(matches!(document_from_str(&v.to_string()), Err(IoError::Parse(_))));
    let mut v = good.clone();
    node_value(&mut v, "f")["clips_content"] = serde_json::json!("yes");
    assert!(matches!(document_from_str(&v.to_string()), Err(IoError::Parse(_))));
    let mut v = good;
    node_value(&mut v, "f")["props"] = serde_json::json!({"RoundedRect": {"radii": [1.0, -1.0, 0.0, 0.0]}});
    assert!(matches!(document_from_str(&v.to_string()), Err(IoError::Invalid(_))));
}

#[test]
fn svg_export_clips_the_frame_content() {
    let (mut d, f, _) = doc();
    let svg = export_svg(&d, &[f], 1.0).unwrap();
    assert!(svg.contains(r#"<clipPath id="clip1"><path d="M0 0 L100 0 L100 80 L0 80 Z"/></clipPath>"#), "{svg}");
    assert!(svg.contains(r#"<g clip-path="url(#clip1)">"#), "{svg}");
    d.get_mut(f).unwrap().clips_content = false;
    let svg = export_svg(&d, &[f], 1.0).unwrap();
    assert!(!svg.contains("clip"), "{svg}");
}
