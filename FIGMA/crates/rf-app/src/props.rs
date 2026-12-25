//! Properties-panel edits with one undo step per gesture (a whole drag on a number or in a
//! colour picker, or one typed value).
//!
//! - Geometry (X, Y, W, H of the selection bounds) uses the editor's own drag: `begin_move` or
//!   `begin_resize`, `update_drag` with the total change, `end_drag` when the gesture ends.
//! - Paint, corner radius and rotation run inside the editor's property-edit session
//!   (`begin_paint_edit` / `end_paint_edit`), which folds the gesture into one step.
//! - Text styles (font size, alignment, family, weight, italic, line height, spacing, case,
//!   decoration, vertical alignment, auto-resize mode) run inside a text-edit session (one
//!   undo step per change unless a typing session is already open).
//! - Corner radii, polygon/star counts, star ratio and ellipse arcs run in the property-edit
//!   session too.

use kurbo::{Rect, Vec2};
use rf_editor::{Editor, Handle};
use rf_model::{
    Color, LineHeight, Node, NodeId, NodeProps, StyleEdit, TextAlign, TextAutoResize, TextCase, TextProps,
    TextVerticalAlign, MAX_LINE_HEIGHT_PERCENT, MAX_LINE_HEIGHT_PX, MAX_SPACING,
};
use rf_scene::world_transform;

use crate::appearance::{self, Appearance, AppearanceEdit};
use crate::text;

/// Width of a stroke added from the panel.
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

impl<T> Value<T> {
    /// `f` applied to a `Same` value.
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> Value<U> {
        match self {
            Value::None => Value::None,
            Value::Same(v) => Value::Same(f(v)),
            Value::Mixed => Value::Mixed,
        }
    }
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
    /// Fills, strokes, layer opacity and blend mode.
    pub appearance: Appearance,
    /// Shadows and blurs.
    pub effects: crate::effects::Effects,
    /// Over rounded rectangles only; all four corners equal, else `Mixed`.
    pub radius: Value<f64>,
    /// Corner radii (tl, tr, br, bl) over rounded rectangles only.
    pub radii: Value<[f64; 4]>,
    /// Polygon sides and star points, over polygons and stars only.
    pub point_count: Value<u32>,
    /// Inner-radius ratio over stars only.
    pub star_ratio: Value<f64>,
    /// Arc start and sweep (degrees) and inner-radius ratio, over ellipses only.
    pub arc_start: Value<f64>,
    pub arc_sweep: Value<f64>,
    pub arc_ratio: Value<f64>,
    /// The node and what its text section shows when exactly one text node is selected.
    pub text: Option<(NodeId, text::TextView)>,
}

fn selected_nodes(ed: &Editor) -> Vec<&Node> {
    let doc = ed.doc();
    ed.selection().iter().filter(|id| !rf_scene::is_page_or_root(doc, **id)).filter_map(|id| doc.get(*id)).collect()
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
    let radius = common(nodes.iter().filter_map(|n| match n.props {
        NodeProps::RoundedRect { radii } => Some(radii),
        // A frame is square until a radius is set.
        NodeProps::None if n.kind == rf_model::NodeKind::Frame => Some([0.0; 4]),
        _ => None,
    }));
    let radii = radius;
    let radius = match radius {
        Value::Same(r) if r.iter().all(|v| *v == r[0]) => Value::Same(r[0]),
        Value::Same(_) | Value::Mixed => Value::Mixed,
        Value::None => Value::None,
    };
    Some(Summary {
        count: nodes.len(),
        bounds,
        rotation,
        appearance: appearance::summarize(ed)?,
        effects: crate::effects::summarize(ed)?,
        radius,
        radii,
        point_count: common(nodes.iter().filter_map(|n| match n.props {
            NodeProps::RegularPolygon { sides } => Some(sides),
            NodeProps::Star { points, .. } => Some(points),
            _ => None,
        })),
        star_ratio: common(nodes.iter().filter_map(|n| match n.props {
            NodeProps::Star { inner_ratio, .. } => Some(inner_ratio),
            _ => None,
        })),
        arc_start: common(nodes.iter().filter_map(|n| rf_model::ellipse_arc(&n.props)).map(|a| a.0)),
        arc_sweep: common(nodes.iter().filter_map(|n| rf_model::ellipse_arc(&n.props)).map(|a| a.1)),
        arc_ratio: common(nodes.iter().filter_map(|n| rf_model::ellipse_arc(&n.props)).map(|a| a.2)),
        text: match nodes[..] {
            [n] => text::text_view(ed, n.id).map(|v| (n.id, v)),
            _ => None,
        },
    })
}

