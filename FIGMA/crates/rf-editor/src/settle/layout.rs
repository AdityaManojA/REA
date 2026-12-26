//! Settle stage 4: auto layout (wave 4, part 1).
//!
//! For every auto-layout frame an edit touched (a child's size, visibility, order or parent;
//! the frame's layout or a child's layout item; a text edit), the outermost contiguous
//! auto-layout ancestor is laid out again: [`compute`] is the pure layout function (sizes
//! and places a frame's flow children from the document as it is), [`lay_out`] writes its
//! result (and recurses into nested auto-layout frames). The stage records the changes as
//! `SetGeometry` and `SetProps` (text auto-resize modes) ops. It never runs on load. Drags
//! preview the same pass from a snapshot (`crate::layout::Preview`).
//!
//! Rules (see `rf_model::layout`; wave 8 adds wrapping columns, baseline alignment, strokes
//! in layout and grids, `compute_grid`): children in `children` order (the back-most first);
//! hidden and absolute children are skipped (absolute ones follow their constraints when the
//! frame's size changes); groups, vectors and rotated or skewed children keep their size and
//! are placed by their bounding box; a line only stretches along its length; text hugs by
//! its auto-resize mode and is measured with the installed measurer (none: kept as is).

use kurbo::{Affine, Point, Rect, Size};
use rf_model::{
    supports_sides, AutoLayout, CrossAlign, Document, GridCell, LayoutDirection, LayoutItem, LineHeight, MainAlign, Node, NodeId, NodeKind, NodeProps, SizeMode, StrokeAlign, TextAutoResize,
    TextProps, Track,
};

use crate::layout::{set_state, LayoutState};
use crate::{set_geometry, structure, Geometry, Op, TextMeasure, EPS};

/// The stage: lays out every auto-layout tree `ops` touched and returns what changed.
pub(super) fn run(doc: &mut Document, measure: Option<&TextMeasure>, ops: &[Op]) -> Vec<Op> {
    let roots = affected_roots(doc, ops);
    if roots.is_empty() {
        return Vec::new();
    }
    let saved = snapshot(doc, &roots);
    for r in &roots {
        lay_out(doc, measure, *r);
    }
    changed_ops(doc, &saved, |_| false)
}

/// A frame with auto layout.
pub(crate) fn is_layout(doc: &Document, id: NodeId) -> bool {
    doc.get(id).is_some_and(|n| n.kind == NodeKind::Frame && n.layout.is_some())
}

/// Placed by its parent's auto layout: inside an auto-layout frame, visible, not absolute.
pub(crate) fn in_flow(doc: &Document, id: NodeId) -> bool {
    doc.get(id).is_some_and(|n| n.visible && !n.item.absolute && n.parent.is_some_and(|p| is_layout(doc, p)))
}

/// The nodes `op` may have changed in a way auto layout depends on (a removed node's
/// former parent).
fn touched(op: &Op) -> Vec<NodeId> {
    match op {
        Op::SetGeometry { node, .. } | Op::SetText { node, .. } | Op::SetProps { node, .. } | Op::SetFlags { node, .. } | Op::SetLayout { node, .. } => vec![*node],
        Op::SetNode { old, new } if !paint_only(old, new) => vec![new.id],
        Op::Insert { nodes, .. } => nodes.first().map(|n| vec![n.id]).unwrap_or_default(),
        Op::Remove { nodes, .. } => nodes.first().and_then(|n| n.parent).into_iter().collect(),
        _ => Vec::new(),
    }
}

/// True when `old` and `new` differ only in fields auto layout never reads (paints, effects,
/// opacity, names, style and variable links, export, handoff and prototype settings): a style
/// or variable written into many nodes lays nothing out again. Every field is named, so a new
/// one has to be sorted here.
fn paint_only(old: &Node, new: &Node) -> bool {
    let Node {
        id,
        kind,
        name: _,
        parent,
        children,
        transform,
        size,
        props,
        fills: _,
        strokes,
        visible,
        locked: _,
        opacity: _,
        blend_mode: _,
        export_settings: _,
        layout_grids: _,
        guides: _,
        clips_content,
        constraints,
        effects: _,
        is_mask,
        layout,
        item,
        style_refs: _,
        link,
        origin,
        overrides: _,
        bindings: _,
        var_modes: _,
        handoff: _,
        proto: _,
        comp,
    } = old;
    *id == new.id
        && *kind == new.kind
        && *parent == new.parent
        && *children == new.children
        && *transform == new.transform
        && *size == new.size
        && *props == new.props
        && *strokes == new.strokes
        && *visible == new.visible
        && *clips_content == new.clips_content
        && *constraints == new.constraints
        && *is_mask == new.is_mask
        && *layout == new.layout
        && *item == new.item
        && *link == new.link
        && *origin == new.origin
        && *comp == new.comp
}

