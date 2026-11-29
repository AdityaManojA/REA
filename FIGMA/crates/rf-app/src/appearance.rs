//! The selection's fills, strokes, layer opacity and blend mode as the properties panel shows
//! them, and the edits the panel makes to them. Edits run through `Props::set_paint` (as
//! `PaintEdit::Appearance`), so a drag on a colour, opacity, offset or width is one undo step.

use rf_editor::Editor;
use rf_model::{BlendMode, Color, GradientStop, Paint, PaintKind, Stroke, MAX_GRADIENT_STOPS, MAX_PAINTS, MIN_GRADIENT_STOPS};
use rf_model::{is_open_path, supports_sides, ArrowHead, StrokeAlign, StrokeCap, StrokeJoin, StrokeSides, MAX_DASHES, MAX_MITER_LIMIT, MIN_MITER_LIMIT};

use crate::props::{common, Value, DEFAULT_STROKE_WIDTH};

/// Colour of a fill added with "+" (the editor's default shape grey).
pub const DEFAULT_FILL: Color = Color { r: 0.5, g: 0.5, b: 0.5, a: 1.0 };
const BLACK: Color = Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListKind {
    Fill,
    Stroke,
}

/// One fill or stroke row, its properties across the selection.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub visible: Value<bool>,
    pub opacity: Value<f32>,
    pub kind: Value<PaintKind>,
    /// Over solid paints only.
    pub color: Value<Color>,
    /// Over gradients only.
    pub stops: Value<Vec<GradientStop>>,
    /// Degrees, over linear and angular gradients only.
    pub angle: Value<f64>,
    /// Strokes only.
    pub width: Value<f64>,
    /// Strokes only.
    pub stroke: Option<StrokeOptions>,
}

/// One stroke row's options across the selection.
#[derive(Debug, Clone, PartialEq)]
pub struct StrokeOptions {
    pub align: Value<StrokeAlign>,
    pub cap: Value<StrokeCap>,
    pub join: Value<StrokeJoin>,
    pub miter_limit: Value<f64>,
    /// Empty = solid.
    pub dashes: Value<Vec<f64>>,
    pub start_arrow: Value<ArrowHead>,
    pub end_arrow: Value<ArrowHead>,
    pub sides: Value<Option<StrokeSides>>,
}

/// A dash pattern that fits in a `Copy` edit: the first `len` entries of `values`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dashes {
    values: [f64; MAX_DASHES],
    len: usize,
}

impl Dashes {
    /// `None` when `d` has more than `MAX_DASHES` entries.
    pub fn new(d: &[f64]) -> Option<Self> {
        let mut values = [0.0; MAX_DASHES];
        values.get_mut(..d.len())?.copy_from_slice(d);
        Some(Dashes { values, len: d.len() })
    }

    pub fn as_slice(&self) -> &[f64] {
        &self.values[..self.len]
    }
}

/// A side of a per-side stroke.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Top,
    Right,
    Bottom,
    Left,
}

/// A fill or stroke list across the selection.
#[derive(Debug, Clone, PartialEq)]
pub enum List {
    /// The selected nodes have different numbers of items: "+" replaces them all with one.
    Mixed,
    /// Bottom to top (the panel shows them top first).
    Items(Vec<Item>),
}

