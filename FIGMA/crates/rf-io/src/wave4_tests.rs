//! Wave 4 data in files and on the clipboard: unchanged files stay byte-identical, each
//! part's checks, and the clipboard's styles and variables.

use super::*;
use kurbo::Size;
use rf_model::{
    AutoLayout, BindField, CollectionId, PropDef, PropValue, Color, ComponentLink, LayoutItem, Mode, ModeId, NewNode, NodeKind, OverrideField, Paint,
    Style, StyleId, StyleValue, VarKind, VarValue, Variable, VariableCollection, VariableId,
};

/// Written by the code before wave 4 (`rf_render::demo_document` plus a page using every
/// wave-3 feature: effects, masks, constraints, style runs, guides, grids, export settings).
const WAVE3_FILE: &str = include_str!("fixtures/wave3.rf");

const NEW_KEYS: [&str; 12] =
    ["layout", "item", "style_refs", "link", "origin", "overrides", "bindings", "var_modes", "styles", "variables", "aliases", "scopes"];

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
    doc.data_mut().styles.insert(style, Style { id: style, name: "Red".into(), value: StyleValue::Paint(vec![red]), bindings: Default::default() });
    let c = |v: f32| VarValue::Color(Color { r: v, g: v, b: v, a: 1.0 });
    doc.data_mut().variables.push(VariableCollection {
        id: col,
        name: "Theme".into(),
        modes: vec![Mode { id: modes[0], name: "Light".into() }, Mode { id: modes[1], name: "Dark".into() }],
        variables: vec![Variable { id: var, name: "fg".into(), kind: VarKind::Color, values: [(modes[0], c(0.0)), (modes[1], c(1.0))].into(), aliases: Default::default(), scopes: Vec::new() }],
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
fn part1_more_layout_rejects_and_no_layout_on_load() {
    let too_big = rf_model::MAX_LAYOUT_LENGTH + 1.0;
    let mut x = fx();
    x.doc.get_mut(x.f).unwrap().layout = Some(AutoLayout { gap: too_big, ..Default::default() });
    invalid(&x.doc, "gap out of range");
    let mut x = fx();
    x.doc.get_mut(x.f).unwrap().layout = Some(AutoLayout { cross_gap: -0.5, ..Default::default() });
    invalid(&x.doc, "negative cross gap");
    let mut x = fx();
    x.doc.get_mut(x.r).unwrap().item = LayoutItem { min_w: Some(-1.0), ..Default::default() };
    invalid(&x.doc, "negative min width");
    let mut x = fx();
    x.doc.get_mut(x.r).unwrap().item = LayoutItem { max_w: Some(too_big), ..Default::default() };
    invalid(&x.doc, "max width out of range");
    // Lenient: Fill outside auto layout and Hug on a rectangle are kept, not errors.
    let mut x = fx();
    let r = x.doc.get_mut(x.r).unwrap();
    (r.item.size_h, r.item.size_v) = (rf_model::SizeMode::Fill, rf_model::SizeMode::Hug);
    r.transform = kurbo::Affine::translate((33.0, 44.0));
    // A layout frame whose child is not where layout would put it: loading does not move it.
    x.doc.get_mut(x.f).unwrap().layout = Some(AutoLayout { gap: 8.0, padding: [5.0; 4], ..Default::default() });
    let text = document_to_string(&x.doc).unwrap();
    let back = document_from_str(&text).unwrap();
    assert_eq!(back, x.doc);
    assert_eq!(back.get(x.r).unwrap().transform, kurbo::Affine::translate((33.0, 44.0)));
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
    // A deleted main: the instance keeps its id (and may be restored).
    x.doc.get_mut(inst).unwrap().link = Some(ComponentLink::Instance { main: NodeId { session: 1, seq: 999 } });
    assert!(check(&x.doc).is_ok(), "an instance whose main was deleted");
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
fn part4_variable_limits_and_values_are_checked() {
    let mut x = fx();
    x.doc.data_mut().variables[0].variables[0].values.insert(x.modes[1], VarValue::Number(1.0));
    invalid(&x.doc, "a number in a colour variable");
    let mut x = fx();
    x.doc.data_mut().variables[0].variables[0].values.insert(x.modes[1], VarValue::Color(Color { r: 2.0, g: 0.0, b: 0.0, a: 1.0 }));
    invalid(&x.doc, "a colour channel out of range");
    let mut x = fx();
    x.doc.data_mut().variables[0].variables[0].kind = VarKind::Number;
    invalid(&x.doc, "values that do not match the variable's type");
    let mut x = fx();
    let c = &mut x.doc.data_mut().variables[0];
    c.modes.clear();
    c.variables.clear();
    invalid(&x.doc, "a collection without modes");
    let mut x = fx();
    x.doc.data_mut().variables[0].name = String::new();
    invalid(&x.doc, "an empty collection name");
    let mut x = fx();
    x.doc.data_mut().variables[0].variables[0].name = "n".repeat(rf_model::MAX_VARIABLE_NAME_CHARS + 1);
    invalid(&x.doc, "a long variable name");
    let mut x = fx();
    x.doc.get_mut(x.f).unwrap().var_modes.insert(CollectionId(NodeId { session: 1, seq: 999 }), x.modes[0]);
    invalid(&x.doc, "a mode of a missing collection");
    let mut x = fx();
    let r = x.doc.get_mut(x.r).unwrap();
    r.bindings.insert(BindField::TextContent, x.var);
    invalid(&x.doc, "a colour bound to text");
    // The valid document still loads: bindings of every field kind check against their types.
    let mut x = fx();
    let r = x.doc.get_mut(x.r).unwrap();
    r.bindings.insert(BindField::Fill(0), x.var);
    r.bindings.insert(BindField::Stroke(1), x.var);
    check(&x.doc).expect("colour fields take a colour variable");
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

/// Main "f" (holding "r") and an instance of it holding a copy of "r" with an override.
fn with_instance() -> (Fx, NodeId, NodeId) {
    let mut x = fx();
    x.doc.get_mut(x.f).unwrap().link = Some(ComponentLink::Main);
    let page = x.doc.first_page();
    let inst = x.doc.insert(page, 1, NewNode::new(NodeKind::Frame, "i", Size::new(100.0, 100.0))).unwrap();
    x.doc.get_mut(inst).unwrap().link = Some(ComponentLink::Instance { main: x.f });
    let copy = x.doc.insert(inst, 0, NewNode::new(NodeKind::RoundedRectangle, "r", Size::new(10.0, 10.0))).unwrap();
    let c = x.doc.get_mut(copy).unwrap();
    c.origin = Some(x.r);
    c.overrides = vec![OverrideField::Fills, OverrideField::Opacity];
    (x, inst, copy)
}

#[test]
fn part3_instances_round_trip_and_bad_links_are_refused() {
    let (x, _, _) = with_instance();
    let text = document_to_string(&x.doc).unwrap();
    assert_eq!(document_from_str(&text).unwrap(), x.doc);
    // Overrides only on instance nodes.
    let mut y = with_instance().0;
    y.doc.get_mut(y.r).unwrap().overrides = vec![OverrideField::Fills];
    invalid(&y.doc, "overrides on a main's node");
    // An origin only inside an instance, pointing into that instance's main.
    let (mut y, inst, copy) = with_instance();
    let page = y.doc.first_page();
    y.doc.reparent(copy, page, 0).unwrap();
    invalid(&y.doc, "origin outside an instance");
    let (mut y, _, copy) = with_instance();
    y.doc.get_mut(copy).unwrap().origin = Some(inst);
    invalid(&y.doc, "origin outside the main");
    // A cycle through nesting: f holds an instance of g, g holds an instance of f.
    let (mut y, _, _) = with_instance();
    let page = y.doc.first_page();
    let g = y.doc.insert(page, 0, NewNode::new(NodeKind::Frame, "g", Size::new(10.0, 10.0))).unwrap();
    y.doc.get_mut(g).unwrap().link = Some(ComponentLink::Main);
    let ig = y.doc.insert(y.f, 0, NewNode::new(NodeKind::Frame, "ig", Size::new(10.0, 10.0))).unwrap();
    y.doc.get_mut(ig).unwrap().link = Some(ComponentLink::Instance { main: g });
    assert!(check(&y.doc).is_ok(), "f holding an instance of g is fine");
    let fi = y.doc.insert(g, 0, NewNode::new(NodeKind::Frame, "fi", Size::new(10.0, 10.0))).unwrap();
    y.doc.get_mut(fi).unwrap().link = Some(ComponentLink::Instance { main: y.f });
    invalid(&y.doc, "f and g containing each other");
    // Under an instance whose main was deleted, origins may be missing too.
    let (mut y, inst, _) = with_instance();
    let gone = y.doc.remove(y.f).unwrap()[0].id;
    assert!(check(&y.doc).is_ok());
    assert_eq!(y.doc.get(inst).unwrap().link, Some(ComponentLink::Instance { main: gone }));
}

#[test]
fn component_properties_round_trip_and_bad_ones_are_refused() {
    let (mut x, inst, copy) = with_instance();
    let mut def = PropDef::new("Show", PropValue::Bool(true));
    def.description = "Shows the box".into();
    let main = x.doc.get_mut(x.f).unwrap();
    main.comp.description = "A card".into();
    main.comp.defs = vec![def, PropDef::new("Label", PropValue::Text("Hi".into())), PropDef::new("Icon", PropValue::Swap(x.f))];
    x.doc.get_mut(x.r).unwrap().comp.binds = vec!["Show".into()];
    x.doc.get_mut(inst).unwrap().comp.values.insert("Show".into(), PropValue::Bool(false));
    let text = document_to_string(&x.doc).unwrap();
    assert!(text.contains("\"comp\""));
    assert_eq!(document_from_str(&text).unwrap(), x.doc);
    // Without properties the key is not written.
    let (y, _, _) = with_instance();
    assert!(!document_to_string(&y.doc).unwrap().contains("\"comp\""));
    // Repeated names, empty names, repeated bindings.
    let mut y = with_instance().0;
    y.doc.get_mut(y.f).unwrap().comp.defs = vec![PropDef::new("A", PropValue::Bool(true)), PropDef::new("A", PropValue::Bool(false))];
    invalid(&y.doc, "two properties named A");
    let mut y = with_instance().0;
    y.doc.get_mut(y.f).unwrap().comp.defs = vec![PropDef::new("", PropValue::Bool(true))];
    invalid(&y.doc, "an empty name");
    x.doc.get_mut(copy).unwrap().comp.binds = vec!["Show".into(), "Show".into()];
    invalid(&x.doc, "a binding twice");
}

#[test]
fn wave8_layout_data_round_trips_and_is_checked() {
    use rf_model::{CrossAlign, GridCell, LayoutDirection, Track};
    let mut x = fx();
    x.doc.get_mut(x.f).unwrap().layout = Some(AutoLayout {
        direction: LayoutDirection::Grid,
        cross_align: CrossAlign::Baseline,
        strokes_in_layout: true,
        columns: vec![Track::Fixed(20.0), Track::Hug, Track::Fr(1.5)],
        rows: vec![Track::Hug],
        ..Default::default()
    });
    x.doc.get_mut(x.r).unwrap().item = LayoutItem { cell: Some(GridCell { column: 1, row: 0, column_span: 2, row_span: 1 }), ..Default::default() };
    let text = document_to_string(&x.doc).unwrap();
    let back = document_from_str(&text).unwrap();
    assert_eq!(back, x.doc);
    assert_eq!(document_to_string(&back).unwrap(), text);
    let mut bad = x.doc.clone();
    bad.get_mut(x.f).unwrap().layout.as_mut().unwrap().columns = vec![Track::Fr(-1.0)];
    invalid(&bad, "negative fr");
    let mut bad = x.doc.clone();
    bad.get_mut(x.f).unwrap().layout.as_mut().unwrap().rows = vec![Track::Hug; 101];
    invalid(&bad, "too many rows");
    let mut bad = x.doc.clone();
    bad.get_mut(x.r).unwrap().item.cell = Some(GridCell { column: 0, row: 0, column_span: 0, row_span: 1 });
    invalid(&bad, "zero span");
}

#[test]
fn aliases_scopes_and_style_bindings_round_trip_and_are_checked() {
    let mut x = fx();
    let other = VariableId(x.doc.alloc_id());
    let c = |v: f32| VarValue::Color(Color { r: v, g: v, b: v, a: 1.0 });
    let col = &mut x.doc.data_mut().variables[0];
    col.variables.push(Variable {
        id: other,
        name: "brand/alias".into(),
        kind: VarKind::Color,
        values: [(x.modes[0], c(0.0)), (x.modes[1], c(1.0))].into(),
        aliases: [(x.modes[1], x.var)].into(),
        scopes: vec![rf_model::VarScope::Fill],
    });
    x.doc.data_mut().styles.get_mut(&x.style).unwrap().bindings.insert(0, x.var);
    let text = document_to_string(&x.doc).unwrap();
    assert!(text.contains("\"aliases\"") && text.contains("\"scopes\""));
    let back = document_from_str(&text).unwrap();
    assert_eq!(back, x.doc);
    assert_eq!(document_to_string(&back).unwrap(), text);

    let mut y = fx();
    y.doc.data_mut().styles.get_mut(&y.style).unwrap().bindings.insert(2, y.var);
    invalid(&y.doc, "a style colour that is not there");
    let mut y = fx();
    y.doc.data_mut().styles.get_mut(&y.style).unwrap().bindings.insert(0, VariableId(NodeId { session: 1, seq: 999 }));
    invalid(&y.doc, "a style colour bound to a missing variable");
    let mut y = fx();
    let fg = y.var;
    let col = &mut y.doc.data_mut().variables[0];
    col.variables[0].aliases.insert(y.modes[0], fg);
    invalid(&y.doc, "a variable that aliases itself");
    let mut y = fx();
    let (a, b) = (y.var, VariableId(y.doc.alloc_id()));
    let col = &mut y.doc.data_mut().variables[0];
    let mut twin = col.variables[0].clone();
    (twin.id, twin.name) = (b, "b".into());
    col.variables[0].aliases.insert(y.modes[0], b);
    twin.aliases.insert(y.modes[1], a);
    col.variables.push(twin);
    invalid(&y.doc, "an alias cycle");
    let mut y = fx();
    let col = &mut y.doc.data_mut().variables[0];
    let mut twin = col.variables[0].clone();
    (twin.id, twin.name, twin.kind) = (VariableId(NodeId { session: 1, seq: 998 }), "n".into(), VarKind::Number);
    twin.values = [(y.modes[0], VarValue::Number(1.0)), (y.modes[1], VarValue::Number(1.0))].into();
    twin.aliases.insert(y.modes[0], y.var);
    col.variables.push(twin);
    invalid(&y.doc, "an alias to another type");
}

#[test]
fn token_files_parse_with_types_groups_aliases_and_scopes() {
    use rf_model::{ImportValue, VarScope};
    let text = r##"{
      "$extensions": {"rf": {"collection": "Theme", "modes": ["Light", "Dark"]}},
      "Dark": {"$type": "color", "brand": {"base": {"$value": "#000"}, "alias": {"$value": "{brand.base}",
         "$extensions": {"rf": {"scopes": ["fill", "stroke"]}}}}, "gap": {"$type": "dimension", "$value": "8px"}},
      "Light": {"$type": "color", "brand": {"base": {"$value": "#FFFFFF80"}, "alias": {"$value": {"colorSpace": "srgb", "components": [1, 0, 0]}}},
         "gap": {"$type": "number", "$value": 4}, "only-light": {"$type": "boolean", "$value": true}}
    }"##;
    let Tokens { collection: col, modes, variables: vars } = parse_tokens(text).unwrap();
    assert_eq!((col.as_deref(), modes.as_slice()), (Some("Theme"), ["Light".to_string(), "Dark".to_string()].as_slice()));
    let by = |n: &str| vars.iter().find(|v| v.name == n).unwrap();
    let c = |r, g, b, a| ImportValue::Value(VarValue::Color(Color { r, g, b, a }));
    assert_eq!(by("brand/base").values, [c(1.0, 1.0, 1.0, 128.0 / 255.0), c(0.0, 0.0, 0.0, 1.0)]);
    assert_eq!(by("brand/alias").values, [c(1.0, 0.0, 0.0, 1.0), ImportValue::Alias("brand/base".into())]);
    assert_eq!(by("brand/alias").scopes, [VarScope::Fill, VarScope::Stroke]);
    assert_eq!(by("gap").values, [ImportValue::Value(VarValue::Number(4.0)), ImportValue::Value(VarValue::Number(8.0))]);
    assert_eq!(by("only-light").values[1], ImportValue::Value(VarValue::Boolean(true)), "a mode without the token copies the first value");
    for bad in ["[]", "{}", r#"{"A": {"x": {"$type": "shadow", "$value": 1}}}"#, r#"{"A": {"x": {"$type": "color", "$value": "red"}}}"#, "nope"] {
        assert!(parse_tokens(bad).is_err(), "{bad}");
    }
}
