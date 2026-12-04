//! Structural checks of prototype data (wave 6), shared by the editor, the MCP layer and
//! file loading: limits, numbers in range, well-formed keys, links and conditionals. Whether
//! destinations, variables and expressions make sense in a document is the editor's check.

use crate::handoff::valid_url;
use crate::paint::valid_color;
use crate::prototype::{
    Action, Branch, Easing, Flow, Interaction, OverlayPosition, PresentSettings, Proto, Transition,
    Trigger, MAX_ACTIONS, MAX_FLOWS, MAX_INTERACTIONS,
};

/// Expressions (set variable, conditions) are 1..=this many chars.
pub const MAX_EXPR_CHARS: usize = 1000;
/// Flow names are 1..=this many chars; descriptions at most `MAX_FLOW_DESCRIPTION_CHARS`.
pub const MAX_FLOW_NAME_CHARS: usize = 200;
pub const MAX_FLOW_DESCRIPTION_CHARS: usize = 2000;
/// Transition durations are at most this long (springs ignore theirs).
pub const MAX_DURATION_MS: u32 = 10_000;
/// Trigger delays are at most this long.
pub const MAX_DELAY_MS: u32 = 600_000;
/// Scroll-to and manual overlay offsets are at most this far, in either direction.
pub const MAX_PROTO_OFFSET: f64 = 100_000.0;
/// The modifiers a key trigger may name, in the order they are written.
pub const KEY_MODIFIERS: [&str; 4] = ["Ctrl", "Alt", "Shift", "Meta"];

impl Proto {
    /// Within the limits above and those of `prototype.rs`, every number finite and in
    /// range, every key, link, expression and conditional well-formed.
    pub fn is_valid(&self) -> bool {
        self.interactions.len() <= MAX_INTERACTIONS
            && self.interactions.iter().all(Interaction::is_valid)
            && self.flows.len() <= MAX_FLOWS
            && self.flows.iter().all(Flow::is_valid)
            && self.settings.as_ref().is_none_or(PresentSettings::is_valid)
    }
}

impl Interaction {
    pub fn is_valid(&self) -> bool {
        trigger_ok(&self.trigger)
            && action_count(&self.actions) <= MAX_ACTIONS
            && self.actions.iter().all(action_ok)
    }
}

impl Flow {
    pub fn is_valid(&self) -> bool {
        valid_flow_name(&self.name)
            && self.description.chars().count() <= MAX_FLOW_DESCRIPTION_CHARS
    }
}

impl PresentSettings {
    pub fn is_valid(&self) -> bool {
        let device = self.device.as_ref().is_none_or(|d| {
            (1..=64).contains(&d.chars().count()) && !d.chars().any(char::is_control)
        });
        device && self.background.as_ref().is_none_or(valid_color)
    }
}

/// A flow name: 1..=`MAX_FLOW_NAME_CHARS` chars, not blank, no control characters.
pub fn valid_flow_name(name: &str) -> bool {
    (1..=MAX_FLOW_NAME_CHARS).contains(&name.chars().count())
        && !name.trim().is_empty()
        && !name.chars().any(char::is_control)
}

/// The actions of `actions`, counting those inside conditionals (and each conditional).
pub fn action_count(actions: &[Action]) -> usize {
    actions
        .iter()
        .map(|a| match a {
            Action::Conditional { branches } => {
                1 + branches
                    .iter()
                    .map(|b| action_count(&b.actions))
                    .sum::<usize>()
            }
            _ => 1,
        })
        .sum()
}

