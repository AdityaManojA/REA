//! Clip content and constraints for the create, update and get tools.

use crate::{ConstraintsIo, HConstraint, VConstraint};
use rf_model::{Constraint, Constraints, Node, NodeKind, NodeProps};

pub(crate) fn h_to_model(h: HConstraint) -> Constraint {
    match h {
        HConstraint::Left => Constraint::Min,
        HConstraint::Right => Constraint::Max,
        HConstraint::LeftRight => Constraint::Stretch,
        HConstraint::Center => Constraint::Center,
        HConstraint::Scale => Constraint::Scale,
    }
}

pub(crate) fn v_to_model(v: VConstraint) -> Constraint {
    match v {
        VConstraint::Top => Constraint::Min,
        VConstraint::Bottom => Constraint::Max,
        VConstraint::TopBottom => Constraint::Stretch,
        VConstraint::Center => Constraint::Center,
        VConstraint::Scale => Constraint::Scale,
    }
}

/// `base` with the axes `c` gives.
pub(crate) fn merge(base: Constraints, c: ConstraintsIo) -> Constraints {
    Constraints {
        horizontal: c.horizontal.map_or(base.horizontal, h_to_model),
        vertical: c.vertical.map_or(base.vertical, v_to_model),
    }
}

pub(crate) fn constraints_out(c: Constraints) -> ConstraintsIo {
    let h = match c.horizontal {
        Constraint::Min => HConstraint::Left,
        Constraint::Max => HConstraint::Right,
        Constraint::Stretch => HConstraint::LeftRight,
        Constraint::Center => HConstraint::Center,
        Constraint::Scale => HConstraint::Scale,
    };
    let v = match c.vertical {
        Constraint::Min => VConstraint::Top,
        Constraint::Max => VConstraint::Bottom,
        Constraint::Stretch => VConstraint::TopBottom,
        Constraint::Center => VConstraint::Center,
        Constraint::Scale => VConstraint::Scale,
    };
    ConstraintsIo { horizontal: Some(h), vertical: Some(v) }
}

/// The node takes a corner radius: a rectangle, or a frame (square until one is set).
pub(crate) fn has_corners(n: &Node) -> bool {
    matches!(n.props, NodeProps::RoundedRect { .. }) || n.kind == NodeKind::Frame && n.props == NodeProps::None
}

/// Corner radii as `get_nodes` reports them: rectangles and frames.
pub(crate) fn corner_radii(n: &Node) -> Option<[f64; 4]> {
    match n.props {
        NodeProps::RoundedRect { radii } => Some(radii),
        NodeProps::None if n.kind == NodeKind::Frame => Some([0.0; 4]),
        _ => None,
    }
}