/// A paint change for every selected node.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PaintEdit {
    /// One solid fill of this colour (replacing all fills): the swatch row.
    Fill(Color),
    /// Fill and stroke lists, layer opacity and blend mode.
    Appearance(AppearanceEdit),
    /// Shadows and blurs.
    Effects(crate::effects::EffectEdit),
    /// Rounded rectangles in the selection.
    Radius(f64),
    /// Each corner (tl, tr, br, bl) of the rounded rectangles in the selection.
    Radii([f64; 4]),
    /// Sides of the polygons and points of the stars in the selection.
    PointCount(u32),
    /// Inner-radius ratio of the stars in the selection.
    StarRatio(f64),
    /// Arc start, sweep (degrees) or inner-radius ratio of the ellipses in the selection;
    /// `None` keeps that value.
    EllipseArc(Option<f64>, Option<f64>, Option<f64>),
    /// Degrees, absolute, each node about its own centre.
    Rotation(f64),
    /// A page's background colour (shown with nothing selected).
    PageBackground(NodeId, Color),
    /// The colour adjustments of fill `.0` (an image paint) of the selection.
    ImageAdjust(usize, rf_model::ImageAdjust),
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
    /// A value outside the valid range is clamped (1..=1000 px or %).
    LineHeight(LineHeight),
    /// World units, clamped to ±`MAX_SPACING`.
    LetterSpacing(f32),
    /// World units, clamped to 0..=`MAX_SPACING`.
    ParagraphSpacing(f32),
    Case(TextCase),
    Underline(bool),
    Strikethrough(bool),
    VerticalAlign(TextVerticalAlign),
    /// Re-fits the box: auto width measures the text unwrapped, auto height keeps the width,
    /// fixed keeps the box.
    AutoResize(TextAutoResize),
    /// The characters' own colour (`None`: back to the node's fills).
    Fill(Option<Color>),
}

impl TextEdit {
    /// The character-style change this is (clamped), or `None` for a paragraph setting.
    fn char_style(&self) -> Option<StyleEdit> {
        Some(match self.clone() {
            TextEdit::FontSize(v) => StyleEdit::FontSize(v.clamp(rf_model::MIN_FONT_SIZE, rf_model::MAX_FONT_SIZE)),
            TextEdit::Family(f) => StyleEdit::Family(f),
            TextEdit::Weight(w) => StyleEdit::Weight(w.clamp(rf_model::MIN_FONT_WEIGHT, rf_model::MAX_FONT_WEIGHT)),
            TextEdit::Italic(i) => StyleEdit::Italic(i),
            TextEdit::LetterSpacing(v) => StyleEdit::LetterSpacing(v.clamp(-MAX_SPACING, MAX_SPACING)),
            TextEdit::Underline(u) => StyleEdit::Underline(u),
            TextEdit::Strikethrough(st) => StyleEdit::Strikethrough(st),
            TextEdit::Fill(c) => StyleEdit::Fill(c),
            _ => return None,
        })
    }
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
        if matches!(edit, PaintEdit::Radius(v) | PaintEdit::Rotation(v) if !v.is_finite())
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

    /// Runs `f`, an edit made with property-edit commands (auto layout), as part of a
    /// property gesture: one undo step per gesture, `dragging` as in `set_geometry`.
    pub fn session(&mut self, ed: &mut Editor, dragging: bool, f: impl FnOnce(&mut Editor)) {
        self.end_geometry(ed);
        self.end_text(ed);
        if ed.is_dragging() {
            return;
        }
        if self.paint.as_deref().is_some_and(|sel| sel != ed.selection()) {
            self.end_paint(ed);
        }
        if self.paint.is_none() {
            ed.begin_paint_edit();
            self.paint = Some(ed.selection().to_vec());
        }
        f(ed);
        if !dragging {
            self.end_paint(ed);
        }
    }

