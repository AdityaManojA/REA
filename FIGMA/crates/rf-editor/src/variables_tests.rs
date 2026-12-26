//! Variable commands and settle stage 3: modes change bound fills, sizes and text; each
//! command is one undo step; refused commands leave no trace.

use std::sync::Arc;

use kurbo::{Affine, Size};
use rf_model::{BindField, Color, NewNode, Paint, StyleId, Style, StyleValue, TextProps};

use super::*;

fn rgb(r: f32, g: f32, b: f32) -> Color {
    Color { r, g, b, a: 1.0 }
}

struct Fx {
    ed: Editor,
    col: CollectionId,
    light: ModeId,
    dark: ModeId,
    bg: VariableId,
    size: VariableId,
    label: VariableId,
    frame: NodeId,
    rect: NodeId,
    text: NodeId,
}

/// Collection "Theme" (Light, Dark) with a colour `bg`, a number `size` and a string `label`;
/// a frame holding a rectangle (fill, bound to `bg` and `size` as width) and a text (content
/// bound to `label`, font size to `size`). The editor measures text as 10 units per
/// character and 1.5 line heights.
fn fx() -> Fx {
    let mut doc = Document::new(1);
    let page = doc.first_page();
    let mut n = NewNode::new(NodeKind::Frame, "Frame", Size::new(300.0, 300.0));
    n.fills.push(Paint::Solid(rgb(1.0, 1.0, 1.0)));
    let frame = doc.insert(page, 0, n).unwrap();
    let mut n = NewNode::new(NodeKind::RoundedRectangle, "Rect", Size::new(20.0, 10.0));
    n.fills.push(Paint::Solid(rgb(0.5, 0.5, 0.5)));
    let rect = doc.insert(frame, 0, n).unwrap();
    let mut n = NewNode::new(NodeKind::Text, "Text", Size::new(50.0, 15.0));
    n.props = NodeProps::Text(TextProps::new("Hi", 10.0));
    let text = doc.insert(frame, 1, n).unwrap();
    let mut ed = Editor::new(doc);
    ed.set_text_measure(Arc::new(|p: &TextProps, wrap: Option<f64>| {
        Size::new(wrap.unwrap_or(p.content.chars().count() as f64 * p.font_size), p.font_size * 1.5)
    }));
    let (col, light) = ed.create_collection("Theme").unwrap();
    let dark = ed.add_mode(col, "Dark").unwrap();
    let bg = ed.create_variable(col, "bg", VarKind::Color, Some(VarValue::Color(rgb(1.0, 1.0, 1.0)))).unwrap();
    let size = ed.create_variable(col, "size", VarKind::Number, Some(VarValue::Number(40.0))).unwrap();
    let label = ed.create_variable(col, "label", VarKind::String, Some(VarValue::String("Light".into()))).unwrap();
    ed.set_variable_value(bg, dark, VarValue::Color(rgb(0.0, 0.0, 0.0))).unwrap();
    ed.set_variable_value(size, dark, VarValue::Number(80.0)).unwrap();
    ed.set_variable_value(label, dark, VarValue::String("Dark mode".into())).unwrap();
    Fx { ed, col, light, dark, bg, size, label, frame, rect, text }
}

fn bind_all(f: &mut Fx) {
    assert_eq!(f.ed.bind(&[f.rect], BindField::Fill(0), f.bg), Ok(1));
    assert_eq!(f.ed.bind(&[f.rect], BindField::Width, f.size), Ok(1));
    assert_eq!(f.ed.bind(&[f.text], BindField::TextContent, f.label), Ok(1));
    assert_eq!(f.ed.bind(&[f.text], BindField::FontSize, f.size), Ok(1));
}

fn node(f: &Fx, id: NodeId) -> &Node {
    f.ed.doc().get(id).unwrap()
}

fn text_props(n: &Node) -> &TextProps {
    match &n.props {
        NodeProps::Text(p) => p,
        _ => panic!("not text"),
    }
}

fn depth(ed: &Editor) -> usize {
    ed.undo.len()
}

/// Runs `f` and asserts it made exactly one undo step.
fn one_step<T>(ed: &mut Editor, f: impl FnOnce(&mut Editor) -> T) -> T {
    let before = depth(ed);
    let out = f(ed);
    assert_eq!(depth(ed), before + 1, "exactly one undo step");
    out
}

#[test]
fn binding_writes_the_value_of_the_first_mode_at_once() {
    let mut f = fx();
    bind_all(&mut f);
    assert_eq!(node(&f, f.rect).fills, [Paint::Solid(rgb(1.0, 1.0, 1.0))]);
    assert_eq!(node(&f, f.rect).size.width, 40.0);
    let t = node(&f, f.text);
    assert_eq!((text_props(t).content.as_str(), text_props(t).font_size), ("Light", 40.0));
    assert_eq!(t.size, Size::new(200.0, 60.0), "re-measured: 5 chars * 40, 1.5 * 40");
}

