//! Effects (shadows, blurs) in tool input and output.

use kurbo::Vec2;
use rf_model::{Effect, EffectKind, MAX_EFFECTS, MAX_EFFECT_BLUR, MAX_EFFECT_OFFSET, MAX_EFFECT_SPREAD};

use crate::{check_range, err, format_color, parse_color, round3, EffectIo, EffectType, ToolResult};

/// Model effects from an `effects` parameter.
pub(crate) fn effects_param(v: &Option<Vec<EffectIo>>) -> ToolResult<Option<Vec<Effect>>> {
    let Some(list) = v else { return Ok(None) };
    if list.len() > MAX_EFFECTS {
        return err(format!("at most {MAX_EFFECTS} effects per node, got {}", list.len()), "remove some effects");
    }
    list.iter().enumerate().map(|(i, e)| effect_from(&format!("effects[{i}]"), e)).collect::<ToolResult<Vec<_>>>().map(Some)
}

fn effect_from(what: &str, e: &EffectIo) -> ToolResult<Effect> {
    let kind = match e.kind {
        EffectType::DropShadow => EffectKind::DropShadow,
        EffectType::InnerShadow => EffectKind::InnerShadow,
        EffectType::LayerBlur => EffectKind::LayerBlur,
        EffectType::BackgroundBlur => EffectKind::BackgroundBlur,
    };
    let shadow = matches!(kind, EffectKind::DropShadow | EffectKind::InnerShadow);
    let present = [("color", e.color.is_some()), ("x", e.x.is_some()), ("y", e.y.is_some()), ("spread", e.spread.is_some())];
    if let Some((f, _)) = present.iter().find(|(_, on)| *on && !shadow) {
        return err(format!("{what}: {f} applies to shadows only"), "blurs take blur and visible");
    }
    if e.show_behind.is_some() && kind != EffectKind::DropShadow {
        return err(format!("{what}: show_behind applies to drop_shadow only"), "remove show_behind");
    }
    let mut out = Effect::new(kind).with_visible(e.visible.unwrap_or(true));
    let blur = check_range(&format!("{what}.blur"), e.blur.unwrap_or(out.blur()), 0.0, MAX_EFFECT_BLUR)?;
    match &mut out {
        Effect::DropShadow { color, offset, blur: b, spread, show_behind, .. } => {
            set_shadow(what, e, color, offset, spread)?;
            *b = blur;
            *show_behind = e.show_behind.unwrap_or(false);
        }
        Effect::InnerShadow { color, offset, blur: b, spread, .. } => {
            set_shadow(what, e, color, offset, spread)?;
            *b = blur;
        }
        Effect::LayerBlur { radius, .. } | Effect::BackgroundBlur { radius, .. } => *radius = blur,
    }
    debug_assert!(out.is_valid());
    Ok(out)
}

fn set_shadow(what: &str, e: &EffectIo, color: &mut rf_model::Color, offset: &mut Vec2, spread: &mut f64) -> ToolResult<()> {
    if let Some(c) = &e.color {
        *color = parse_color(c)?;
    }
    let o = MAX_EFFECT_OFFSET;
    offset.x = check_range(&format!("{what}.x"), e.x.unwrap_or(offset.x), -o, o)?;
    offset.y = check_range(&format!("{what}.y"), e.y.unwrap_or(offset.y), -o, o)?;
    *spread = check_range(&format!("{what}.spread"), e.spread.unwrap_or(0.0), -MAX_EFFECT_SPREAD, MAX_EFFECT_SPREAD)?;
    Ok(())
}

/// How a node's effects are reported (every value, so `update` accepts them back).
pub(crate) fn effects_out(effects: &[Effect]) -> Vec<EffectIo> {
    effects
        .iter()
        .map(|e| {
            let kind = match e.kind() {
                EffectKind::DropShadow => EffectType::DropShadow,
                EffectKind::InnerShadow => EffectType::InnerShadow,
                EffectKind::LayerBlur => EffectType::LayerBlur,
                EffectKind::BackgroundBlur => EffectType::BackgroundBlur,
            };
            let shadow = e.shadow();
            EffectIo {
                kind,
                color: shadow.map(|s| format_color(s.0)),
                x: shadow.map(|s| round3(s.1.x)),
                y: shadow.map(|s| round3(s.1.y)),
                blur: Some(round3(e.blur())),
                spread: shadow.map(|s| round3(s.2)),
                visible: Some(e.visible()),
                show_behind: match e {
                    Effect::DropShadow { show_behind, .. } => Some(*show_behind),
                    _ => None,
                },
            }
        })
        .collect()
}