/// The outermost auto-layout frames to lay out again after `ops`, in first-touched order.
fn affected_roots(doc: &Document, ops: &[Op]) -> Vec<NodeId> {
    let (mut roots, mut seen) = (Vec::new(), std::collections::HashSet::new());
    for id in ops.iter().flat_map(touched) {
        let parent = doc.get(id).and_then(|n| n.parent);
        for c in [Some(id), parent].into_iter().flatten() {
            if is_layout(doc, c) {
                let r = outer_root(doc, c);
                if seen.insert(r) {
                    roots.push(r);
                }
            }
        }
    }
    roots
}

/// Climbs from auto-layout frame `id` while it sits in the flow of an auto-layout parent.
pub(crate) fn outer_root(doc: &Document, id: NodeId) -> NodeId {
    let mut root = id;
    while in_flow(doc, root) {
        match doc.get(root).and_then(|n| n.parent) {
            Some(p) => root = p,
            None => break,
        }
    }
    root
}

/// The outermost auto-layout frames inside `id` (it excluded).
pub(crate) fn inner_roots(doc: &Document, id: NodeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    for c in doc.children(id) {
        if is_layout(doc, *c) {
            out.push(*c);
        } else {
            out.extend(inner_roots(doc, *c));
        }
    }
    out
}

// ---- the pure layout function ----

/// A child's place in its frame: top-left corner and size of its bounding box in the
/// frame's coordinates; `resize` = which sides layout may change.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Placed {
    pub id: NodeId,
    pub origin: Point,
    pub size: Size,
    pub resize: (bool, bool),
}

/// A frame's computed size (its own units) and its flow children's places.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Plan {
    pub size: Size,
    pub kids: Vec<Placed>,
}

/// The diagonal of `t` (x and y scale) when it neither rotates nor skews.
fn diagonal(t: Affine) -> Option<(f64, f64)> {
    let c = t.as_coeffs();
    (c[1].abs() < EPS && c[2].abs() < EPS && c[0].abs() > EPS && c[3].abs() > EPS).then_some((c[0], c[3]))
}

/// Which sides of `n` auto layout may set: none for groups, vectors and rotated or skewed
/// nodes; only the length of a line.
pub(crate) fn resizable(n: &Node) -> (bool, bool) {
    if matches!(n.kind, NodeKind::Group | NodeKind::Vector | NodeKind::Page) || diagonal(n.transform).is_none() {
        return (false, false);
    }
    (true, !matches!(n.props, NodeProps::Line))
}

/// `id`'s bounding box in its parent's coordinates (a group: its visible children's).
pub(crate) fn child_box(doc: &Document, id: NodeId) -> Rect {
    let Some(n) = doc.get(id) else { return Rect::ZERO };
    if n.kind == NodeKind::Group {
        let kids = n.children.iter().filter(|c| doc.get(**c).is_some_and(|c| c.visible));
        if let Some(b) = kids.map(|c| n.transform.transform_rect_bbox(child_box(doc, *c))).reduce(|a, b| a.union(b)) {
            return b;
        }
    }
    let (w, h) = (n.size.width, n.size.height);
    match diagonal(n.transform) {
        // Exact (no rounding through the corners), so repeated layouts do not drift.
        Some((a, d)) => {
            let c = n.transform.as_coeffs();
            let (x0, y0) = (c[4] + (a * w).min(0.0), c[5] + (d * h).min(0.0));
            Rect::new(x0, y0, x0 + (a * w).abs(), y0 + (d * h).abs())
        }
        None => n.transform.transform_rect_bbox(Rect::new(0.0, 0.0, w, h)),
    }
}

/// How `id` sizes each side (horizontal, vertical) as layout sees it: `Fill` only in an
/// auto-layout flow; `Hug` for an auto-layout frame that asks for it and for text by its
/// auto-resize mode (`Fill` on a text's side wins over its mode); `Fixed` for sides layout
/// cannot change.
pub(crate) fn modes(doc: &Document, id: NodeId) -> (SizeMode, SizeMode) {
    let Some(n) = doc.get(id) else { return (SizeMode::Fixed, SizeMode::Fixed) };
    let (rw, rh) = resizable(n);
    let flow = !n.item.absolute && n.parent.is_some_and(|p| is_layout(doc, p));
    let pick = |asked: SizeMode, hug: bool, ok: bool| match asked {
        _ if !ok => SizeMode::Fixed,
        SizeMode::Fill if flow => SizeMode::Fill,
        _ if hug => SizeMode::Hug,
        _ => SizeMode::Fixed,
    };
    let (hw, hh) = match &n.props {
        NodeProps::Text(p) => (p.auto_resize == TextAutoResize::WidthAndHeight, p.auto_resize != TextAutoResize::Fixed),
        _ => {
            let frame = n.kind == NodeKind::Frame && n.layout.is_some();
            (frame && n.item.size_h == SizeMode::Hug, frame && n.item.size_v == SizeMode::Hug)
        }
    };
    (pick(n.item.size_h, hw, rw), pick(n.item.size_v, hh, rh))
}

/// The auto-resize mode a text with sizing `modes` has.
pub(crate) fn text_mode(modes: (SizeMode, SizeMode)) -> TextAutoResize {
    match modes {
        (SizeMode::Hug, _) => TextAutoResize::WidthAndHeight,
        (_, SizeMode::Hug) => TextAutoResize::Height,
        _ => TextAutoResize::Fixed,
    }
}

