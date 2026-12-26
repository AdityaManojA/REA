//! Auto layout commands (wave 4, part 1): set a frame's auto layout and a node's layout-item
//! settings, add auto layout to (or wrap) the selection, remove it, reorder by dragging
//! inside an auto-layout frame, and the live preview of resize drags. The layout pass itself
//! is the settle stage `settle::layout`.

use kurbo::{Point, Rect, Size};
use rf_model::{AutoLayout, Document, GridCell, LayoutDirection, LayoutItem, NewNode, NodeId, NodeKind, NodeProps, SizeMode, TextAutoResize};
use rf_scene::{is_artboard, is_page_or_root, world_transform};

use crate::settle::layout::{self as pass, child_box, in_flow, is_layout, Saved};
use crate::{invertible, DragKind, Editor, Op, TextMeasure, EPS};

/// A node's auto layout (frames only) and layout-item settings, as `Op::SetLayout` stores them.
pub(crate) type LayoutState = (Option<AutoLayout>, LayoutItem);

pub(crate) fn set_state(doc: &mut Document, id: NodeId, s: LayoutState) {
    if let Some(n) = doc.get_mut(id) {
        (n.layout, n.item) = s;
    } else {
        debug_assert!(false, "history refers to a missing node");
    }
}

/// Default gap and padding of a new auto layout with nothing to measure them from.
const DEFAULT_SPACING: f64 = 10.0;

/// Rounded to a tenth (spacing guessed from positions).
fn tenth(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

/// Direction and gap that fit boxes already laid out side by side: the axis they spread
/// along most, and their mean spacing on it (at least 0).
fn guess(boxes: &[Rect]) -> (LayoutDirection, f64) {
    let Some(u) = boxes.iter().copied().reduce(|a, b| a.union(b)) else { return (LayoutDirection::Horizontal, DEFAULT_SPACING) };
    let widest = boxes.iter().map(|b| b.width()).fold(0.0, f64::max);
    let tallest = boxes.iter().map(|b| b.height()).fold(0.0, f64::max);
    let horiz = u.width() - widest >= u.height() - tallest;
    let dir = if horiz { LayoutDirection::Horizontal } else { LayoutDirection::Vertical };
    if boxes.len() < 2 {
        return (dir, DEFAULT_SPACING);
    }
    let mut spans: Vec<(f64, f64)> = boxes.iter().map(|b| if horiz { (b.x0, b.x1) } else { (b.y0, b.y1) }).collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let gaps: f64 = spans.windows(2).map(|w| w[1].0 - w[0].1).sum();
    (dir, tenth((gaps / (spans.len() - 1) as f64).max(0.0)))
}

/// Start of `b` along `dir` (to order children for a new layout).
fn start(b: Rect, dir: LayoutDirection) -> f64 {
    match dir {
        LayoutDirection::Horizontal | LayoutDirection::Grid => b.x0,
        LayoutDirection::Vertical => b.y0,
    }
}

/// Lays out every auto-layout frame in `root`'s subtree (outermost first, absolute and nested
/// ones too) as the settle pass would after an edit, writing straight into `doc` without
/// recording anything: for importers that build auto layout before the document reaches an
/// editor.
pub fn lay_out_tree(doc: &mut Document, measure: Option<&TextMeasure>, root: NodeId) {
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        if is_layout(doc, id) && !in_flow(doc, id) {
            pass::lay_out(doc, measure, id);
        }
        stack.extend(doc.children(id).iter().rev());
    }
}

/// A resize drag inside auto layout: the trees it previews from their state at drag start.
pub(crate) struct Preview {
    roots: Vec<NodeId>,
    saved: Vec<Saved>,
    /// The dragged nodes and their bounding-box sizes at drag start.
    targets: Vec<(NodeId, Size)>,
}