#[test]
fn a_mode_switch_changes_bound_fills_sizes_and_text_in_one_step() {
    let mut f = fx();
    bind_all(&mut f);
    let before = f.ed.doc().clone();
    let (frame, col, dark) = (f.frame, f.col, f.dark);
    one_step(&mut f.ed, |ed| assert_eq!(ed.set_frame_mode(&[frame], col, Some(dark)), Ok(1)));
    assert_eq!(node(&f, f.rect).fills, [Paint::Solid(rgb(0.0, 0.0, 0.0))]);
    assert_eq!(node(&f, f.rect).size.width, 80.0);
    let t = node(&f, f.text);
    assert_eq!((text_props(t).content.as_str(), text_props(t).font_size), ("Dark mode", 80.0));
    assert_eq!(t.size, Size::new(720.0, 120.0));
    assert_eq!(f.ed.node_mode(f.text, f.col), Some(f.dark), "inherited from the frame");
    let after = f.ed.doc().clone();
    assert!(f.ed.undo());
    assert_eq!(*f.ed.doc(), before, "one undo restores every bound field");
    assert!(f.ed.redo());
    assert_eq!(*f.ed.doc(), after);
    // Back to inheriting: the first mode again.
    one_step(&mut f.ed, |ed| assert_eq!(ed.set_frame_mode(&[frame], col, None), Ok(1)));
    assert_eq!(node(&f, f.rect).fills, [Paint::Solid(rgb(1.0, 1.0, 1.0))]);
}

#[test]
fn a_nested_frame_with_its_own_mode_keeps_it() {
    let mut f = fx();
    let inner = {
        let mut doc = f.ed.doc().clone();
        let mut n = NewNode::new(NodeKind::Frame, "Inner", Size::new(100.0, 100.0));
        n.transform = Affine::translate((100.0, 100.0));
        let id = doc.insert(f.frame, 2, n).unwrap();
        let mut c = NewNode::new(NodeKind::RoundedRectangle, "Inner rect", Size::new(10.0, 10.0));
        c.fills.push(Paint::Solid(rgb(0.5, 0.5, 0.5)));
        let child = doc.insert(id, 0, c).unwrap();
        f.ed.replace_document(doc);
        (id, child)
    };
    let (_, child) = inner;
    bind_all(&mut f);
    assert_eq!(f.ed.bind(&[child], BindField::Fill(0), f.bg), Ok(1));
    f.ed.set_frame_mode(&[inner.0], f.col, Some(f.light)).unwrap();
    f.ed.set_frame_mode(&[f.frame], f.col, Some(f.dark)).unwrap();
    assert_eq!(node(&f, f.rect).fills, [Paint::Solid(rgb(0.0, 0.0, 0.0))], "the outer frame's child follows it");
    assert_eq!(node(&f, child).fills, [Paint::Solid(rgb(1.0, 1.0, 1.0))], "the inner frame chose Light");
    // Dropping the inner choice: it inherits Dark.
    f.ed.set_frame_mode(&[inner.0], f.col, None).unwrap();
    assert_eq!(node(&f, child).fills, [Paint::Solid(rgb(0.0, 0.0, 0.0))]);
}

#[test]
fn editing_a_variable_value_updates_every_bound_node_in_one_step() {
    let mut f = fx();
    bind_all(&mut f);
    let (size, light) = (f.size, f.light);
    one_step(&mut f.ed, |ed| ed.set_variable_value(size, light, VarValue::Number(25.0)).unwrap());
    assert_eq!(node(&f, f.rect).size.width, 25.0);
    assert_eq!(text_props(node(&f, f.text)).font_size, 25.0);
    // A value in a mode nobody uses changes nothing but the data.
    let dark = f.dark;
    let snapshot: Vec<Node> = [f.rect, f.text].iter().map(|id| node(&f, *id).clone()).collect();
    one_step(&mut f.ed, |ed| ed.set_variable_value(size, dark, VarValue::Number(99.0)).unwrap());
    assert_eq!(snapshot, [node(&f, f.rect).clone(), node(&f, f.text).clone()]);
    // Setting the same value again is not a step.
    let n = depth(&f.ed);
    f.ed.set_variable_value(size, dark, VarValue::Number(99.0)).unwrap();
    assert_eq!(depth(&f.ed), n);
}

#[test]
fn reparenting_into_a_frame_with_another_mode_resolves_the_subtree() {
    let mut f = fx();
    bind_all(&mut f);
    let page = f.ed.current_page();
    let mut doc = f.ed.doc().clone();
    let n = NewNode::new(NodeKind::Frame, "Dark frame", Size::new(100.0, 100.0));
    let dark_frame = doc.insert(page, 1, n).unwrap();
    f.ed.replace_document(doc);
    f.ed.set_frame_mode(&[dark_frame], f.col, Some(f.dark)).unwrap();
    assert_eq!(node(&f, f.rect).fills, [Paint::Solid(rgb(1.0, 1.0, 1.0))]);
    let (rect, n) = (f.rect, depth(&f.ed));
    assert!(f.ed.move_node(rect, dark_frame, 0));
    assert_eq!(depth(&f.ed), n + 1);
    assert_eq!(node(&f, f.rect).fills, [Paint::Solid(rgb(0.0, 0.0, 0.0))]);
    assert_eq!(node(&f, f.rect).size.width, 80.0);
}

