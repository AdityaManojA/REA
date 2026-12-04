//! Prototyping (wave 6): what a layer does when the prototype is played, how frames scroll,
//! and where a page's prototype starts.
//!
//! Every node may carry `Proto` data; pages also hold their flows and presenter settings.
//! Destinations are node ids; one that no longer exists is skipped when the prototype plays
//! (never an error). Expressions are kept as text and checked by the editor and evaluated by
//! the presenter. Files without prototype data load with none.

use serde::{Deserialize, Serialize};

use crate::{CollectionId, Color, ModeId, NodeId, VariableId};

/// Per node at most this many interactions, and per interaction this many actions (counting
/// those inside conditionals).
pub const MAX_INTERACTIONS: usize = 32;
pub const MAX_ACTIONS: usize = 32;
/// Per page at most this many flows.
pub const MAX_FLOWS: usize = 64;

/// A node's prototype data. `Default` is "nothing set"; such nodes write nothing.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Proto {
    /// Drawn and run in order; for one trigger the first matching interaction runs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub interactions: Vec<Interaction>,
    /// Frames: which ways their content scrolls when it overflows.
    #[serde(default, skip_serializing_if = "is_default")]
    pub overflow: Overflow,
    /// Children of a scrolling frame: whether they scroll with its content.
    #[serde(default, skip_serializing_if = "is_default")]
    pub scroll: ScrollBehavior,
    /// Pages only: named starting points of the page's prototype.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub flows: Vec<Flow>,
    /// Pages only: how the presenter shows the page's prototype.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<PresentSettings>,
}

impl Proto {
    pub fn is_empty(&self) -> bool {
        *self == Proto::default()
    }
}

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

/// What starts an interaction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Trigger {
    /// Press and release on the layer without dragging.
    Click,
    /// A drag that starts on the layer.
    Drag,
    /// While the pointer is over the layer; reverts when it leaves.
    Hover,
    /// While the button is held down on the layer; reverts on release.
    Press,
    MouseEnter { delay_ms: u32 },
    MouseLeave { delay_ms: u32 },
    MouseDown { delay_ms: u32 },
    MouseUp { delay_ms: u32 },
    /// Timed from when the screen (or overlay) holding the layer appears.
    AfterDelay { delay_ms: u32 },
    /// A key, optionally with modifiers, written as `"Shift+K"`, `"Enter"`, `"ArrowRight"`.
    Key { key: String },
}

/// A trigger and what it does, in order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Interaction {
    pub trigger: Trigger,
    pub actions: Vec<Action>,
}

/// One step of an interaction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    /// Replace the screen with a top-level frame.
    Navigate {
        to: NodeId,
        transition: Transition,
        #[serde(default)]
        preserve_scroll: bool,
    },
    /// Close the top overlay, else go back to the previous screen (transition reversed).
    Back,
    /// Scroll every scrolling frame around `to` so it shows, `offset` from its top-left.
    ScrollTo {
        to: NodeId,
        transition: Transition,
        #[serde(default)]
        offset: [f64; 2],
    },
    OpenLink {
        url: String,
    },
    /// Show a frame above the screen.
    OpenOverlay {
        to: NodeId,
        transition: Transition,
        #[serde(default)]
        overlay: OverlaySettings,
    },
    /// Replace the top overlay.
    SwapOverlay {
        to: NodeId,
        transition: Transition,
    },
    CloseOverlay,
    /// Show another variant (of the same set) in place of the instance holding the layer.
    ChangeTo {
        to: NodeId,
        transition: Transition,
    },
    /// Give a variable the value of an expression (every mode of it).
    SetVariable {
        variable: VariableId,
        value: Expr,
    },
    /// Switch the mode a collection uses on the screen.
    SetVariableMode {
        collection: CollectionId,
        mode: ModeId,
    },
    /// The first branch whose condition is true runs; a branch without a condition is
    /// "else" and comes last.
    Conditional {
        branches: Vec<Branch>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Branch {
    /// `None`: else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition: Option<Expr>,
    pub actions: Vec<Action>,
}

/// An expression over variables, numbers, text and booleans, as written by the user
/// (e.g. `count + 1`, `theme == "Dark" and open`). Checked by the editor, evaluated by the
/// presenter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Expr(pub String);

/// How a change of screen, overlay or variant is animated.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Transition {
    pub kind: TransitionKind,
    /// Move, push and slide only.
    #[serde(default)]
    pub direction: Direction,
    /// Ignored by instant and by springs (a spring plays until it settles).
    #[serde(default = "default_duration")]
    pub duration_ms: u32,
    #[serde(default)]
    pub easing: Easing,
}