fn clamp(v: f64, lo: Option<f64>, hi: Option<f64>) -> f64 {
    let v = hi.map_or(v, |h| v.min(h));
    lo.map_or(v, |l| v.max(l))
}

/// (min, max) of one side of `item`.
fn limits(item: &LayoutItem, horizontal: bool) -> (Option<f64>, Option<f64>) {
    if horizontal {
        (item.min_w, item.max_w)
    } else {
        (item.min_h, item.max_h)
    }
}

/// Measures `p` (`None`: unwrapped); `None` when no measurer is installed or the result is
/// not a usable size.
fn measured(m: Option<&TextMeasure>, p: &TextProps, wrap: Option<f64>) -> Option<Size> {
    let s = m?(p, wrap);
    (s.width.is_finite() && s.height.is_finite() && s.width >= 0.0 && s.height >= 0.0).then_some(s)
}

/// The bounding-box size `id` takes in its parent when its sides are set to `w` / `h`
/// (`None`: its own size, a hugging side fitted to its content), clamped by its min / max.
fn natural(doc: &Document, m: Option<&TextMeasure>, id: NodeId, w: Option<f64>, h: Option<f64>) -> Size {
    let Some(n) = doc.get(id) else { return Size::ZERO };
    let (rw, rh) = resizable(n);
    let Some((a, d)) = diagonal(n.transform).filter(|_| rw || rh) else { return child_box(doc, id).size() };
    let (sx, sy) = (a.abs(), d.abs());
    let (mw, mh) = modes(doc, id);
    let cur = Size::new(n.size.width * sx, n.size.height * sy);
    let (w, h) = (w.filter(|_| rw), h.filter(|_| rh));
    let s = match &n.props {
        NodeProps::Text(p) => {
            let ww = w.unwrap_or_else(|| match measured(m, p, None) {
                Some(s) if mw == SizeMode::Hug => s.width * sx,
                _ => cur.width,
            });
            let hh = h.unwrap_or_else(|| {
                let wrap = (mw != SizeMode::Hug || w.is_some()).then_some(ww / sx);
                match measured(m, p, wrap) {
                    Some(s) if mh == SizeMode::Hug => s.height * sy,
                    _ => cur.height,
                }
            });
            Size::new(ww, hh)
        }
        _ if n.layout.is_some() => {
            let gw = w.map(|v| v / sx).or((mw != SizeMode::Hug).then_some(n.size.width));
            let gh = h.map(|v| v / sy).or((mh != SizeMode::Hug).then_some(n.size.height));
            let s = compute(doc, m, id, gw, gh).size;
            Size::new(s.width * sx, s.height * sy)
        }
        _ => Size::new(w.unwrap_or(cur.width), h.unwrap_or(cur.height)),
    };
    let width = if rw { clamp(s.width, n.item.min_w, n.item.max_w) } else { cur.width };
    let height = if rh { clamp(s.height, n.item.min_h, n.item.max_h) } else { cur.height };
    Size::new(width, height)
}

fn cross_offset(align: CrossAlign, free: f64) -> f64 {
    match align {
        CrossAlign::Start | CrossAlign::Baseline => 0.0,
        CrossAlign::Center => free / 2.0,
        CrossAlign::End => free,
    }
}

/// The room `id`'s visible strokes take outside its box (left, top, right, bottom; parent
/// units) when its auto-layout parent includes strokes in layout; else none.
fn stroke_room(doc: &Document, id: NodeId) -> [f64; 4] {
    let Some(n) = doc.get(id) else { return [0.0; 4] };
    let parent = n.parent.and_then(|p| doc.get(p)).and_then(|p| p.layout.as_ref());
    if !parent.is_some_and(|l| l.strokes_in_layout) {
        return [0.0; 4];
    }
    let (sx, sy) = diagonal(n.transform).map_or((1.0, 1.0), |(a, d)| (a.abs(), d.abs()));
    let mut room = [0.0f64; 4];
    for s in n.strokes.iter().filter(|s| s.paint.visible()) {
        let outside = match s.align {
            StrokeAlign::Inside => 0.0,
            StrokeAlign::Center => 0.5,
            StrokeAlign::Outside => 1.0,
        };
        let w = match s.sides {
            Some(d) if supports_sides(n) => [d.left, d.top, d.right, d.bottom],
            _ => [s.width; 4],
        };
        for (i, r) in room.iter_mut().enumerate() {
            let scale = if i % 2 == 0 { sx } else { sy };
            *r = r.max(w[i].max(0.0) * outside * scale);
        }
    }
    room
}

/// `v` (with `extra` room around the box) clamped as the box's min / max asks.
fn clamp_outer(v: f64, extra: f64, lo: Option<f64>, hi: Option<f64>) -> f64 {
    clamp(v - extra, lo, hi) + extra
}

/// The pixel line height of `p`'s first line.
fn line_height(p: &TextProps) -> f64 {
    match p.line_height {
        LineHeight::Auto => 1.2 * p.font_size,
        LineHeight::Percent(v) => f64::from(v) / 100.0 * p.font_size,
        LineHeight::Px(v) => f64::from(v),
    }
}

