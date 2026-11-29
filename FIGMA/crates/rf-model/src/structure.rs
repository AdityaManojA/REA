//! Frame structure: how a layer follows its parent frame when the frame is resized.

use serde::{Deserialize, Serialize};

/// How a layer follows one axis of its parent frame's resize. Named for the horizontal
/// axis; vertically `Min` is top, `Max` bottom, `Stretch` top and bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum Constraint {
    /// Keeps its distance to the left (top) edge and its size.
    #[default]
    Min,
    /// Keeps its distance to the right (bottom) edge and its size.
    Max,
    /// Keeps both distances: its size changes with the frame.
    Stretch,
    /// Keeps its offset from the frame's centre and its size.
    Center,
    /// Position and size scale with the frame.
    Scale,
}

impl Constraint {
    pub const ALL: [Constraint; 5] = [Constraint::Min, Constraint::Max, Constraint::Stretch, Constraint::Center, Constraint::Scale];

    /// The span `lo..hi` (in the frame's coordinates, origin at its left / top edge) after
    /// the frame's side changes from `old_len` to `new_len`. A frame side of zero (or a
    /// non-finite one) leaves the span as it is.
    pub fn apply(self, lo: f64, hi: f64, old_len: f64, new_len: f64) -> (f64, f64) {
        if !(old_len.is_finite() && new_len.is_finite()) || old_len <= 0.0 {
            return (lo, hi);
        }
        let d = new_len - old_len;
        match self {
            Constraint::Min => (lo, hi),
            Constraint::Max => (lo + d, hi + d),
            Constraint::Stretch => (lo, hi + d),
            Constraint::Center => (lo + d / 2.0, hi + d / 2.0),
            Constraint::Scale => {
                let k = new_len / old_len;
                (lo * k, hi * k)
            }
        }
    }
}

/// A layer's constraints relative to its parent frame (through any groups in between).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Constraints {
    #[serde(default)]
    pub horizontal: Constraint,
    #[serde(default)]
    pub vertical: Constraint,
}

impl Constraints {
    /// Left and top: the default, which files do not store.
    pub fn is_default(&self) -> bool {
        *self == Constraints::default()
    }
}

pub(crate) fn is_false(v: &bool) -> bool {
    !*v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_mode_on_a_growing_and_a_shrinking_frame() {
        // A span 10..30 in a frame 100 wide that becomes 140 (then 60).
        let cases = [
            (Constraint::Min, (10.0, 30.0), (10.0, 30.0)),
            (Constraint::Max, (50.0, 70.0), (-30.0, -10.0)),
            (Constraint::Stretch, (10.0, 70.0), (10.0, -10.0)),
            (Constraint::Center, (30.0, 50.0), (-10.0, 10.0)),
            (Constraint::Scale, (14.0, 42.0), (6.0, 18.0)),
        ];
        for (c, grow, shrink) in cases {
            let g = c.apply(10.0, 30.0, 100.0, 140.0);
            let s = c.apply(10.0, 30.0, 100.0, 60.0);
            assert!((g.0 - grow.0).abs() < 1e-12 && (g.1 - grow.1).abs() < 1e-12, "{c:?} grow {g:?}");
            assert!((s.0 - shrink.0).abs() < 1e-12 && (s.1 - shrink.1).abs() < 1e-12, "{c:?} shrink {s:?}");
            assert_eq!(c.apply(10.0, 30.0, 100.0, 100.0), (10.0, 30.0), "{c:?} unchanged frame");
            assert_eq!(c.apply(10.0, 30.0, 0.0, 50.0), (10.0, 30.0), "{c:?} empty frame");
            assert_eq!(c.apply(10.0, 30.0, 100.0, f64::NAN), (10.0, 30.0), "{c:?} NaN");
        }
    }

    #[test]
    fn default_is_left_top_and_round_trips() {
        let d = Constraints::default();
        assert!(d.is_default());
        assert_eq!((d.horizontal, d.vertical), (Constraint::Min, Constraint::Min));
        let c = Constraints { horizontal: Constraint::Stretch, vertical: Constraint::Scale };
        let json = serde_json::to_string(&c).unwrap();
        assert_eq!(serde_json::from_str::<Constraints>(&json).unwrap(), c);
        assert_eq!(serde_json::from_str::<Constraints>(r#"{"vertical":"Max"}"#).unwrap().vertical, Constraint::Max);
        assert!(serde_json::from_str::<Constraints>(r#"{"horizontal":"Sideways"}"#).is_err());
    }
}