#[test]
fn delete_variable_keeps_the_last_values_and_drops_the_bindings() {
    let mut f = fx();
    bind_all(&mut f);
    f.ed.set_frame_mode(&[f.frame], f.col, Some(f.dark)).unwrap();
    let before = f.ed.doc().clone();
    let (bg, size) = (f.bg, f.size);
    one_step(&mut f.ed, |ed| ed.delete_variable(bg).unwrap());
    assert_eq!(node(&f, f.rect).fills, [Paint::Solid(rgb(0.0, 0.0, 0.0))], "the Dark colour stays");
    assert!(!node(&f, f.rect).bindings.contains_key(&BindField::Fill(0)));
    assert!(node(&f, f.rect).bindings.contains_key(&BindField::Width), "other bindings stay");
    assert!(f.ed.doc().data().variable(f.bg).is_none());
    // The frame now changes mode again: the remaining bindings follow, the deleted one does not.
    f.ed.set_frame_mode(&[f.frame], f.col, Some(f.light)).unwrap();
    assert_eq!(node(&f, f.rect).fills, [Paint::Solid(rgb(0.0, 0.0, 0.0))]);
    assert_eq!(node(&f, f.rect).size.width, 40.0);
    assert!(f.ed.undo() && f.ed.undo());
    assert_eq!(*f.ed.doc(), before);
    one_step(&mut f.ed, |ed| ed.delete_variable(size).unwrap());
    assert_eq!(node(&f, f.rect).size.width, 80.0);
    assert_eq!(text_props(node(&f, f.text)).font_size, 80.0);
}

#[test]
fn deleting_a_collection_keeps_values_and_clears_modes() {
    let mut f = fx();
    bind_all(&mut f);
    f.ed.set_frame_mode(&[f.frame], f.col, Some(f.dark)).unwrap();
    let col = f.col;
    one_step(&mut f.ed, |ed| ed.delete_collection(col).unwrap());
    assert!(f.ed.doc().data().variables.is_empty());
    assert!(node(&f, f.rect).bindings.is_empty() && node(&f, f.frame).var_modes.is_empty());
    assert_eq!(node(&f, f.rect).size.width, 80.0);
    assert!(f.ed.undo());
    assert_eq!(node(&f, f.rect).bindings.len(), 2);
}

#[test]
fn delete_mode_clears_frame_choices_and_keeps_the_last_mode() {
    let mut f = fx();
    bind_all(&mut f);
    f.ed.set_frame_mode(&[f.frame], f.col, Some(f.dark)).unwrap();
    let (col, dark, light) = (f.col, f.dark, f.light);
    one_step(&mut f.ed, |ed| ed.delete_mode(col, dark).unwrap());
    assert!(node(&f, f.frame).var_modes.is_empty());
    assert_eq!(node(&f, f.rect).size.width, 40.0, "back to the first mode");
    assert!(f.ed.doc().data().collection(col).unwrap().variables.iter().all(|v| v.values.len() == 1));
    let n = depth(&f.ed);
    assert_eq!(f.ed.delete_mode(col, light), Err(VariableError::LastMode));
    assert_eq!(depth(&f.ed), n);
    assert!(f.ed.undo());
    assert_eq!(node(&f, f.frame).var_modes.get(&col), Some(&dark));
}

#[test]
fn deleting_the_first_mode_makes_the_next_one_the_default() {
    let mut f = fx();
    bind_all(&mut f);
    let (col, light) = (f.col, f.light);
    one_step(&mut f.ed, |ed| ed.delete_mode(col, light).unwrap());
    assert_eq!(node(&f, f.rect).fills, [Paint::Solid(rgb(0.0, 0.0, 0.0))], "Dark is first now");
}

#[test]
fn binding_a_fill_clears_the_fill_style_reference() {
    let mut f = fx();
    let style = StyleId(f.ed.doc.alloc_id());
    f.ed.doc.data_mut().styles.insert(
        style,
        Style { id: style, name: "Red".into(), value: StyleValue::Paint(vec![Paint::Solid(rgb(1.0, 0.0, 0.0))]), bindings: Default::default() },
    );
    f.ed.doc.get_mut(f.rect).unwrap().style_refs.fill = Some(style);
    let (rect, bg) = (f.rect, f.bg);
    one_step(&mut f.ed, |ed| assert_eq!(ed.bind(&[rect], BindField::Fill(0), bg), Ok(1)));
    assert_eq!(node(&f, f.rect).style_refs.fill, None);
    assert_eq!(node(&f, f.rect).fills, [Paint::Solid(rgb(1.0, 1.0, 1.0))]);
    assert!(f.ed.undo());
    assert_eq!(node(&f, f.rect).style_refs.fill, Some(style), "undo restores the reference");
}

