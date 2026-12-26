//! The Collaboration window (wave 13) driven with simulated input.

use super::*;
use rf_model::Document;

use crate::collab_app::CollabCmd;
use crate::palette::PanelAction;

/// Clicks `key` after the window settled; the actions without `EndGesture`.
fn click_key(ctx: &egui::Context, m: &Model, key: &str) -> Vec<Action> {
    for _ in 0..3 {
        tall_frame(ctx, m, vec![]);
    }
    let at = rect_of(ctx, key).unwrap_or_else(|| panic!("no widget {key}")).center();
    let press = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() };
    let mut acts = tall_frame(ctx, m, vec![Event::PointerMoved(at), press(true)]);
    acts.extend(tall_frame(ctx, m, vec![press(false)]));
    acts.retain(|a| *a != Action::EndGesture);
    acts
}

#[test]
fn collaboration_window_hosts_or_joins() {
    let ed = Editor::new(Document::new(1));
    let ctx = ctx();
    crate::collab_app::toggle(&ctx);
    assert!(crate::collab_app::is_open(&ctx));
    let m = model(&ed);
    let name = rf_collab::wire::default_name();
    let acts = click_key(&ctx, &m, "collab host");
    assert!(acts.contains(&Action::Panel(PanelAction::Collab(CollabCmd::Host { name: name.clone() }))), "{acts:?}");
    let acts = click_key(&ctx, &m, "collab join");
    let join = CollabCmd::Join { name, address: String::new(), code: String::new() };
    assert!(acts.contains(&Action::Panel(PanelAction::Collab(join))), "{acts:?}");
    crate::collab_app::toggle(&ctx);
    assert!(!crate::collab_app::is_open(&ctx));
}