/// How far below the top of `id`'s bounding box (sized `size`, parent units) its first
/// baseline lies: a text's first line (0.8 em below the top of the em box centred in its
/// line, as the SVG export places it), an auto-layout frame's first child's, else the bottom.
fn baseline(doc: &Document, m: Option<&TextMeasure>, id: NodeId, size: Size) -> f64 {
    let Some(n) = doc.get(id) else { return size.height };
    let Some((a, d)) = diagonal(n.transform).filter(|(a, d)| *a > 0.0 && *d > 0.0 && n.kind != NodeKind::Group) else { return size.height };
    match &n.props {
        NodeProps::Text(p) => ((line_height(p) - p.font_size) / 2.0 + 0.8 * p.font_size) * d,
        _ if n.layout.as_ref().is_some_and(|l| l.direction != LayoutDirection::Grid) => {
            let plan = compute(doc, m, id, Some(size.width / a), Some(size.height / d));
            plan.kids.first().map_or(size.height, |k| (k.origin.y + baseline(doc, m, k.id, k.size)) * d)
        }
        _ => size.height,
    }
}

/// A flow child as `compute` sees it.
struct Kid {
    id: NodeId,
    main: SizeMode,
    cross: SizeMode,
    item: LayoutItem,
    resize: (bool, bool),
    /// Room for strokes: left, top, right, bottom.
    room: [f64; 4],
    /// Room along the main and the cross axis (both sides).
    extra: (f64, f64),
}