#[test]
fn refused_commands_change_nothing() {
    let mut f = fx();
    let before = f.ed.doc().clone();
    let n = depth(&f.ed);
    let (rect, text, bg, size, col, light) = (f.rect, f.text, f.bg, f.size, f.col, f.light);
    let page = f.ed.current_page();
    fn mismatch<T>(expected: VarKind, got: VarKind) -> std::result::Result<T, VariableError> {
        Err(VariableError::TypeMismatch { expected, got })
    }
    assert_eq!(f.ed.bind(&[rect], BindField::Width, bg), mismatch(VarKind::Number, VarKind::Color));
    assert_eq!(f.ed.bind(&[rect], BindField::Fill(0), size), mismatch(VarKind::Color, VarKind::Number));
    assert_eq!(f.ed.set_variable_value(bg, light, VarValue::Number(1.0)), mismatch(VarKind::Color, VarKind::Number));
    assert!(matches!(f.ed.create_variable(col, "x", VarKind::Number, Some(VarValue::Boolean(true))), Err(VariableError::TypeMismatch { .. })));
    assert_eq!(f.ed.set_variable_value(size, light, VarValue::Number(f64::NAN)), Err(VariableError::InvalidValue));
    assert!(matches!(f.ed.bind(&[rect], BindField::Fill(3), bg), Err(VariableError::NotBindable(_))), "no such fill");
    assert!(matches!(f.ed.bind(&[rect], BindField::FontSize, size), Err(VariableError::NotBindable(_))));
    assert!(matches!(f.ed.bind(&[rect], BindField::StrokeWidth, size), Err(VariableError::NotBindable(_))), "no stroke");
    assert!(matches!(f.ed.bind(&[text], BindField::Gap, size), Err(VariableError::NotBindable(_))));
    assert_eq!(f.ed.bind(&[page], BindField::Width, size), Err(VariableError::NoNode));
    // All or nothing: the rectangle cannot take a font size, so the text is not bound either.
    assert!(matches!(f.ed.bind(&[text, rect], BindField::FontSize, size), Err(VariableError::NotBindable(_))));
    assert_eq!(*f.ed.doc(), before);
    assert_eq!(depth(&f.ed), n);
}

#[test]
fn names_are_checked_and_unique() {
    let mut f = fx();
    let (col, light) = (f.col, f.light);
    assert_eq!(f.ed.create_collection("  "), Err(VariableError::BadName));
    assert_eq!(f.ed.create_collection("Theme"), Err(VariableError::DuplicateName));
    assert_eq!(f.ed.add_mode(col, "Dark"), Err(VariableError::DuplicateName));
    assert_eq!(f.ed.create_variable(col, "bg", VarKind::Boolean, None), Err(VariableError::DuplicateName));
    assert_eq!(f.ed.rename_variable(f.bg, "size"), Err(VariableError::DuplicateName));
    assert_eq!(f.ed.rename_mode(col, light, "Dark"), Err(VariableError::DuplicateName));
    assert_eq!(f.ed.rename_variable(f.bg, &"x".repeat(MAX_VARIABLE_NAME_CHARS + 1)), Err(VariableError::BadName));
    one_step(&mut f.ed, |ed| ed.rename_variable(f.bg, " surface ").unwrap());
    assert_eq!(f.ed.doc().data().variable(f.bg).unwrap().1.name, "surface");
    one_step(&mut f.ed, |ed| ed.rename_mode(col, light, "Day").unwrap());
    one_step(&mut f.ed, |ed| ed.rename_collection(col, "Colours").unwrap());
    assert!(f.ed.doc().data().variables[0].is_valid());
}

#[test]
fn every_command_is_one_undo_step_and_the_data_stays_valid() {
    let mut ed = Editor::new(Document::new(1));
    let (col, mode) = one_step(&mut ed, |ed| ed.create_collection("Theme").unwrap());
    let dark = one_step(&mut ed, |ed| ed.add_mode(col, "Dark").unwrap());
    let v = one_step(&mut ed, |ed| ed.create_variable(col, "n", VarKind::Number, Some(VarValue::Number(3.0))).unwrap());
    one_step(&mut ed, |ed| ed.set_variable_value(v, dark, VarValue::Number(4.0)).unwrap());
    one_step(&mut ed, |ed| ed.rename_variable(v, "m").unwrap());
    let c = &ed.doc().data().variables[0];
    assert!(c.is_valid() && c.variables[0].values[&mode] == VarValue::Number(3.0) && c.variables[0].values[&dark] == VarValue::Number(4.0));
    one_step(&mut ed, |ed| ed.delete_variable(v).unwrap());
    one_step(&mut ed, |ed| ed.delete_mode(col, dark).unwrap());
    one_step(&mut ed, |ed| ed.delete_collection(col).unwrap());
    while ed.undo() {}
    assert!(ed.doc().data().variables.is_empty());
}

#[test]
fn new_modes_start_with_the_first_modes_values() {
    let mut f = fx();
    let (col, bg) = (f.col, f.bg);
    let third = f.ed.add_mode(col, "High contrast").unwrap();
    let v = f.ed.doc().data().variable(bg).unwrap().1;
    assert_eq!(v.values[&third], v.values[&f.light]);
}

#[test]
fn bound_properties_clamp_and_unbinding_keeps_the_value() {
    let mut f = fx();
    let (rect, size) = (f.rect, f.size);
    assert_eq!(f.ed.bind(&[rect], BindField::CornerRadius, size), Ok(1));
    assert_eq!(f.ed.bind(&[rect], BindField::Opacity, size), Ok(1));
    assert_eq!(node(&f, f.rect).opacity, 1.0, "40 clamps to 1");
    assert_eq!(node(&f, f.rect).props, NodeProps::RoundedRect { radii: [5.0; 4] }, "at most half the shorter side");
    one_step(&mut f.ed, |ed| assert_eq!(ed.unbind(&[rect], BindField::Opacity), Ok(1)));
    assert_eq!(f.ed.unbind(&[rect], BindField::Opacity), Ok(0), "nothing left to unbind");
    f.ed.set_variable_value(size, f.light, VarValue::Number(2.0)).unwrap();
    assert_eq!(node(&f, f.rect).props, NodeProps::RoundedRect { radii: [2.0; 4] });
    assert_eq!(node(&f, f.rect).opacity, 1.0);
}

