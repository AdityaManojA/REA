//! Inspect mode on the canvas (wave 5): the canvas only selects, hovers, zooms and pans;
//! moves, drawing tools, text and vector editing and editing keys are refused with a notice.
//! Hovering a layer shows its outline and, while another is selected, the distances between
//! them (and to the frame around the selection); an auto-layout frame under the pointer (or
//! the selected one) shows its padding and gaps.

use super::*;
use rf_scene::measure::layout_spacing;

/// The notice shown when an edit is refused in Inspect mode.
pub const READ_ONLY: &str = "Inspect mode is read-only: press Shift+D to go back to Design to edit";

impl Input {
    /// Turns Inspect mode on or off; any open text edit, pen path, vector edit or gesture
    /// ends first and the Select tool is chosen.
    pub fn set_inspect(&mut self, on: bool) {
        self.end_text_edit();
        self.finish_pen();
        self.leave_vector_edit();
        self.cancel();
        self.tool = Tool::Select;
        self.inspect = on;
        self.hover = None;
        self.notice = None;
    }

    /// Shift+D toggles the mode; in Inspect mode keys that would edit are refused. `None`:
    /// the key goes on as usual.
    pub(super) fn inspect_key(&mut self, key: KeyIn, mods: Mods) -> Option<bool> {
        if key == KeyIn::Char('d') && (mods.ctrl, mods.shift, mods.alt) == (false, true, false) {
            self.set_inspect(!self.inspect);
            return Some(true);
        }
        if !self.inspect {
            return None;
        }
        let plain = !mods.ctrl && !mods.alt;
        let edits = edit_command(key, mods).is_some()
            || matches!(
                key,
                KeyIn::Delete | KeyIn::Left | KeyIn::Right | KeyIn::Up | KeyIn::Down
            )
            || key == KeyIn::Char('a') && plain && mods.shift
            || matches!(key, KeyIn::Char(c) if plain && "frolpt0123456789".contains(c));
        if !edits {
            return None;
        }
        self.notice = Some(READ_ONLY.into());
        Some(true)
    }

    /// A left press in Inspect mode: selects what is under it (Shift adds or removes), or
    /// starts a marquee. Never moves, resizes, draws or drags guides.
    pub(super) fn inspect_press(&mut self, screen: Point, mods: Mods) -> bool {
        let world = self.world(screen);
        let press = match self.target(world, mods.ctrl) {
            Some(id) if self.editor.selection().contains(&id) => Press::Move { reclick: true },
            Some(id) => {
                self.editor.select_ids(&[id], mods.shift);
                Press::Move { reclick: false }
            }
            None => Press::Marquee,
        };
        self.gesture = Gesture::Left {
            start: screen,
            press,
            dragging: false,
            mods,
        };
        true
    }

    /// A double-click in Inspect mode steps into the selected container only.
    pub(super) fn inspect_double_click(&mut self, world: Point) {
        if let Some(child) = self.child_at(world) {
            self.editor.select_ids(&[child], false);
        }
    }

    /// The deepest layer under the pointer changed (Inspect mode): true when it needs a
    /// redraw.
    pub(super) fn inspect_hover(&mut self) -> bool {
        if !self.inspect || self.gesture != Gesture::Idle {
            return false;
        }
        let over = self.canvas.area() <= 0.0 || self.canvas.contains(self.cursor);
        // Measuring needs the layer actually under the pointer, however deep it is.
        let hover = if over {
            self.target(self.world(self.cursor), true)
        } else {
            None
        };
        std::mem::replace(&mut self.hover, hover) != hover
    }

