//! Prototype editing on the canvas (wave 6), while the Prototype tab is shown: each
//! interaction's connection drawn from its layer to its destination, the handle on the
//! selected layer that is dragged onto a frame to connect it ("on click → navigate to",
//! instant; onto another variant of its set: "change to"), dragging the end of a selected
//! layer's connection to re-target it (onto empty canvas: removes it), picking a destination
//! for the Prototype panel with a click, and the flows' labelled badges.

use super::*;
use rf_editor::{change_to_targets, destinations, set_destination};
use rf_model::Interaction;
use rf_render::{
    connect_handle, connection_ends, Connection, ProtoMarks, CONNECT_HANDLE_OFFSET_PX,
    CONNECT_HANDLE_PX,
};

/// Grab distance around a connection's end, screen pixels.
const END_GRAB_PX: f64 = 7.0;

/// A destination to set by clicking a frame on the canvas: destination `dest` (numbered as
/// `rf_editor::destinations` does) of interaction `interaction` of each of `ids`.
#[derive(Debug, Clone, PartialEq)]
pub struct Pick {
    pub ids: Vec<NodeId>,
    pub interaction: usize,
    pub dest: usize,
}

/// A connection being dragged from layer `from`: a new one, or the end of destination `k` of
/// interaction `i` of `from`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ConnDrag {
    from: NodeId,
    existing: Option<(usize, usize)>,
    /// The pointer, world space.
    at: Point,
}

/// The canvas side of prototype editing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProtoState {
    drag: Option<ConnDrag>,
    /// Waiting for a click on a frame (the panel's "pick on canvas").
    pub pick: Option<Pick>,
}

impl Input {
    /// Shows or hides the Prototype tab's canvas marks; any connection drag or pick ends.
    pub fn set_prototype(&mut self, on: bool) {
        self.prototype = on;
        self.proto = ProtoState::default();
    }

    /// Starts waiting for a click on the frame to use as a destination.
    pub fn start_pick(&mut self, pick: Pick) {
        self.proto.pick = Some(pick);
        self.notice = Some("Click a frame to use as the destination (Esc cancels)".into());
    }

    /// The single selected layer that can start a connection.
    fn connect_source(&self) -> Option<NodeId> {
        match self.editor.selection() {
            [one] if !is_page_or_root(self.editor.doc(), *one) => Some(*one),
            _ => None,
        }
    }

    /// The frame a connection from `from` dropped at `world` lands on: another variant of
    /// its set, else the top-most frame directly on the current page (not `from` itself).
    fn drop_target(&self, from: NodeId, world: Point) -> Option<NodeId> {
        let doc = self.editor.doc();
        let inside =
            |id: &NodeId| *id != from && node_bounds(doc, *id).is_some_and(|b| b.contains(world));
        if let Some(v) = change_to_targets(doc, from).into_iter().find(inside) {
            return Some(v);
        }
        let page = self.editor.current_page();
        doc.children(page)
            .iter()
            .rev()
            .copied()
            .filter(|id| {
                doc.get(*id)
                    .is_some_and(|n| n.kind == rf_model::NodeKind::Frame && n.visible)
            })
            .find(inside)
    }

    /// A left press in the Prototype tab: a pick, the connect handle or a connection's end.
    /// `None`: the press goes on as usual.
    pub(super) fn proto_press(&mut self, screen: Point) -> Option<bool> {
        if !self.prototype || self.inspect {
            return None;
        }
        let world = self.world(screen);
        if let Some(pick) = self.proto.pick.take() {
            self.notice = None;
            let to = pick
                .ids
                .first()
                .and_then(|from| self.drop_target(*from, world));
            if let Some(to) = to {
                self.set_destinations(&pick.ids, pick.interaction, pick.dest, Some(to));
            }
            return Some(true);
        }
        let from = self.connect_source()?;
        let doc = self.editor.doc();
        let b = node_bounds(doc, from)?;
        let handle =
            self.view.to_affine() * connect_handle(b) + Vec2::new(CONNECT_HANDLE_OFFSET_PX, 0.0);
        if (handle - screen).hypot() <= CONNECT_HANDLE_PX + 2.0 {
            self.proto.drag = Some(ConnDrag {
                from,
                existing: None,
                at: world,
            });
            return Some(true);
        }
        let list = &doc.get(from)?.proto.interactions;
        for (i, inter) in list.iter().enumerate() {
            for (k, to) in destinations(inter).into_iter().enumerate() {
                let Some(tb) = node_bounds(doc, to) else {
                    continue;
                };
                let end = self.view.to_affine() * connection_ends(b, tb).1;
                if (end - screen).hypot() <= END_GRAB_PX {
                    self.proto.drag = Some(ConnDrag {
                        from,
                        existing: Some((i, k)),
                        at: world,
                    });
                    return Some(true);
                }
            }
        }
        None
    }