#[test]
fn visible_and_stroke_bindings_resolve() {
    let mut f = fx();
    let flag = f.ed.create_variable(f.col, "shown", VarKind::Boolean, Some(VarValue::Boolean(true))).unwrap();
    f.ed.set_variable_value(flag, f.dark, VarValue::Boolean(false)).unwrap();
    f.ed.set_strokes_for_test(f.rect);
    let (rect, bg, size) = (f.rect, f.bg, f.size);
    assert_eq!(f.ed.bind(&[rect], BindField::Visible, flag), Ok(1));
    assert_eq!(f.ed.bind(&[rect], BindField::Stroke(0), bg), Ok(1));
    assert_eq!(f.ed.bind(&[rect], BindField::StrokeWidth, size), Ok(1));
    assert!(node(&f, f.rect).visible);
    assert_eq!(node(&f, f.rect).strokes[0].paint, Paint::Solid(rgb(1.0, 1.0, 1.0)));
    assert_eq!(node(&f, f.rect).strokes[0].width, 40.0);
    f.ed.set_frame_mode(&[f.frame], f.col, Some(f.dark)).unwrap();
    assert!(!node(&f, f.rect).visible);
    assert_eq!(node(&f, f.rect).strokes[0].paint, Paint::Solid(rgb(0.0, 0.0, 0.0)));
    assert_eq!(node(&f, f.rect).strokes[0].width, 80.0);
}

impl Editor {
    fn set_strokes_for_test(&mut self, id: NodeId) {
        self.doc.get_mut(id).unwrap().strokes = vec![rf_model::Stroke::new(Paint::Solid(rgb(0.2, 0.2, 0.2)), 1.0)];
    }
}

#[test]
fn undo_and_redo_never_run_the_settle_pass_again() {
    let mut f = fx();
    bind_all(&mut f);
    f.ed.set_frame_mode(&[f.frame], f.col, Some(f.dark)).unwrap();
    let after = f.ed.doc().clone();
    while f.ed.undo() {}
    while f.ed.redo() {}
    assert_eq!(*f.ed.doc(), after);
}

#[test]
fn bound_gap_and_padding_write_into_the_layout_and_the_layout_follows() {
    let mut f = fx();
    let layout = rf_model::AutoLayout { gap: 4.0, direction: rf_model::LayoutDirection::Horizontal, ..Default::default() };
    assert!(f.ed.set_layout(f.frame, Some(layout)));
    let gap = f.ed.create_variable(f.col, "gap", VarKind::Number, Some(VarValue::Number(8.0))).unwrap();
    f.ed.set_variable_value(gap, f.dark, VarValue::Number(30.0)).unwrap();
    let pad = f.ed.create_variable(f.col, "pad", VarKind::Number, Some(VarValue::Number(5.0))).unwrap();
    let x_of = |f: &Fx, id: NodeId| node(f, id).transform.translation().x;
    assert_eq!(f.ed.bind(&[f.frame], BindField::Gap, gap), Ok(1));
    assert_eq!(f.ed.bind(&[f.frame], BindField::Padding(rf_model::PaddingSide::Left), pad), Ok(1));
    let l = node(&f, f.frame).layout.clone().unwrap();
    assert_eq!((l.gap, l.padding[0], l.padding[1]), (8.0, 5.0, 0.0), "written into the layout fields");
    let first = x_of(&f, f.rect);
    assert_eq!(first, 5.0, "left padding");
    assert_eq!(x_of(&f, f.text) - first, 20.0 + 8.0, "the layout placed the next child by the bound gap");
    let (frame, col, dark) = (f.frame, f.col, f.dark);
    one_step(&mut f.ed, |ed| assert_eq!(ed.set_frame_mode(&[frame], col, Some(dark)), Ok(1)));
    assert_eq!(node(&f, f.frame).layout.clone().unwrap().gap, 30.0);
    assert_eq!(x_of(&f, f.text) - x_of(&f, f.rect), 50.0);
    assert!(f.ed.undo());
    assert_eq!(x_of(&f, f.text) - x_of(&f, f.rect), 28.0);
}

#[test]
fn a_gap_binding_on_a_frame_without_layout_waits_for_the_layout() {
    let mut f = fx();
    let gap = f.ed.create_variable(f.col, "gap", VarKind::Number, Some(VarValue::Number(12.0))).unwrap();
    assert_eq!(f.ed.bind(&[f.frame], BindField::Gap, gap), Ok(1));
    assert!(node(&f, f.frame).layout.is_none(), "nothing to write into yet");
    let layout = rf_model::AutoLayout { gap: 1.0, ..Default::default() };
    assert!(f.ed.set_layout(f.frame, Some(layout)));
    assert_eq!(node(&f, f.frame).layout.clone().unwrap().gap, 12.0, "the binding applies as soon as the frame has a layout");
}