/// A key trigger's key: modifiers from `KEY_MODIFIERS` (each once, in that order) joined
/// with `+` to one key name of 1..=32 chars without spaces, e.g. `"Shift+K"`, `"Enter"`.
pub fn valid_key(key: &str) -> bool {
    let mut parts: Vec<&str> = key.split('+').collect();
    let Some(name) = parts.pop() else {
        return false;
    };
    let mut next = 0;
    for m in parts {
        match KEY_MODIFIERS[next..].iter().position(|k| *k == m) {
            Some(i) => next += i + 1,
            None => return false,
        }
    }
    (1..=32).contains(&name.chars().count())
        && !name.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// An expression's text: 1..=`MAX_EXPR_CHARS` chars, not blank. (Its syntax is checked
/// by the editor.)
pub fn valid_expr_text(text: &str) -> bool {
    (1..=MAX_EXPR_CHARS).contains(&text.chars().count()) && !text.trim().is_empty()
}

fn trigger_ok(t: &Trigger) -> bool {
    match t {
        Trigger::Click | Trigger::Drag | Trigger::Hover | Trigger::Press => true,
        Trigger::MouseEnter { delay_ms }
        | Trigger::MouseLeave { delay_ms }
        | Trigger::MouseDown { delay_ms }
        | Trigger::MouseUp { delay_ms }
        | Trigger::AfterDelay { delay_ms } => *delay_ms <= MAX_DELAY_MS,
        Trigger::Key { key } => valid_key(key),
    }
}

fn offset_ok(o: [f64; 2]) -> bool {
    o.iter()
        .all(|v| v.is_finite() && v.abs() <= MAX_PROTO_OFFSET)
}

/// Durations in range; a bezier's x within 0..=1 and its y finite and within -10..=10; a
/// spring's mass, stiffness and damping positive and at most 1000, 10 000 and 1000.
pub fn valid_transition(t: &Transition) -> bool {
    let easing = match t.easing {
        Easing::Bezier {
            points: [x1, y1, x2, y2],
        } => {
            [x1, x2].iter().all(|x| (0.0..=1.0).contains(x))
                && [y1, y2]
                    .iter()
                    .all(|y| y.is_finite() && (-10.0..=10.0).contains(y))
        }
        Easing::Spring {
            mass,
            stiffness,
            damping,
        } => {
            let ok = |v: f32, max: f32| v.is_finite() && v > 0.0 && v <= max;
            ok(mass, 1000.0) && ok(stiffness, 10_000.0) && ok(damping, 1000.0)
        }
        _ => true,
    };
    t.duration_ms <= MAX_DURATION_MS && easing
}

fn action_ok(a: &Action) -> bool {
    match a {
        Action::Navigate { transition, .. }
        | Action::SwapOverlay { transition, .. }
        | Action::ChangeTo { transition, .. } => valid_transition(transition),
        Action::ScrollTo {
            transition, offset, ..
        } => valid_transition(transition) && offset_ok(*offset),
        Action::OpenOverlay {
            transition,
            overlay,
            ..
        } => {
            let at = match overlay.position {
                OverlayPosition::Manual { offset } => offset_ok(offset),
                _ => true,
            };
            valid_transition(transition)
                && at
                && overlay.background.as_ref().is_none_or(valid_color)
        }
        Action::OpenLink { url } => valid_url(url),
        Action::Back | Action::CloseOverlay | Action::SetVariableMode { .. } => true,
        Action::SetVariable { value, .. } => valid_expr_text(&value.0),
        Action::Conditional { branches } => branches_ok(branches),
    }
}

/// At least one branch; only the last may be "else" (no condition).
fn branches_ok(branches: &[Branch]) -> bool {
    let n = branches.len();
    n >= 1
        && branches
            .iter()
            .enumerate()
            .all(|(i, b)| match &b.condition {
                Some(c) => valid_expr_text(&c.0),
                None => i + 1 == n && n > 1,
            })
        && branches.iter().all(|b| b.actions.iter().all(action_ok))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prototype::Expr;
    use crate::NodeId;

    #[test]
    fn keys_links_limits_and_conditionals_are_checked() {
        for k in [
            "K",
            "Shift+K",
            "Ctrl+Alt+Shift+Meta+ArrowRight",
            "Enter",
            "Plus",
        ] {
            assert!(valid_key(k), "{k}");
        }
        for k in [
            "",
            "Shift+",
            "Shift+Ctrl+K",
            "Hyper+K",
            "Ctrl+Ctrl+K",
            "Page Down",
        ] {
            assert!(!valid_key(k), "{k}");
        }
        let to = NodeId { session: 1, seq: 2 };
        let nav = Action::Navigate {
            to,
            transition: Transition::default(),
            preserve_scroll: false,
        };
        let one = |actions| Proto {
            interactions: vec![Interaction {
                trigger: Trigger::Click,
                actions,
            }],
            ..Default::default()
        };
        assert!(one(vec![nav.clone()]).is_valid());
        assert!(one(vec![]).is_valid(), "an interaction may do nothing yet");
        assert!(!one(vec![nav.clone(); MAX_ACTIONS + 1]).is_valid());
        assert!(!one(vec![Action::OpenLink {
            url: "javascript:alert(1)".into()
        }])
        .is_valid());
        let slow = Transition {
            duration_ms: MAX_DURATION_MS + 1,
            ..Default::default()
        };
        assert!(!one(vec![Action::Navigate {
            to,
            transition: slow,
            preserve_scroll: false
        }])
        .is_valid());
        let bad_curve = Transition {
            easing: Easing::Bezier {
                points: [1.5, 0.0, 0.5, 1.0],
            },
            ..Default::default()
        };
        assert!(!one(vec![Action::ChangeTo {
            to,
            transition: bad_curve
        }])
        .is_valid());
        assert!(valid_transition(&Transition {
            easing: Easing::BOUNCY,
            ..Default::default()
        }));
        let cond = |branches| one(vec![Action::Conditional { branches }]);
        let when = |c: &str| Branch {
            condition: Some(Expr(c.into())),
            actions: vec![Action::Back],
        };
        let other = Branch {
            condition: None,
            actions: vec![],
        };
        assert!(cond(vec![when("a"), when("b"), other.clone()]).is_valid());
        assert!(
            !cond(vec![other.clone(), when("a")]).is_valid(),
            "else comes last"
        );
        assert!(!cond(vec![other]).is_valid(), "else alone");
        assert!(!cond(vec![when(" ")]).is_valid(), "blank condition");
        assert!(!cond(vec![]).is_valid());
        let flows = |name: &str| Proto {
            flows: vec![Flow {
                name: name.into(),
                start: to,
                description: String::new(),
            }],
            ..Default::default()
        };
        assert!(flows("Sign up").is_valid());
        assert!(!flows("  ").is_valid());
    }
}