/// Lays out auto-layout frame `frame` with its own size set to `w` × `h` (`None`: hug the
/// content, clamped by its min / max), without changing anything: its resulting size and
/// where each flow child goes. A frame without auto layout keeps its size and places nothing.
pub(crate) fn compute(doc: &Document, m: Option<&TextMeasure>, frame: NodeId, w: Option<f64>, h: Option<f64>) -> Plan {
    let Some(n) = doc.get(frame) else { return Plan::default() };
    let Some(l) = &n.layout else { return Plan { size: n.size, kids: Vec::new() } };
    if l.direction == LayoutDirection::Grid {
        return compute_grid(doc, m, n, l, w, h);
    }
    let horiz = l.direction == LayoutDirection::Horizontal;
    let wrap = l.wraps();
    let [pl, pt, pr, pb] = l.padding;
    let (pad_main, pad_cross) = if horiz { (pl + pr, pt + pb) } else { (pt + pb, pl + pr) };
    let (given_main, given_cross) = if horiz { (w, h) } else { (h, w) };
    let inner_main = given_main.map(|v| (v - pad_main).max(0.0));
    let inner_cross = given_cross.map(|v| (v - pad_cross).max(0.0));
    let wh = |main: Option<f64>, cross: Option<f64>| if horiz { (main, cross) } else { (cross, main) };
    let mc = |s: Size| if horiz { (s.width, s.height) } else { (s.height, s.width) };
    let kids: Vec<Kid> = n
        .children
        .iter()
        .filter_map(|c| {
            let k = doc.get(*c).filter(|k| k.visible && !k.item.absolute)?;
            let (mw, mh) = modes(doc, *c);
            let (main, cross) = if horiz { (mw, mh) } else { (mh, mw) };
            let room = stroke_room(doc, *c);
            let (ew, eh) = (room[0] + room[2], room[1] + room[3]);
            let extra = if horiz { (ew, eh) } else { (eh, ew) };
            Some(Kid { id: *c, main, cross, item: k.item, resize: resizable(k), room, extra })
        })
        .collect();
    let count = kids.len();
    // Sizes with the room for strokes around them.
    let size_of = |k: &Kid, main: Option<f64>, cross: Option<f64>| {
        let (a, b) = wh(main.map(|v| (v - k.extra.0).max(0.0)), cross.map(|v| (v - k.extra.1).max(0.0)));
        let (sm, sc) = mc(natural(doc, m, k.id, a, b));
        (sm + k.extra.0, sc + k.extra.1)
    };

    // Cross sides that fill: the inner size, or in a hugging frame the largest other child.
    let mut cross_given: Vec<Option<f64>> = vec![None; count];
    if !wrap && kids.iter().any(|k| k.cross == SizeMode::Fill) {
        let stretch = inner_cross.or_else(|| {
            let others = kids.iter().filter(|k| k.cross != SizeMode::Fill);
            let pool: Vec<&Kid> = if others.clone().next().is_some() { others.collect() } else { kids.iter().collect() };
            pool.iter().map(|k| size_of(k, None, None).1).reduce(f64::max)
        });
        for (i, k) in kids.iter().enumerate() {
            if k.cross == SizeMode::Fill {
                cross_given[i] = stretch;
            }
        }
    }

    // Main sides: own sizes, then the free space shared by the filling ones.
    let distribute = !wrap && inner_main.is_some();
    let mut mains = vec![0.0; count];
    let mut open = Vec::new();
    for (i, k) in kids.iter().enumerate() {
        if k.main == SizeMode::Fill && distribute {
            open.push(i);
        } else {
            mains[i] = size_of(k, None, cross_given[i]).0;
        }
    }
    if let (false, Some(inner)) = (open.is_empty(), inner_main) {
        let fixed: f64 = (0..count).filter(|i| !open.contains(i)).map(|i| mains[i]).sum();
        let mut free = inner - fixed - l.gap * count.saturating_sub(1) as f64;
        // Equal shares. Children their min / max holds are settled at that and the rest share
        // again: when the clamps add up to more than the shares, those held by a min first,
        // when to less, those held by a max (as CSS flex does).
        while !open.is_empty() {
            let share = (free / open.len() as f64).max(0.0);
            let held: Vec<(usize, f64)> = open
                .iter()
                .map(|&i| {
                    let (lo, hi) = limits(&kids[i].item, horiz);
                    (i, clamp_outer(share, kids[i].extra.0, lo, hi))
                })
                .filter(|(_, v)| *v != share)
                .collect();
            if held.is_empty() {
                for &i in &open {
                    mains[i] = share;
                }
                break;
            }
            let excess: f64 = held.iter().map(|(_, v)| v - share).sum();
            let held = held.into_iter().filter(|(_, v)| if excess > 0.0 { *v > share } else if excess < 0.0 { *v < share } else { true });
            for (i, v) in held {
                mains[i] = v;
                free -= v;
                open.retain(|j| *j != i);
            }
        }
    }

    // Cross sides with the final main sizes (a wrapping text's height follows its width).
    let mut crosses: Vec<f64> = kids.iter().enumerate().map(|(i, k)| size_of(k, Some(mains[i]), cross_given[i]).1).collect();

    // Lines (rows, or columns of a vertical layout): one, or greedy ones when wrapping in a
    // known size.
    let mut rows: Vec<std::ops::Range<usize>> = Vec::new();
    match inner_main.filter(|_| wrap) {
        Some(inner) => {
            let (mut start, mut used) = (0, 0.0);
            for (i, &m) in mains.iter().enumerate() {
                let add = if i == start { m } else { l.gap + m };
                if i > start && used + add > inner + EPS {
                    rows.push(start..i);
                    (start, used) = (i, m);
                } else {
                    used += add;
                }
            }
            rows.push(start..count);
        }
        None => rows.push(0..count),
    }
    rows.retain(|r| !r.is_empty());
    if wrap {
        // Filling the cross side in a wrapped layout: the size of its line.
        for r in &rows {
            let fixed = r.clone().filter(|i| kids[*i].cross != SizeMode::Fill).map(|i| crosses[i]).reduce(f64::max);
            let line = fixed.or_else(|| r.clone().map(|i| crosses[i]).reduce(f64::max)).unwrap_or(0.0);
            for i in r.clone().filter(|i| kids[*i].cross == SizeMode::Fill) {
                let (lo, hi) = limits(&kids[i].item, !horiz);
                crosses[i] = clamp_outer(line, kids[i].extra.1, lo, hi);
            }
        }
    }
    // Baseline alignment: each child's baseline below its top (room for strokes included);
    // a line is as tall as the most above plus the most below its baseline.
    let base: Option<Vec<f64>> = (horiz && l.cross_align == CrossAlign::Baseline).then(|| {
        kids.iter()
            .enumerate()
            .map(|(i, k)| k.room[1] + baseline(doc, m, k.id, Size::new(mains[i] - k.extra.0, crosses[i] - k.extra.1)))
            .collect()
    });
    let above: Vec<f64> = rows.iter().map(|r| base.as_ref().map_or(0.0, |b| r.clone().map(|i| b[i]).fold(0.0, f64::max))).collect();
    let row_main: Vec<f64> = rows.iter().map(|r| r.clone().map(|i| mains[i]).sum::<f64>() + l.gap * (r.len() - 1) as f64).collect();
    let row_cross: Vec<f64> = rows
        .iter()
        .enumerate()
        .map(|(j, r)| {
            let tallest = r.clone().map(|i| crosses[i]).fold(0.0, f64::max);
            let below = base.as_ref().map_or(0.0, |b| r.clone().map(|i| crosses[i] - b[i]).fold(0.0, f64::max));
            tallest.max(above[j] + below)
        })
        .collect();
    let cross_gap = if wrap { l.cross_gap } else { 0.0 };
    let content_main = row_main.iter().copied().fold(0.0, f64::max);
    let content_cross = row_cross.iter().sum::<f64>() + cross_gap * rows.len().saturating_sub(1) as f64;
    let (main_lo, main_hi) = limits(&n.item, horiz);
    let (cross_lo, cross_hi) = limits(&n.item, !horiz);
    let main = given_main.unwrap_or_else(|| clamp(content_main + pad_main, main_lo, main_hi));
    let cross = given_cross.unwrap_or_else(|| clamp(content_cross + pad_cross, cross_lo, cross_hi));
    let (inner_m, inner_c) = ((main - pad_main).max(0.0), (cross - pad_cross).max(0.0));

    // Place.
    let mut placed = Vec::with_capacity(count);
    let mut at_c = if wrap { cross_offset(l.cross_align, inner_c - content_cross) } else { 0.0 };
    for (r, row) in rows.iter().enumerate() {
        let line = if wrap { row_cross[r] } else { inner_c };
        let free = inner_m - row_main[r];
        let n_row = row.len();
        let (mut at_m, gap) = match l.main_align {
            MainAlign::Start => (0.0, l.gap),
            MainAlign::Center => (free / 2.0, l.gap),
            MainAlign::End => (free, l.gap),
            MainAlign::SpaceBetween if n_row > 1 => {
                let sum: f64 = row.clone().map(|i| mains[i]).sum();
                (0.0, ((inner_m - sum) / (n_row - 1) as f64).max(0.0))
            }
            MainAlign::SpaceBetween => (0.0, l.gap),
        };
        for i in row.clone() {
            let k = &kids[i];
            let off = at_c
                + match &base {
                    Some(b) => above[r] - b[i],
                    None => cross_offset(l.cross_align, line - crosses[i]),
                };
            let [rl, rt, ..] = k.room;
            let (mi, ci) = (mains[i] - k.extra.0, crosses[i] - k.extra.1);
            let (origin, size) = if horiz {
                (Point::new(pl + at_m + rl, pt + off + rt), Size::new(mi, ci))
            } else {
                (Point::new(pl + off + rl, pt + at_m + rt), Size::new(ci, mi))
            };
            placed.push(Placed { id: k.id, origin, size, resize: k.resize });
            at_m += mains[i] + gap;
        }
        at_c += row_cross[r] + cross_gap;
    }
    Plan { size: if horiz { Size::new(main, cross) } else { Size::new(cross, main) }, kids: placed }
}