    /// Changes a text style of text node `id`: inside its open text-edit session if there is
    /// one, else as one undo step per gesture. Character styles apply to the selection when
    /// `id` is edited on the canvas (at a caret: to what is typed next), else to the whole
    /// text (dropping that property's style runs).
    pub fn set_text_style(&mut self, ed: &mut Editor, id: NodeId, edit: TextEdit, dragging: bool) {
        let bad = match edit {
            TextEdit::FontSize(v) => !v.is_finite(),
            TextEdit::LetterSpacing(v) | TextEdit::ParagraphSpacing(v) => !v.is_finite(),
            TextEdit::LineHeight(LineHeight::Px(v) | LineHeight::Percent(v)) => !v.is_finite(),
            _ => false,
        };
        if bad {
            return;
        }
        self.end_geometry(ed);
        self.end_paint(ed);
        let Some((mut props, _)) = text::text_props(ed, id) else { return };
        if let Some(style) = edit.char_style() {
            if ed.canvas_text_node() == Some(id) {
                ed.text_style(&style, &text::fit);
                return;
            }
            match style {
                StyleEdit::Fill(Some(_)) => _ = props.apply_style(0..props.content.len(), &style),
                _ => _ = props.apply_style_to_all(&style),
            }
            if matches!(style, StyleEdit::Family(_)) {
                fit_style_to_family(&mut props);
            }
        }
        match edit {
            TextEdit::FontSize(_)
            | TextEdit::Family(_)
            | TextEdit::Weight(_)
            | TextEdit::Italic(_)
            | TextEdit::LetterSpacing(_)
            | TextEdit::Underline(_)
            | TextEdit::Strikethrough(_)
            | TextEdit::Fill(_) => {}
            TextEdit::Align(a) => props.align = a,
            TextEdit::LineHeight(lh) => {
                props.line_height = match lh {
                    LineHeight::Auto => LineHeight::Auto,
                    LineHeight::Px(v) => LineHeight::Px(v.clamp(1.0, MAX_LINE_HEIGHT_PX)),
                    LineHeight::Percent(v) => LineHeight::Percent(v.clamp(1.0, MAX_LINE_HEIGHT_PERCENT)),
                }
            }
            TextEdit::ParagraphSpacing(v) => props.paragraph_spacing = v.clamp(0.0, MAX_SPACING),
            TextEdit::Case(c) => props.case = c,
            TextEdit::VerticalAlign(v) => props.vertical_align = v,
            TextEdit::AutoResize(m) => props.auto_resize = m,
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
    match edit {
        PaintEdit::Fill(c) => ed.set_fill(c),
        PaintEdit::Appearance(e) => appearance::apply(ed, e),
        PaintEdit::Effects(e) => crate::effects::apply(ed, e),
        PaintEdit::Radius(r) => ed.set_corner_radius(r),
        PaintEdit::Radii(r) => ed.set_corner_radii(r),
        PaintEdit::PointCount(n) => ed.set_point_count(n),
        PaintEdit::StarRatio(r) => ed.set_star_ratio(r),
        PaintEdit::EllipseArc(start, sweep, ratio) => ed.set_ellipse_arc(start, sweep, ratio),
        PaintEdit::Rotation(d) => ed.set_rotation(d),
        PaintEdit::PageBackground(page, c) => _ = ed.set_page_background(page, c),
        PaintEdit::ImageAdjust(index, adjust) => {
            if adjust.is_valid() {
                ed.edit_fills(|fills| {
                    let mut f = fills.to_vec();
                    if let Some(ip) = f.get(index).and_then(|p| p.image().cloned()) {
                        f[index] = f[index].with_base(rf_model::Paint::Image(rf_model::ImagePaint { adjust, ..ip }));
                    }
                    f
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::{Affine, Point, Size};
    use rf_model::{Document, NewNode, NodeKind, Paint, Stroke};

    fn rgb(r: f32, g: f32, b: f32) -> Color {
        Color { r, g, b, a: 1.0 }
    }

    /// Two rectangles: a at (10,10) 20x20 grey fill, b at (100,10) 40x20 red fill + 2 px stroke.
    fn setup() -> (Editor, NodeId, NodeId) {
        let mut doc = Document::new(1);
        let root = doc.first_page();
        let mut a = NewNode::new(NodeKind::RoundedRectangle, "a", Size::new(20.0, 20.0));
        a.transform = Affine::translate((10.0, 10.0));
        a.fills = vec![Paint::Solid(rgb(0.5, 0.5, 0.5))];
        let a = doc.insert(root, 0, a).unwrap();
        let mut b = NewNode::new(NodeKind::RoundedRectangle, "b", Size::new(40.0, 20.0));
        b.transform = Affine::translate((100.0, 10.0));
        b.fills = vec![Paint::Solid(rgb(1.0, 0.0, 0.0))];
        b.strokes = vec![Stroke { paint: Paint::Solid(rgb(0.0, 0.0, 1.0)), width: 2.0, ..Default::default() }];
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
        let one = |s: &Summary| match &s.appearance.fills {
            appearance::List::Items(v) => v[0].color,
            appearance::List::Mixed => Value::Mixed,
        };
        assert_eq!(one(&s), Value::Same(rgb(0.5, 0.5, 0.5)));
        assert_eq!(s.appearance.strokes, appearance::List::Items(Vec::new()));
        assert_eq!(s.radius, Value::Same(0.0));
        assert_eq!(s.rotation, Value::Same(0.0));
        ed.click(Point::new(110.0, 15.0), 0.0, true);
        let s = summarize(&ed).unwrap();
        assert_eq!(s.count, 2);
        assert_eq!(s.bounds, Rect::new(10.0, 10.0, 140.0, 30.0));
        assert_eq!(one(&s), Value::Mixed);
        assert_eq!(s.appearance.strokes, appearance::List::Mixed);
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
    fn image_adjust_drag_is_one_step_and_ignores_other_fills() {
        let (mut ed, a, _) = setup();
        let img = rf_model::ImagePaint::new(rf_model::ImageId::of(b"x"), rf_model::ImageScaleMode::Fill);
        let fills = vec![Paint::Solid(rgb(1.0, 0.0, 0.0)), Paint::Image(img)];
        ed.edit_fills(|_| fills.clone());
        let mut p = Props::default();
        for v in [0.1, 0.3, 0.5] {
            p.set_paint(&mut ed, PaintEdit::ImageAdjust(1, rf_model::ImageAdjust { exposure: v, ..Default::default() }), true);
        }
        p.set_paint(&mut ed, PaintEdit::ImageAdjust(0, rf_model::ImageAdjust { exposure: 1.0, ..Default::default() }), true);
        p.end(&mut ed);
        let fills = &ed.doc().get(a).unwrap().fills;
        assert_eq!(fills[1].image().unwrap().adjust.exposure, 0.5);
        assert_eq!(fills[0], Paint::Solid(rgb(1.0, 0.0, 0.0)));
        assert_eq!(undo_depth(&mut ed), 2, "set the fills, then one adjust drag");
    }

    #[test]
    fn font_size_drag_is_one_step_and_folds_into_an_open_session() {
        let (mut ed, _, _) = setup();
        let t = text::create_with(&mut ed, kurbo::Point::new(300.0, 300.0), "Text");
        let base = undo_depth(&mut ed);
        let mut p = Props::default();
        for s in [30.0, 40.0, 50.0] {
            p.set_text_style(&mut ed, t, TextEdit::FontSize(s), true);
        }
        assert!(p.is_active() && ed.text_editing() == Some(t));
        p.end(&mut ed);
        assert_eq!(ed.text_editing(), None);
        assert_eq!(summarize(&ed).unwrap().text.unwrap().1.props.font_size, 50.0);
        assert_eq!(undo_depth(&mut ed), base + 1);
        // Typed alignment while a typing session is open joins that session.
        ed.begin_text_edit(t);
        p.set_text_style(&mut ed, t, TextEdit::Align(TextAlign::Right), false);
        assert_eq!(ed.text_editing(), Some(t), "the typing session stays open");
        ed.commit_text_edit();
        assert_eq!(undo_depth(&mut ed), base + 2);
        assert_eq!(summarize(&ed).unwrap().text.unwrap().1.props.align, TextAlign::Right);
    }

    #[test]
    fn character_styles_go_to_the_selection_while_editing_on_the_canvas_else_to_all() {
        use rf_editor::TextSel;
        let (mut ed, _, _) = setup();
        let t = text::create_with(&mut ed, kurbo::Point::new(300.0, 300.0), "Hello world");
        let base = undo_depth(&mut ed);
        let mut p = Props::default();
        ed.begin_canvas_text(t, TextSel { anchor: 0, focus: 5, upstream: false });
        p.set_text_style(&mut ed, t, TextEdit::Weight(700), false);
        p.set_text_style(&mut ed, t, TextEdit::Fill(Some(Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 })), false);
        // A paragraph setting still applies to the node, inside the same session.
        p.set_text_style(&mut ed, t, TextEdit::Align(TextAlign::Center), false);
        assert_eq!(ed.canvas_text_node(), Some(t), "the edit stays open");
        let v = summarize(&ed).unwrap().text.unwrap().1;
        assert!(v.editing && !v.mixed.any());
        assert_eq!((v.props.weight, v.fill.unwrap().r, v.props.align), (700, 1.0, TextAlign::Center));
        ed.commit_text_edit();
        assert_eq!(undo_depth(&mut ed), base + 1, "one step for the whole edit");
        let v = summarize(&ed).unwrap().text.unwrap().1;
        assert!(v.mixed.weight && v.mixed.fill);
        // Not editing: the whole text, and the runs of that property go.
        p.set_text_style(&mut ed, t, TextEdit::Weight(300), false);
        let v = summarize(&ed).unwrap().text.unwrap().1;
        assert!(!v.mixed.weight && v.mixed.fill);
        assert_eq!(v.props.weight, 300);
        p.set_text_style(&mut ed, t, TextEdit::Fill(None), false);
        assert!(text::text_props(&ed, t).unwrap().0.runs.is_empty());
        assert_eq!(undo_depth(&mut ed), base + 3);
    }

    #[test]
    fn family_weight_and_italic_are_one_step_each_and_refit_the_box() {
        let (mut ed, _, _) = setup();
        let t = text::create_with(&mut ed, kurbo::Point::new(300.0, 300.0), "Text");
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
