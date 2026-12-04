//! Easing curves and physical springs: how far (0 → 1) an animation has got after some
//! time. Back curves and springs overshoot (values above 1 or below 0 on the way).

use rf_model::{Easing, Transition, TransitionKind};

/// A spring has settled once it stays within this of its end (and moves slower than this
/// per second).
const SETTLE: f64 = 1e-3;
/// Springs that never settle are cut off here.
const MAX_SPRING_MS: f64 = 10_000.0;

/// The cubic bezier control points of a named curve (CSS-style x1, y1, x2, y2).
fn bezier_points(e: Easing) -> Option<[f64; 4]> {
    Some(match e {
        Easing::Linear => return None,
        Easing::EaseIn => [0.42, 0.0, 1.0, 1.0],
        Easing::EaseOut => [0.0, 0.0, 0.58, 1.0],
        Easing::EaseInOut => [0.42, 0.0, 0.58, 1.0],
        Easing::EaseInBack => [0.36, 0.0, 0.66, -0.56],
        Easing::EaseOutBack => [0.34, 1.56, 0.64, 1.0],
        Easing::EaseInOutBack => [0.68, -0.6, 0.32, 1.6],
        Easing::Bezier { points } => points.map(f64::from),
        Easing::Spring { .. } => return None,
    })
}

