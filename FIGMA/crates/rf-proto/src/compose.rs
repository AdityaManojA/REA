//! What the presenter shows at one moment, as a small document of its own: the screen and
//! overlays copied from the play document at their places in screen space (the screen's
//! top-left at 0,0), with scroll offsets applied (fixed layers moved above the content,
//! sticky ones stopped at the frame's edge), transitions placed and smart-animate tweens
//! worked out. The renderer draws it like any page, and hit-testing reads it, so input
//! always meets what is drawn.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use kurbo::{Affine, Point, Rect, Size, Vec2};
use rf_model::{
    Color, Document, NewNode, Node, NodeId, NodeKind, NodeProps, Overflow, Paint, ScrollBehavior,
};

/// Scroll offsets per scrolling frame (play ids): how far its content has moved up / left.
pub type Scroll = BTreeMap<NodeId, Vec2>;

/// A top-level frame of some document, drawn at `at` (its top-left, screen space).
#[derive(Clone, Copy)]
pub struct Shot<'a> {
    pub doc: &'a Document,
    pub root: NodeId,
    pub at: Vec2,
    pub opacity: f64,
    pub scroll: &'a Scroll,
}

/// Which part of the play state a frame on screen is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    Screen,
    /// Index in the overlay stack (0 = bottom).
    Overlay(usize),
}