/// Offset of a box in a cell `free` larger than it, by `align` across.
fn main_offset(align: MainAlign, free: f64) -> f64 {
    match align {
        MainAlign::Start | MainAlign::SpaceBetween => 0.0,
        MainAlign::Center => free / 2.0,
        MainAlign::End => free,
    }
}

/// Grid track sizes: fixed ones as given, hugging ones (and `fr` ones when the inner size
/// is not known) from `hug(track)`, `fr` ones sharing what the others and the gaps leave of
/// `inner`.
fn track_sizes(tracks: &[Track], inner: Option<f64>, gap: f64, hug: impl Fn(usize) -> f64) -> Vec<f64> {
    let mut out: Vec<f64> = tracks
        .iter()
        .enumerate()
        .map(|(i, t)| match t {
            Track::Fixed(v) => *v,
            Track::Fr(_) if inner.is_some() => 0.0,
            Track::Hug | Track::Fr(_) => hug(i),
        })
        .collect();
    let weight = |t: &Track| if let Track::Fr(f) = t { *f } else { 0.0 };
    let total: f64 = tracks.iter().map(weight).sum();
    if let (Some(inner), true) = (inner, total > 0.0) {
        let used: f64 = out.iter().sum::<f64>() + gap * tracks.len().saturating_sub(1) as f64;
        let free = (inner - used).max(0.0);
        for (i, t) in tracks.iter().enumerate() {
            if let Track::Fr(f) = t {
                out[i] = free * f / total;
            }
        }
    }
    out
}

/// Total size of `n` tracks from `at` with the gaps between them.
fn span(sizes: &[f64], at: usize, n: usize, gap: f64) -> f64 {
    sizes[at..at + n].iter().sum::<f64>() + gap * n.saturating_sub(1) as f64
}

/// Where every one of `items` goes in a grid `columns` wide (at least 1): (column, row,
/// column span, row span). Those with a cell take it (the grid widens to fit them); the
/// others take the next free cell, row by row. Also the number of columns.
pub(crate) fn grid_cells(items: &[Option<GridCell>], columns: usize) -> (Vec<[usize; 4]>, usize) {
    let as_usize = |c: &GridCell| [c.column, c.row, c.column_span.max(1), c.row_span.max(1)].map(usize::from);
    let cols = items.iter().flatten().map(|c| as_usize(c)[0] + as_usize(c)[2]).fold(columns.max(1), usize::max);
    let mut taken = std::collections::HashSet::new();
    for [c, r, cs, rs] in items.iter().flatten().map(as_usize) {
        for x in c..c + cs {
            for y in r..r + rs {
                taken.insert((x, y));
            }
        }
    }
    let mut next = 0;
    let cells = items
        .iter()
        .map(|cell| match cell {
            Some(c) => as_usize(c),
            None => {
                while taken.contains(&(next % cols, next / cols)) {
                    next += 1;
                }
                let at = (next % cols, next / cols);
                taken.insert(at);
                next += 1;
                [at.0, at.1, 1, 1]
            }
        })
        .collect();
    (cells, cols)
}

