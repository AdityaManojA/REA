//! Properties-panel edits with one undo step per gesture (a whole drag on a number or in a
//! colour picker, or one typed value).
//!
//! - Geometry (X, Y, W, H of the selection bounds) uses the editor's own drag: `begin_move` or
//!   `begin_resize`, `update_drag` with the total change, `end_drag` when the gesture ends.
//! - Paint, corner radius and rotation run inside the editor's property-edit session
//!   (`begin_paint_edit` / `end_paint_edit`), which folds the gesture into one step.
//! - Font size, alignment, family, weight and italic of a text node run inside a text-edit
//!   session (one undo step per change unless a typing session is already open).

use kurbo::{Rect, Vec2};
use rf_editor::{Editor, Handle};
use rf_model::{Color, Node, NodeId, NodeProps, Paint, Stroke, TextAlign, TextProps};
use rf_scene::world_transform;

use crate::text;

/// Width of a stroke turned on from the panel, and of a stroke given a colour when none of
/// the selection has one.
pub const DEFAULT_STROKE_WIDTH: f64 = 1.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    X,
    Y,
    W,
    H,
}

/// A property across the selection.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Value<T> {
    /// No selected node has the property.
    None,
    Same(T),
    Mixed,
}

/// `Same` when every item is equal, `Mixed` when two differ, `None` when there are none.
pub fn common<T: PartialEq>(items: impl IntoIterator<Item = T>) -> Value<T> {
    let mut out = Value::None;
    for v in items {
        match &out {
            Value::None => out = Value::Same(v),
            Value::Same(s) if *s == v => {}
            _ => return Value::Mixed,
        }
    }
    out
}

/// What the properties panel shows for the current selection.
#[derive(Debug, Clone, PartialEq)]
pub struct Summary {
    pub count: usize,
    /// World units; X/Y/W/H edit these.
    pub bounds: Rect,
    /// Degrees, from each node's world transform.
    pub rotation: Value<f64>,
    /// First fill's colour, `None` inside `Same` = no fill.
    pub fill: Value<Option<Color>>,
    pub stroke_on: Value<bool>,
    /// Over the stroked nodes only.
    pub stroke_color: Value<Color>,
    pub stroke_width: Value<f64>,
    /// Over rounded rectangles only; all four corners equal, else `Mixed`.
    pub radius: Value<f64>,
    /// The node and its text when exactly one text node is selected.
    pub text: Option<(NodeId, TextProps)>,
}

fn selected_nodes(ed: &Editor) -> Vec<&Node> {
    let doc = ed.doc();
    ed.selection().iter().filter(|id| **id != doc.root()).filter_map(|id| doc.get(*id)).collect()
}

fn solid(p: &Paint) -> Color {
    match p {
        Paint::Solid(c) => *c,
    }
}

/// `None` when nothing is selected.
pub fn summarize(ed: &Editor) -> Option<Summary> {
    let nodes = selected_nodes(ed);
    let bounds = ed.selection_bounds()?;
    let doc = ed.doc();
    let rotation = common(nodes.iter().filter_map(|n| world_transform(doc, n.id)).map(|t| {
        let c = t.as_coeffs();
        // Rounded so float noise does not read as "Mixed".
        (c[1].atan2(c[0]).to_degrees() * 100.0).round() / 100.0
    }));
    let stroked = || nodes.iter().filter_map(|n| n.strokes.first());
    let radius = common(nodes.iter().filter_map(|n| match n.props {
        NodeProps::RoundedRect { radii } => Some(radii),
        _ => None,
    }));
    let radius = match radius {
        Value::Same(r) if r.iter().all(|v| *v == r[0]) => Value::Same(r[0]),
        Value::Same(_) | Value::Mixed => Value::Mixed,
        Value::None => Value::None,
    };
    Some(Summary {
        count: nodes.len(),
        bounds,
        rotation,
        fill: common(nodes.iter().map(|n| n.fills.first().map(solid))),
        stroke_on: common(nodes.iter().map(|n| !n.strokes.is_empty())),
        stroke_color: common(stroked().map(|s| solid(&s.paint))),
        stroke_width: common(stroked().map(|s| s.width)),
        radius,
        text: match nodes[..] {
            [n] => text::text_props(ed, n.id).map(|(p, _)| (n.id, p)),
            _ => None,
        },
    })
}