impl Preview {
    /// For a resize of `ids`: the auto-layout trees they sit in or contain. None when there
    /// are none.
    pub(crate) fn new(doc: &Document, ids: &[NodeId]) -> Option<Preview> {
        let mut roots = Vec::new();
        for &id in ids {
            let parent = doc.get(id).and_then(|n| n.parent);
            let mine = [parent, Some(id)].into_iter().flatten().filter(|c| is_layout(doc, *c)).map(|c| pass::outer_root(doc, c));
            for r in mine.chain(pass::inner_roots(doc, id)) {
                if !roots.contains(&r) {
                    roots.push(r);
                }
            }
        }
        if roots.is_empty() {
            return None;
        }
        let saved = pass::snapshot(doc, &roots);
        let targets = ids.iter().map(|id| (*id, child_box(doc, *id).size())).collect();
        Some(Preview { roots, saved, targets })
    }

    /// Back to the state at drag start.
    pub(crate) fn restore(&self, doc: &mut Document) {
        pass::restore(doc, &self.saved);
    }

    /// After the drag has set the targets' geometry: a side the drag resized becomes fixed
    /// (it was hugging or filling), then the trees are laid out.
    pub(crate) fn run(&self, doc: &mut Document, m: Option<&TextMeasure>) {
        for (id, orig) in &self.targets {
            let now = child_box(doc, *id).size();
            let Some(n) = doc.get_mut(*id) else { continue };
            if (now.width - orig.width).abs() > EPS {
                n.item.size_h = SizeMode::Fixed;
            }
            if (now.height - orig.height).abs() > EPS {
                n.item.size_v = SizeMode::Fixed;
            }
        }
        for r in &self.roots {
            pass::lay_out(doc, m, *r);
        }
    }

    /// What the preview changed, as undo ops (the targets' own geometry is recorded by the drag).
    pub(crate) fn changed_ops(&self, doc: &Document) -> Vec<Op> {
        pass::changed_ops(doc, &self.saved, |id| self.targets.iter().any(|t| t.0 == id))
    }
}

impl Editor {
    /// How `id` sizes its sides (horizontal, vertical) in auto layout: `Hug` for an
    /// auto-layout frame that asks for it and for auto-sizing text, `Fill` inside an
    /// auto-layout frame, else `Fixed`. None for an unknown id.
    pub fn layout_modes(&self, id: NodeId) -> Option<(SizeMode, SizeMode)> {
        self.doc.get(id).map(|_| pass::modes(&self.doc, id))
    }

    /// The cell a child of a grid sits in now: its own, or the free one it was given. None
    /// outside a grid's flow.
    pub fn grid_cell(&self, id: NodeId) -> Option<GridCell> {
        let n = self.doc.get(self.doc.get(id)?.parent?)?;
        let l = n.layout.as_ref().filter(|l| l.direction == LayoutDirection::Grid)?;
        let kids: Vec<NodeId> = n.children.iter().copied().filter(|c| self.doc.get(*c).is_some_and(|k| k.visible && !k.item.absolute)).collect();
        let i = kids.iter().position(|c| *c == id)?;
        let items: Vec<Option<GridCell>> = kids.iter().map(|c| self.doc.get(*c).and_then(|k| k.item.cell)).collect();
        let [c, r, cs, rs] = pass::grid_cells(&items, l.columns.len()).0[i].map(|v| u16::try_from(v).ok());
        Some(GridCell { column: c?, row: r?, column_span: cs?, row_span: rs? })
    }

    /// True when `id`'s parent is an auto-layout frame (it may fill, be absolute, ...).
    pub fn in_auto_layout(&self, id: NodeId) -> bool {
        self.doc.get(id).and_then(|n| n.parent).is_some_and(|p| is_layout(&self.doc, p))
    }

    /// Sets or removes frame `id`'s auto layout (one undo step; children are laid out in the
    /// same step; removing keeps every position). False (no step) when unchanged, `id` is not
    /// a frame, the layout is invalid, or while busy.
    pub fn set_layout(&mut self, id: NodeId, layout: Option<AutoLayout>) -> bool {
        self.set_layouts(&[(id, layout)])
    }

