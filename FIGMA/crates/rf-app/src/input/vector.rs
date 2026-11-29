//! The pen tool and vector edit mode on the canvas. Self-contained: `Input` hands presses,
//! moves, releases and keys here first; they act only while the pen is the tool or a vector
//! node is being edited, and otherwise fall through (return `None`).

use kurbo::{Affine, Point, Vec2};
use rf_editor::{Part, Pen, PenPress, PointRef, VectorPath};
use rf_model::{NodeId, NodeKind};
use rf_render::VectorMarks;
use rf_scene::{hit_test_in, world_transform};

use super::{Button, Input, KeyIn, Mods, Tool, CLICK_SLOP_PX, HANDLE_GRAB_PX};

/// The pen's and vector edit mode's state.
#[derive(Debug, Default)]
pub struct VectorState {
    pen: Pen,
    /// A pen press in progress: where it started (screen).
    pen_down: Option<Point>,
    edit: Option<Edit>,
}

/// Vector edit mode on one node.
#[derive(Debug)]
struct Edit {
    node: NodeId,
    selected: Vec<PointRef>,
    drag: Option<Drag>,
}

/// A press on a point or handle in edit mode.
#[derive(Debug)]
struct Drag {
    start: Point,
    grab: (PointRef, Part),
    /// The path at the press, in world space, and the node's local and world transforms.
    path: VectorPath,
    local: Affine,
    world: Affine,
    moved: bool,
}

impl Input {
    /// The node in vector edit mode, if any (edit mode ends when the node is gone, is no
    /// longer the only selection or is on another page).
    pub fn vector_editing(&self) -> Option<NodeId> {
        let e = self.vector.edit.as_ref()?;
        let ed = &self.editor;
        let ok = ed.selection() == [e.node]
            && ed.doc().get(e.node).is_some_and(|n| n.kind == NodeKind::Vector)
            && rf_scene::page_of(ed.doc(), e.node) == Some(ed.current_page());
        ok.then_some(e.node)
    }

    /// A pen path is being drawn.
    pub fn pen_active(&self) -> bool {
        self.vector.pen.is_active()
    }

    /// Enters vector edit mode on `id` (a vector node, selected alone). False otherwise.
    pub fn edit_vector(&mut self, id: NodeId) -> bool {
        if self.editor.vector_path(id).is_none() {
            return false;
        }
        self.editor.select_ids(&[id], false);
        self.vector.edit = Some(Edit { node: id, selected: Vec::new(), drag: None });
        true
    }

    /// Leaves vector edit mode (the node stays selected).
    pub fn leave_vector_edit(&mut self) {
        if self.vector.edit.as_ref().is_some_and(|e| e.drag.as_ref().is_some_and(|d| d.moved)) {
            self.editor.end_paint_edit();
        }
        self.vector.edit = None;
    }

    /// A new document: drops the pen's path in progress and edit mode (nothing is committed).
    pub fn forget_vector_state(&mut self) {
        self.vector = VectorState::default();
    }

    /// Commits the pen's open path (if it has two points) and goes back to Select.
    pub fn finish_pen(&mut self) {
        self.vector.pen_down = None;
        if let Some(path) = self.vector.pen.finish() {
            self.editor.add_vector(&path);
            self.tool = Tool::Select;
        }
    }

    /// Double-click (or Enter) on the single selected vector at `world`: edit its points.
    pub(super) fn enter_vector_edit_at(&mut self, world: Option<Point>) -> bool {
        let &[one] = self.editor.selection() else { return false };
        if let Some(w) = world {
            let hit = hit_test_in(self.editor.doc(), self.editor.current_page(), w, self.px_to_world(super::HIT_PX));
            if hit != Some(one) {
                return false;
            }
        }
        self.edit_vector(one)
    }

    /// The edited path in world space with the node's local and world transforms.
    fn edited_path(&self, id: NodeId) -> Option<(VectorPath, Affine, Affine)> {
        let (path, local) = self.editor.vector_path(id)?;
        let world = world_transform(self.editor.doc(), id).filter(|w| w.determinant().abs() > 1e-12)?;
        Some((path.transformed(world), local, world))
    }