/// `compute` for a grid (see `rf_model::layout`).
fn compute_grid(doc: &Document, m: Option<&TextMeasure>, n: &Node, l: &AutoLayout, w: Option<f64>, h: Option<f64>) -> Plan {
    let [pl, pt, pr, pb] = l.padding;
    let kids: Vec<(NodeId, &Node)> = n.children.iter().filter_map(|c| doc.get(*c).filter(|k| k.visible && !k.item.absolute).map(|k| (*c, k))).collect();
    let (cells, ncols) = grid_cells(&kids.iter().map(|(_, k)| k.item.cell).collect::<Vec<_>>(), l.columns.len());
    let nrows = cells.iter().map(|c| c[1] + c[3]).fold(l.rows.len(), usize::max);
    let track = |ts: &[Track], i: usize| ts.get(i).copied().unwrap_or(Track::Hug);
    let cols: Vec<Track> = (0..ncols).map(|i| track(&l.columns, i)).collect();
    let rows: Vec<Track> = (0..nrows).map(|i| track(&l.rows, i)).collect();
    let modes: Vec<(SizeMode, SizeMode)> = kids.iter().map(|(id, _)| modes(doc, *id)).collect();
    let rooms: Vec<[f64; 4]> = kids.iter().map(|(id, _)| stroke_room(doc, *id)).collect();
    let extra = |i: usize| (rooms[i][0] + rooms[i][2], rooms[i][1] + rooms[i][3]);

    // Columns from the children's own widths, then each child's width.
    let own: Vec<Size> = kids.iter().map(|(id, _)| natural(doc, m, *id, None, None)).collect();
    let inner_w = w.map(|v| (v - pl - pr).max(0.0));
    // A hugging track fits its one-track children that do not fill, or when all of them
    // fill, those.
    let hug = |axis: usize, track: usize, size: &dyn Fn(usize) -> f64| {
        let fills = |i: usize| if axis == 0 { modes[i].0 } else { modes[i].1 } == SizeMode::Fill;
        let mine: Vec<usize> = (0..kids.len()).filter(|i| cells[*i][axis] == track && cells[*i][axis + 2] == 1).collect();
        let pool: Vec<usize> = mine.iter().copied().filter(|i| !fills(*i)).collect();
        let pool = if pool.is_empty() { mine } else { pool };
        pool.into_iter().map(size).fold(0.0, f64::max)
    };
    let col_w = track_sizes(&cols, inner_w, l.gap, |c| hug(0, c, &|i| own[i].width + extra(i).0));
    let widths: Vec<f64> = (0..kids.len())
        .map(|i| match modes[i].0 {
            SizeMode::Fill => clamp_outer(span(&col_w, cells[i][0], cells[i][2], l.gap), extra(i).0, kids[i].1.item.min_w, kids[i].1.item.max_w),
            _ => own[i].width + extra(i).0,
        })
        .collect();
    // Rows from the children's heights at those widths, then each child's height.
    let tall: Vec<f64> = (0..kids.len()).map(|i| natural(doc, m, kids[i].0, Some((widths[i] - extra(i).0).max(0.0)), None).height + extra(i).1).collect();
    let inner_h = h.map(|v| (v - pt - pb).max(0.0));
    let row_h = track_sizes(&rows, inner_h, l.cross_gap, |r| hug(1, r, &|i| tall[i]));
    let heights: Vec<f64> = (0..kids.len())
        .map(|i| match modes[i].1 {
            SizeMode::Fill => clamp_outer(span(&row_h, cells[i][1], cells[i][3], l.cross_gap), extra(i).1, kids[i].1.item.min_h, kids[i].1.item.max_h),
            _ => tall[i],
        })
        .collect();

    let content_w = span(&col_w, 0, ncols, l.gap);
    let content_h = if nrows == 0 { 0.0 } else { span(&row_h, 0, nrows, l.cross_gap) };
    let width = w.unwrap_or_else(|| clamp(content_w + pl + pr, n.item.min_w, n.item.max_w));
    let height = h.unwrap_or_else(|| clamp(content_h + pt + pb, n.item.min_h, n.item.max_h));
    let placed = (0..kids.len())
        .map(|i| {
            let [c, r, cs, rs] = cells[i];
            let x = pl + span(&col_w, 0, c, l.gap) + if c > 0 { l.gap } else { 0.0 };
            let y = pt + span(&row_h, 0, r, l.cross_gap) + if r > 0 { l.cross_gap } else { 0.0 };
            let dx = main_offset(l.main_align, span(&col_w, c, cs, l.gap) - widths[i]);
            let dy = cross_offset(l.cross_align, span(&row_h, r, rs, l.cross_gap) - heights[i]);
            let (ew, eh) = extra(i);
            let origin = Point::new(x + dx + rooms[i][0], y + dy + rooms[i][1]);
            Placed { id: kids[i].0, origin, size: Size::new(widths[i] - ew, heights[i] - eh), resize: resizable(kids[i].1) }
        })
        .collect();
    Plan { size: Size::new(width, height), kids: placed }
}

// ---- writing a layout ----

/// Lays out auto-layout frame `root` (hugging sides fitted to the content) and everything
/// inside it; changes the document directly.
pub(crate) fn lay_out(doc: &mut Document, m: Option<&TextMeasure>, root: NodeId) {
    let Some(n) = doc.get(root).filter(|n| n.layout.is_some()) else { return };
    let (mw, mh) = modes(doc, root);
    let w = (mw != SizeMode::Hug).then_some(n.size.width);
    let h = (mh != SizeMode::Hug).then_some(n.size.height);
    let plan = compute(doc, m, root, w, h);
    apply(doc, m, root, &plan);
}