/// One thing drawn, back to front.
pub enum Part<'a> {
    /// A frame as it plays: it takes input as `layer`.
    Frame(Shot<'a>, Layer),
    /// Drawn only (a screen on its way out).
    Ghost(Shot<'a>),
    /// Smart animate `p` of the way from `from` to `to`: matched layers tween, the rest
    /// dissolve. Takes input as `layer` (the `to` side).
    Smart {
        from: Shot<'a>,
        to: Shot<'a>,
        p: f64,
        layer: Layer,
    },
    /// A plain rectangle (device bodies, overlay backgrounds).
    Rect {
        rect: Rect,
        radius: f64,
        color: Color,
    },
}

/// The composed document and how its layers map back to the play document.
pub struct Display {
    pub doc: Document,
    pub page: NodeId,
    /// Display id → play id, for frames that take input.
    source: HashMap<NodeId, NodeId>,
    /// Play id → display id.
    shown: HashMap<NodeId, NodeId>,
    /// Frames that take input, back to front.
    layers: Vec<(NodeId, Layer)>,
}

impl Display {
    /// Composes `parts`, back to front.
    pub fn new(parts: &[Part<'_>]) -> Display {
        let doc = Document::new(1);
        let page = doc.first_page();
        let mut b = Builder {
            d: Display {
                doc,
                page,
                source: HashMap::new(),
                shown: HashMap::new(),
                layers: Vec::new(),
            },
            images: BTreeSet::new(),
        };
        for part in parts {
            match part {
                Part::Frame(s, layer) => {
                    if let Some(root) = b.root(s, true) {
                        b.d.layers.push((root, *layer));
                    }
                }
                Part::Ghost(s) => _ = b.root(s, false),
                Part::Smart { from, to, p, layer } => {
                    if let Some(root) = b.smart(from, to, *p) {
                        b.d.layers.push((root, *layer));
                    }
                }
                Part::Rect {
                    rect,
                    radius,
                    color,
                } => b.rect(*rect, *radius, *color),
            }
        }
        b.d
    }

    /// The play id of display node `id` (frames that take input only).
    pub fn source(&self, id: NodeId) -> Option<NodeId> {
        self.source.get(&id).copied()
    }

    /// Screen-space bounds of play node `id` as drawn.
    pub fn bounds_of(&self, id: NodeId) -> Option<Rect> {
        rf_scene::node_bounds(&self.doc, *self.shown.get(&id)?)
    }

    /// The input-taking frame on top at `p`.
    pub fn layer_at(&self, p: Point) -> Option<Layer> {
        self.layers
            .iter()
            .rev()
            .find(|(root, _)| {
                rf_scene::world_bounds(&self.doc, *root).is_some_and(|b| b.contains(p))
            })
            .map(|(_, l)| *l)
    }

    /// The play ids of the visible layers under `p`, front to back, in the top-most frame
    /// holding `p` (a frame above hides those below it). Clipped parts are not hit.
    pub fn hits(&self, p: Point) -> Vec<NodeId> {
        let Some(&(root, _)) = self.layers.iter().rev().find(|(root, _)| {
            rf_scene::world_bounds(&self.doc, *root).is_some_and(|b| b.contains(p))
        }) else {
            return Vec::new();
        };
        let mut order = Vec::new();
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            let Some(n) = self.doc.get(id).filter(|n| n.visible) else {
                continue;
            };
            order.push(id);
            stack.extend(n.children.iter().rev());
        }
        order
            .into_iter()
            .rev()
            .filter(|id| self.contains(*id, p))
            .filter_map(|id| self.source(id))
            .collect()
    }

    fn contains(&self, id: NodeId, p: Point) -> bool {
        let Some(n) = self.doc.get(id) else {
            return false;
        };
        if rf_scene::clipped_out(&self.doc, id, p) {
            return false;
        }
        if n.kind == NodeKind::Group {
            return rf_scene::node_bounds(&self.doc, id).is_some_and(|b| b.contains(p));
        }
        let Some(t) =
            rf_scene::world_transform(&self.doc, id).filter(|t| t.determinant().abs() > 1e-12)
        else {
            return false;
        };
        let local = t.inverse() * p;
        // Thin layers (lines) get a little room.
        let r = Rect::from_origin_size(Point::ZERO, n.size);
        let slack = if n.size.width < 4.0 || n.size.height < 4.0 {
            2.0
        } else {
            0.0
        };
        r.inflate(slack, slack).contains(local)
    }
}

struct Builder {
    d: Display,
    images: BTreeSet<rf_model::ImageId>,
}

/// How a child of a scrolling frame is shifted by the frame's offset.
fn child_shift(parent: &Node, child: &Node, scroll: &Scroll) -> Vec2 {
    if parent.kind != NodeKind::Frame || parent.proto.overflow == Overflow::None {
        return Vec2::ZERO;
    }
    let Some(off) = scroll.get(&parent.id) else {
        return Vec2::ZERO;
    };
    match child.proto.scroll {
        ScrollBehavior::Scrolls => -*off,
        ScrollBehavior::Fixed => Vec2::ZERO,
        ScrollBehavior::Sticky => {
            let b = child
                .transform
                .transform_rect_bbox(Rect::from_origin_size(Point::ZERO, child.size));
            -Vec2::new(off.x.min(b.x0.max(0.0)), off.y.min(b.y0.max(0.0)))
        }
    }
}

/// A node's children in drawing order: fixed children of a scrolling frame after the rest.
fn draw_children(doc: &Document, n: &Node) -> Vec<NodeId> {
    let fixed = |c: &NodeId| {
        n.kind == NodeKind::Frame
            && n.proto.overflow != Overflow::None
            && doc
                .get(*c)
                .is_some_and(|c| c.proto.scroll == ScrollBehavior::Fixed)
    };
    let (mut rest, top): (Vec<NodeId>, Vec<NodeId>) =
        n.children.iter().copied().partition(|c| !fixed(c));
    rest.extend(top);
    rest
}

impl Builder {
    /// Inserts a copy of `node` (no children) under `parent` at `index` (end when `None`).
    fn insert(
        &mut self,
        src: &Document,
        node: &Node,
        parent: NodeId,
        index: Option<usize>,
    ) -> Option<NodeId> {
        let at = index
            .unwrap_or(usize::MAX)
            .min(self.d.doc.children(parent).len());
        let id = self
            .d
            .doc
            .insert(parent, at, NewNode::new(node.kind, "", Size::ZERO))
            .ok()?;
        for img in node.image_refs() {
            if self.images.insert(img.clone()) {
                if let Some(blob) = src.image(img) {
                    _ = self.d.doc.add_image(blob.clone());
                }
            }
        }
        let mut n = node.clone();
        n.id = id;
        n.parent = Some(parent);
        n.children = Vec::new();
        *self.d.doc.get_mut(id)? = n;
        Some(id)
    }

    /// Copies `id`'s subtree from `src` under `parent`; `hook` sees each copy (display id,
    /// source id) after its children are in. Children of scrolling frames are shifted.
    fn copy(
        &mut self,
        src: &Document,
        id: NodeId,
        parent: NodeId,
        index: Option<usize>,
        scroll: &Scroll,
        hook: &mut dyn FnMut(&mut Builder, NodeId, NodeId),
    ) -> Option<NodeId> {
        let node = src.get(id)?;
        let new = self.insert(src, node, parent, index)?;
        for c in draw_children(src, node) {
            let Some(child) = src.get(c) else { continue };
            let shift = child_shift(node, child, scroll);
            if let Some(cn) = self.copy(src, c, new, None, scroll, hook) {
                if shift != Vec2::ZERO {
                    if let Some(n) = self.d.doc.get_mut(cn) {
                        n.transform = Affine::translate(shift) * n.transform;
                    }
                }
            }
        }
        hook(self, new, id);
        Some(new)
    }

    fn place_root(&mut self, id: NodeId, at: Vec2, opacity: f64) {
        if let Some(n) = self.d.doc.get_mut(id) {
            n.transform = Affine::translate(at);
            n.opacity = (f64::from(n.opacity) * opacity).clamp(0.0, 1.0) as f32;
        }
    }

    fn root(&mut self, s: &Shot<'_>, input: bool) -> Option<NodeId> {
        let page = self.d.page;
        let mut map = Vec::new();
        let root = self.copy(s.doc, s.root, page, None, s.scroll, &mut |_, d, src| {
            map.push((d, src))
        })?;
        self.place_root(root, s.at, s.opacity);
        if input {
            for (d, src) in map {
                self.d.source.insert(d, src);
                self.d.shown.insert(src, d);
            }
        }
        Some(root)
    }

    fn rect(&mut self, rect: Rect, radius: f64, color: Color) {
        let mut n = NewNode::new(NodeKind::RoundedRectangle, "", rect.size());
        n.transform = Affine::translate(rect.origin().to_vec2());
        n.props = NodeProps::RoundedRect { radii: [radius; 4] };
        n.fills = vec![Paint::Solid(color)];
        let page = self.d.page;
        let at = self.d.doc.children(page).len();
        _ = self.d.doc.insert(page, at, n);
    }

    fn smart(&mut self, from: &Shot<'_>, to: &Shot<'_>, p: f64) -> Option<NodeId> {
        let mut pairs = HashMap::new();
        match_trees(from.doc, from.root, to.doc, to.root, &mut pairs);
        let matched_from: HashSet<NodeId> = pairs.values().copied().collect();
        let page = self.d.page;
        let mut copies = Vec::new();
        let root = self.copy(to.doc, to.root, page, None, to.scroll, &mut |_, d, src| {
            copies.push((d, src))
        })?;
        let fade_in = p.clamp(0.0, 1.0);
        for &(d, t) in &copies {
            self.d.source.insert(d, t);
            self.d.shown.insert(t, d);
            match pairs.get(&t) {
                Some(&f) => {
                    let (Some(fnode), Some(dnode)) = (from.doc.get(f), self.d.doc.get_mut(d))
                    else {
                        continue;
                    };
                    let ft = if f == from.root {
                        Affine::translate(from.at)
                    } else {
                        effective(from.doc, fnode, from.scroll)
                    };
                    if t == to.root {
                        dnode.transform = Affine::translate(to.at);
                    }
                    tween(dnode, fnode, ft, p);
                }
                None => {
                    // Fade only the top-most unmatched layer: its children fade with it.
                    let parent_matched = to
                        .doc
                        .get(t)
                        .and_then(|n| n.parent)
                        .is_some_and(|q| pairs.contains_key(&q));
                    if parent_matched {
                        if let Some(n) = self.d.doc.get_mut(d) {
                            n.opacity = (f64::from(n.opacity) * fade_in) as f32;
                        }
                    }
                }
            }
        }
        // Outgoing layers with no match fade out inside their matched parent.
        let display_of: HashMap<NodeId, NodeId> = copies.iter().map(|(d, t)| (*t, *d)).collect();
        let mut orphans = Vec::new();
        for (&t, &f) in &pairs {
            let Some(fnode) = from.doc.get(f) else {
                continue;
            };
            for (i, c) in fnode.children.iter().enumerate() {
                if !matched_from.contains(c) {
                    if let Some(d) = display_of.get(&t) {
                        orphans.push((*d, *c, f, i));
                    }
                }
            }
        }
        orphans.sort_by_key(|(d, c, _, i)| (*d, *i, *c));
        for (d, c, f, i) in orphans {
            let (Some(fnode), Some(cnode)) = (from.doc.get(f), from.doc.get(c)) else {
                continue;
            };
            let shift = child_shift(fnode, cnode, from.scroll);
            if let Some(new) = self.copy(from.doc, c, d, Some(i), from.scroll, &mut |_, _, _| {}) {
                if let Some(n) = self.d.doc.get_mut(new) {
                    n.transform = Affine::translate(shift) * n.transform;
                    n.opacity = (f64::from(n.opacity) * (1.0 - fade_in)) as f32;
                }
            }
        }
        self.place_root_opacity(root, to.opacity);
        Some(root)
    }

    fn place_root_opacity(&mut self, id: NodeId, opacity: f64) {
        if let Some(n) = self.d.doc.get_mut(id) {
            n.opacity = (f64::from(n.opacity) * opacity).clamp(0.0, 1.0) as f32;
        }
    }
}

/// A node's transform in its parent as drawn (with its scroll shift).
fn effective(doc: &Document, n: &Node, scroll: &Scroll) -> Affine {
    let shift = n
        .parent
        .and_then(|p| doc.get(p))
        .map_or(Vec2::ZERO, |p| child_shift(p, n, scroll));
    Affine::translate(shift) * n.transform
}

/// Pairs layers of `t`'s tree (`td`) with those of `f`'s tree (`fd`) by name and place: the
/// roots pair, then the k-th child named N of a pair pairs with the k-th child named N of its
/// partner. `out`: to id → from id.
pub fn match_trees(
    fd: &Document,
    f: NodeId,
    td: &Document,
    t: NodeId,
    out: &mut HashMap<NodeId, NodeId>,
) {
    out.insert(t, f);
    let (Some(fnode), Some(tnode)) = (fd.get(f), td.get(t)) else {
        return;
    };
    let mut used: HashMap<&str, usize> = HashMap::new();
    for tc in &tnode.children {
        let Some(tn) = td.get(*tc) else { continue };
        let k = used.entry(tn.name.as_str()).or_insert(0);
        let found = fnode
            .children
            .iter()
            .filter(|c| fd.get(**c).is_some_and(|n| n.name == tn.name))
            .nth(*k);
        *k += 1;
        if let Some(fc) = found {
            match_trees(fd, *fc, td, *tc, out);
        }
    }
}

fn lerp(a: f64, b: f64, p: f64) -> f64 {
    a + (b - a) * p
}

fn lerp_color(a: Color, b: Color, p: f64) -> Color {
    let l = |x: f32, y: f32| (lerp(f64::from(x), f64::from(y), p) as f32).clamp(0.0, 1.0);
    Color {
        r: l(a.r, b.r),
        g: l(a.g, b.g),
        b: l(a.b, b.b),
        a: l(a.a, b.a),
    }
}

fn lerp_paint(a: &Paint, b: &mut Paint, p: f64) {
    if let (Paint::Solid(x), Paint::Solid(y)) = (a, &mut *b) {
        *y = lerp_color(*x, *y, p);
    }
}

/// Rotation, then translation, interpolated; the destination's scale and skew kept.
fn lerp_affine(a: Affine, b: Affine, p: f64) -> Affine {
    let angle = |m: Affine| m.as_coeffs()[1].atan2(m.as_coeffs()[0]);
    let (aa, ab) = (angle(a), angle(b));
    let mut d = ab - aa;
    while d > std::f64::consts::PI {
        d -= std::f64::consts::TAU;
    }
    while d < -std::f64::consts::PI {
        d += std::f64::consts::TAU;
    }
    let turn = aa + d * p - ab;
    let linear = Affine::rotate(turn) * b.with_translation(Vec2::ZERO);
    let (ta, tb) = (a.translation(), b.translation());
    linear.with_translation(Vec2::new(lerp(ta.x, tb.x, p), lerp(ta.y, tb.y, p)))
}

/// `d` (the destination's values) moved back toward `f`'s, `p` of the way from `f` (with
/// transform `ft`) to `d`: position, rotation, size, opacity, solid fills and strokes,
/// stroke widths and corner radii. Other properties show the destination's.
pub(crate) fn tween(d: &mut Node, f: &Node, ft: Affine, p: f64) {
    d.transform = lerp_affine(ft, d.transform, p);
    d.size = Size::new(
        lerp(f.size.width, d.size.width, p).max(0.0),
        lerp(f.size.height, d.size.height, p).max(0.0),
    );
    d.opacity = lerp(f64::from(f.opacity), f64::from(d.opacity), p).clamp(0.0, 1.0) as f32;
    if f.fills.len() == d.fills.len() {
        for (a, b) in f.fills.iter().zip(d.fills.iter_mut()) {
            lerp_paint(a, b, p);
        }
    }
    if f.strokes.len() == d.strokes.len() {
        for (a, b) in f.strokes.iter().zip(d.strokes.iter_mut()) {
            lerp_paint(&a.paint, &mut b.paint, p);
            b.width = lerp(a.width, b.width, p).max(0.0);
        }
    }
    if let (NodeProps::RoundedRect { radii: a }, NodeProps::RoundedRect { radii: b }) =
        (&f.props, &mut d.props)
    {
        for (x, y) in a.iter().zip(b.iter_mut()) {
            *y = lerp(*x, *y, p).max(0.0);
        }
    }
}

#[cfg(test)]
#[path = "compose_tests.rs"]
mod tests;
