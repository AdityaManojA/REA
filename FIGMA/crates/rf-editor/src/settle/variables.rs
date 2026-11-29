//! Settle stage 3: variable resolve (wave 4, part 4).
//!
//! To do (part 4): for every node whose bindings, modes (its own or an ancestor's) or bound
//! variables changed in `ops`, write each bound variable's value for the node's mode into
//! the bound field (a binding wins over a style for its field). Changes are `Op::SetNode`;
//! text whose box follows its content is re-measured with `measure`.

use rf_model::Document;

use crate::{Op, TextMeasure};

/// Stub: no variables yet, nothing to resolve.
pub(super) fn resolve(_doc: &mut Document, _measure: Option<&TextMeasure>, _ops: &[Op]) -> Vec<Op> {
    Vec::new()
}