/// A paint change for every selected node.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PaintEdit {
    Fill(Color),
    /// On with the given colour, or off (no fills).
    FillOn(Option<Color>),
    /// On with the current colour/width (or black, `DEFAULT_STROKE_WIDTH`), or off.
    StrokeOn(bool),
    /// Each node keeps its own width (unstroked nodes get `DEFAULT_STROKE_WIDTH`).
    StrokeColor(Color),
    /// Each node keeps its own colour (unstroked nodes get black).
    StrokeWidth(f64),
    /// Rounded rectangles in the selection.
    Radius(f64),
    /// Degrees, absolute, each node about its own centre.
    Rotation(f64),
}

/// A text-style change for the single selected text node.
#[derive(Debug, Clone, PartialEq)]
pub enum TextEdit {
    FontSize(f64),
    Align(TextAlign),
    /// A family name (empty: the default family). A listed family also moves the weight to
    /// the nearest one it has and turns italic off when it has none.
    Family(String),
    /// `MIN_FONT_WEIGHT..=MAX_FONT_WEIGHT` (clamped).
    Weight(u16),
    Italic(bool),
}

/// In-progress property gesture, if any.
#[derive(Default)]
pub struct Props {
    geometry: Option<(Field, Rect)>,
    /// Selection when a property-edit session (paint, radius, rotation) began.
    paint: Option<Vec<NodeId>>,
    /// A font-size drag holds a text-edit session open.
    text: bool,
}

impl Props {
    /// Sets `field` of the selection bounds to `value`. `dragging`: more values of this
    /// gesture follow; the step is committed by the first call with `dragging == false` or
    /// by `end`. Ignored while a canvas drag is in progress.
    pub fn set_geometry(&mut self, ed: &mut Editor, field: Field, value: f64, dragging: bool) {
        if !value.is_finite() {
            return;
        }
        self.end_paint(ed);
        self.end_text(ed);
        if self.geometry.is_some_and(|(f, _)| f != field) {
            self.end(ed);
        }
        let (_, start) = match self.geometry {
            Some(g) => g,
            None => {
                if ed.is_dragging() {
                    return;
                }
                let Some(start) = ed.selection_bounds() else { return };
                match field {
                    Field::X | Field::Y => ed.begin_move(),
                    Field::W => ed.begin_resize(Handle::Right),
                    Field::H => ed.begin_resize(Handle::Bottom),
                }
                if !ed.is_dragging() {
                    return;
                }
                *self.geometry.insert((field, start))
            }
        };
        let delta = match field {
            Field::X => Vec2::new(value - start.x0, 0.0),
            Field::Y => Vec2::new(0.0, value - start.y0),
            Field::W => Vec2::new(value - start.width(), 0.0),
            Field::H => Vec2::new(0.0, value - start.height()),
        };
        ed.update_drag(delta);
        if field == Field::W {
            text::fit_heights(ed);
        }
        if !dragging {
            self.end(ed);
        }
    }

    /// Applies `edit` to the selection. `dragging` as in `set_geometry`.
    pub fn set_paint(&mut self, ed: &mut Editor, edit: PaintEdit, dragging: bool) {
        if matches!(edit, PaintEdit::StrokeWidth(v) | PaintEdit::Radius(v) | PaintEdit::Rotation(v) if !v.is_finite())
            || matches!(edit, PaintEdit::StrokeWidth(w) if w < 0.0)
        {
            return;
        }
        self.end_geometry(ed);
        self.end_text(ed);
        if ed.is_dragging() {
            return;
        }
        // A selection change ends the gesture (its step is kept).
        if self.paint.as_deref().is_some_and(|sel| sel != ed.selection()) {
            self.end_paint(ed);
        }
        if self.paint.is_none() {
            ed.begin_paint_edit();
            self.paint = Some(ed.selection().to_vec());
        }
        apply_paint(ed, edit);
        if !dragging {
            self.end_paint(ed);
        }
    }

