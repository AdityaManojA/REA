//! The boolean tool, and "use as mask" for the update and get tools.

use rf_editor::{BoolOp, ShapeError};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{err, format_id, Ctx, ToolResult, MAX_SELECT_IDS};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BooleanOp {
    Union,
    Subtract,
    Intersect,
    Exclude,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BooleanParams {
    pub op: BooleanOp,
    /// Two or more layers; subtract takes the bottom-most minus the others.
    pub ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct BooleanOut {
    /// The new vector node that replaced the inputs.
    pub id: String,
    pub name: String,
    pub bounds: crate::Bounds,
}

/// A refused shape command as a tool error.
pub(crate) fn shape_err<T>(e: ShapeError) -> ToolResult<T> {
    let hint = match e {
        ShapeError::NeedTwo => "pass two or more ids",
        ShapeError::Text => "leave text out",
        ShapeError::Artboard => "use layers inside artboards, not artboards",
        ShapeError::Empty => "pick inputs that overlap (intersect) or that are not covered by the others (subtract)",
        ShapeError::NotAShape => "use a rect, ellipse, polygon, star, vector or image as the mask",
        ShapeError::NothingSelected | ShapeError::NoStroke | ShapeError::Unavailable => "check the ids with get_tree and retry",
    };
    err(e.to_string(), hint)
}

impl Ctx<'_> {
    pub fn boolean(&mut self, p: &BooleanParams) -> ToolResult<BooleanOut> {
        if !(2..=MAX_SELECT_IDS).contains(&p.ids.len()) {
            return err(format!("{} ids given", p.ids.len()), format!("pass 2..={MAX_SELECT_IDS} ids"));
        }
        let mut ids = Vec::new();
        for s in &p.ids {
            let id = self.node(s, false)?;
            self.unlocked(id)?;
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        let op = match p.op {
            BooleanOp::Union => BoolOp::Union,
            BooleanOp::Subtract => BoolOp::Subtract,
            BooleanOp::Intersect => BoolOp::Intersect,
            BooleanOp::Exclude => BoolOp::Exclude,
        };
        let id = self.edit(op.label(), |s| {
            s.select(&ids);
            s.ed.boolean_selection(op).or_else(shape_err)
        })?;
        let name = self.doc().get(id).map_or_else(String::new, |n| n.name.clone());
        Ok(BooleanOut { id: format_id(id), name, bounds: self.bounds_of(id) })
    }
}