impl List {
    pub fn len(&self) -> usize {
        match self {
            List::Mixed => 0,
            List::Items(v) => v.len(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Appearance {
    pub fills: List,
    pub strokes: List,
    pub opacity: Value<f32>,
    pub blend: Value<BlendMode>,
    /// Every selected node is a line or open path: strokes are centred and may have arrowheads.
    pub open_paths: bool,
    /// Every selected node is a rectangle with square corners: strokes may have per-side widths.
    pub per_side: bool,
}

/// A change to one fill or stroke, applied to that item of every selected node.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ItemEdit {
    Visible(bool),
    /// 0..=1 (clamped).
    Opacity(f32),
    /// Converts, keeping colours (see `Paint::to_kind`).
    Kind(PaintKind),
    /// A solid paint's colour.
    Color(Color),
    /// Degrees: a linear gradient turns about its midpoint, an angular one about its centre.
    Angle(f64),
    StopColor(usize, Color),
    /// Kept between the neighbouring stops so the order (and the stop's index) never changes.
    StopOffset(usize, f32),
    /// A stop in the middle of the widest gap, with the colour half way between its ends.
    AddStop,
    /// Ignored when only two stops are left.
    RemoveStop(usize),
    /// Strokes only (also sets every side of a per-side stroke).
    Width(f64),
    Align(StrokeAlign),
    Cap(StrokeCap),
    Join(StrokeJoin),
    /// Clamped to the accepted range.
    MiterLimit(f64),
    /// Ignored unless empty or a valid pattern.
    Dashes(Dashes),
    StartArrow(ArrowHead),
    EndArrow(ArrowHead),
    /// On: every side starts at the stroke's width. Off: one width again.
    PerSide(bool),
    SideWidth(Side, f64),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AppearanceEdit {
    /// On top of each node's list; a `Mixed` list is replaced by the one new item.
    Add(ListKind),
    Remove(ListKind, usize),
    /// `from` to `to` (indices bottom to top).
    Move(ListKind, usize, usize),
    Item(ListKind, usize, ItemEdit),
    /// Layer opacity 0..=1.
    Opacity(f32),
    Blend(BlendMode),
}

fn rows<'a, T: 'a>(lists: &[&'a [T]]) -> Option<usize> {
    let n = lists.first().map_or(0, |l| l.len());
    lists.iter().all(|l| l.len() == n).then_some(n)
}

fn item<'a>(paints: impl Iterator<Item = &'a Paint> + Clone, widths: Option<Vec<f64>>) -> Item {
    let g = |p: &&Paint| p.gradient().is_some();
    Item {
        visible: common(paints.clone().map(Paint::visible)),
        opacity: common(paints.clone().map(Paint::opacity)),
        kind: common(paints.clone().map(Paint::kind)),
        color: common(paints.clone().filter_map(Paint::solid_color)),
        stops: common(paints.clone().filter_map(|p| p.gradient().map(|g| g.stops.clone()))),
        angle: common(
            paints
                .filter(g)
                .filter(|p| p.kind() != PaintKind::Radial)
                .filter_map(|p| p.gradient().map(|g| (g.angle() * 100.0).round() / 100.0)),
        ),
        width: widths.map_or(Value::None, common),
        stroke: None,
    }
}

fn stroke_options(strokes: &[&Stroke]) -> StrokeOptions {
    let all = || strokes.iter().copied();
    StrokeOptions {
        align: common(all().map(|s| s.align)),
        cap: common(all().map(|s| s.cap)),
        join: common(all().map(|s| s.join)),
        miter_limit: common(all().map(|s| s.miter_limit)),
        dashes: common(all().map(|s| s.dashes.clone())),
        start_arrow: common(all().map(|s| s.start_arrow)),
        end_arrow: common(all().map(|s| s.end_arrow)),
        sides: common(all().map(|s| s.sides)),
    }
}

/// `None` when nothing is selected.
pub fn summarize(ed: &Editor) -> Option<Appearance> {
    let doc = ed.doc();
    let nodes: Vec<_> = ed.selection().iter().filter(|id| !rf_scene::is_page_or_root(doc, **id)).filter_map(|id| doc.get(*id)).collect();
    if nodes.is_empty() {
        return None;
    }
    let fill_lists: Vec<&[Paint]> = nodes.iter().map(|n| n.fills.as_slice()).collect();
    let fills = match rows(&fill_lists) {
        None => List::Mixed,
        Some(n) => List::Items((0..n).map(|i| item(fill_lists.iter().map(move |l| &l[i]), None)).collect()),
    };
    let stroke_lists: Vec<&[Stroke]> = nodes.iter().map(|n| n.strokes.as_slice()).collect();
    let strokes = match rows(&stroke_lists) {
        None => List::Mixed,
        Some(n) => List::Items(
            (0..n)
                .map(|i| {
                    let widths = stroke_lists.iter().map(|l| l[i].width).collect();
                    let mut it = item(stroke_lists.iter().map(move |l| &l[i].paint), Some(widths));
                    it.stroke = Some(stroke_options(&stroke_lists.iter().map(|l| &l[i]).collect::<Vec<_>>()));
                    it
                })
                .collect(),
        ),
    };
    Some(Appearance {
        fills,
        strokes,
        opacity: common(nodes.iter().map(|n| n.opacity)),
        blend: common(nodes.iter().map(|n| n.blend_mode)),
        open_paths: nodes.iter().all(|n| is_open_path(n)),
        per_side: nodes.iter().all(|n| supports_sides(n)),
    })
}

fn lerp(a: Color, b: Color, t: f32) -> Color {
    let m = |x: f32, y: f32| x + (y - x) * t;
    Color { r: m(a.r, b.r), g: m(a.g, b.g), b: m(a.b, b.b), a: m(a.a, b.a) }
}

/// `p` with `e` applied (unchanged when `e` does not apply to it).
fn edit_paint(p: &Paint, e: ItemEdit) -> Paint {
    let regrade = |f: &dyn Fn(&mut rf_model::Gradient)| match p.gradient() {
        Some(g) => {
            let mut g = g.clone();
            f(&mut g);
            p.with_base(Paint::from_gradient(p.kind(), g))
        }
        None => p.clone(),
    };
    match e {
        ItemEdit::Visible(v) => p.with_style(p.opacity(), v),
        ItemEdit::Opacity(o) if o.is_finite() => p.with_style(o.clamp(0.0, 1.0), p.visible()),
        ItemEdit::Kind(k) => p.to_kind(k),
        ItemEdit::Color(c) if p.kind() == PaintKind::Solid => p.with_base(Paint::Solid(c)),
        ItemEdit::Angle(d) => match p.kind() {
            PaintKind::Linear => regrade(&|g| g.set_angle(d)),
            PaintKind::Angular => regrade(&|g| g.set_angle_about(d, true)),
            _ => p.clone(),
        },
        ItemEdit::StopColor(i, c) => regrade(&|g| {
            if let Some(s) = g.stops.get_mut(i) {
                s.color = c;
            }
        }),
        ItemEdit::StopOffset(i, o) if o.is_finite() => regrade(&|g| {
            if i < g.stops.len() {
                let lo = if i == 0 { 0.0 } else { g.stops[i - 1].offset };
                let hi = g.stops.get(i + 1).map_or(1.0, |s| s.offset);
                g.stops[i].offset = o.clamp(lo, hi);
            }
        }),
        ItemEdit::AddStop => regrade(&|g| {
            if g.stops.len() >= MAX_GRADIENT_STOPS {
                return;
            }
            let gap = |i: usize| g.stops[i + 1].offset - g.stops[i].offset;
            if let Some(i) = (0..g.stops.len().saturating_sub(1)).max_by(|a, b| gap(*a).total_cmp(&gap(*b))) {
                let (a, b) = (g.stops[i], g.stops[i + 1]);
                g.stops.insert(i + 1, GradientStop::new((a.offset + b.offset) / 2.0, lerp(a.color, b.color, 0.5)));
            }
        }),
        ItemEdit::RemoveStop(i) => regrade(&|g| {
            if g.stops.len() > MIN_GRADIENT_STOPS && i < g.stops.len() {
                g.stops.remove(i);
            }
        }),
        _ => p.clone(),
    }
}

fn edit_list<T: Clone>(list: &[T], edit: AppearanceEdit, new: impl Fn() -> T, item: impl Fn(&T, ItemEdit) -> T) -> Vec<T> {
    let mut v = list.to_vec();
    match edit {
        AppearanceEdit::Add(_) if v.len() < MAX_PAINTS => v.push(new()),
        AppearanceEdit::Remove(_, i) if i < v.len() => _ = v.remove(i),
        AppearanceEdit::Move(_, from, to) if from < v.len() && to < v.len() => {
            let x = v.remove(from);
            v.insert(to, x);
        }
        AppearanceEdit::Item(_, i, e) if i < v.len() => v[i] = item(&v[i], e),
        _ => {}
    }
    v
}

/// `s` with `e` applied (unchanged when `e` does not apply or its value is invalid).
fn edit_stroke(s: &Stroke, e: ItemEdit) -> Stroke {
    let mut out = s.clone();
    let len = |v: f64| v.is_finite().then(|| v.clamp(0.0, rf_model::MAX_STROKE_LENGTH));
    match e {
        ItemEdit::Width(w) => {
            if let Some(w) = len(w) {
                out.width = w;
                out.sides = out.sides.map(|_| StrokeSides::all(w));
            }
        }
        ItemEdit::Align(a) => out.align = a,
        ItemEdit::Cap(c) => out.cap = c,
        ItemEdit::Join(j) => out.join = j,
        ItemEdit::MiterLimit(m) if m.is_finite() => out.miter_limit = m.clamp(MIN_MITER_LIMIT, MAX_MITER_LIMIT),
        ItemEdit::Dashes(d) if rf_model::valid_dashes(d.as_slice()) => out.dashes = d.as_slice().to_vec(),
        ItemEdit::StartArrow(a) => out.start_arrow = a,
        ItemEdit::EndArrow(a) => out.end_arrow = a,
        ItemEdit::PerSide(on) => out.sides = on.then(|| s.sides.unwrap_or(StrokeSides::all(s.width))),
        ItemEdit::SideWidth(side, w) => {
            if let (Some(sides), Some(w)) = (&mut out.sides, len(w)) {
                match side {
                    Side::Top => sides.top = w,
                    Side::Right => sides.right = w,
                    Side::Bottom => sides.bottom = w,
                    Side::Left => sides.left = w,
                }
            }
        }
        _ => out.paint = edit_paint(&s.paint, e),
    }
    out
}

/// Applies `edit` to every selected node (one editor command).
pub fn apply(ed: &mut Editor, edit: AppearanceEdit) {
    let mixed = |ed: &Editor, k: ListKind| summarize(ed).is_some_and(|a| matches!(if k == ListKind::Fill { a.fills } else { a.strokes }, List::Mixed));
    let new_fill = || Paint::Solid(DEFAULT_FILL);
    let new_stroke = || Stroke { paint: Paint::Solid(BLACK), width: DEFAULT_STROKE_WIDTH, ..Default::default() };
    match edit {
        AppearanceEdit::Opacity(o) => ed.set_opacity(o),
        AppearanceEdit::Blend(b) => ed.set_blend_mode(b),
        AppearanceEdit::Add(ListKind::Fill) if mixed(ed, ListKind::Fill) => ed.set_fills(vec![new_fill()]),
        AppearanceEdit::Add(ListKind::Stroke) if mixed(ed, ListKind::Stroke) => ed.set_strokes(vec![new_stroke()]),
        AppearanceEdit::Add(ListKind::Fill)
        | AppearanceEdit::Remove(ListKind::Fill, _)
        | AppearanceEdit::Move(ListKind::Fill, ..)
        | AppearanceEdit::Item(ListKind::Fill, ..) => ed.edit_fills(|f| edit_list(f, edit, new_fill, edit_paint)),
        AppearanceEdit::Add(ListKind::Stroke)
        | AppearanceEdit::Remove(ListKind::Stroke, _)
        | AppearanceEdit::Move(ListKind::Stroke, ..)
        | AppearanceEdit::Item(ListKind::Stroke, ..) => ed.edit_strokes(|s| {
            edit_list(s, edit, new_stroke, edit_stroke)
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::props::{PaintEdit, Props};
    use kurbo::{Affine, Size};
    use rf_model::{Document, NewNode, NodeId, NodeKind};

    fn rgb(r: f32, g: f32, b: f32) -> Color {
        Color { r, g, b, a: 1.0 }
    }

    /// a: one grey fill; b: one red fill and a blue 2 px stroke. Both selected.
    fn setup() -> (Editor, NodeId, NodeId) {
        let mut doc = Document::new(1);
        let root = doc.first_page();
        let mut a = NewNode::new(NodeKind::RoundedRectangle, "a", Size::new(20.0, 20.0));
        a.fills = vec![Paint::Solid(rgb(0.5, 0.5, 0.5))];
        let a = doc.insert(root, 0, a).unwrap();
        let mut b = NewNode::new(NodeKind::RoundedRectangle, "b", Size::new(40.0, 20.0));
        b.transform = Affine::translate((100.0, 0.0));
        b.fills = vec![Paint::Solid(rgb(1.0, 0.0, 0.0))];
        b.strokes = vec![Stroke { paint: Paint::Solid(rgb(0.0, 0.0, 1.0)), width: 2.0, ..Default::default() }];
        let b = doc.insert(root, 1, b).unwrap();
        let mut ed = Editor::new(doc);
        ed.select_ids(&[a, b], false);
        (ed, a, b)
    }

    fn steps(ed: &mut Editor) -> usize {
        let mut n = 0;
        while ed.undo() {
            n += 1;
        }
        for _ in 0..n {
            ed.redo();
        }
        n
    }

    fn run(ed: &mut Editor, p: &mut Props, e: AppearanceEdit, dragging: bool) {
        p.set_paint(ed, PaintEdit::Appearance(e), dragging);
    }

    #[test]
    fn summary_shows_mixed_per_property_and_per_list() {
        let (ed, ..) = setup();
        let s = summarize(&ed).unwrap();
        let List::Items(f) = &s.fills else { panic!("same count") };
        assert_eq!((f.len(), f[0].color, f[0].kind, f[0].visible), (1, Value::Mixed, Value::Same(PaintKind::Solid), Value::Same(true)));
        assert_eq!(s.strokes, List::Mixed, "one node has a stroke, the other none");
        assert_eq!((s.opacity, s.blend), (Value::Same(1.0), Value::Same(BlendMode::Normal)));
    }

    #[test]
    fn add_remove_reorder_are_one_step_each() {
        let (mut ed, a, b) = setup();
        let mut p = Props::default();
        run(&mut ed, &mut p, AppearanceEdit::Add(ListKind::Fill), false);
        assert_eq!(ed.doc().get(a).unwrap().fills.len(), 2);
        assert_eq!(ed.doc().get(b).unwrap().fills[1], Paint::Solid(DEFAULT_FILL));
        // Mixed strokes: "+" gives every node the one new stroke.
        run(&mut ed, &mut p, AppearanceEdit::Add(ListKind::Stroke), false);
        for id in [a, b] {
            assert_eq!(ed.doc().get(id).unwrap().strokes, vec![Stroke { paint: Paint::Solid(BLACK), width: 1.0, ..Default::default() }]);
        }
        run(&mut ed, &mut p, AppearanceEdit::Move(ListKind::Fill, 1, 0), false);
        assert_eq!(ed.doc().get(a).unwrap().fills[0], Paint::Solid(DEFAULT_FILL));
        assert_eq!(ed.doc().get(b).unwrap().fills[1], Paint::Solid(rgb(1.0, 0.0, 0.0)), "each node keeps its own paints");
        run(&mut ed, &mut p, AppearanceEdit::Remove(ListKind::Fill, 0), false);
        assert_eq!(ed.doc().get(a).unwrap().fills, vec![Paint::Solid(rgb(0.5, 0.5, 0.5))]);
        assert_eq!(steps(&mut ed), 4);
        // Out-of-range indices change nothing.
        run(&mut ed, &mut p, AppearanceEdit::Remove(ListKind::Fill, 5), false);
        run(&mut ed, &mut p, AppearanceEdit::Move(ListKind::Fill, 0, 3), false);
        assert_eq!(steps(&mut ed), 4);
    }

    #[test]
    fn visibility_opacity_and_type_edit_one_item_of_every_node() {
        let (mut ed, a, b) = setup();
        let mut p = Props::default();
        run(&mut ed, &mut p, AppearanceEdit::Item(ListKind::Fill, 0, ItemEdit::Visible(false)), false);
        for o in [0.9, 0.6, 0.3] {
            run(&mut ed, &mut p, AppearanceEdit::Item(ListKind::Fill, 0, ItemEdit::Opacity(o)), true);
        }
        p.end(&mut ed);
        let f = ed.doc().get(a).unwrap().fills[0].clone();
        assert_eq!((f.visible(), f.opacity()), (false, 0.3));
        assert_eq!(ed.doc().get(b).unwrap().fills[0].solid_color(), Some(rgb(1.0, 0.0, 0.0)), "colour kept per node");
        run(&mut ed, &mut p, AppearanceEdit::Item(ListKind::Fill, 0, ItemEdit::Kind(PaintKind::Linear)), false);
        let g = ed.doc().get(b).unwrap().fills[0].clone();
        assert_eq!((g.kind(), g.opacity(), g.visible()), (PaintKind::Linear, 0.3, false));
        assert_eq!(g.gradient().unwrap().stops[0].color, rgb(1.0, 0.0, 0.0));
        assert_eq!(steps(&mut ed), 3, "the opacity drag is one step");
        let s = summarize(&ed).unwrap();
        let List::Items(f) = &s.fills else { panic!() };
        assert_eq!(f[0].kind, Value::Same(PaintKind::Linear));
        assert_eq!(f[0].stops, Value::Mixed, "different colours");
        assert_eq!(f[0].angle, Value::Same(0.0));
    }

    #[test]
    fn stop_edits_keep_order_and_drags_are_one_step() {
        let (mut ed, a, _) = setup();
        ed.select_ids(&[a], false);
        let mut p = Props::default();
        let fill = |e| AppearanceEdit::Item(ListKind::Fill, 0, e);
        run(&mut ed, &mut p, fill(ItemEdit::Kind(PaintKind::Linear)), false);
        run(&mut ed, &mut p, fill(ItemEdit::AddStop), false);
        let stops = |ed: &Editor| ed.doc().get(a).unwrap().fills[0].gradient().unwrap().stops.clone();
        assert_eq!(stops(&ed).iter().map(|s| s.offset).collect::<Vec<_>>(), vec![0.0, 0.5, 1.0]);
        assert_eq!(stops(&ed)[1].color.a, 0.5, "half way between the end colours");
        for o in [0.6, 0.9, 1.4] {
            run(&mut ed, &mut p, fill(ItemEdit::StopOffset(1, o)), true);
        }
        p.end(&mut ed);
        assert_eq!(stops(&ed)[1].offset, 1.0, "held below the next stop");
        run(&mut ed, &mut p, fill(ItemEdit::StopColor(2, rgb(0.0, 1.0, 0.0))), false);
        assert_eq!(stops(&ed)[2].color, rgb(0.0, 1.0, 0.0));
        run(&mut ed, &mut p, fill(ItemEdit::Angle(90.0)), false);
        assert!((ed.doc().get(a).unwrap().fills[0].gradient().unwrap().angle() - 90.0).abs() < 1e-9);
        run(&mut ed, &mut p, fill(ItemEdit::RemoveStop(0)), false);
        run(&mut ed, &mut p, fill(ItemEdit::RemoveStop(0)), false);
        assert_eq!(stops(&ed).len(), 2, "never fewer than two stops");
        assert_eq!(steps(&mut ed), 6);
        assert!(rf_io::document_to_string(ed.doc()).is_ok(), "still a valid document");
    }

    #[test]
    fn stroke_width_and_layer_opacity_and_blend() {
        let (mut ed, a, b) = setup();
        ed.select_ids(&[b], false);
        let mut p = Props::default();
        run(&mut ed, &mut p, AppearanceEdit::Item(ListKind::Stroke, 0, ItemEdit::Width(5.0)), false);
        run(&mut ed, &mut p, AppearanceEdit::Item(ListKind::Stroke, 0, ItemEdit::Width(f64::NAN)), false);
        assert_eq!(ed.doc().get(b).unwrap().strokes[0].width, 5.0);
        ed.select_ids(&[a, b], false);
        for o in [0.8, 0.5, 0.25] {
            run(&mut ed, &mut p, AppearanceEdit::Opacity(o), true);
        }
        run(&mut ed, &mut p, AppearanceEdit::Blend(BlendMode::Screen), false);
        for id in [a, b] {
            let n = ed.doc().get(id).unwrap();
            assert_eq!((n.opacity, n.blend_mode), (0.25, BlendMode::Screen));
        }
        assert_eq!(steps(&mut ed), 2, "width; opacity drag + blend in one gesture");
    }

    #[test]
    fn add_stops_up_to_the_cap_and_paints_up_to_the_cap() {
        let (mut ed, a, _) = setup();
        ed.select_ids(&[a], false);
        let mut p = Props::default();
        run(&mut ed, &mut p, AppearanceEdit::Item(ListKind::Fill, 0, ItemEdit::Kind(PaintKind::Radial)), false);
        for _ in 0..40 {
            run(&mut ed, &mut p, AppearanceEdit::Item(ListKind::Fill, 0, ItemEdit::AddStop), false);
        }
        assert_eq!(ed.doc().get(a).unwrap().fills[0].gradient().unwrap().stops.len(), MAX_GRADIENT_STOPS);
        for _ in 0..20 {
            run(&mut ed, &mut p, AppearanceEdit::Add(ListKind::Fill), false);
        }
        assert_eq!(ed.doc().get(a).unwrap().fills.len(), MAX_PAINTS);
    }
}
