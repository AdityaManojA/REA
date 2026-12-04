//! The prototype player (wave 6): plays a page's prototype on a working copy of the
//! document, without a window or GPU.
//!
//! - `expr`: expressions of set-variable actions and conditions (the editor checks them).
//! - `easing`: easing curves and physical springs.
//! - `transition`: where the outgoing and incoming screens are drawn during a transition.
//! - `player`: the play state machine (screens, history, overlays, scrolling, variables,
//!   variant changes, timers, pointer and key input).
//! - `compose`: what is on screen at a moment, as a small document the renderer draws and
//!   hit-testing reads (smart animate tweens included).

pub mod compose;
pub mod easing;
pub mod expr;
pub mod player;
pub mod transition;

pub use compose::{Display, Layer, Scroll};
pub use expr::{check, evaluate, kind_of, Value};
pub use player::{interactions, normalize_key, start_of, Overlay, Player, Visit};
