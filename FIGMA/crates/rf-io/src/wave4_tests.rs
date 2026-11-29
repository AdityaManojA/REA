//! Wave 4 data in files and on the clipboard: unchanged files stay byte-identical, each
//! part's checks, and the clipboard's styles and variables.

use super::*;
use kurbo::Size;
use rf_model::{
    AutoLayout, BindField, CollectionId, Color, ComponentLink, LayoutItem, Mode, ModeId, NewNode, NodeKind, OverrideField, Paint,
    Style, StyleId, StyleValue, VarKind, VarValue, Variable, VariableCollection, VariableId,
};

/// Written by the code before wave 4 (`rf_render::demo_document` plus a page using every
/// wave-3 feature: effects, masks, constraints, style runs, guides, grids, export settings).
const WAVE3_FILE: &str = include_str!("fixtures/wave3.rf");

const NEW_KEYS: [&str; 10] = ["layout", "item", "style_refs", "link", "origin", "overrides", "bindings", "var_modes", "styles", "variables"];

#[test]
fn files_written_before_wave_4_load_and_save_byte_identically() {
    let doc = document_from_str(WAVE3_FILE).unwrap();
    assert_eq!(document_to_string(&doc).unwrap(), WAVE3_FILE);
    let demo = document_to_string(&rf_render::demo_document()).unwrap();
    assert_eq!(document_to_string(&document_from_str(&demo).unwrap()).unwrap(), demo);
    for text in [WAVE3_FILE, demo.as_str()] {
        for key in NEW_KEYS {
            assert!(!text.contains(&format!("\"{key}\"")), "{key}");
        }
    }
    let clip = rf_io_clip(&doc);
    assert!(NEW_KEYS.iter().all(|k| !clip.contains(&format!("\"{k}\""))), "clipboard text unchanged too");
}

/// Clipboard text of every layer of the first page of `doc`.
fn rf_io_clip(doc: &Document) -> String {
    let mut clip = Document::new(0);
    let page = clip.first_page();
    for (i, id) in doc.children(doc.first_page()).iter().enumerate() {
        let mut n = doc.get(*id).unwrap().clone();
        n.children.clear();
        let new = NewNode::new(n.kind, n.name.clone(), n.size);
        let c = clip.insert(page, i, new).unwrap();
        n.id = c;
        n.parent = Some(page);
        *clip.get_mut(c).unwrap() = n;
    }
    clipboard_to_string(&clip).unwrap()
}

/// A page with frame `f` holding rectangle `r`, a paint style, and a collection with one
/// colour variable in modes Light and Dark.
struct Fx {
    doc: Document,
    f: NodeId,
    r: NodeId,
    style: StyleId,
    col: CollectionId,
    modes: [ModeId; 2],
    var: VariableId,
}

fn fx() -> Fx {
    let mut doc = Document::new(1);
    let page = doc.first_page();
    let f = doc.insert(page, 0, NewNode::new(NodeKind::Frame, "f", Size::new(100.0, 100.0))).unwrap();
    let r = doc.insert(f, 0, NewNode::new(NodeKind::RoundedRectangle, "r", Size::new(10.0, 10.0))).unwrap();
    let style = StyleId(doc.alloc_id());
    let col = CollectionId(doc.alloc_id());
    let modes = [ModeId(doc.alloc_id()), ModeId(doc.alloc_id())];
    let var = VariableId(doc.alloc_id());
    let red = Paint::Solid(Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 });
    doc.data_mut().styles.insert(style, Style { id: style, name: "Red".into(), value: StyleValue::Paint(vec![red]) });
    let c = |v: f32| VarValue::Color(Color { r: v, g: v, b: v, a: 1.0 });
    doc.data_mut().variables.push(VariableCollection {
        id: col,
        name: "Theme".into(),
        modes: vec![Mode { id: modes[0], name: "Light".into() }, Mode { id: modes[1], name: "Dark".into() }],
        variables: vec![Variable { id: var, name: "fg".into(), kind: VarKind::Color, values: [(modes[0], c(0.0)), (modes[1], c(1.0))].into() }],
    });
    Fx { doc, f, r, style, col, modes, var }
}