    /// The pointer moved while a connection is dragged.
    pub(super) fn proto_move(&mut self, screen: Point) -> Option<bool> {
        let at = self.world(screen);
        let d = self.proto.drag.as_mut()?;
        d.at = at;
        Some(true)
    }

    /// The button went up while a connection is dragged: connect, re-target or remove.
    pub(super) fn proto_release(&mut self) -> Option<bool> {
        let d = self.proto.drag.take()?;
        let to = self.drop_target(d.from, d.at);
        let r = match (d.existing, to) {
            (None, Some(to)) => self.editor.connect(d.from, to).map(drop),
            (None, None) => Ok(()),
            (Some((i, k)), to) => self
                .set_destinations(&[d.from], i, k, to)
                .map_or(Ok(()), Err),
        };
        if let Err(e) = r {
            self.notice = Some(format!("Prototype: {e}"));
        }
        Some(true)
    }

    /// Points destination `k` of interaction `i` of each of `ids` at `to` (`None` removes
    /// it), one undo step; the error, if refused.
    fn set_destinations(
        &mut self,
        ids: &[NodeId],
        i: usize,
        k: usize,
        to: Option<NodeId>,
    ) -> Option<rf_editor::ProtoError> {
        let doc = self.editor.doc();
        let mut edits = Vec::new();
        for id in ids {
            let mut list: Vec<Interaction> = doc.get(*id)?.proto.interactions.clone();
            let Some(inter) = list.get_mut(i) else {
                continue;
            };
            if !set_destination(inter, k, to) {
                continue;
            }
            if inter.actions.is_empty() {
                list.remove(i);
            }
            edits.push((*id, list));
        }
        let r = self.editor.set_interactions_of(edits).err();
        if let Some(e) = &r {
            self.notice = Some(format!("Prototype: {e}"));
        }
        r
    }

    /// Esc while picking or dragging a connection: stop. True when something was cancelled.
    pub(super) fn proto_cancel(&mut self) -> bool {
        let busy = self.proto.drag.is_some() || self.proto.pick.is_some();
        self.proto = ProtoState::default();
        busy
    }