    /// `set_layout` for several frames as one step (folds into an open property-edit
    /// session, see `begin_paint_edit`). Nothing changes when any entry is refused.
    pub fn set_layouts(&mut self, changes: &[(NodeId, Option<AutoLayout>)]) -> bool {
        if self.busy() {
            return false;
        }
        let mut ops = Vec::new();
        for (id, layout) in changes {
            let Some(n) = self.doc.get(*id) else { return false };
            if n.kind != NodeKind::Frame || is_page_or_root(&self.doc, *id) || layout.as_ref().is_some_and(|l| !l.is_valid()) {
                return false;
            }
            if n.layout != *layout {
                ops.push(Op::SetLayout { node: *id, old: (n.layout.clone(), n.item), new: (layout.clone(), n.item) });
            }
        }
        self.commit_layout_ops(ops)
    }

    /// Sets how `id` sizes itself in auto layout. `item.size_h` / `size_v` are the sizing
    /// asked for (as `layout_modes` reports it): for text, `Hug` sets its auto-resize mode
    /// (width hugging = auto width, height only = auto height) and is stored as `Fixed`.
    /// One undo step; false (no step) when unchanged, invalid (`LayoutItem::is_valid`),
    /// `id` is unknown, the root or a page, or while busy.
    pub fn set_item(&mut self, id: NodeId, item: LayoutItem) -> bool {
        self.set_items(&[(id, item)])
    }

    /// `set_item` for several nodes as one step (folds into an open property-edit session).
    /// Nothing changes when any entry is refused.
    pub fn set_items(&mut self, changes: &[(NodeId, LayoutItem)]) -> bool {
        if self.busy() || changes.iter().any(|(id, item)| !item.is_valid() || is_page_or_root(&self.doc, *id) || self.doc.get(*id).is_none()) {
            return false;
        }
        let mut ops = Vec::new();
        for &(id, asked) in changes {
            let Some(n) = self.doc.get(id) else { continue };
            let mut item = asked;
            if let NodeProps::Text(p) = &n.props {
                let fixed = |m: SizeMode| if m == SizeMode::Hug { SizeMode::Fixed } else { m };
                (item.size_h, item.size_v) = (fixed(asked.size_h), fixed(asked.size_v));
                let mode = pass::text_mode((asked.size_h, asked.size_v));
                if mode != p.auto_resize {
                    let mut new = p.clone();
                    new.auto_resize = mode;
                    // Outside auto layout nothing else measures the box: fit it here.
                    let size = match self.text_measure.as_ref().filter(|_| !self.in_auto_layout(id)) {
                        Some(m) if mode == TextAutoResize::WidthAndHeight => m(&new, None),
                        Some(m) if mode == TextAutoResize::Height => Size::new(n.size.width, m(&new, Some(n.size.width)).height),
                        _ => n.size,
                    };
                    if size != n.size && size.width.is_finite() && size.height.is_finite() {
                        ops.push(Op::SetGeometry { node: id, old: (n.transform, n.size), new: (n.transform, size) });
                    }
                    ops.push(Op::SetProps { node: id, old: n.props.clone(), new: NodeProps::Text(new) });
                }
            }
            if item != n.item {
                ops.push(Op::SetLayout { node: id, old: (n.layout.clone(), n.item), new: (n.layout.clone(), item) });
            }
        }
        self.commit_layout_ops(ops)
    }

    /// Applies `ops` (not yet applied) and commits them as a property edit.
    fn commit_layout_ops(&mut self, ops: Vec<Op>) -> bool {
        if ops.is_empty() {
            return false;
        }
        for op in &ops {
            op.apply(&mut self.doc);
        }
        self.commit_property(ops);
        true
    }