/// Writes `plan` for `frame`: its size (absolute children follow their constraints), then
/// each child's place, recursing into nested frames.
fn apply(doc: &mut Document, m: Option<&TextMeasure>, frame: NodeId, plan: &Plan) {
    let Some(old) = doc.get(frame).map(|n| n.size) else { return };
    if plan.size != old {
        if let Some(n) = doc.get_mut(frame) {
            n.size = plan.size;
        }
        structure::follow_resize(doc, frame, old);
    }
    for p in &plan.kids {
        let Some(n) = doc.get(p.id) else { continue };
        let (before, kind, nested) = (n.size, n.kind, n.layout.is_some());
        place(doc, p);
        if p.resize == (true, true) {
            let want = text_mode(modes(doc, p.id));
            if let Some(NodeProps::Text(t)) = doc.get_mut(p.id).map(|n| &mut n.props) {
                t.auto_resize = want;
            }
        }
        let Some(size) = doc.get(p.id).map(|n| n.size) else { continue };
        if nested {
            let sub = compute(doc, m, p.id, Some(size.width), Some(size.height));
            apply(doc, m, p.id, &sub);
        } else if kind == NodeKind::Frame && size != before {
            structure::follow_resize(doc, p.id, before);
            for r in inner_roots(doc, p.id) {
                lay_out(doc, m, r);
            }
        }
    }
}

/// Moves (and where allowed resizes) a child so its bounding box is `p`'s.
fn place(doc: &mut Document, p: &Placed) {
    let Some(n) = doc.get(p.id) else { return };
    let (t, size) = (n.transform, n.size);
    let geometry: Geometry = match diagonal(t).filter(|_| p.resize.0 || p.resize.1) {
        Some((a, d)) => {
            let w = if p.resize.0 { p.size.width / a.abs() } else { size.width };
            let h = if p.resize.1 { p.size.height / d.abs() } else { size.height };
            let c = t.as_coeffs();
            let (tx, ty) = (p.origin.x - (a * w).min(0.0), p.origin.y - (d * h).min(0.0));
            (Affine::new([c[0], c[1], c[2], c[3], tx, ty]), Size::new(w, h))
        }
        None => {
            let d = p.origin - child_box(doc, p.id).origin();
            if d.hypot() < EPS {
                return;
            }
            (Affine::translate(d) * t, size)
        }
    };
    if geometry != (t, size) {
        set_geometry(doc, p.id, geometry);
    }
}

// ---- before / after ----

/// A node's layout-relevant state, to undo a layout pass or a drag preview.
pub(crate) struct Saved {
    id: NodeId,
    geometry: Geometry,
    text: Option<TextProps>,
    state: LayoutState,
}

/// The state of `roots` and everything inside them.
pub(crate) fn snapshot(doc: &Document, roots: &[NodeId]) -> Vec<Saved> {
    let mut out = Vec::new();
    let mut stack: Vec<NodeId> = roots.iter().rev().copied().collect();
    while let Some(id) = stack.pop() {
        let Some(n) = doc.get(id) else { continue };
        let text = match &n.props {
            NodeProps::Text(p) => Some(p.clone()),
            _ => None,
        };
        out.push(Saved { id, geometry: (n.transform, n.size), text, state: (n.layout.clone(), n.item) });
        stack.extend(n.children.iter().rev());
    }
    out
}

/// Puts every saved node back as it was.
pub(crate) fn restore(doc: &mut Document, saved: &[Saved]) {
    for s in saved {
        if doc.get(s.id).is_none() {
            continue;
        }
        set_geometry(doc, s.id, s.geometry);
        set_state(doc, s.id, s.state.clone());
        if let (Some(p), Some(n)) = (&s.text, doc.get_mut(s.id)) {
            n.props = NodeProps::Text(p.clone());
        }
    }
}

/// Undo ops for the saved nodes that changed since `snapshot`; geometry and text of nodes
/// `skip` names are left out (recorded elsewhere).
pub(crate) fn changed_ops(doc: &Document, saved: &[Saved], skip: impl Fn(NodeId) -> bool) -> Vec<Op> {
    let mut ops = Vec::new();
    for s in saved {
        let Some(n) = doc.get(s.id) else { continue };
        if !skip(s.id) {
            let new = (n.transform, n.size);
            if new != s.geometry {
                ops.push(Op::SetGeometry { node: s.id, old: s.geometry, new });
            }
            if let (Some(old), NodeProps::Text(p)) = (&s.text, &n.props) {
                if p != old {
                    ops.push(Op::SetProps { node: s.id, old: NodeProps::Text(old.clone()), new: n.props.clone() });
                }
            }
        }
        let state = (n.layout.clone(), n.item);
        if state != s.state {
            ops.push(Op::SetLayout { node: s.id, old: s.state.clone(), new: state });
        }
    }
    ops
}
