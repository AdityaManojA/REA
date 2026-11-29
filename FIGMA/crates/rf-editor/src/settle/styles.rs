//! Settle stage 2: style apply (wave 4, part 2).
//!
//! To do (part 2): a node property linked to a style (`Node::style_refs`) that `ops` changed
//! by hand detaches that reference (a partial-run text edit does not detach the text style);
//! a style changed by `ops` (`Op::SetDocData`) is written into every node that uses it, on
//! every page. Changes are `Op::SetNode`; text whose box follows its content is re-measured
//! with `measure`.

use rf_model::Document;

use crate::{Op, TextMeasure};

/// Stub: no styles yet, nothing to apply.
pub(super) fn apply(_doc: &mut Document, _measure: Option<&TextMeasure>, _ops: &[Op]) -> Vec<Op> {
    Vec::new()
}
