//! Where the two screens of a transition are drawn part of the way through it.
//!
//! `from` is the screen shown before the transition, `to` the one it brings in. Directions
//! name the way things move: with `Left`, a moving-in screen enters from the right edge
//! travelling left. Back plays a transition in reverse: the caller samples it at `1 - p`
//! with the screen it returns to as `from` and the one it leaves as `to`.

use kurbo::{Size, Vec2};
use rf_model::{Direction, TransitionKind};

/// How the outgoing screen of a slide shifts, relative to the incoming one.
const SLIDE_PARALLAX: f64 = 0.3;

/// Where one screen is drawn: offset from its resting place, and its opacity (0..=1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub offset: Vec2,
    pub opacity: f64,
}

impl Placement {
    pub const REST: Placement = Placement {
        offset: Vec2::ZERO,
        opacity: 1.0,
    };
}

/// Both screens part of the way through a transition.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    pub from: Placement,
    pub to: Placement,
    /// The incoming screen is drawn above the outgoing one (else below).
    pub to_on_top: bool,
}

/// The way `d` moves, one screen long (`size`).
fn travel(d: Direction, size: Size) -> Vec2 {
    match d {
        Direction::Left => Vec2::new(-size.width, 0.0),
        Direction::Right => Vec2::new(size.width, 0.0),
        Direction::Up => Vec2::new(0.0, -size.height),
        Direction::Down => Vec2::new(0.0, size.height),
    }
}

/// The screens of a `kind` transition going `dir`, `p` of the way through (eased; may
/// overshoot 0..=1 with springs and back curves). Smart animate places both at rest: the
/// layers tween instead (`compose`).
pub fn sample(kind: TransitionKind, dir: Direction, p: f64, size: Size) -> Sample {
    let m = travel(dir, size);
    let place = |offset: Vec2| Placement {
        offset,
        opacity: 1.0,
    };
    let (from, to, to_on_top) = match kind {
        TransitionKind::Instant => (
            Placement {
                offset: Vec2::ZERO,
                opacity: 0.0,
            },
            Placement::REST,
            true,
        ),
        TransitionKind::Dissolve => (
            Placement::REST,
            Placement {
                offset: Vec2::ZERO,
                opacity: p.clamp(0.0, 1.0),
            },
            true,
        ),
        TransitionKind::SmartAnimate => (Placement::REST, Placement::REST, true),
        TransitionKind::MoveIn => (Placement::REST, place(-m * (1.0 - p)), true),
        TransitionKind::MoveOut => (place(m * p), Placement::REST, false),
        TransitionKind::Push => (place(m * p), place(-m * (1.0 - p)), true),
        TransitionKind::SlideIn => (place(m * (SLIDE_PARALLAX * p)), place(-m * (1.0 - p)), true),
        TransitionKind::SlideOut => (
            place(m * p),
            place(-m * (SLIDE_PARALLAX * (1.0 - p))),
            false,
        ),
    };
    Sample {
        from,
        to,
        to_on_top,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: Size = Size::new(400.0, 800.0);

    #[test]
    fn transitions_move_the_way_their_direction_names() {
        let half = |k, d| sample(k, d, 0.5, SIZE);
        // Move in from the right, travelling left; the old screen stays under it.
        let s = half(TransitionKind::MoveIn, Direction::Left);
        assert_eq!(
            (s.from.offset, s.to.offset, s.to_on_top),
            (Vec2::ZERO, Vec2::new(200.0, 0.0), true)
        );
        // Move out upward: the old screen leaves on top.
        let s = half(TransitionKind::MoveOut, Direction::Up);
        assert_eq!(
            (s.from.offset, s.to.offset, s.to_on_top),
            (Vec2::new(0.0, -400.0), Vec2::ZERO, false)
        );
        // Push right: both travel right together.
        let s = half(TransitionKind::Push, Direction::Right);
        assert_eq!(
            (s.from.offset, s.to.offset),
            (Vec2::new(200.0, 0.0), Vec2::new(-200.0, 0.0))
        );
        // Slide in: the old screen shifts a little the same way.
        let s = half(TransitionKind::SlideIn, Direction::Down);
        assert_eq!(s.to.offset, Vec2::new(0.0, -400.0));
        assert!((s.from.offset.y - 120.0).abs() < 1e-9);
        let s = half(TransitionKind::SlideOut, Direction::Left);
        assert_eq!(s.from.offset, Vec2::new(-200.0, 0.0));
        assert!((s.to.offset.x - 60.0).abs() < 1e-9 && !s.to_on_top);
        // Dissolve fades the new screen in over the old one.
        let s = half(TransitionKind::Dissolve, Direction::Left);
        assert_eq!((s.from.opacity, s.to.opacity), (1.0, 0.5));
        // At the ends: the incoming screen at rest, the outgoing one gone or covered.
        for k in [
            TransitionKind::MoveIn,
            TransitionKind::Push,
            TransitionKind::SlideIn,
            TransitionKind::Dissolve,
        ] {
            let end = sample(k, Direction::Left, 1.0, SIZE);
            assert_eq!(end.to, Placement::REST, "{k:?}");
            let start = sample(k, Direction::Left, 0.0, SIZE);
            assert_eq!(start.from, Placement::REST, "{k:?}");
        }
        assert_eq!(
            sample(TransitionKind::MoveOut, Direction::Left, 1.0, SIZE)
                .from
                .offset,
            Vec2::new(-400.0, 0.0)
        );
    }

    #[test]
    fn reversed_it_goes_the_other_way_and_overshoot_carries_through() {
        // Back samples at 1 - p: a push left played back moves right.
        let early = sample(TransitionKind::Push, Direction::Left, 1.0 - 0.1, SIZE);
        let later = sample(TransitionKind::Push, Direction::Left, 1.0 - 0.6, SIZE);
        assert!(later.to.offset.x > early.to.offset.x && later.from.offset.x > early.from.offset.x);
        // A spring past its end pushes the new screen past its resting place.
        let over = sample(TransitionKind::MoveIn, Direction::Left, 1.1, SIZE);
        assert!(over.to.offset.x < 0.0);
        assert_eq!(
            sample(TransitionKind::Dissolve, Direction::Left, 1.2, SIZE)
                .to
                .opacity,
            1.0,
            "opacity stays in range"
        );
    }
}
