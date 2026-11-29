//! "Use as mask": a layer whose outline clips the siblings above it (see `rf_scene::masks_of`).

use rf_model::{NodeId, NodeKind, NodeProps};
use rf_scene::{is_artboard, is_page_or_root};

use crate::{Editor, Op, ShapeError};

impl Editor {
    /// Whether `id` can be a mask: a shape, vector or image layer (not an artboard, group,
    /// frame, line or text, whose outline is not what they show).
    pub fn can_be_mask(&self, id: NodeId) -> Result<(), ShapeError> {
        let n = self.doc.get(id).ok_or(ShapeError::Unavailable)?;
        if is_page_or_root(&self.doc, id) || is_artboard(&self.doc, id) {
            return Err(ShapeError::Artboard);
        }
        if matches!(n.kind, NodeKind::Group | NodeKind::Frame) || matches!(n.props, NodeProps::Line | NodeProps::Text(_)) {
            return Err(ShapeError::NotAShape);
        }
        Ok(())
    }

    /// Turns "use as mask" on or off for every node of `ids` as one undo step. Ok(false)
    /// when nothing changes; nothing changes on an error (turning it off is always allowed).
    pub fn set_mask(&mut self, ids: &[NodeId], on: bool) -> Result<bool, ShapeError> {
        if self.busy() {
            return Err(ShapeError::Unavailable);
        }
        if ids.is_empty() {
            return Err(ShapeError::NothingSelected);
        }
        let mut ops = Vec::new();
        for &id in ids {
            let n = self.doc.get(id).ok_or(ShapeError::Unavailable)?;
            let old = (n.clips_content, n.constraints, n.is_mask);
            if old.2 == on {
                continue;
            }
            if on {
                self.can_be_mask(id)?;
            }
            ops.push(Op::SetStructure { node: id, old, new: (old.0, old.1, on) });
        }
        let changed = !ops.is_empty();
        for op in &ops {
            op.apply(&mut self.doc);
        }
        let sel = self.selection.clone();
        self.commit(ops, sel.clone(), sel);
        Ok(changed)
    }

    /// The context-menu and palette toggle: the selection becomes masks unless all of it
    /// already is, then none of it is.
    pub fn toggle_mask_selection(&mut self) -> Result<bool, ShapeError> {
        let ids = self.top_level_selection();
        let all = !ids.is_empty() && ids.iter().all(|id| self.doc.get(*id).is_some_and(|n| n.is_mask));
        self.set_mask(&ids, !all)
    }
}