    /// The hovered layer's outline and the padding and gap bands (with their values) of the
    /// auto-layout frame hovered, else the selected one.
    pub(super) fn inspect_marks(&self, o: &mut Overlay, labels: &mut Vec<Label>) {
        if self.gesture != Gesture::Idle {
            return;
        }
        let doc = self.editor.doc();
        let hover = self.hover.filter(|id| doc.get(*id).is_some());
        if let Some(h) = hover.filter(|h| !self.editor.selection().contains(h)) {
            o.hover = node_bounds(doc, h);
        }
        let single = match self.editor.selection() {
            [one] => Some(*one),
            _ => None,
        };
        let frame = hover
            .filter(|h| doc.get(*h).is_some_and(|n| n.layout.is_some()))
            .or(single);
        let Some(s) = frame.and_then(|f| layout_spacing(doc, f)) else {
            return;
        };
        for (r, value) in s
            .padding_rects
            .iter()
            .zip(s.padding.iter().filter(|p| **p > 0.0))
        {
            labels.push(Label {
                at: r.center(),
                text: length_text(*value),
                kind: LabelKind::Measure,
            });
        }
        for (r, len) in &s.gaps {
            labels.push(Label {
                at: r.center(),
                text: length_text(*len),
                kind: LabelKind::Measure,
            });
        }
        o.spacing.extend(s.padding_rects);
        o.spacing.extend(s.gaps.iter().map(|g| g.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rf_model::{AutoLayout, NewNode, NodeKind};

    /// A 200×100 frame at the origin (with `layout`) holding a 20×20 box at (10, 10).
    fn input_with(layout: Option<AutoLayout>) -> (Input, NodeId, NodeId) {
        let mut doc = rf_model::Document::new(1);
        let page = doc.first_page();
        let f = doc
            .insert(
                page,
                0,
                NewNode::new(NodeKind::Frame, "Frame", kurbo::Size::new(200.0, 100.0)),
            )
            .unwrap();
        doc.get_mut(f).unwrap().layout = layout;
        let mut r = NewNode::new(
            NodeKind::RoundedRectangle,
            "Box",
            kurbo::Size::new(20.0, 20.0),
        );
        r.transform = kurbo::Affine::translate((10.0, 10.0));
        r.fills = vec![rf_model::Paint::Solid(rf_model::Color {
            r: 1.0,
            g: 0.0,
            b: 0.0,
            a: 1.0,
        })];
        let r = doc.insert(f, 0, r).unwrap();
        (
            Input::new(
                Editor::new(doc),
                Viewport {
                    pan: Vec2::ZERO,
                    zoom: 1.0,
                },
            ),
            f,
            r,
        )
    }

    fn input() -> (Input, NodeId, NodeId) {
        input_with(None)
    }

    #[test]
    fn inspect_mode_selects_but_never_edits() {
        let (mut i, f, r) = input();
        let m = Mods::default();
        assert!(i.key(KeyIn::Char('d'), Mods { shift: true, ..m }));
        assert!(i.inspect);
        // A click selects; a drag does not move.
        i.pointer_down(Point::new(15.0, 15.0), Button::Left, m);
        i.pointer_move(Point::new(60.0, 60.0));
        i.pointer_up(Point::new(60.0, 60.0), Button::Left);
        assert_eq!(i.editor.selection(), [r]);
        assert!(!i.editor.can_undo(), "nothing moved");
        assert_eq!(i.notice.as_deref(), Some(READ_ONLY));
        // Editing keys and tools are refused; navigation works.
        for k in [
            KeyIn::Delete,
            KeyIn::Left,
            KeyIn::Char('r'),
            KeyIn::Char('5'),
        ] {
            i.key(k, m);
            assert_eq!(i.notice.as_deref(), Some(READ_ONLY), "{k:?}");
        }
        i.key(KeyIn::Char('g'), Mods { ctrl: true, ..m });
        assert_eq!(i.tool, Tool::Select);
        assert!(i.editor.doc().get(r).is_some() && !i.editor.can_undo());
        i.set_tool(Tool::Rectangle);
        assert_eq!(i.tool, Tool::Select);
        i.key(KeyIn::Escape, m);
        assert!(i.editor.selection().is_empty() || i.editor.selection() == [f]);
        // Back to Design: keys edit again.
        i.key(KeyIn::Char('d'), Mods { shift: true, ..m });
        assert!(!i.inspect);
        i.editor.select_ids(&[r], false);
        i.key(KeyIn::Right, m);
        assert!(i.editor.can_undo());
    }

    #[test]
    fn hover_shows_distances_and_auto_layout_spacing() {
        let (mut i, _, r) = input();
        i.set_inspect(true);
        i.editor.select_ids(&[r], false);
        // Over the frame's empty area: the distances from the box to the frame.
        i.pointer_move(Point::new(150.0, 80.0));
        let (o, labels) = i.overlay_and_labels();
        assert_eq!(
            o.hover, None,
            "the frame is the selection's container, hovered as such"
        );
        assert!(
            !o.measures.is_empty() && labels.iter().any(|l| l.text == "10"),
            "{labels:?}"
        );
        let (mut i, f, _) = input_with(Some(AutoLayout {
            gap: 0.0,
            padding: [10.0, 10.0, 0.0, 0.0],
            ..Default::default()
        }));
        i.set_inspect(true);
        i.editor.select_ids(&[f], false);
        let (o, labels) = i.overlay_and_labels();
        assert_eq!(o.spacing.len(), 2, "left and top padding bands");
        assert!(labels.iter().filter(|l| l.text == "10").count() >= 2);
    }

    #[test]
    fn hover_inside_the_selected_frame_measures_the_layer_under_the_pointer() {
        let (mut i, f, r) = input();
        i.set_inspect(true);
        i.editor.select_ids(&[f], false);
        i.pointer_move(Point::new(15.0, 15.0));
        assert_eq!(i.hover, Some(r), "the box inside the frame, not the frame");
        let (o, labels) = i.overlay_and_labels();
        assert!(o.hover.is_some());
        assert!(!o.measures.is_empty(), "distances from the frame to the box");
        assert!(labels.iter().any(|l| l.text == "10"), "{labels:?}");
    }
}
