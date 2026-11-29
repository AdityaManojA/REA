//! Settle stage 4: auto layout (wave 4, part 1).
//!
//! To do (part 1): for every auto-layout frame affected by `ops` (a child's size,
//! visibility, order or parent changed; the frame's layout or a child's layout item changed;
//! a text was edited; a bound gap or padding changed), climb to the outermost contiguous
//! auto-layout ancestor and lay it out: hug sizes bottom-up, fill shares top-down, then
//! place. Changes are `Op::SetGeometry` (and `Op::SetProps` for text auto-resize modes);
//! text is measured with `measure`. Never runs on load. Drags preview the same pass from a
//! saved snapshot in `update_drag` (as constraints do) and `finish_drag` records the result.

use rf_model::Document;

use crate::{Op, TextMeasure};

/// Stub: no auto layout yet, nothing to place.
pub(super) fn run(_doc: &mut Document, _measure: Option<&TextMeasure>, _ops: &[Op]) -> Vec<Op> {
    Vec::new()
}