fn check(doc: &Document) -> Result<Document, IoError> {
    document_from_str(&serde_json::to_string(&serde_json::json!({"format": "rf", "version": 1, "document": doc})).unwrap())
}

fn invalid(doc: &Document, what: &str) {
    assert!(matches!(check(doc), Err(IoError::Invalid(_))), "{what}: {:?}", check(doc).map(|_| ()));
    assert!(document_to_string(doc).is_err(), "{what}: not saved either");
}

#[test]
fn wave4_data_round_trips() {
    let mut x = fx();
    let f = x.doc.get_mut(x.f).unwrap();
    f.layout = Some(AutoLayout { gap: 8.0, ..Default::default() });
    f.link = Some(ComponentLink::Main);
    f.var_modes.insert(x.col, x.modes[1]);
    let r = x.doc.get_mut(x.r).unwrap();
    r.item = LayoutItem { min_w: Some(5.0), ..Default::default() };
    r.style_refs.fill = Some(x.style);
    r.bindings.insert(BindField::Stroke(0), x.var);
    let text = document_to_string(&x.doc).unwrap();
    let back = document_from_str(&text).unwrap();
    assert_eq!(back, x.doc);
    assert_eq!(document_to_string(&back).unwrap(), text);
}

#[test]
fn part1_layout_checks() {
    let mut x = fx();
    x.doc.get_mut(x.r).unwrap().layout = Some(AutoLayout::default());
    invalid(&x.doc, "layout on a rectangle");
    let mut x = fx();
    x.doc.get_mut(x.f).unwrap().layout = Some(AutoLayout { padding: [0.0, -1.0, 0.0, 0.0], ..Default::default() });
    invalid(&x.doc, "negative padding");
    let mut x = fx();
    x.doc.get_mut(x.r).unwrap().item = LayoutItem { min_h: Some(9.0), max_h: Some(3.0), ..Default::default() };
    invalid(&x.doc, "min above max");
}

#[test]
fn part2_style_checks() {
    let mut x = fx();
    x.doc.get_mut(x.r).unwrap().style_refs.fill = Some(StyleId(NodeId { session: 1, seq: 999 }));
    invalid(&x.doc, "missing style");
    let mut x = fx();
    x.doc.get_mut(x.r).unwrap().style_refs.effect = Some(x.style);
    invalid(&x.doc, "a paint style used as an effect style");
    let mut x = fx();
    x.doc.data_mut().styles.get_mut(&x.style).unwrap().name.clear();
    invalid(&x.doc, "empty style name");
    // A file listing one style id twice.
    let x = fx();
    let mut v: serde_json::Value = serde_json::from_str(&document_to_string(&x.doc).unwrap()).unwrap();
    let styles = v["document"]["styles"].as_array_mut().unwrap();
    styles.push(styles[0].clone());
    assert!(matches!(document_from_str(&v.to_string()), Err(IoError::Invalid(_))));
}

#[test]
fn part3_component_checks() {
    let mut x = fx();
    x.doc.get_mut(x.r).unwrap().link = Some(ComponentLink::Main);
    invalid(&x.doc, "a rectangle as a component");
    let mut x = fx();
    let page = x.doc.first_page();
    let inst = x.doc.insert(page, 1, NewNode::new(NodeKind::Frame, "i", Size::new(10.0, 10.0))).unwrap();
    x.doc.get_mut(inst).unwrap().link = Some(ComponentLink::Instance { main: x.f });
    invalid(&x.doc, "main is not a main component");
    x.doc.get_mut(x.f).unwrap().link = Some(ComponentLink::Main);
    assert!(check(&x.doc).is_ok());
    x.doc.get_mut(inst).unwrap().link = Some(ComponentLink::Instance { main: NodeId { session: 1, seq: 999 } });
    invalid(&x.doc, "missing main");
    // An instance inside its own main.
    x.doc.reparent(inst, x.f, 0).unwrap();
    x.doc.get_mut(inst).unwrap().link = Some(ComponentLink::Instance { main: x.f });
    invalid(&x.doc, "instance inside its main");
    let mut x = fx();
    x.doc.get_mut(x.r).unwrap().origin = Some(NodeId { session: 1, seq: 999 });
    invalid(&x.doc, "missing origin");
    let mut x = fx();
    x.doc.get_mut(x.r).unwrap().overrides = vec![OverrideField::Size, OverrideField::Fills];
    invalid(&x.doc, "unsorted overrides");
}

