//! Masks in `.rf` files and in SVG export.

use super::*;
use kurbo::{Affine, Size};
use rf_model::{Color, NewNode, NodeKind, Paint};

fn rect(name: &str, x: f64, w: f64) -> NewNode {
    let mut n = NewNode::new(NodeKind::RoundedRectangle, name, Size::new(w, 20.0));
    n.transform = Affine::translate((x, 0.0));
    n.fills.push(Paint::Solid(Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }));
    n
}

/// Page: [a, mask, b]; returns the document and the mask.
fn masked() -> (Document, NodeId) {
    let mut d = Document::new(3);
    let page = d.first_page();
    d.insert(page, 0, rect("a", 0.0, 10.0)).unwrap();
    let m = d.insert(page, 1, rect("the mask", 5.0, 10.0)).unwrap();
    d.insert(page, 2, rect("b", 0.0, 40.0)).unwrap();
    d.get_mut(m).unwrap().is_mask = true;
    (d, m)
}

#[test]
fn the_mask_flag_round_trips_and_older_files_open_without_it() {
    let (d, m) = masked();
    let text = document_to_string(&d).unwrap();
    assert_eq!(text.matches("\"is_mask\"").count(), 1, "stored only where set");
    let back = document_from_str(&text).unwrap();
    assert_eq!(back, d);
    assert!(back.get(m).unwrap().is_mask);
    // A file written before masks existed has no such field anywhere.
    let mut old = d.clone();
    old.get_mut(m).unwrap().is_mask = false;
    let old_text = document_to_string(&old).unwrap();
    assert!(!old_text.contains("is_mask"));
    let opened = document_from_str(&old_text).unwrap();
    assert_eq!(opened, old);
    assert!(!opened.get(m).unwrap().is_mask);
}

#[test]
fn svg_export_clips_the_siblings_after_a_mask_and_leaves_the_mask_out() {
    let (d, _) = masked();
    let svg = export_svg(&d, &[], 1.0).unwrap();
    assert!(roxmltree::Document::parse(&svg).is_ok(), "well-formed XML\n{svg}");
    let def = svg.find("<clipPath id=\"mask").expect("a clip path for the mask");
    assert!(svg[def..].contains("matrix(1 0 0 1 5 0)"), "the mask's own transform\n{svg}");
    let g = svg.find("clip-path=\"url(#mask").expect("a clipped group");
    let (a, b) = (svg.find("data-name=\"a\"").unwrap(), svg.find("data-name=\"b\"").unwrap());
    assert!(a < g && g < b, "a below the mask is outside the group, b above it inside\n{svg}");
    assert!(!svg.contains("data-name=\"the mask\""), "the mask itself is not drawn");
    assert!(svg.contains("data-mask=\"the mask\""));
}