/// The y of a cubic bezier from (0,0) to (1,1) at `x` (0..=1).
fn bezier(p: [f64; 4], x: f64) -> f64 {
    let [x1, y1, x2, y2] = p;
    let (x1, x2) = (x1.clamp(0.0, 1.0), x2.clamp(0.0, 1.0));
    let curve = |a: f64, b: f64, t: f64| {
        let u = 1.0 - t;
        3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t
    };
    // x(t) is monotone for control x in 0..=1: bisect.
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..60 {
        let mid = (lo + hi) / 2.0;
        if curve(x1, x2, mid) < x {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    curve(y1, y2, (lo + hi) / 2.0)
}

/// Position (0 at rest → 1 at the end) of a spring released at time `t` seconds.
fn spring(mass: f64, stiffness: f64, damping: f64, t: f64) -> f64 {
    let (m, k, c) = (mass.max(1e-3), stiffness.max(1e-3), damping.max(0.0));
    let w0 = (k / m).sqrt();
    let zeta = c / (2.0 * (k * m).sqrt());
    if zeta < 1.0 {
        let wd = w0 * (1.0 - zeta * zeta).sqrt();
        1.0 - (-zeta * w0 * t).exp() * ((wd * t).cos() + zeta * w0 / wd * (wd * t).sin())
    } else if (zeta - 1.0).abs() < 1e-9 {
        1.0 - (-w0 * t).exp() * (1.0 + w0 * t)
    } else {
        let s = (zeta * zeta - 1.0).sqrt();
        let (r1, r2) = (-w0 * (zeta - s), -w0 * (zeta + s));
        let c2 = r1 / (r2 - r1);
        let c1 = -1.0 - c2;
        1.0 + c1 * (r1 * t).exp() + c2 * (r2 * t).exp()
    }
}

/// How long a spring takes to settle, in milliseconds (at most 10 s).
pub fn spring_ms(mass: f32, stiffness: f32, damping: f32) -> f64 {
    let (m, k, c) = (f64::from(mass), f64::from(stiffness), f64::from(damping));
    let mut last_out = 0.0;
    let mut prev = 0.0;
    let mut ms = 1.0;
    while ms <= MAX_SPRING_MS {
        let x = spring(m, k, c, ms / 1000.0);
        let speed = (x - prev).abs() * 1000.0;
        if (x - 1.0).abs() > SETTLE || speed > SETTLE * 1000.0 {
            last_out = ms;
        }
        prev = x;
        ms += 1.0;
    }
    (last_out + 1.0).min(MAX_SPRING_MS)
}

/// How long a transition plays, in milliseconds: 0 for instant, the settling time for a
/// spring, else its duration.
pub fn duration_ms(t: &Transition) -> f64 {
    match (t.kind, t.easing) {
        (TransitionKind::Instant, _) => 0.0,
        (
            _,
            Easing::Spring {
                mass,
                stiffness,
                damping,
            },
        ) => spring_ms(mass, stiffness, damping),
        _ => f64::from(t.duration_ms),
    }
}

/// How far an animation with `easing` lasting `duration` ms has got `elapsed` ms after it
/// started: exactly 0 before, exactly 1 from the end on, possibly beyond 0..=1 between.
pub fn progress(easing: Easing, elapsed: f64, duration: f64) -> f64 {
    if duration <= 0.0 || elapsed >= duration {
        return 1.0;
    }
    if elapsed <= 0.0 {
        return 0.0;
    }
    match easing {
        Easing::Spring {
            mass,
            stiffness,
            damping,
        } => spring(
            f64::from(mass),
            f64::from(stiffness),
            f64::from(damping),
            elapsed / 1000.0,
        ),
        e => {
            let x = elapsed / duration;
            bezier_points(e).map_or(x, |p| bezier(p, x))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn curves_start_at_0_end_at_1_and_bend_their_way() {
        for e in [
            Easing::Linear,
            Easing::EaseIn,
            Easing::EaseOut,
            Easing::EaseInOut,
            Easing::EaseInBack,
            Easing::EaseOutBack,
            Easing::EaseInOutBack,
        ] {
            assert_eq!(progress(e, 0.0, 300.0), 0.0, "{e:?}");
            assert_eq!(progress(e, 300.0, 300.0), 1.0, "{e:?}");
            assert_eq!(progress(e, 500.0, 300.0), 1.0, "{e:?}");
        }
        assert!(near(progress(Easing::Linear, 75.0, 300.0), 0.25));
        assert!(progress(Easing::EaseIn, 150.0, 300.0) < 0.5, "slow start");
        assert!(progress(Easing::EaseOut, 150.0, 300.0) > 0.5, "fast start");
        assert!(
            near(progress(Easing::EaseInOut, 150.0, 300.0), 0.5),
            "symmetric"
        );
        // Back curves overshoot: below 0 early (in), above 1 late (out).
        assert!((0..300).any(|t| progress(Easing::EaseInBack, f64::from(t), 300.0) < -0.05));
        assert!((0..300).any(|t| progress(Easing::EaseOutBack, f64::from(t), 300.0) > 1.05));
        let both = (0..300).map(|t| progress(Easing::EaseInOutBack, f64::from(t), 300.0));
        let (lo, hi) = both.fold((0.0f64, 0.0f64), |(l, h), v| (l.min(v), h.max(v)));
        assert!(lo < -0.05 && hi > 1.05);
        // A custom bezier equal to the named ease-out gives the same values.
        let custom = Easing::Bezier {
            points: [0.0, 0.0, 0.58, 1.0],
        };
        assert!(near(
            progress(custom, 100.0, 300.0),
            progress(Easing::EaseOut, 100.0, 300.0)
        ));
        assert_eq!(
            progress(Easing::EaseOut, 10.0, 0.0),
            1.0,
            "zero duration ends at once"
        );
    }

    #[test]
    fn springs_play_until_they_settle() {
        let t = |e: Easing, d: u32| Transition {
            kind: TransitionKind::Dissolve,
            easing: e,
            duration_ms: d,
            ..Transition::default()
        };
        // The duration field is ignored: the spring's physics decides.
        let gentle = duration_ms(&t(Easing::GENTLE, 100));
        assert_eq!(gentle, duration_ms(&t(Easing::GENTLE, 5000)));
        let (quick, bouncy, slow) = (
            duration_ms(&t(Easing::QUICK, 300)),
            duration_ms(&t(Easing::BOUNCY, 300)),
            duration_ms(&t(Easing::SLOW, 300)),
        );
        assert!(
            quick < gentle,
            "stiffer and better damped settles sooner: {quick} {gentle}"
        );
        assert!(
            bouncy > quick,
            "less damping rings longer: {bouncy} {quick}"
        );
        assert!(slow > quick, "{slow}");
        for e in [Easing::GENTLE, Easing::QUICK, Easing::BOUNCY, Easing::SLOW] {
            let Easing::Spring {
                mass,
                stiffness,
                damping,
            } = e
            else {
                unreachable!()
            };
            let d = spring_ms(mass, stiffness, damping);
            assert!((100.0..MAX_SPRING_MS).contains(&d), "{e:?}: {d}");
            // Settled at its end; not long before.
            assert!((progress(e, d - 1.0, d) - 1.0).abs() < 2e-3);
            assert!((progress(e, d * 0.2, d) - 1.0).abs() > 2e-3);
        }
        // An under-damped spring overshoots; a critically damped one does not.
        let bouncy_peak = (0..1000)
            .map(|ms| progress(Easing::BOUNCY, f64::from(ms), 2000.0))
            .fold(0.0, f64::max);
        assert!(bouncy_peak > 1.1, "{bouncy_peak}");
        let critical = Easing::Spring {
            mass: 1.0,
            stiffness: 100.0,
            damping: 20.0,
        };
        assert!((0..2000).all(|ms| progress(critical, f64::from(ms), 3000.0) <= 1.0 + 1e-9));
        let over = Easing::Spring {
            mass: 1.0,
            stiffness: 100.0,
            damping: 40.0,
        };
        let v = progress(over, 300.0, 5000.0);
        assert!(v > 0.5 && v < 1.0, "over-damped creeps up: {v}");
        assert_eq!(duration_ms(&Transition::default()), 0.0, "instant");
    }
}
