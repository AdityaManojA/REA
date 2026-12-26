//! Styles in files and on the clipboard (wave 4, part 2).

use super::*;
use kurbo::Size;
use rf_model::{
    Color, Effect, EffectKind, NewNode, NodeKind, NodeProps, Paint, Style, StyleId, StyleValue, TextProps, TextStyleValue,
};

fn red() -> Paint {
    Paint::Solid(Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 })
}

/// A rectangle and a text on the first page and one style of each kind, all linked.
fn styled() -> (Document, NodeId, NodeId, [StyleId; 3]) {
    let mut d = Document::new(1);
    let page = d.first_page();
    let r = d.insert(page, 0, NewNode::new(NodeKind::RoundedRectangle, "R", Size::new(10.0, 10.0))).unwrap();
    let mut t = NewNode::new(NodeKind::Text, "T", Size::new(10.0, 10.0));
    t.props = NodeProps::Text(TextProps::new("hi", 12.0));
    let t = d.insert(page, 1, t).unwrap();
    let ids = [StyleId(d.alloc_id()), StyleId(d.alloc_id()), StyleId(d.alloc_id())];
    let values = [
        StyleValue::Paint(vec![red()]),
        StyleValue::Text(TextStyleValue::from_text(&TextProps::new("", 12.0))),
        StyleValue::Effect(vec![Effect::new(EffectKind::DropShadow)]),
    ];
    for ((id, value), name) in ids.iter().zip(values).zip(["Brand/Red", "Type/Body", "Shadow"]) {
        d.data_mut().styles.insert(*id, Style { id: *id, name: name.into(), value, bindings: Default::default() });
    }
    let n = d.get_mut(r).unwrap();
    n.fills = vec![red()];
    n.style_refs.fill = Some(ids[0]);
    n.style_refs.effect = Some(ids[2]);
    n.effects = vec![Effect::new(EffectKind::DropShadow)];
    d.get_mut(t).unwrap().style_refs.text = Some(ids[1]);
    (d, r, t, ids)
}

fn invalid(d: &Document, what: &str) {
    let text = serde_json::to_string(&serde_json::json!({ "format": "rf", "version": 1, "document": d })).unwrap();
    assert!(matches!(document_from_str(&text), Err(IoError::Invalid(_))), "{what}");
    assert!(document_to_string(d).is_err(), "{what}: not saved either");
}

#[test]
fn styles_and_references_round_trip_byte_for_byte() {
    let (d, r, t, ids) = styled();
    let text = document_to_string(&d).unwrap();
    assert!(text.contains("\"styles\"") && text.contains("\"style_refs\""));
    let back = document_from_str(&text).unwrap();
    assert_eq!(back, d);
    assert_eq!(document_to_string(&back).unwrap(), text);
    assert_eq!(back.get(r).unwrap().style_refs.fill, Some(ids[0]));
    assert_eq!(back.get(t).unwrap().style_refs.text, Some(ids[1]));
    assert_eq!(back.data().style(ids[0]).unwrap().name, "Brand/Red");
}

#[test]
fn a_dangling_or_mistyped_reference_is_rejected() {
    let (mut d, r, _, ids) = styled();
    d.get_mut(r).unwrap().style_refs.stroke = Some(StyleId(NodeId { session: 1, seq: 4000 }));
    invalid(&d, "missing style");
    let (mut d, r, ..) = styled();
    d.get_mut(r).unwrap().style_refs.fill = Some(ids[2]);
    invalid(&d, "effect style as a fill style");
    let (mut d, r, ..) = styled();
    d.get_mut(r).unwrap().style_refs.text = Some(ids[1]);
    invalid(&d, "text style on a rectangle");
    let (mut d, ..) = styled();
    d.data_mut().styles.remove(&ids[1]);
    invalid(&d, "the style was deleted but the text still refers to it");
}

#[test]
fn invalid_styles_are_rejected() {
    let (mut d, _, _, ids) = styled();
    d.data_mut().styles.get_mut(&ids[0]).unwrap().name = "x".repeat(rf_model::MAX_STYLE_NAME_CHARS + 1);
    invalid(&d, "name too long");
    let (mut d, _, _, ids) = styled();
    d.data_mut().styles.get_mut(&ids[0]).unwrap().value = StyleValue::Paint(vec![red(); rf_model::MAX_PAINTS + 1]);
    invalid(&d, "too many paints");
    let (mut d, _, _, ids) = styled();
    let bad = TextStyleValue { paragraph_spacing: Some(-3.0), ..Default::default() };
    d.data_mut().styles.get_mut(&ids[1]).unwrap().value = StyleValue::Text(bad);
    invalid(&d, "negative paragraph spacing");
    // More styles than the limit.
    let (mut d, ..) = styled();
    for _ in 0..rf_model::MAX_STYLES {
        let id = StyleId(d.alloc_id());
        d.data_mut().styles.insert(id, Style { id, name: "s".into(), value: StyleValue::Paint(vec![red()]), bindings: Default::default() });
    }
    invalid(&d, "too many styles");
}

#[test]
fn the_clipboard_carries_styles_and_checks_references() {
    let (d, r, _, ids) = styled();
    let mut clip = Document::new(0);
    let page = clip.first_page();
    let mut n = d.get(r).unwrap().clone();
    n.children.clear();
    let c = clip.insert(page, 0, NewNode::new(n.kind, n.name.clone(), n.size)).unwrap();
    n.id = c;
    n.parent = Some(page);
    *clip.get_mut(c).unwrap() = n;
    for id in [ids[0], ids[2]] {
        clip.data_mut().styles.insert(id, d.data().style(id).unwrap().clone());
    }
    let text = clipboard_to_string(&clip).unwrap();
    let back = clipboard_from_str(&text).unwrap().unwrap();
    assert_eq!(back.data().styles.len(), 2);
    assert_eq!(back.get(back.children(back.first_page())[0]).unwrap().style_refs.fill, Some(ids[0]));
    // A payload that refers to a style it does not carry is refused (the existing wave4 test covers reading).
    clip.data_mut().styles.remove(&ids[0]);
    assert!(matches!(clipboard_to_string(&clip), Err(IoError::Invalid(_))));
}