    /// Changes the font size or alignment of text node `id`: inside its open text-edit
    /// session if there is one, else as one undo step per gesture.
    pub fn set_text_style(&mut self, ed: &mut Editor, id: NodeId, edit: TextEdit, dragging: bool) {
        if matches!(edit, TextEdit::FontSize(v) if !v.is_finite()) {
            return;
        }
        self.end_geometry(ed);
        self.end_paint(ed);
        let Some((mut props, _)) = text::text_props(ed, id) else { return };
        match edit {
            TextEdit::FontSize(v) => props.font_size = v.clamp(rf_model::MIN_FONT_SIZE, rf_model::MAX_FONT_SIZE),
            TextEdit::Align(a) => props.align = a,
            TextEdit::Family(f) => {
                props.family = f;
                fit_style_to_family(&mut props);
            }
            TextEdit::Weight(w) => props.weight = w.clamp(rf_model::MIN_FONT_WEIGHT, rf_model::MAX_FONT_WEIGHT),
            TextEdit::Italic(i) => props.italic = i,
        }
        if dragging && ed.text_editing().is_none() && ed.begin_text_edit(id) {
            self.text = true;
        }
        text::apply(ed, id, props);
        if !dragging {
            self.end_text(ed);
        }
    }

    /// Ends any gesture in progress, committing it.
    pub fn end(&mut self, ed: &mut Editor) {
        self.end_geometry(ed);
        self.end_paint(ed);
        self.end_text(ed);
    }

    fn end_text(&mut self, ed: &mut Editor) {
        if std::mem::take(&mut self.text) {
            ed.commit_text_edit();
        }
    }

    fn end_geometry(&mut self, ed: &mut Editor) {
        if self.geometry.take().is_some() {
            ed.end_drag();
        }
    }

    fn end_paint(&mut self, ed: &mut Editor) {
        if self.paint.take().is_some() {
            ed.end_paint_edit();
        }
    }

    /// Call once per frame: forgets a geometry gesture the editor no longer has (Esc or a
    /// focus loss cancelled the drag).
    pub fn sync(&mut self, ed: &Editor) {
        if self.geometry.is_some() && !ed.is_dragging() {
            self.geometry = None;
        }
        if self.text && ed.text_editing().is_none() {
            self.text = false;
        }
    }

    pub fn is_active(&self) -> bool {
        self.geometry.is_some() || self.paint.is_some() || self.text
    }
}

/// The listed family for `name` (empty: the default family).
pub fn family_info(name: &str) -> Option<&'static rf_render::FontFamilyInfo> {
    let name = if name.is_empty() { rf_render::DEFAULT_FAMILY } else { name };
    rf_render::font_families().iter().find(|f| f.name == name)
}

/// After a family change: the nearest weight the family has, and no italic if it has none.
/// An unlisted family keeps both (it renders in the default family).
fn fit_style_to_family(props: &mut TextProps) {
    let Some(info) = family_info(&props.family) else { return };
    if !info.weights.contains(&props.weight) {
        if let Some(w) = info.weights.iter().min_by_key(|w| w.abs_diff(props.weight)) {
            props.weight = *w;
        }
    }
    if !info.has_italic {
        props.italic = false;
    }
}

