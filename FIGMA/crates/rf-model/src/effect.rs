//! Per-node effects: drop and inner shadows, layer and background blur.

use kurbo::{Rect, Vec2};
use serde::{Deserialize, Serialize};

use crate::paint::valid_color;
use crate::Color;

/// At most this many effects per node.
pub const MAX_EFFECTS: usize = 8;
/// Inclusive upper limit of a shadow's blur and of a blur radius (world units; never negative).
pub const MAX_EFFECT_BLUR: f64 = 250.0;
/// A shadow's spread lies within ±this (world units).
pub const MAX_EFFECT_SPREAD: f64 = 1000.0;
/// Each component of a shadow's offset lies within ±this (world units).
pub const MAX_EFFECT_OFFSET: f64 = 10_000.0;

/// How far a Gaussian blur of `blur` visibly reaches: three standard deviations, with the
/// standard deviation being half the blur.
pub fn blur_reach(blur: f64) -> f64 {
    1.5 * blur.max(0.0)
}

/// One effect. Values are in the node's local units. Drawn in list order; drop shadows
/// below the node, inner shadows over its fills, a layer blur blurs the node with its children.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Effect {
    DropShadow {
        color: Color,
        offset: Vec2,
        blur: f64,
        spread: f64,
        visible: bool,
        /// Also draw the shadow where the node itself is transparent (otherwise the node's
        /// shape is cut out of it).
        show_behind: bool,
    },
    InnerShadow { color: Color, offset: Vec2, blur: f64, spread: f64, visible: bool },
    LayerBlur { radius: f64, visible: bool },
    /// Blurs what lies behind the node, inside its outline.
    BackgroundBlur { radius: f64, visible: bool },
}

/// What an effect is, without its values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EffectKind {
    DropShadow,
    InnerShadow,
    LayerBlur,
    BackgroundBlur,
}

impl EffectKind {
    pub const ALL: [EffectKind; 4] =
        [EffectKind::DropShadow, EffectKind::InnerShadow, EffectKind::LayerBlur, EffectKind::BackgroundBlur];

    pub fn name(self) -> &'static str {
        match self {
            EffectKind::DropShadow => "Drop shadow",
            EffectKind::InnerShadow => "Inner shadow",
            EffectKind::LayerBlur => "Layer blur",
            EffectKind::BackgroundBlur => "Background blur",
        }
    }
}

const SHADOW: Color = Color { r: 0.0, g: 0.0, b: 0.0, a: 0.25 };

impl Effect {
    /// A visible effect of `kind` with default values (shadows: 25% black, 0,4 offset, blur 4).
    pub fn new(kind: EffectKind) -> Effect {
        let (color, offset, blur, spread, visible) = (SHADOW, Vec2::new(0.0, 4.0), 4.0, 0.0, true);
        match kind {
            EffectKind::DropShadow => Effect::DropShadow { color, offset, blur, spread, visible, show_behind: false },
            EffectKind::InnerShadow => Effect::InnerShadow { color, offset, blur, spread, visible },
            EffectKind::LayerBlur => Effect::LayerBlur { radius: blur, visible },
            EffectKind::BackgroundBlur => Effect::BackgroundBlur { radius: blur, visible },
        }
    }

    pub fn kind(&self) -> EffectKind {
        match self {
            Effect::DropShadow { .. } => EffectKind::DropShadow,
            Effect::InnerShadow { .. } => EffectKind::InnerShadow,
            Effect::LayerBlur { .. } => EffectKind::LayerBlur,
            Effect::BackgroundBlur { .. } => EffectKind::BackgroundBlur,
        }
    }

    pub fn visible(&self) -> bool {
        match *self {
            Effect::DropShadow { visible, .. }
            | Effect::InnerShadow { visible, .. }
            | Effect::LayerBlur { visible, .. }
            | Effect::BackgroundBlur { visible, .. } => visible,
        }
    }

    /// This effect shown or hidden.
    pub fn with_visible(mut self, v: bool) -> Effect {
        match &mut self {
            Effect::DropShadow { visible, .. }
            | Effect::InnerShadow { visible, .. }
            | Effect::LayerBlur { visible, .. }
            | Effect::BackgroundBlur { visible, .. } => *visible = v,
        }
        self
    }

    /// The blur of a shadow or the radius of a blur.
    pub fn blur(&self) -> f64 {
        match *self {
            Effect::DropShadow { blur, .. } | Effect::InnerShadow { blur, .. } => blur,
            Effect::LayerBlur { radius, .. } | Effect::BackgroundBlur { radius, .. } => radius,
        }
    }

    /// Colour, offset and spread of a shadow.
    pub fn shadow(&self) -> Option<(Color, Vec2, f64)> {
        match *self {
            Effect::DropShadow { color, offset, spread, .. } | Effect::InnerShadow { color, offset, spread, .. } => {
                Some((color, offset, spread))
            }
            _ => None,
        }
    }