#[test]
fn an_alias_follows_its_target_in_every_mode_and_refuses_cycles() {
    let mut f = fx();
    let (col, light, dark) = (f.col, f.light, f.dark);
    let prim = f.ed.create_collection("Prim").unwrap().0;
    let red = f.ed.create_variable(prim, "red", VarKind::Color, Some(VarValue::Color(rgb(1.0, 0.0, 0.0)))).unwrap();
    let (rect, bg) = (f.rect, f.bg);
    assert_eq!(f.ed.bind(&[rect], BindField::Fill(0), bg), Ok(1));
    one_step(&mut f.ed, |ed| ed.set_variable_alias(bg, dark, Some(red)).unwrap());
    assert_eq!(node(&f, f.rect).fills, [Paint::Solid(rgb(1.0, 1.0, 1.0))], "Light keeps its own value");
    let frame = f.frame;
    f.ed.set_frame_mode(&[frame], col, Some(dark)).unwrap();
    assert_eq!(node(&f, f.rect).fills, [Paint::Solid(rgb(1.0, 0.0, 0.0))]);
    // The target changing flows through the alias into the bound layer, in one step.
    one_step(&mut f.ed, |ed| ed.set_variable_value(red, ed_first_mode(ed, prim), VarValue::Color(rgb(0.0, 1.0, 0.0))).unwrap());
    assert_eq!(node(&f, f.rect).fills, [Paint::Solid(rgb(0.0, 1.0, 0.0))]);
    let (_, v) = f.ed.doc().data().variable(bg).unwrap();
    assert_eq!(v.values[&dark], VarValue::Color(rgb(0.0, 1.0, 0.0)), "stored value is the last resolved one");
    // Chains, types and cycles.
    let accent = f.ed.create_variable(prim, "accent", VarKind::Color, None).unwrap();
    f.ed.set_variable_alias(red, ed_first_mode(&f.ed, prim), Some(accent)).unwrap();
    let before = depth(&f.ed);
    assert_eq!(f.ed.set_variable_alias(accent, ed_first_mode(&f.ed, prim), Some(bg)), Err(VariableError::AliasCycle));
    assert_eq!(f.ed.set_variable_alias(accent, ed_first_mode(&f.ed, prim), Some(accent)), Err(VariableError::AliasCycle));
    assert_eq!(
        f.ed.set_variable_alias(f.size, light, Some(red)),
        Err(VariableError::TypeMismatch { expected: VarKind::Number, got: VarKind::Color })
    );
    assert_eq!(depth(&f.ed), before, "refused commands leave no trace");
    // Setting a value breaks the alias; deleting the target keeps the value and drops the link.
    f.ed.set_variable_alias(bg, light, Some(red)).unwrap();
    f.ed.delete_variable(red).unwrap();
    let (_, v) = f.ed.doc().data().variable(bg).unwrap();
    assert!(v.aliases.is_empty());
    f.ed.set_variable_alias(bg, dark, Some(accent)).unwrap();
    f.ed.set_variable_value(bg, dark, VarValue::Color(rgb(0.2, 0.2, 0.2))).unwrap();
    assert!(f.ed.doc().data().variable(bg).unwrap().1.aliases.is_empty());
    assert!(f.ed.doc().data().collection(col).unwrap().is_valid());
}

fn ed_first_mode(ed: &Editor, c: CollectionId) -> ModeId {
    ed.doc().data().collection(c).unwrap().modes[0].id
}

#[test]
fn scopes_limit_what_a_variable_binds_to() {
    let mut f = fx();
    let (rect, size) = (f.rect, f.size);
    one_step(&mut f.ed, |ed| ed.set_variable_scopes(size, &[VarScope::Spacing, VarScope::Spacing]).unwrap());
    assert_eq!(f.ed.doc().data().variable(size).unwrap().1.scopes, [VarScope::Spacing]);
    let before = depth(&f.ed);
    assert_eq!(f.ed.bind(&[rect], BindField::Width, size), Err(VariableError::OutOfScope(VarScope::Size)));
    assert_eq!(depth(&f.ed), before);
    f.ed.set_variable_scopes(size, &[VarScope::Size]).unwrap();
    assert_eq!(f.ed.bind(&[rect], BindField::Width, size), Ok(1));
    f.ed.set_variable_scopes(size, &[]).unwrap();
    assert!(f.ed.doc().data().variable(size).unwrap().1.allows(BindField::Gap));
}

#[test]
fn a_style_colour_bound_to_a_variable_follows_each_layers_mode() {
    let mut f = fx();
    let (rect, bg, frame, col, dark) = (f.rect, f.bg, f.frame, f.col, f.dark);
    let style = f.ed.add_style("Surface", StyleValue::Paint(vec![Paint::Solid(rgb(0.5, 0.5, 0.5))])).unwrap();
    f.ed.apply_style(&[rect], crate::StyleSlot::Fill, style).unwrap();
    one_step(&mut f.ed, |ed| ed.bind_style_color(style, 0, Some(bg)).unwrap());
    assert_eq!(f.ed.doc().data().style(style).unwrap().value, StyleValue::Paint(vec![Paint::Solid(rgb(1.0, 1.0, 1.0))]));
    assert_eq!(node(&f, f.rect).fills, [Paint::Solid(rgb(1.0, 1.0, 1.0))]);
    one_step(&mut f.ed, |ed| assert_eq!(ed.set_frame_mode(&[frame], col, Some(dark)), Ok(1)));
    assert_eq!(node(&f, f.rect).fills, [Paint::Solid(rgb(0.0, 0.0, 0.0))]);
    assert_eq!(node(&f, f.rect).style_refs.fill, Some(style), "the mode's colour is not a hand edit");
    // An unrelated edit of the layer keeps the reference too.
    f.ed.select_ids(&[rect], false);
    f.ed.set_opacity(0.5);
    assert_eq!(node(&f, f.rect).style_refs.fill, Some(style));
    // Editing the variable updates the style and the layers using it.
    one_step(&mut f.ed, |ed| ed.set_variable_value(bg, dark, VarValue::Color(rgb(0.0, 0.0, 1.0))).unwrap());
    assert_eq!(node(&f, f.rect).fills, [Paint::Solid(rgb(0.0, 0.0, 1.0))]);
    // Only colours and colour variables bind; unbinding keeps the colour.
    let size = f.size;
    assert!(matches!(f.ed.bind_style_color(style, 0, Some(size)), Err(VariableError::TypeMismatch { .. })));
    assert_eq!(f.ed.bind_style_color(style, 3, Some(bg)), Err(VariableError::NotBindableColor));
    f.ed.bind_style_color(style, 0, None).unwrap();
    assert!(f.ed.doc().data().style(style).unwrap().bindings.is_empty());
    // A style colour edited by hand loses its binding; deleting the variable drops it.
    f.ed.bind_style_color(style, 0, Some(bg)).unwrap();
    f.ed.update_style(style, StyleValue::Paint(vec![Paint::Solid(rgb(0.3, 0.3, 0.3))])).unwrap();
    assert!(f.ed.doc().data().style(style).unwrap().bindings.is_empty());
    f.ed.bind_style_color(style, 0, Some(bg)).unwrap();
    f.ed.delete_variable(bg).unwrap();
    assert!(f.ed.doc().data().style(style).unwrap().bindings.is_empty());
}

