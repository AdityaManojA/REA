//! Frame structure in the right panel: clip content and constraints in Properties, and
//! moving layers by dragging their rows in the Layers list.

use super::*;
use crate::layers::{drop_place, zone, Zone};
use rf_model::{Constraint, Constraints};

/// A change to the layer tree's structure.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StructureEdit {
    Clip { id: NodeId, on: bool },
    Constraints { id: NodeId, constraints: Constraints },
    /// A row dropped in the layers list: `id` to child `index` of `parent` (as
    /// `Editor::move_node` counts it).
    Move { id: NodeId, parent: NodeId, index: usize },
}

impl StructureEdit {
    /// One undo step; false when nothing changed.
    pub fn apply(self, ed: &mut Editor) -> bool {
        match self {
            StructureEdit::Clip { id, on } => ed.set_clips_content(id, on),
            StructureEdit::Constraints { id, constraints } => ed.set_constraints(id, constraints),
            StructureEdit::Move { id, parent, index } => ed.move_node(id, parent, index),
        }
    }
}

const HORIZONTAL: [&str; 5] = ["Left", "Right", "Left & right", "Center", "Scale"];
const VERTICAL: [&str; 5] = ["Top", "Bottom", "Top & bottom", "Center", "Scale"];

/// The frame a node's constraints refer to: its nearest frame ancestor (through groups).
fn parent_frame(doc: &rf_model::Document, id: NodeId) -> Option<NodeId> {
    let mut cur = doc.get(id)?.parent;
    while let Some(p) = cur.and_then(|p| doc.get(p)) {
        match p.kind {
            NodeKind::Frame => return Some(p.id),
            NodeKind::Group => cur = p.parent,
            _ => return None,
        }
    }
    None
}

/// For one selected layer: "Clip content" (frames) and its constraints (inside a frame).
pub(super) fn structure_section(ui: &mut Ui, m: &Model, out: &mut Vec<Action>) {
    let &[id] = m.editor.selection() else { return };
    let doc = m.editor.doc();
    let Some(n) = doc.get(id) else { return };
    if n.kind == NodeKind::Frame {
        let mut on = n.clips_content;
        let r = ui.checkbox(&mut on, "Clip content").on_hover_text("Show the frame's layers only inside the frame");
        test_rect(ui, "clip content", r.rect);
        if r.changed() {
            out.push(Action::Structure(StructureEdit::Clip { id, on }));
        }
    }
    if parent_frame(doc, id).is_none() {
        return;
    }
    let c = n.constraints;
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Constraints").color(TEXT_WEAK)).on_hover_text("How the layer follows its frame when the frame is resized");
        for (axis, names, current) in [("h", HORIZONTAL, c.horizontal), ("v", VERTICAL, c.vertical)] {
            let key = format!("constraint {axis}");
            let idx = Constraint::ALL.iter().position(|k| *k == current).unwrap_or(0);
            let combo = egui::ComboBox::from_id_salt(("rf-constraint", axis, id)).width(84.0).selected_text(names[idx]).show_ui(ui, |ui| {
                for (k, name) in Constraint::ALL.into_iter().zip(names) {
                    let r = ui.selectable_label(k == current, name);
                    test_rect(ui, &format!("{key} {name}"), r.rect);
                    if r.clicked() && k != current {
                        let constraints = if axis == "h" { Constraints { horizontal: k, ..c } } else { Constraints { vertical: k, ..c } };
                        out.push(Action::Structure(StructureEdit::Constraints { id, constraints }));
                    }
                }
            });
            test_rect(ui, &key, combo.response.rect);
        }
    });
}

/// Memory key of the row being dragged in the layers list.
fn drag_key() -> egui::Id {
    egui::Id::unique("rf-layer-drag")
}

/// Starts a row drag when `resp` (the row of `id`) starts being dragged.
pub(super) fn drag_source(ui: &Ui, id: NodeId, resp: &egui::Response) {
    if resp.drag_started() {
        ui.data_mut(|d| d.insert_temp(drag_key(), id));
    }
}

/// While a row is dragged: shows where it would go (a line between rows, or the row it
/// would go into, outlined); on release sends the move. Refused places show nothing.
pub(super) fn layer_drop(ui: &Ui, doc: &rf_model::Document, rows: &[Row], rects: &[Rect], out: &mut Vec<Action>) {
    for (i, r) in rects.iter().enumerate() {
        test_rect(ui, &format!("layer {i}"), *r);
    }
    let Some(dragged) = ui.data(|d| d.get_temp::<NodeId>(drag_key())) else { return };
    let (pos, released) = ui.input(|i| (i.pointer.latest_pos(), !i.pointer.primary_down()));
    let place = pos.and_then(|p| {
        let i = rects.iter().position(|r| r.y_range().contains(p.y))?;
        let z = zone(rows[i].kind, (p.y - rects[i].top()) / rects[i].height().max(1.0));
        drop_place(doc, dragged, &rows[i], z).map(|place| (i, z, place))
    });
    if released {
        ui.data_mut(|d| d.remove::<NodeId>(drag_key()));
        if let Some((_, _, (parent, index))) = place {
            out.push(Action::Structure(StructureEdit::Move { id: dragged, parent, index }));
        }
        return;
    }
    let Some((i, z, _)) = place else { return };
    let r = rects[i];
    let x = r.left() + 4.0 + rows[i].depth as f32 * INDENT;
    let p = ui.painter();
    let stroke = Stroke::new(2.0, ACCENT);
    match z {
        Zone::Into => _ = p.rect_stroke(r, 2.0, stroke, StrokeKind::Inside),
        Zone::Below if doc.children(rows[i].id).is_empty() => _ = p.line_segment([Pos2::new(x, r.bottom()), Pos2::new(r.right(), r.bottom())], stroke),
        // Below a row whose children follow it: into it, on top (in front).
        Zone::Below => _ = p.line_segment([Pos2::new(x + INDENT, r.bottom()), Pos2::new(r.right(), r.bottom())], stroke),
        Zone::Above => _ = p.line_segment([Pos2::new(x, r.top()), Pos2::new(r.right(), r.top())], stroke),
    }
}