    /// Stores `path` (world space) for the node whose transforms were `local` and `world`.
    fn store(&mut self, id: NodeId, path: &VectorPath, local: Affine, world: Affine) {
        let back = path.transformed(world.inverse());
        if back.len() < 2 {
            self.editor.delete_selection();
            self.vector.edit = None;
            return;
        }
        self.editor.set_vector_path(id, local, &back.to_bez());
    }

    pub(super) fn vector_down(&mut self, screen: Point, world: Point, mods: Mods) -> Option<bool> {
        if self.tool == Tool::Pen {
            self.leave_vector_edit();
            match self.vector.pen.press(world, self.px_to_world(HANDLE_GRAB_PX)) {
                PenPress::Added | PenPress::Closing => self.vector.pen_down = Some(screen),
                PenPress::Finish => self.finish_pen(),
            }
            return Some(true);
        }
        if self.pen_active() {
            self.finish_pen();
        }
        let id = self.vector_editing()?;
        let (path, local, w) = self.edited_path(id)?;
        let tol = self.px_to_world(HANDLE_GRAB_PX);
        let edit = self.vector.edit.as_mut()?;
        edit.selected.retain(|r| path.anchor(*r).is_some());
        let shown = path.shown_handles(&edit.selected);
        let grab = match path.hit(world, tol, &shown) {
            Some(g) => g,
            None => match path.hit_segment(world, tol) {
                // A click on a segment adds a point there (one undo step) and grabs it.
                Some(seg) => {
                    let mut p = path.clone();
                    let r = p.insert(seg)?;
                    self.store(id, &p, local, w);
                    let (path, local, w) = self.edited_path(id)?;
                    let edit = self.vector.edit.as_mut()?;
                    edit.selected = vec![r];
                    edit.drag = Some(Drag { start: world, grab: (r, Part::Anchor), path, local, world: w, moved: false });
                    return Some(true);
                }
                // Clicking away leaves edit mode; the press goes on as a normal one.
                None => {
                    self.leave_vector_edit();
                    return None;
                }
            },
        };
        let edit = self.vector.edit.as_mut()?;
        if grab.1 == Part::Anchor {
            match (mods.shift, edit.selected.contains(&grab.0)) {
                (true, true) => edit.selected.retain(|r| *r != grab.0),
                (true, false) => edit.selected.push(grab.0),
                (false, true) => {}
                (false, false) => edit.selected = vec![grab.0],
            }
        }
        edit.drag = Some(Drag { start: world, grab, path, local, world: w, moved: false });
        Some(true)
    }

    pub(super) fn vector_move(&mut self, screen: Point) -> Option<bool> {
        if let Some(start) = self.vector.pen_down {
            if (screen - start).hypot() > CLICK_SLOP_PX {
                let w = self.world(screen);
                self.vector.pen.drag(w);
            }
            return Some(true);
        }
        if self.pen_active() && self.tool == Tool::Pen {
            return Some(true);
        }
        let world = self.world(screen);
        let alt = self.mods.alt;
        let id = self.vector.edit.as_ref().map(|e| e.node)?;
        let edit = self.vector.edit.as_mut()?;
        let selected = edit.selected.clone();
        let d = edit.drag.as_mut()?;
        if !d.moved {
            if (self.view.to_affine() * world - self.view.to_affine() * d.start).hypot() <= CLICK_SLOP_PX {
                return Some(false);
            }
            d.moved = true;
            self.editor.begin_paint_edit();
        }
        let d = self.vector.edit.as_ref()?.drag.as_ref()?;
        let delta: Vec2 = world - d.start;
        let mut p = d.path.clone();
        let (r, part) = d.grab;
        match part {
            Part::Anchor => p.move_anchors(&selected, delta),
            Part::In | Part::Out => {
                let a = d.path.anchor(r)?;
                let h = if part == Part::In { a.h_in } else { a.h_out };
                p.move_handle(r, part, h? + delta, alt);
            }
        }
        let (local, w) = (d.local, d.world);
        self.store(id, &p, local, w);
        Some(true)
    }

