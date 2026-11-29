//! Settle stage 1: instance sync (wave 4, part 3).
//!
//! To do (part 3): for every main component touched by `ops` (a node inside a main changed,
//! was added, removed or moved), rebuild each of its instances on every page: copy every
//! field the instance node has not overridden from its origin, add and remove descendants to
//! match the main (matched by `origin`, in the main's order, fresh ids for new nodes), nested
//! instances first. Detect overrides: an instance node whose field was changed by `ops`
//! records the `OverrideField`. Changes are `Op::SetNode` (and `Op::Insert` / `Op::Remove`
//! for structure). Runs before styles, variables and layout.

use rf_model::Document;

use crate::{Op, TextMeasure};

/// Stub: no components yet, nothing to sync.
pub(super) fn sync(_doc: &mut Document, _measure: Option<&TextMeasure>, _ops: &[Op]) -> Vec<Op> {
    Vec::new()
}