fn apply_paint(ed: &mut Editor, edit: PaintEdit) {
    let first = selected_nodes(ed).into_iter().find_map(|n| n.strokes.first().cloned());
    let black = Paint::Solid(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 });
    let base = first.unwrap_or(Stroke { paint: black, width: DEFAULT_STROKE_WIDTH });
    match edit {
        PaintEdit::Fill(c) => ed.set_fill(c),
        PaintEdit::FillOn(Some(c)) => ed.set_fill(c),
        PaintEdit::FillOn(None) => ed.set_fills(Vec::new()),
        PaintEdit::StrokeOn(true) => ed.edit_stroke(|s| Some(s.cloned().unwrap_or_else(|| base.clone()))),
        PaintEdit::StrokeOn(false) => ed.set_stroke(None),
        PaintEdit::StrokeColor(c) => ed.edit_stroke(|s| {
            Some(Stroke { paint: Paint::Solid(c), width: s.map_or(DEFAULT_STROKE_WIDTH, |s| s.width) })
        }),
        PaintEdit::StrokeWidth(width) => ed.edit_stroke(|s| {
            Some(Stroke { width, paint: s.map_or_else(|| base.paint.clone(), |s| s.paint.clone()) })
        }),
        PaintEdit::Radius(r) => ed.set_corner_radius(r),
        PaintEdit::Rotation(d) => ed.set_rotation(d),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::{Affine, Point, Size};
    use rf_model::{Document, NewNode, NodeKind};

    fn rgb(r: f32, g: f32, b: f32) -> Color {
        Color { r, g, b, a: 1.0 }
    }

    /// Two rectangles: a at (10,10) 20x20 grey fill, b at (100,10) 40x20 red fill + 2 px stroke.
    fn setup() -> (Editor, NodeId, NodeId) {
        let mut doc = Document::new(1);
        let root = doc.root();
        let mut a = NewNode::new(NodeKind::RoundedRectangle, "a", Size::new(20.0, 20.0));
        a.transform = Affine::translate((10.0, 10.0));
        a.fills = vec![Paint::Solid(rgb(0.5, 0.5, 0.5))];
        let a = doc.insert(root, 0, a).unwrap();
        let mut b = NewNode::new(NodeKind::RoundedRectangle, "b", Size::new(40.0, 20.0));
        b.transform = Affine::translate((100.0, 10.0));
        b.fills = vec![Paint::Solid(rgb(1.0, 0.0, 0.0))];
        b.strokes = vec![Stroke { paint: Paint::Solid(rgb(0.0, 0.0, 1.0)), width: 2.0 }];
        let b = doc.insert(root, 1, b).unwrap();
        let mut ed = Editor::new(doc);
        ed.click(Point::new(15.0, 15.0), 0.0, false);
        assert_eq!(ed.selection(), [a]);
        (ed, a, b)
    }

    fn undo_depth(ed: &mut Editor) -> usize {
        let mut n = 0;
        while ed.undo() {
            n += 1;
        }
        for _ in 0..n {
            ed.redo();
        }
        n
    }

    #[test]
    fn common_detects_mixed_values() {
        assert_eq!(common(Vec::<i32>::new()), Value::None);
        assert_eq!(common([3, 3, 3]), Value::Same(3));
        assert_eq!(common([3, 4, 3]), Value::Mixed);
    }

    #[test]
    fn summary_shows_mixed_values_across_a_multi_selection() {
        let (mut ed, _, _) = setup();
        let s = summarize(&ed).unwrap();
        assert_eq!(s.fill, Value::Same(Some(rgb(0.5, 0.5, 0.5))));
        assert_eq!(s.stroke_on, Value::Same(false));
        assert_eq!(s.stroke_width, Value::None);
        assert_eq!(s.radius, Value::Same(0.0));
        assert_eq!(s.rotation, Value::Same(0.0));
        ed.click(Point::new(110.0, 15.0), 0.0, true);
        let s = summarize(&ed).unwrap();
        assert_eq!(s.count, 2);
        assert_eq!(s.bounds, Rect::new(10.0, 10.0, 140.0, 30.0));
        assert_eq!(s.fill, Value::Mixed);
        assert_eq!(s.stroke_on, Value::Mixed);
        // Stroke colour/width come from the stroked node only.
        assert_eq!(s.stroke_width, Value::Same(2.0));
        assert_eq!(s.radius, Value::Same(0.0));
        ed.clear_selection();
        assert!(summarize(&ed).is_none());
    }

    #[test]
    fn typed_geometry_is_one_step_each() {
        let (mut ed, a, _) = setup();
        let mut p = Props::default();
        p.set_geometry(&mut ed, Field::X, 50.0, false);
        assert_eq!(ed.selection_bounds(), Some(Rect::new(50.0, 10.0, 70.0, 30.0)));
        p.set_geometry(&mut ed, Field::Y, 0.0, false);
        p.set_geometry(&mut ed, Field::W, 60.0, false);
        p.set_geometry(&mut ed, Field::H, 5.0, false);
        assert_eq!(ed.selection_bounds(), Some(Rect::new(50.0, 0.0, 110.0, 5.0)));
        // A single rectangle is resized by its size, not scaled.
        assert_eq!(ed.doc().get(a).unwrap().size, Size::new(60.0, 5.0));
        assert!(!p.is_active() && !ed.is_dragging());
        assert_eq!(undo_depth(&mut ed), 4);
        ed.undo();
        assert_eq!(ed.selection_bounds(), Some(Rect::new(50.0, 0.0, 110.0, 20.0)));
    }

    #[test]
    fn dragged_geometry_is_one_step_per_gesture() {
        let (mut ed, _, _) = setup();
        let mut p = Props::default();
        for x in [11.0, 15.0, 30.0, 42.0] {
            p.set_geometry(&mut ed, Field::X, x, true);
        }
        assert!(ed.is_dragging());
        assert_eq!(ed.selection_bounds().unwrap().x0, 42.0);
        p.end(&mut ed);
        assert!(!ed.is_dragging());
        assert_eq!(undo_depth(&mut ed), 1);
        // Switching field mid-gesture commits the first and starts another.
        p.set_geometry(&mut ed, Field::W, 25.0, true);
        p.set_geometry(&mut ed, Field::W, 30.0, true);
        p.set_geometry(&mut ed, Field::H, 40.0, false);
        assert_eq!(ed.selection_bounds(), Some(Rect::new(42.0, 10.0, 72.0, 50.0)));
        assert_eq!(undo_depth(&mut ed), 3);
        ed.undo();
        ed.undo();
        ed.undo();
        assert_eq!(ed.selection_bounds(), Some(Rect::new(10.0, 10.0, 30.0, 30.0)));
    }

    #[test]
    fn multi_selection_geometry_moves_and_scales_the_union() {
        let (mut ed, _, _) = setup();
        ed.click(Point::new(110.0, 15.0), 0.0, true);
        let mut p = Props::default();
        p.set_geometry(&mut ed, Field::X, 0.0, false);
        assert_eq!(ed.selection_bounds(), Some(Rect::new(0.0, 10.0, 130.0, 30.0)));
        p.set_geometry(&mut ed, Field::W, 260.0, false);
        let b = ed.selection_bounds().unwrap();
        assert!((b.width() - 260.0).abs() < 1e-9 && b.x0.abs() < 1e-9);
        assert_eq!(undo_depth(&mut ed), 2);
    }

    #[test]
    fn cancelled_geometry_gesture_is_forgotten() {
        let (mut ed, _, _) = setup();
        let mut p = Props::default();
        p.set_geometry(&mut ed, Field::X, 99.0, true);
        ed.cancel_drag(); // what Esc / focus loss does
        p.sync(&ed);
        assert!(!p.is_active());
        assert_eq!(ed.selection_bounds().unwrap().x0, 10.0);
        assert_eq!(undo_depth(&mut ed), 0);
    }

    #[test]
    fn colour_drag_is_one_step_and_undo_restores_the_original() {
        let (mut ed, a, _) = setup();
        let mut p = Props::default();
        for v in [0.1, 0.2, 0.3, 0.4] {
            p.set_paint(&mut ed, PaintEdit::Fill(rgb(v, 0.0, 0.0)), true);
        }
        p.set_paint(&mut ed, PaintEdit::Fill(rgb(0.9, 0.0, 0.0)), false);
        assert_eq!(ed.doc().get(a).unwrap().fills, vec![Paint::Solid(rgb(0.9, 0.0, 0.0))]);
        assert!(!p.is_active());
        assert_eq!(undo_depth(&mut ed), 1);
        ed.undo();
        assert_eq!(ed.doc().get(a).unwrap().fills, vec![Paint::Solid(rgb(0.5, 0.5, 0.5))]);
        assert!(!ed.is_dirty());
    }

    #[test]
    fn a_gesture_back_to_the_start_leaves_no_step_and_never_undoes_older_work() {
        let (mut ed, _, _) = setup();
        let mut p = Props::default();
        p.set_geometry(&mut ed, Field::X, 20.0, false); // an older step
        p.set_paint(&mut ed, PaintEdit::Fill(rgb(1.0, 1.0, 0.0)), true);
        p.set_paint(&mut ed, PaintEdit::Fill(rgb(0.5, 0.5, 0.5)), true);
        p.set_paint(&mut ed, PaintEdit::Fill(rgb(0.5, 0.5, 0.5)), false);
        assert_eq!(undo_depth(&mut ed), 1);
        assert_eq!(ed.selection_bounds().unwrap().x0, 20.0);
    }

    #[test]
    fn another_edit_mid_gesture_ends_it_and_keeps_both_steps() {
        let (mut ed, a, _) = setup();
        let mut p = Props::default();
        p.set_paint(&mut ed, PaintEdit::Fill(rgb(1.0, 0.0, 0.0)), true);
        ed.nudge(Vec2::new(1.0, 0.0)); // e.g. an arrow key
        p.set_paint(&mut ed, PaintEdit::Fill(rgb(0.0, 0.0, 1.0)), false);
        assert_eq!(ed.doc().get(a).unwrap().fills, vec![Paint::Solid(rgb(0.0, 0.0, 1.0))]);
        assert_eq!(undo_depth(&mut ed), 3);
    }

    #[test]
    fn stroke_toggle_colour_and_width() {
        let (mut ed, a, _) = setup();
        let mut p = Props::default();
        p.set_paint(&mut ed, PaintEdit::StrokeOn(true), false);
        let black = Paint::Solid(rgb(0.0, 0.0, 0.0));
        assert_eq!(ed.doc().get(a).unwrap().strokes, vec![Stroke { paint: black.clone(), width: 1.0 }]);
        for w in [1.5, 2.5, 4.0] {
            p.set_paint(&mut ed, PaintEdit::StrokeWidth(w), true);
        }
        p.end(&mut ed);
        p.set_paint(&mut ed, PaintEdit::StrokeColor(rgb(1.0, 0.0, 0.0)), false);
        let red = Paint::Solid(rgb(1.0, 0.0, 0.0));
        assert_eq!(ed.doc().get(a).unwrap().strokes, vec![Stroke { paint: red, width: 4.0 }]);
        p.set_paint(&mut ed, PaintEdit::StrokeWidth(f64::NAN), false);
        p.set_paint(&mut ed, PaintEdit::StrokeOn(false), false);
        assert!(ed.doc().get(a).unwrap().strokes.is_empty());
        assert_eq!(undo_depth(&mut ed), 4);
        ed.undo();
        ed.undo();
        assert_eq!(ed.doc().get(a).unwrap().strokes, vec![Stroke { paint: black, width: 4.0 }]);
    }

    #[test]
    fn stroke_width_on_a_mixed_selection_uses_the_stroked_nodes_colour() {
        let (mut ed, a, b) = setup();
        ed.click(Point::new(110.0, 15.0), 0.0, true);
        let mut p = Props::default();
        p.set_paint(&mut ed, PaintEdit::StrokeWidth(3.0), false);
        let blue = Stroke { paint: Paint::Solid(rgb(0.0, 0.0, 1.0)), width: 3.0 };
        assert_eq!(ed.doc().get(a).unwrap().strokes, vec![blue.clone()]);
        assert_eq!(ed.doc().get(b).unwrap().strokes, vec![blue]);
        assert_eq!(summarize(&ed).unwrap().stroke_on, Value::Same(true));
    }

    #[test]
    fn fill_turns_off_and_on() {
        let (mut ed, a, _) = setup();
        let mut p = Props::default();
        p.set_paint(&mut ed, PaintEdit::FillOn(None), false);
        assert!(ed.doc().get(a).unwrap().fills.is_empty());
        assert_eq!(summarize(&ed).unwrap().fill, Value::Same(None));
        p.set_paint(&mut ed, PaintEdit::FillOn(Some(rgb(0.2, 0.2, 0.2))), false);
        assert_eq!(ed.doc().get(a).unwrap().fills, vec![Paint::Solid(rgb(0.2, 0.2, 0.2))]);
        assert_eq!(undo_depth(&mut ed), 2);
    }

    #[test]
    fn multi_selection_stroke_edits_change_only_the_edited_property() {
        let (mut ed, a, b) = setup();
        // a: green 5 px; b: blue 2 px.
        ed.set_stroke(Some(Stroke { paint: Paint::Solid(rgb(0.0, 1.0, 0.0)), width: 5.0 }));
        ed.select_ids(&[a, b], false);
        let mut p = Props::default();
        p.set_paint(&mut ed, PaintEdit::StrokeColor(rgb(1.0, 0.0, 0.0)), false);
        let red = |w| vec![Stroke { paint: Paint::Solid(rgb(1.0, 0.0, 0.0)), width: w }];
        assert_eq!(ed.doc().get(a).unwrap().strokes, red(5.0));
        assert_eq!(ed.doc().get(b).unwrap().strokes, red(2.0));
        ed.undo();
        p.set_paint(&mut ed, PaintEdit::StrokeWidth(7.0), false);
        assert_eq!(ed.doc().get(a).unwrap().strokes, vec![Stroke { paint: Paint::Solid(rgb(0.0, 1.0, 0.0)), width: 7.0 }]);
        assert_eq!(ed.doc().get(b).unwrap().strokes, vec![Stroke { paint: Paint::Solid(rgb(0.0, 0.0, 1.0)), width: 7.0 }]);
    }

    #[test]
    fn radius_and_rotation_drags_are_one_step_each() {
        let (mut ed, a, _) = setup();
        let mut p = Props::default();
        for r in [1.0, 2.0, 4.0, 30.0] {
            p.set_paint(&mut ed, PaintEdit::Radius(r), true);
        }
        p.end(&mut ed);
        assert_eq!(summarize(&ed).unwrap().radius, Value::Same(10.0), "clamped to half of 20");
        for d in [5.0, 20.0, 45.0] {
            p.set_paint(&mut ed, PaintEdit::Rotation(d), true);
        }
        p.set_paint(&mut ed, PaintEdit::Rotation(f64::NAN), true);
        p.end(&mut ed);
        assert_eq!(summarize(&ed).unwrap().rotation, Value::Same(45.0));
        assert_eq!(undo_depth(&mut ed), 2);
        ed.undo();
        assert_eq!(summarize(&ed).unwrap().rotation, Value::Same(0.0));
        // Rounded corners (radius 10) give the outline's bounds a little float noise.
        let b = ed.selection_bounds().unwrap();
        assert!((b.x0 - 10.0).abs() < 1e-9 && (b.y1 - 30.0).abs() < 1e-9, "{b:?}");
        assert_eq!(ed.doc().get(a).unwrap().transform, Affine::translate((10.0, 10.0)));
    }

    #[test]
    fn font_size_drag_is_one_step_and_folds_into_an_open_session() {
        let (mut ed, _, _) = setup();
        let t = text::create(&mut ed, kurbo::Point::new(300.0, 300.0), None).unwrap();
        ed.commit_text_edit();
        let base = undo_depth(&mut ed);
        let mut p = Props::default();
        for s in [30.0, 40.0, 50.0] {
            p.set_text_style(&mut ed, t, TextEdit::FontSize(s), true);
        }
        assert!(p.is_active() && ed.text_editing() == Some(t));
        p.end(&mut ed);
        assert_eq!(ed.text_editing(), None);
        assert_eq!(summarize(&ed).unwrap().text.unwrap().1.font_size, 50.0);
        assert_eq!(undo_depth(&mut ed), base + 1);
        // Typed alignment while a typing session is open joins that session.
        ed.begin_text_edit(t);
        p.set_text_style(&mut ed, t, TextEdit::Align(TextAlign::Right), false);
        assert_eq!(ed.text_editing(), Some(t), "the typing session stays open");
        ed.commit_text_edit();
        assert_eq!(undo_depth(&mut ed), base + 2);
        assert_eq!(summarize(&ed).unwrap().text.unwrap().1.align, TextAlign::Right);
    }

    #[test]
    fn family_weight_and_italic_are_one_step_each_and_refit_the_box() {
        let (mut ed, _, _) = setup();
        let t = text::create(&mut ed, kurbo::Point::new(300.0, 300.0), None).unwrap();
        ed.commit_text_edit();
        let base = undo_depth(&mut ed);
        let mut p = Props::default();
        let state = |ed: &Editor| {
            let (tp, size) = text::text_props(ed, t).unwrap();
            assert!(text::is_auto_width(&tp, size), "auto width kept: {tp:?} {size:?}");
            (tp.family, tp.weight, tp.italic, size)
        };
        let s0 = state(&ed);
        assert_eq!((s0.0.as_str(), s0.1, s0.2), ("", 400, false));
        p.set_text_style(&mut ed, t, TextEdit::Weight(900), false);
        let s1 = state(&ed);
        assert_eq!(s1.1, 900);
        assert!(s1.3.width > s0.3.width, "bolder is wider: {:?} -> {:?}", s0.3, s1.3);
        p.set_text_style(&mut ed, t, TextEdit::Italic(true), false);
        assert!(state(&ed).2);
        p.set_text_style(&mut ed, t, TextEdit::Family("Playfair Display".into()), false);
        let s3 = state(&ed);
        assert_eq!((s3.0.as_str(), s3.1, s3.2), ("Playfair Display", 900, true));
        assert_ne!(s3.3, s1.3, "re-measured");
        assert!(!p.is_active() && ed.text_editing().is_none());
        assert_eq!(undo_depth(&mut ed), base + 3);
        // A family with one upright weight snaps weight and drops italic, still one step.
        p.set_text_style(&mut ed, t, TextEdit::Family("Bebas Neue".into()), false);
        let s4 = state(&ed);
        assert_eq!((s4.0.as_str(), s4.1, s4.2), ("Bebas Neue", 400, false));
        assert_eq!(undo_depth(&mut ed), base + 4);
        // Same value again: no step. Out-of-range weight is clamped.
        p.set_text_style(&mut ed, t, TextEdit::Family("Bebas Neue".into()), false);
        assert_eq!(undo_depth(&mut ed), base + 4);
        p.set_text_style(&mut ed, t, TextEdit::Weight(5), false);
        assert_eq!(state(&ed).1, 100);
        ed.undo();
        ed.undo();
        assert_eq!(state(&ed), s3);
        ed.undo();
        ed.undo();
        ed.undo();
        assert_eq!(state(&ed), s0);
    }
}