#[test]
fn an_effect_style_shadow_colour_binds_too() {
    let mut f = fx();
    let (bg, rect) = (f.bg, f.rect);
    let shadow = rf_model::Effect::new(rf_model::EffectKind::DropShadow);
    let style = f.ed.add_style("Shadow", StyleValue::Effect(vec![shadow])).unwrap();
    f.ed.apply_style(&[rect], crate::StyleSlot::Effect, style).unwrap();
    f.ed.bind_style_color(style, 0, Some(bg)).unwrap();
    assert!(matches!(node(&f, f.rect).effects[0], rf_model::Effect::DropShadow { color, .. } if color == rgb(1.0, 1.0, 1.0)));
    f.ed.set_variable_scopes(bg, &[VarScope::Fill]).unwrap();
    let blur = f.ed.add_style("Blur", StyleValue::Effect(vec![rf_model::Effect::new(rf_model::EffectKind::LayerBlur)])).unwrap();
    assert_eq!(f.ed.bind_style_color(blur, 0, Some(bg)), Err(VariableError::OutOfScope(VarScope::Effect)));
}

fn iv(name: &str, kind: VarKind, values: Vec<ImportValue>) -> ImportVariable {
    ImportVariable { name: name.into(), kind, values, scopes: Vec::new() }
}

#[test]
fn import_creates_updates_and_aliases_in_one_step() {
    let mut f = fx();
    let c = |v| ImportValue::Value(VarValue::Color(rgb(v, 0.0, 0.0)));
    let vars = [
        iv("brand/base", VarKind::Color, vec![c(0.1), c(0.2)]),
        iv("brand/alias", VarKind::Color, vec![ImportValue::Alias("brand/base".into()), c(0.9)]),
        iv("size", VarKind::Number, vec![ImportValue::Value(VarValue::Number(1.0)), ImportValue::Value(VarValue::Number(2.0))]),
    ];
    let modes = ["Mode 1".to_string(), "Night".to_string()];
    let col = one_step(&mut f.ed, |ed| ed.import_variables("Theme", &modes, &vars).unwrap());
    assert_eq!(col, f.col, "matched by name");
    let c = f.ed.doc().data().collection(col).unwrap();
    assert_eq!(c.modes.len(), 3, "Night added");
    assert!(c.is_valid());
    let size = c.variables.iter().find(|v| v.name == "size").unwrap();
    assert_eq!(size.id, f.size, "matched by name");
    assert_eq!(size.values[&f.light], VarValue::Number(1.0));
    let alias = c.variables.iter().find(|v| v.name == "brand/alias").unwrap();
    assert_eq!(alias.aliases.len(), 1);
    assert_eq!(alias.values[&f.light], VarValue::Color(rgb(0.1, 0.0, 0.0)));
    // Refusals change nothing.
    let before = depth(&f.ed);
    let bad = [iv("size", VarKind::Color, vec![c_val(), c_val()])];
    assert!(matches!(f.ed.import_variables("Theme", &modes, &bad), Err(VariableError::TypeMismatch { .. })));
    let bad = [iv("x", VarKind::Color, vec![ImportValue::Alias("nope".into()), c_val()])];
    assert_eq!(f.ed.import_variables("Theme", &modes, &bad), Err(VariableError::UnknownAlias("nope".into())));
    let bad = [
        iv("a", VarKind::Color, vec![ImportValue::Alias("b".into()), c_val()]),
        iv("b", VarKind::Color, vec![ImportValue::Alias("a".into()), c_val()]),
    ];
    assert_eq!(f.ed.import_variables("New", &modes, &bad), Err(VariableError::AliasCycle));
    assert_eq!(depth(&f.ed), before);
    assert!(f.ed.doc().data().collection(f.col).is_some() && f.ed.doc().data().variables.len() == 1);
}

fn c_val() -> ImportValue {
    ImportValue::Value(VarValue::Color(rgb(0.0, 0.0, 0.0)))
}