    /// Shift+A. One frame without auto layout: gives it one fitted to its children (they are
    /// ordered along it by position; it hugs them, padding and gap as they sit now). Else
    /// wraps the selected layers (same parent) in a new auto-layout frame that hugs them,
    /// placed where the front-most of them was, and selects it. One undo step; the frame, or
    /// None when the selection cannot be wrapped or while busy.
    pub fn add_layout_selection(&mut self) -> Option<NodeId> {
        if self.busy() {
            return None;
        }
        let ids = self.top_level_selection();
        if let [one] = ids[..] {
            if self.doc.get(one).is_some_and(|n| n.kind == NodeKind::Frame && n.layout.is_none()) {
                return self.layout_frame(one);
            }
        }
        self.wrap_in_layout(ids)
    }

    fn layout_frame(&mut self, frame: NodeId) -> Option<NodeId> {
        let n = self.doc.get(frame)?;
        let flow: Vec<NodeId> = n.children.iter().copied().filter(|c| self.doc.get(*c).is_some_and(|k| k.visible && !k.item.absolute)).collect();
        let boxes: Vec<Rect> = flow.iter().map(|c| child_box(&self.doc, *c)).collect();
        let (direction, gap) = guess(&boxes);
        let (mut layout, mut item) = (AutoLayout { direction, gap, ..Default::default() }, n.item);
        let size = n.size;
        match boxes.iter().copied().reduce(|a, b| a.union(b)) {
            Some(u) => {
                layout.padding = [u.x0, u.y0, size.width - u.x1, size.height - u.y1].map(|v| tenth(v.max(0.0)));
                (item.size_h, item.size_v) = (SizeMode::Hug, SizeMode::Hug);
            }
            None => layout.padding = [DEFAULT_SPACING; 4],
        }
        // Children in the order they sit along the new direction (the others keep their slots).
        let slots: Vec<usize> = n.children.iter().enumerate().filter(|(_, c)| flow.contains(c)).map(|(i, _)| i).collect();
        let mut sorted: Vec<(NodeId, Rect)> = flow.iter().copied().zip(boxes).collect();
        sorted.sort_by(|a, b| start(a.1, direction).total_cmp(&start(b.1, direction)));
        let mut target = n.children.clone();
        for (slot, (id, _)) in slots.into_iter().zip(&sorted) {
            target[slot] = *id;
        }
        let mut ops = Vec::new();
        for (i, id) in target.iter().enumerate() {
            if self.doc.children(frame).get(i) != Some(id) {
                ops.extend(self.reparent_ops(*id, frame, i).unwrap_or_default());
            }
        }
        let old = self.doc.get(frame).map(|n| (n.layout.clone(), n.item))?;
        let op = Op::SetLayout { node: frame, old, new: (Some(layout), item) };
        op.apply(&mut self.doc);
        ops.push(op);
        let sel = self.selection.clone();
        self.commit(ops, sel.clone(), sel);
        Some(frame)
    }