    /// Blur in 0..=`MAX_EFFECT_BLUR`, spread within ±`MAX_EFFECT_SPREAD`, offset within
    /// ±`MAX_EFFECT_OFFSET`, colour channels in 0..=1, everything finite.
    pub fn is_valid(&self) -> bool {
        let blur = self.blur();
        let blur_ok = blur.is_finite() && (0.0..=MAX_EFFECT_BLUR).contains(&blur);
        blur_ok
            && self.shadow().is_none_or(|(color, offset, spread)| {
                valid_color(&color)
                    && spread.is_finite()
                    && spread.abs() <= MAX_EFFECT_SPREAD
                    && [offset.x, offset.y].iter().all(|v| v.is_finite() && v.abs() <= MAX_EFFECT_OFFSET)
            })
    }

    /// The area this effect can draw on, for content covering `content` (both in local
    /// units); `None` for effects that draw only inside the content or not at all.
    pub fn reach(&self, content: Rect) -> Option<Rect> {
        if !self.visible() {
            return None;
        }
        match *self {
            Effect::DropShadow { offset, blur, spread, .. } => {
                let grow = (spread + blur_reach(blur)).max(0.0);
                Some((content + offset).inflate(grow, grow))
            }
            Effect::LayerBlur { radius, .. } => Some(content.inflate(blur_reach(radius), blur_reach(radius))),
            Effect::InnerShadow { .. } | Effect::BackgroundBlur { .. } => None,
        }
    }
}

/// At most `MAX_EFFECTS`, each valid.
pub fn valid_effects(effects: &[Effect]) -> bool {
    effects.len() <= MAX_EFFECTS && effects.iter().all(Effect::is_valid)
}

/// `content` grown to everything `effects` can draw (local units).
pub fn effects_bounds(effects: &[Effect], content: Rect) -> Rect {
    effects.iter().filter_map(|e| e.reach(content)).fold(content, |a, b| a.union(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid_and_kinds_round_trip() {
        for k in EffectKind::ALL {
            let e = Effect::new(k);
            assert_eq!(e.kind(), k);
            assert!(e.is_valid() && e.visible());
            assert!(!e.with_visible(false).visible());
        }
    }

    #[test]
    fn limits() {
        let shadow = |blur: f64, spread: f64, x: f64| Effect::DropShadow {
            color: SHADOW,
            offset: Vec2::new(x, 0.0),
            blur,
            spread,
            visible: true,
            show_behind: false,
        };
        assert!(shadow(0.0, 0.0, 0.0).is_valid() && shadow(MAX_EFFECT_BLUR, -MAX_EFFECT_SPREAD, MAX_EFFECT_OFFSET).is_valid());
        for bad in [shadow(-1.0, 0.0, 0.0), shadow(250.1, 0.0, 0.0), shadow(f64::NAN, 0.0, 0.0)] {
            assert!(!bad.is_valid(), "{bad:?}");
        }
        assert!(!shadow(4.0, 1000.5, 0.0).is_valid() && !shadow(4.0, 0.0, -10_001.0).is_valid());
        assert!(!shadow(4.0, 0.0, f64::INFINITY).is_valid());
        let bad_colour = Effect::InnerShadow { color: Color { r: 2.0, ..SHADOW }, offset: Vec2::ZERO, blur: 1.0, spread: 0.0, visible: true };
        assert!(!bad_colour.is_valid());
        assert!(!Effect::LayerBlur { radius: 251.0, visible: true }.is_valid());
        assert!(valid_effects(&[Effect::new(EffectKind::LayerBlur); MAX_EFFECTS]));
        assert!(!valid_effects(&[Effect::new(EffectKind::LayerBlur); MAX_EFFECTS + 1]));
    }

    #[test]
    fn bounds_grow_by_shadow_and_blur_only_when_visible() {
        let r = Rect::new(0.0, 0.0, 10.0, 10.0);
        let drop = Effect::DropShadow { color: SHADOW, offset: Vec2::new(5.0, -2.0), blur: 4.0, spread: 1.0, visible: true, show_behind: false };
        // 1 spread + 6 (three standard deviations of 2).
        assert_eq!(effects_bounds(&[drop], r), Rect::new(-2.0, -9.0, 22.0, 15.0));
        assert_eq!(effects_bounds(&[drop.with_visible(false)], r), r);
        assert_eq!(effects_bounds(&[Effect::new(EffectKind::InnerShadow), Effect::new(EffectKind::BackgroundBlur)], r), r);
        assert_eq!(effects_bounds(&[Effect::LayerBlur { radius: 2.0, visible: true }], r), r.inflate(3.0, 3.0));
        let shrink = Effect::DropShadow { color: SHADOW, offset: Vec2::ZERO, blur: 0.0, spread: -3.0, visible: true, show_behind: false };
        assert_eq!(effects_bounds(&[shrink], r), r, "a negative spread never shrinks the bounds");
    }

    #[test]
    fn serde_round_trip() {
        let all: Vec<Effect> = EffectKind::ALL.into_iter().map(Effect::new).collect();
        let json = serde_json::to_string(&all).unwrap();
        let back: Vec<Effect> = serde_json::from_str(&json).unwrap();
        assert_eq!(back, all);
    }
}