#[test]
fn pasting_into_another_document_keeps_aliases_inside_the_collection() {
    let mut f = fx();
    let (rect, bg, size, dark) = (f.rect, f.bg, f.size, f.dark);
    f.ed.bind(&[rect], BindField::Fill(0), bg).unwrap();
    let base = f.ed.create_variable(f.col, "base", VarKind::Color, Some(VarValue::Color(rgb(0.0, 1.0, 0.0)))).unwrap();
    f.ed.set_variable_alias(bg, dark, Some(base)).unwrap();
    f.ed.set_variable_scopes(size, &[VarScope::Size]).unwrap();
    f.ed.select_ids(&[rect], false);
    let clip = f.ed.copy_selection().unwrap();
    let mut e = Editor::new(Document::new(2));
    let pasted = e.paste(&clip, kurbo::Vec2::ZERO);
    let n = e.doc().get(pasted[0]).unwrap();
    let (c, v) = e.doc().data().variable(n.bindings[&BindField::Fill(0)]).unwrap();
    let target = v.aliases.values().next().copied().unwrap();
    assert!(c.variable(target).is_some_and(|t| t.name == "base" && t.id != base), "alias points inside the new collection");
    assert!(c.is_valid());
}

#[test]
fn tokens_export_and_import_round_trip_a_collection() {
    let mut f = fx();
    let (col, dark) = (f.col, f.dark);
    let prim = f.ed.create_collection("Prim").unwrap().0;
    let red = f.ed.create_variable(prim, "brand/red", VarKind::Color, Some(VarValue::Color(rgb(1.0, 0.0, 0.0)))).unwrap();
    f.ed.set_variable_alias(f.bg, dark, Some(red)).unwrap();
    f.ed.set_variable_scopes(f.size, &[VarScope::Size, VarScope::Spacing]).unwrap();
    f.ed.create_variable(col, "ui/on", VarKind::Boolean, Some(VarValue::Boolean(true))).unwrap();
    let text = rf_io::export_tokens(f.ed.doc().data().collection(col).unwrap(), f.ed.doc().data()).unwrap();
    assert!(text.contains("{Prim.brand.red}"), "{text}");
    // Into a fresh document that has the target collection: names and modes match.
    let mut e = Editor::new(Document::new(2));
    let pc = e.create_collection("Prim").unwrap().0;
    let pr = e.create_variable(pc, "brand/red", VarKind::Color, Some(VarValue::Color(rgb(0.0, 0.0, 1.0)))).unwrap();
    let t = rf_io::parse_tokens(&text).unwrap();
    let c = e.import_variables(t.collection.as_deref().unwrap(), &t.modes, &t.variables).unwrap();
    let (src, got) = (f.ed.doc().data().collection(col).unwrap(), e.doc().data().collection(c).unwrap());
    assert_eq!(got.modes.iter().map(|m| &m.name).collect::<Vec<_>>(), src.modes.iter().map(|m| &m.name).collect::<Vec<_>>());
    assert!(got.is_valid());
    for v in &src.variables {
        let g = got.variables.iter().find(|g| g.name == v.name).unwrap_or_else(|| panic!("{}", v.name));
        assert_eq!((g.kind, &g.scopes), (v.kind, &v.scopes));
        assert_eq!(g.aliases.len(), v.aliases.len());
        if v.aliases.is_empty() {
            for (m, val) in &v.values {
                let name = &src.modes.iter().find(|x| x.id == *m).unwrap().name;
                let gm = got.modes.iter().find(|x| &x.name == name).unwrap().id;
                assert_eq!(g.values[&gm], *val, "{} in {name}", v.name);
            }
        }
    }
    let bg = got.variables.iter().find(|v| v.name == "bg").unwrap();
    assert_eq!(bg.aliases.values().copied().collect::<Vec<_>>(), [pr], "the alias lands on the other collection's variable");
    assert_eq!(bg.values[&got.modes[1].id], VarValue::Color(rgb(0.0, 0.0, 1.0)), "resolved through the alias");
}

/// A value written into many nodes that only repaints them (a colour) does not lay their
/// auto-layout frames out again; one that resizes them (a width) does.
#[test]
fn a_bound_colour_lays_nothing_out_again_and_a_bound_width_does() {
    let mut f = fx();
    bind_all(&mut f);
    // Auto layout switched on behind the editor's back: the next layout pass moves the children.
    f.ed.doc.get_mut(f.frame).unwrap().layout = Some(rf_model::AutoLayout::default());
    let moves = |ed: &Editor| ed.undo.last().unwrap().ops.iter().filter(|op| matches!(op, Op::SetGeometry { .. })).count();
    let (bg, size, light) = (f.bg, f.size, f.light);
    one_step(&mut f.ed, |ed| ed.set_variable_value(bg, light, VarValue::Color(rgb(0.2, 0.3, 0.4))).unwrap());
    assert_eq!(node(&f, f.rect).fills, [Paint::Solid(rgb(0.2, 0.3, 0.4))]);
    assert_eq!(moves(&f.ed), 0, "a colour lays nothing out");
    one_step(&mut f.ed, |ed| ed.set_variable_value(size, light, VarValue::Number(30.0)).unwrap());
    assert_eq!(node(&f, f.rect).size.width, 30.0);
    assert!(moves(&f.ed) > 0, "a width lays the frame out again");
}