    fn wrap_in_layout(&mut self, mut ids: Vec<NodeId>) -> Option<NodeId> {
        let parent = self.doc.get(*ids.first()?)?.parent?;
        if ids.iter().any(|id| self.doc.get(*id).and_then(|n| n.parent) != Some(parent) || is_page_or_root(&self.doc, *id)) {
            return None;
        }
        world_transform(&self.doc, parent).filter(|a| invertible(*a))?;
        let boxes: Vec<Rect> = ids.iter().map(|id| child_box(&self.doc, *id)).collect();
        let u = boxes.iter().copied().reduce(|a, b| a.union(b))?;
        let (direction, gap) = guess(&boxes);
        let pos = |doc: &Document, id: &NodeId| doc.children(parent).iter().position(|c| c == id).unwrap_or(0);
        let top = ids.iter().map(|id| pos(&self.doc, id)).max()?;
        let mut order: Vec<(NodeId, Rect)> = ids.iter().copied().zip(boxes).collect();
        order.sort_by(|a, b| start(a.1, direction).total_cmp(&start(b.1, direction)));
        ids = order.into_iter().map(|(id, _)| id).collect();
        let mut new = NewNode::new(NodeKind::Frame, self.next_default_name("Frame"), Size::new(u.width().max(EPS), u.height().max(EPS)));
        new.transform = kurbo::Affine::translate(u.origin().to_vec2());
        let frame = self.doc.insert(parent, top + 1, new).ok()?;
        // Like an artboard drawn with the Frame tool when it lands on the page.
        let artboard = is_artboard(&self.doc, frame);
        if let Some(n) = self.doc.get_mut(frame) {
            n.layout = Some(AutoLayout { direction, gap, ..Default::default() });
            (n.item.size_h, n.item.size_v) = (SizeMode::Hug, SizeMode::Hug);
            if artboard {
                n.fills.push(rf_model::Paint::Solid(rf_model::Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 }));
            }
        }
        let mut ops = vec![Op::Insert { nodes: self.doc.get(frame).cloned().into_iter().collect(), index: top + 1 }];
        for (k, id) in ids.iter().enumerate() {
            ops.extend(self.reparent_ops(*id, frame, k).unwrap_or_default());
        }
        let before = std::mem::replace(&mut self.selection, vec![frame]);
        self.commit(ops, before, vec![frame]);
        Some(frame)
    }

    /// Removes auto layout from every selected frame that has one; positions stay. One undo
    /// step; false when none had it, or while busy.
    pub fn remove_layout_selection(&mut self) -> bool {
        let frames: Vec<(NodeId, Option<AutoLayout>)> = self.selection.iter().filter(|id| is_layout(&self.doc, **id)).map(|id| (*id, None)).collect();
        !frames.is_empty() && self.set_layouts(&frames)
    }

    /// `end_drag_at` with free movement (Ctrl): no reordering by auto layout; a layer that
    /// ends up in an auto-layout frame's flow becomes absolute there, where it was dropped.
    pub fn end_drag_free_at(&mut self, world: Point) {
        self.finish_drag(Some((world, true)));
    }

    /// While layers are being moved over an auto-layout frame (the one they would be dropped
    /// into, `drop_parent_at`): the insertion line where they would go, as a world rectangle
    /// (zero width or height when the frame is not rotated). None otherwise, also for
    /// absolute layers.
    pub fn layout_drop_hint(&self, world: Point) -> Option<Rect> {
        let drag = self.drag.as_ref().filter(|d| matches!(d.kind, DragKind::Move))?;
        let ids: Vec<NodeId> = drag.targets.iter().map(|t| t.id).collect();
        let frame = self.layout_drop_target(&ids, world)?;
        let (_, a, b) = self.drop_slot(frame, world, &ids)?;
        Some(world_transform(&self.doc, frame)?.transform_rect_bbox(Rect::from_points(a, b)))
    }

    /// The auto-layout frame `ids` dropped at `world` reorder into, if any: never for
    /// artboards or absolute layers.
    fn layout_drop_target(&self, ids: &[NodeId], world: Point) -> Option<NodeId> {
        let ok = ids.iter().all(|id| !is_artboard(&self.doc, *id) && self.doc.get(*id).is_some_and(|n| !n.item.absolute));
        let target = self.drop_parent_at(world, ids);
        (ok && is_layout(&self.doc, target)).then_some(target)
    }

    /// Where layers dropped at `world` go in auto-layout frame `frame` (`moving` left out):
    /// before which flow child (None = after the last) and the insertion line's two ends in
    /// the frame's coordinates.
    fn drop_slot(&self, frame: NodeId, world: Point, moving: &[NodeId]) -> Option<(Option<NodeId>, Point, Point)> {
        let doc = &self.doc;
        let n = doc.get(frame)?;
        let l = n.layout.as_ref()?;
        // Worked out for a row; a column's coordinates are swapped in and out. Grids fill
        // row by row like a wrapping row.
        let horiz = l.direction != LayoutDirection::Vertical;
        let wrap = l.wraps() || l.direction == LayoutDirection::Grid;
        let pt_ = |q: Point| if horiz { q } else { Point::new(q.y, q.x) };
        let rect = |r: Rect| if horiz { r } else { Rect::new(r.y0, r.x0, r.y1, r.x1) };
        let p = pt_(world_transform(doc, frame).filter(|w| invertible(*w))?.inverse() * world);
        let sibs: Vec<(NodeId, Rect)> = n.children.iter().filter(|c| !moving.contains(c) && in_flow(doc, **c)).map(|c| (*c, rect(child_box(doc, *c)))).collect();
        let before = |b: &Rect| if wrap { b.y1 <= p.y || (b.y0 <= p.y && b.center().x < p.x) } else { b.center().x < p.x };
        let k = sibs.iter().take_while(|(_, b)| before(b)).count();
        let [pl, pt, pr, pb] = if horiz { l.padding } else { [l.padding[1], l.padding[0], l.padding[3], l.padding[2]] };
        let s = if horiz { n.size } else { Size::new(n.size.height, n.size.width) };
        let (w, h, half) = (s.width, s.height, l.gap / 2.0);
        let prev = k.checked_sub(1).and_then(|i| sibs.get(i)).map(|s| s.1);
        let next = sibs.get(k).map(|s| s.1);
        // Along the main axis: between the neighbours (or beside the one there is); across:
        // the inner side, or the neighbour's line when wrapping.
        let (at, row) = match (prev, next) {
            (Some(a), Some(b)) if !wrap || a.y1 > b.y0 => ((a.x1 + b.x0) / 2.0, a.union(b)),
            (_, Some(b)) => (b.x0 - half, b),
            (Some(a), None) => (a.x1 + half, a),
            (None, None) => (pl, Rect::new(pl, pt, w - pr, h - pb)),
        };
        let (a, b) = if wrap { (Point::new(at, row.y0), Point::new(at, row.y1)) } else { (Point::new(at, pt), Point::new(at, (h - pb).max(pt))) };
        Some((sibs.get(k).map(|s| s.0), pt_(a), pt_(b)))
    }

    /// The ops of dropping moved layers `ids` at `world`: into an auto-layout frame at the
    /// place under the pointer, else into the frame under the pointer as for any drop. With
    /// `free`, auto layout does not reorder: layers left in a flow become absolute.
    pub(crate) fn layout_drop_ops(&mut self, ids: &[NodeId], world: Point, free: bool) -> Vec<Op> {
        if let Some(frame) = self.layout_drop_target(ids, world).filter(|_| !free) {
            let Some((anchor, _, _)) = self.drop_slot(frame, world, ids) else { return Vec::new() };
            let mut order = ids.to_vec();
            let index_in_parent = |doc: &Document, id: &NodeId| doc.get(*id).and_then(|n| n.parent).and_then(|p| doc.children(p).iter().position(|c| c == id));
            order.sort_by_key(|id| index_in_parent(&self.doc, id));
            let mut ops = Vec::new();
            for id in order {
                let rest: Vec<NodeId> = self.doc.children(frame).iter().copied().filter(|c| *c != id).collect();
                let index = anchor.and_then(|a| rest.iter().position(|c| *c == a)).unwrap_or(rest.len());
                ops.extend(self.reparent_ops(id, frame, index).unwrap_or_default());
            }
            return ops;
        }
        let mut ops = self.drop_ops(ids, world);
        if free {
            for &id in ids {
                let Some(n) = self.doc.get(id).filter(|_| in_flow(&self.doc, id)) else { continue };
                let old = (n.layout.clone(), n.item);
                let new = (n.layout.clone(), LayoutItem { absolute: true, ..n.item });
                set_state(&mut self.doc, id, new.clone());
                ops.push(Op::SetLayout { node: id, old, new });
            }
        }
        ops
    }
}

