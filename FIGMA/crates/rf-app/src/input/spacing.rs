//! On-canvas padding and gap handles (wave 8): with one auto-layout frame selected and the
//! Select tool on (Design mode), a short bar sits in the middle of each padding band and of
//! each gap between its children. Hovering a bar shows its band and value; dragging it
//! changes that padding or the gap (one undo step; whole units, never below 0). A gap that
//! was spaced out (space between) becomes a fixed gap. Grids show padding bars only.

use super::*;
use kurbo::{Line, ParamCurveNearest};
use rf_model::{LayoutDirection, MainAlign, MAX_LAYOUT_LENGTH};
use rf_scene::world_transform;

/// Length of a handle bar, screen pixels.
const BAR_PX: f64 = 14.0;

/// What a spacing handle changes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Spacing {
    /// Padding of one side: 0 left, 1 top, 2 right, 3 bottom.
    Padding(usize),
    /// The gap between flow children.
    Gap,
}

/// A handle in its frame's coordinates: its band, its bar and the value it shows.
struct Handle {
    which: Spacing,
    band: Rect,
    bar: Line,
    value: f64,
}

impl Input {
    /// The frame whose handles show: the single selected auto-layout frame, with the Select
    /// tool in Design mode.
    fn spacing_frame(&self) -> Option<NodeId> {
        if self.inspect || self.prototype || self.tool != Tool::Select || self.vector_editing().is_some() {
            return None;
        }
        let &[one] = self.editor.selection() else { return None };
        self.editor.doc().get(one)?.layout.as_ref()?;
        Some(one)
    }

    /// `frame`'s handles and its world transform (invertible).
    fn spacing_handles(&self, frame: NodeId) -> Option<(Vec<Handle>, kurbo::Affine)> {
        let doc = self.editor.doc();
        let n = doc.get(frame)?;
        let l = n.layout.as_ref()?;
        let t = world_transform(doc, frame).filter(|t| t.determinant().abs() > 1e-12)?;
        let (w, h) = (n.size.width, n.size.height);
        let [pl, pt, pr, pb] = l.padding;
        let half = self.px_to_world(BAR_PX) / 2.0 / t.determinant().abs().sqrt();
        let upright = |c: Point| Line::new(c - Vec2::new(0.0, half), c + Vec2::new(0.0, half));
        let level = |c: Point| Line::new(c - Vec2::new(half, 0.0), c + Vec2::new(half, 0.0));
        let pad = |i: usize, band: Rect, bar: Line| Handle { which: Spacing::Padding(i), band, bar, value: l.padding[i] };
        let mut out = vec![
            pad(0, Rect::new(0.0, 0.0, pl, h), upright(Point::new(pl / 2.0, h / 2.0))),
            pad(1, Rect::new(0.0, 0.0, w, pt), level(Point::new(w / 2.0, pt / 2.0))),
            pad(2, Rect::new(w - pr, 0.0, w, h), upright(Point::new(w - pr / 2.0, h / 2.0))),
            pad(3, Rect::new(0.0, h - pb, w, h), level(Point::new(w / 2.0, h - pb / 2.0))),
        ];
        if l.direction != LayoutDirection::Grid {
            let horiz = l.direction == LayoutDirection::Horizontal;
            let inv = t.inverse();
            let boxes: Vec<Rect> = n
                .children
                .iter()
                .filter(|c| doc.get(**c).is_some_and(|c| c.visible && !c.item.absolute))
                .filter_map(|c| Some(inv.transform_rect_bbox(node_bounds(doc, *c)?)))
                .collect();
            for p in boxes.windows(2) {
                let (a, b) = (p[0], p[1]);
                // Neighbours in one line (not the first of the next wrapped line).
                let (band, value) = match horiz {
                    true if b.x0 >= a.x1 - 1e-9 => (Rect::new(a.x1, a.y0.min(b.y0), b.x0, a.y1.max(b.y1)), b.x0 - a.x1),
                    false if b.y0 >= a.y1 - 1e-9 => (Rect::new(a.x0.min(b.x0), a.y1, a.x1.max(b.x1), b.y0), b.y0 - a.y1),
                    _ => continue,
                };
                let bar = if horiz { upright(band.center()) } else { level(band.center()) };
                out.push(Handle { which: Spacing::Gap, band, bar, value });
            }
        }
        Some((out, t))
    }

    /// The handle under `world`: its frame, what it changes and its value.
    pub(super) fn spacing_at(&self, world: Point) -> Option<(NodeId, Spacing, f64)> {
        let frame = self.spacing_frame()?;
        let (handles, t) = self.spacing_handles(frame)?;
        let p = t.inverse() * world;
        let tol = self.px_to_world(HIT_PX) / t.determinant().abs().sqrt();
        handles
            .iter()
            .map(|h| (h, h.bar.nearest(p, 1e-9).distance_sq.sqrt()))
            .filter(|(_, d)| *d <= tol)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(h, _)| (frame, h.which, h.value))
    }

    /// A handle drag from `start` to `now` (screen): the new value, applied to `frame`'s
    /// layout (folded into the drag's undo step).
    pub(super) fn spacing_drag(&mut self, frame: NodeId, which: Spacing, value: f64, start: Point, now: Point) {
        let Some(t) = world_transform(self.editor.doc(), frame).filter(|t| t.determinant().abs() > 1e-12) else { return };
        let Some(mut l) = self.editor.doc().get(frame).and_then(|n| n.layout.clone()) else { return };
        let inv = t.inverse();
        let d = inv * self.world(now) - inv * self.world(start);
        let along = match which {
            Spacing::Padding(0) => d.x,
            Spacing::Padding(1) => d.y,
            Spacing::Padding(2) => -d.x,
            Spacing::Padding(_) => -d.y,
            Spacing::Gap if l.direction == LayoutDirection::Vertical => d.y,
            Spacing::Gap => d.x,
        };
        let v = (value + along).round().clamp(0.0, MAX_LAYOUT_LENGTH);
        match which {
            Spacing::Padding(i) => l.padding[i] = v,
            Spacing::Gap => {
                l.gap = v;
                if l.main_align == MainAlign::SpaceBetween {
                    l.main_align = MainAlign::Start;
                }
            }
        }
        self.editor.set_layout(frame, Some(l));
    }

    /// The bars of the selected auto-layout frame; the band and value of the one hovered or
    /// dragged.
    pub(super) fn spacing_marks(&self, o: &mut Overlay, labels: &mut Vec<Label>) {
        let (frame, active) = match self.gesture {
            Gesture::Left { press: Press::Spacing { frame, which, .. }, dragging: true, .. } => (frame, Some(which)),
            Gesture::Idle => match self.spacing_frame() {
                Some(f) => (f, self.spacing_at(self.world(self.cursor)).map(|h| h.1)),
                None => return,
            },
            _ => return,
        };
        let Some((handles, t)) = self.spacing_handles(frame) else { return };
        for h in &handles {
            o.spacing_handles.push(t * h.bar);
            if Some(h.which) == active {
                o.spacing.push(t.transform_rect_bbox(h.band));
                labels.push(Label { at: t * h.band.center(), text: length_text(h.value), kind: LabelKind::Measure });
            }
        }
    }
}