fn default_duration() -> u32 {
    300
}

impl Default for Transition {
    fn default() -> Self {
        Transition {
            kind: TransitionKind::Instant,
            direction: Direction::default(),
            duration_ms: default_duration(),
            easing: Easing::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransitionKind {
    #[default]
    Instant,
    Dissolve,
    /// Layers matched by name and hierarchy tween; the rest dissolve.
    SmartAnimate,
    MoveIn,
    MoveOut,
    Push,
    SlideIn,
    SlideOut,
}

/// The way a move, push or slide travels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    #[default]
    Left,
    Right,
    Up,
    Down,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Easing {
    Linear,
    EaseIn,
    #[default]
    EaseOut,
    EaseInOut,
    EaseInBack,
    EaseOutBack,
    EaseInOutBack,
    /// CSS-style cubic bezier control points (x1, y1, x2, y2).
    Bezier { points: [f32; 4] },
    /// A physical spring; presets: `Easing::GENTLE`, `QUICK`, `BOUNCY`, `SLOW`.
    Spring { mass: f32, stiffness: f32, damping: f32 },
}

impl Easing {
    pub const GENTLE: Easing = Easing::Spring { mass: 1.0, stiffness: 100.0, damping: 15.0 };
    pub const QUICK: Easing = Easing::Spring { mass: 1.0, stiffness: 300.0, damping: 20.0 };
    pub const BOUNCY: Easing = Easing::Spring { mass: 1.0, stiffness: 600.0, damping: 15.0 };
    pub const SLOW: Easing = Easing::Spring { mass: 1.0, stiffness: 80.0, damping: 20.0 };
}

/// Where an overlay shows and how it closes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct OverlaySettings {
    #[serde(default)]
    pub position: OverlayPosition,
    /// A click outside the overlay closes it.
    #[serde(default = "yes")]
    pub close_on_outside: bool,
    /// Drawn over the screen under the overlay; `None` leaves it as is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<Color>,
}

fn yes() -> bool {
    true
}

impl Default for OverlaySettings {
    fn default() -> Self {
        OverlaySettings { position: OverlayPosition::default(), close_on_outside: true, background: None }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum OverlayPosition {
    #[default]
    Center,
    TopLeft,
    TopCenter,
    TopRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
    /// From the top-left of the layer whose interaction opened it.
    Manual { offset: [f64; 2] },
}

/// Which ways a frame's overflowing content scrolls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Overflow {
    #[default]
    None,
    Horizontal,
    Vertical,
    Both,
}

/// How a child of a scrolling frame moves when the frame scrolls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScrollBehavior {
    /// Moves with the content.
    #[default]
    Scrolls,
    /// Stays put (drawn above the content).
    Fixed,
    /// Scrolls until it reaches the frame's edge, then stays there.
    Sticky,
}

/// A named starting point of a page's prototype.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Flow {
    pub name: String,
    /// A top-level frame of the page.
    pub start: NodeId,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}

/// How the presenter shows a page's prototype.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct PresentSettings {
    /// A device frame drawn around the screen (by name, e.g. "Phone", "Tablet", "Desktop");
    /// `None`: no device.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    /// Behind the screen; `None`: the presenter's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<Color>,
    /// Outline the layers that have interactions after a click that does nothing.
    #[serde(default = "yes")]
    pub hotspot_hints: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_proto_writes_nothing_and_a_full_one_round_trips() {
        assert!(Proto::default().is_empty());
        let p = Proto {
            interactions: vec![Interaction {
                trigger: Trigger::Key { key: "Shift+K".into() },
                actions: vec![
                    Action::Back,
                    Action::Conditional {
                        branches: vec![
                            Branch { condition: Some(Expr("count > 1".into())), actions: vec![Action::CloseOverlay] },
                            Branch { condition: None, actions: vec![] },
                        ],
                    },
                ],
            }],
            overflow: Overflow::Vertical,
            scroll: ScrollBehavior::Sticky,
            flows: vec![],
            settings: Some(PresentSettings { device: Some("Phone".into()), background: None, hotspot_hints: true }),
        };
        let s = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<Proto>(&s).unwrap(), p);
        let t: Transition = serde_json::from_str(r#"{"kind":"push"}"#).unwrap();
        assert_eq!((t.duration_ms, t.easing), (300, Easing::EaseOut), "defaults fill in");
    }
}