#[test]
fn part4_variable_checks() {
    let mut x = fx();
    x.doc.get_mut(x.r).unwrap().bindings.insert(BindField::Opacity, x.var);
    invalid(&x.doc, "a colour bound to opacity");
    let mut x = fx();
    x.doc.get_mut(x.r).unwrap().bindings.insert(BindField::Fill(0), VariableId(NodeId { session: 1, seq: 999 }));
    invalid(&x.doc, "missing variable");
    let mut x = fx();
    x.doc.get_mut(x.f).unwrap().var_modes.insert(x.col, ModeId(NodeId { session: 1, seq: 999 }));
    invalid(&x.doc, "missing mode");
    let mut x = fx();
    x.doc.data_mut().variables[0].variables[0].values.remove(&x.modes[1]);
    invalid(&x.doc, "no value for a mode");
    let mut x = fx();
    let mut twin = x.doc.data().variables[0].clone();
    twin.name = "Twin".into();
    x.doc.data_mut().variables.push(twin);
    invalid(&x.doc, "ids used twice");
}

#[test]
fn clipboard_carries_styles_and_variables_and_may_point_outside() {
    let x = fx();
    let mut clip = Document::new(0);
    let page = clip.first_page();
    let mut n = x.doc.get(x.r).unwrap().clone();
    let id = clip.insert(page, 0, NewNode::new(n.kind, "r", n.size)).unwrap();
    (n.id, n.parent) = (id, Some(page));
    n.style_refs.fill = Some(x.style);
    n.bindings.insert(BindField::Fill(0), x.var);
    n.origin = Some(NodeId { session: 1, seq: 999 });
    *clip.get_mut(id).unwrap() = n;
    let mut frame = NewNode::new(NodeKind::Frame, "i", Size::new(10.0, 10.0));
    frame.name = "instance".into();
    let inst = clip.insert(page, 1, frame).unwrap();
    clip.get_mut(inst).unwrap().link = Some(ComponentLink::Instance { main: x.f });
    *clip.data_mut() = x.doc.data().clone();
    let text = clipboard_to_string(&clip).unwrap();
    assert!(text.contains("\"styles\"") && text.contains("\"variables\""));
    let back = clipboard_from_str(&text).unwrap().unwrap();
    assert_eq!(*back.data(), *x.doc.data());
    let kids = back.children(back.first_page()).to_vec();
    let (r, i) = (back.get(kids[0]).unwrap(), back.get(kids[1]).unwrap());
    assert_eq!((r.style_refs.fill, r.bindings.get(&BindField::Fill(0))), (Some(x.style), Some(&x.var)));
    assert_eq!(r.origin, Some(NodeId { session: 1, seq: 999 }), "outside the payload: resolved on paste");
    assert_eq!(i.link, Some(ComponentLink::Instance { main: x.f }));
    // Styles and variables must travel with the nodes that use them.
    let mut bare: serde_json::Value = serde_json::from_str(&text).unwrap();
    bare.as_object_mut().unwrap().remove("styles");
    assert!(matches!(clipboard_from_str(&bare.to_string()), Err(IoError::Invalid(_))), "missing style");
    let mut dup: serde_json::Value = serde_json::from_str(&text).unwrap();
    let styles = dup["styles"].as_array_mut().unwrap();
    styles.push(styles[0].clone());
    assert!(matches!(clipboard_from_str(&dup.to_string()), Err(IoError::Invalid(_))), "duplicate style id");
}
