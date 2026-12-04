//! The settle pass (wave 4): after every edit, before its undo step is recorded, derived
//! values are brought up to date and written into real node fields (write-through), so the
//! renderer, export and MCP read paths never look at styles, variables, components or
//! layout settings.
//!
//! Stages run in this fixed order, each seeing the ops of the edit and of the stages before
//! it: (1) instance sync, (2) style apply, (3) variable resolve, (4) auto layout, (5) flows
//! whose start left its page are dropped (wave 6, `prototype::drop_lost_flows`). A stage
//! applies its changes to the document itself and returns them as ops (already applied);
//! they are appended to the same undo step. Undo and redo replay stored ops only and never
//! settle again. Stages must be deterministic: walk children in order, never iterate a
//! `HashMap`. Stages 1–3 change nodes with `Op::SetNode`; layout uses `SetGeometry` and
//! `SetProps` (text auto-resize modes). A stage with nothing to do returns no ops.

use rf_model::Document;

use crate::{Editor, Op, TextMeasure};

pub(crate) mod instances;
pub(crate) mod layout;
mod styles;
mod variables;

/// One settle stage: sees the step's ops so far (the edit's, then earlier stages'), all
/// already applied to the document; applies its own changes and returns them as ops.
type Stage = fn(&mut Document, Option<&TextMeasure>, &[Op]) -> Vec<Op>;

/// The stages, in their fixed order.
const STAGES: [Stage; 5] = [instances::sync, styles::apply, variables::resolve, layout::run, crate::prototype::drop_lost_flows];

impl Editor {
    /// `ops` (an edit, already applied) followed by what the settle stages derive from it.
    pub(crate) fn settled(&mut self, mut ops: Vec<Op>) -> Vec<Op> {
        for stage in STAGES {
            let more = stage(&mut self.doc, self.text_measure.as_ref(), &ops);
            ops.extend(more);
        }
        ops
    }
}