    pub(super) fn vector_up(&mut self, screen: Point, button: Button) -> Option<bool> {
        if button != Button::Left {
            return None;
        }
        if self.vector.pen_down.take().is_some() {
            if let Some(path) = self.vector.pen.release() {
                self.editor.add_vector(&path);
                self.tool = Tool::Select;
            }
            return Some(true);
        }
        let d = self.vector.edit.as_mut()?.drag.take()?;
        if d.moved {
            self.editor.end_paint_edit();
        } else if d.grab.1 == Part::Anchor && self.double_click(screen) {
            // Double-click on a point: corner <-> smooth.
            let id = self.vector_editing()?;
            let mut p = d.path.clone();
            p.toggle_smooth(d.grab.0);
            self.store(id, &p, d.local, d.world);
        }
        Some(true)
    }

    /// The window lost focus or Esc cancelled a gesture: a press in progress ends here.
    pub(super) fn vector_cancel(&mut self) {
        self.vector.pen_down = None;
        self.vector.pen.cancel_press();
        if let Some(d) = self.vector.edit.as_mut().and_then(|e| e.drag.take()) {
            if d.moved {
                self.editor.end_paint_edit();
            }
        }
    }

    /// Keys of the pen (Enter / Escape finish, Backspace and Ctrl+Z remove the last point)
    /// and of edit mode (Escape / Enter leave, Delete removes the selected points).
    pub(super) fn vector_key(&mut self, key: KeyIn, mods: Mods) -> Option<bool> {
        if self.pen_active() {
            match key {
                KeyIn::Enter | KeyIn::Escape => self.finish_pen(),
                KeyIn::Delete => _ = self.vector.pen.pop(),
                KeyIn::Char('z') if mods.ctrl && !mods.shift => _ = self.vector.pen.pop(),
                // Any other key (another tool, a command) first commits the path.
                _ => {
                    self.finish_pen();
                    return None;
                }
            }
            return Some(true);
        }
        let id = self.vector_editing()?;
        match key {
            KeyIn::Escape | KeyIn::Enter => self.leave_vector_edit(),
            KeyIn::Delete => {
                let (mut path, local, w) = self.edited_path(id)?;
                let selected = std::mem::take(&mut self.vector.edit.as_mut()?.selected);
                if !selected.is_empty() {
                    path.delete(&selected);
                    self.store(id, &path, local, w);
                }
            }
            _ => return None,
        }
        Some(true)
    }

    /// The overlay marks: the pen's path with the next segment to the cursor, or the edited
    /// path with its points and the handles of the selected ones.
    pub(super) fn vector_marks(&self) -> Option<VectorMarks> {
        if self.pen_active() {
            let anchors: Vec<(Point, bool)> = self.vector.pen.anchors().iter().map(|a| (a.p, false)).collect();
            let handles = self.vector.pen.anchors().iter().flat_map(|a| [a.h_in, a.h_out].into_iter().flatten().map(move |h| (a.p, h))).collect();
            return Some(VectorMarks { path: self.vector.pen.preview(self.world(self.cursor)), anchors, handles });
        }
        let id = self.vector_editing()?;
        let (path, _, _) = self.edited_path(id)?;
        let selected = &self.vector.edit.as_ref()?.selected;
        let anchors = path.refs().filter_map(|r| Some((path.anchor(r)?.p, selected.contains(&r)))).collect();
        let handles = path.shown_handles(selected).into_iter().filter_map(|(r, _, h)| Some((path.anchor(r)?.p, h))).collect();
        Some(VectorMarks { path: path.to_bez(), anchors, handles })
    }
}

#[cfg(test)]
#[path = "vector_tests.rs"]
mod tests;