    /// The connections on the current page (the selected layers' highlighted), the connect
    /// handle, the dragged connection; each flow's badge goes to `labels`.
    pub(super) fn proto_marks(&self, labels: &mut Vec<Label>) -> ProtoMarks {
        let doc = self.editor.doc();
        let selection = self.editor.selection();
        let mut m = ProtoMarks::default();
        let mut stack = doc.children(self.editor.current_page()).to_vec();
        while let Some(id) = stack.pop() {
            let Some(n) = doc.get(id) else { continue };
            stack.extend(n.children.iter().copied());
            if n.proto.interactions.is_empty() || !n.visible {
                continue;
            }
            let Some(from) = node_bounds(doc, id) else {
                continue;
            };
            let highlighted = selection.contains(&id);
            for inter in &n.proto.interactions {
                for to in destinations(inter) {
                    if let Some(to) = node_bounds(doc, to) {
                        m.connections.push(Connection {
                            from,
                            to,
                            highlighted,
                        });
                    }
                }
            }
        }
        if self.proto.drag.is_none() {
            m.handle = self
                .connect_source()
                .and_then(|id| node_bounds(doc, id))
                .map(connect_handle);
        }
        if let Some(d) = self.proto.drag {
            let from = node_bounds(doc, d.from).unwrap_or(Rect::from_origin_size(d.at, (0.0, 0.0)));
            m.dragging = Some((from, d.at));
            m.target = self
                .drop_target(d.from, d.at)
                .and_then(|t| node_bounds(doc, t));
        }
        if let Some(page) = doc.get(self.editor.current_page()) {
            for f in &page.proto.flows {
                let Some(b) = node_bounds(doc, f.start) else {
                    continue;
                };
                let text = format!("Start: {}", f.name);
                let half = (text.chars().count() as f64 * 3.0 + 8.0) / self.view.zoom;
                labels.push(Label {
                    at: Point::new(b.x0 + half, b.y0 - 28.0 / self.view.zoom),
                    text,
                    kind: LabelKind::Flow,
                });
            }
        }
        m
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rf_model::{NewNode, NodeKind, ProtoAction};

    /// Screens A (0..100) and B (200..300) and a button in A at (10, 10).
    fn input() -> (Input, NodeId, NodeId, NodeId) {
        let mut doc = rf_model::Document::new(1);
        let page = doc.first_page();
        let frame = |doc: &mut rf_model::Document, x: f64, name: &str| {
            let mut n = NewNode::new(NodeKind::Frame, name, kurbo::Size::new(100.0, 100.0));
            n.transform = kurbo::Affine::translate((x, 0.0));
            doc.insert(page, doc.children(page).len(), n).unwrap()
        };
        let a = frame(&mut doc, 0.0, "A");
        let b = frame(&mut doc, 200.0, "B");
        let mut r = NewNode::new(
            NodeKind::RoundedRectangle,
            "Button",
            kurbo::Size::new(20.0, 20.0),
        );
        r.transform = kurbo::Affine::translate((10.0, 10.0));
        let button = doc.insert(a, 0, r).unwrap();
        let mut i = Input::new(
            Editor::new(doc),
            Viewport {
                pan: Vec2::ZERO,
                zoom: 1.0,
            },
        );
        i.set_prototype(true);
        (i, a, b, button)
    }

    fn drag(i: &mut Input, from: Point, to: Point) {
        i.pointer_down(from, Button::Left, Mods::default());
        i.pointer_move(to);
        i.pointer_up(to, Button::Left);
    }

    #[test]
    fn dragging_the_handle_onto_a_frame_connects_and_dragging_the_end_retargets_or_removes() {
        let (mut i, a, b, button) = input();
        i.editor.select_ids(&[button], false);
        let handle = Point::new(30.0 + CONNECT_HANDLE_OFFSET_PX, 20.0);
        assert!(i.overlay().proto.unwrap().handle.is_some());
        // Dropped on empty canvas: nothing.
        drag(&mut i, handle, Point::new(150.0, 300.0));
        assert!(!i.editor.can_undo());
        drag(&mut i, handle, Point::new(250.0, 50.0));
        let list = &i.editor.doc().get(button).unwrap().proto.interactions;
        assert_eq!(list.len(), 1);
        assert!(matches!(list[0].actions[0], ProtoAction::Navigate { to, .. } if to == b));
        assert_eq!(i.editor.selection(), [button], "the selection stays");
        let o = i.overlay().proto.unwrap();
        assert_eq!(o.connections.len(), 1);
        assert!(o.connections[0].highlighted);
        // The end sits on B's left edge; dragged onto A it re-targets.
        let end = connection_ends(
            Rect::new(10.0, 10.0, 30.0, 30.0),
            Rect::new(200.0, 0.0, 300.0, 100.0),
        )
        .1;
        drag(&mut i, end, Point::new(50.0, 90.0));
        assert_eq!(
            destinations(&i.editor.doc().get(button).unwrap().proto.interactions[0]),
            vec![a]
        );
        // Off any frame: removed.
        let end = connection_ends(
            Rect::new(10.0, 10.0, 30.0, 30.0),
            Rect::new(0.0, 0.0, 100.0, 100.0),
        )
        .1;
        drag(&mut i, end, Point::new(150.0, 300.0));
        assert!(i
            .editor
            .doc()
            .get(button)
            .unwrap()
            .proto
            .interactions
            .is_empty());
        assert_eq!(i.editor.selection(), [button]);
        // Not in the Design tab.
        i.set_prototype(false);
        assert!(i.overlay().proto.is_none());
    }

    #[test]
    fn a_pick_sets_the_destination_and_flows_show_badges() {
        let (mut i, a, b, button) = input();
        i.editor.connect(button, b).unwrap();
        i.start_pick(Pick {
            ids: vec![button],
            interaction: 0,
            dest: 0,
        });
        i.pointer_down(Point::new(50.0, 50.0), Button::Left, Mods::default());
        i.pointer_up(Point::new(50.0, 50.0), Button::Left);
        assert_eq!(
            destinations(&i.editor.doc().get(button).unwrap().proto.interactions[0]),
            vec![a]
        );
        assert!(i.proto.pick.is_none());
        let page = i.editor.current_page();
        i.editor
            .add_flow(page, a, Some("Onboarding".into()))
            .unwrap();
        let (_, labels) = i.overlay_and_labels();
        assert!(
            labels
                .iter()
                .any(|l| l.text == "Start: Onboarding" && l.kind == LabelKind::Flow),
            "{labels:?}"
        );
        // Esc cancels a pick.
        i.start_pick(Pick {
            ids: vec![button],
            interaction: 0,
            dest: 0,
        });
        i.key(KeyIn::Escape, Mods::default());
        assert!(i.proto.pick.is_none());
    }
}
