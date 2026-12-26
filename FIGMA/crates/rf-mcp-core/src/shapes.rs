//! The boolean tool, "use as mask" for the update and get tools, and ellipse arcs for the
//! create, update and get tools.

use rf_editor::{BoolOp, ShapeError};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use rf_model::{NodeProps, MAX_ARC_RATIO, MAX_ARC_START, MAX_ARC_SWEEP};

use crate::{check_range, err, format_id, opt, round3, Ctx, ToolResult, MAX_SELECT_IDS};

/// An ellipse drawn as an arc, a pie or a donut. Omitted values keep theirs (a new ellipse:
/// start 0, sweep 360, inner_ratio 0).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ArcIo {
    /// Degrees clockwise from the right-hand side (3 o'clock), -360..=360.
    pub start: Option<f64>,
    /// Degrees from the start, 0..=360 (360: the whole ellipse).
    pub sweep: Option<f64>,
    /// Part of the radii cut out of the middle, 0..=1 (0: a pie; above 0: a donut).
    pub inner_ratio: Option<f64>,
}

/// The arc values of an `arc` parameter, checked: (start, sweep, inner ratio).
pub(crate) type ArcValues = (Option<f64>, Option<f64>, Option<f64>);

pub(crate) fn arc_param(a: Option<&ArcIo>) -> ToolResult<Option<ArcValues>> {
    let Some(a) = a else { return Ok(None) };
    Ok(Some((
        opt(a.start, |v| check_range("arc.start", v, -MAX_ARC_START, MAX_ARC_START))?,
        opt(a.sweep, |v| check_range("arc.sweep", v, 0.0, MAX_ARC_SWEEP))?,
        opt(a.inner_ratio, |v| check_range("arc.inner_ratio", v, 0.0, MAX_ARC_RATIO))?,
    )))
}

/// An ellipse's arc for the get tools; `None` for a whole ellipse and other nodes.
pub(crate) fn arc_out(props: &NodeProps) -> Option<ArcIo> {
    let NodeProps::EllipseArc { start, sweep, inner_ratio } = *props else { return None };
    Some(ArcIo { start: Some(round3(start)), sweep: Some(round3(sweep)), inner_ratio: Some(round3(inner_ratio)) })
}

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
