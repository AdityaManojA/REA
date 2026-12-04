//! The Prototype tab, driven with simulated input; edits applied the way the app does.

use super::*;
use rf_model::{Document, NewNode, Trigger};

use super::super::prototype_panel::{key_text, ProtoEdit};
use crate::input::Input;

/// Screens A and B and a button in A; the input (Prototype tab shown) and the ids.
fn input() -> (Input, NodeId, NodeId) {
    let mut d = Document::new(1);
    let page = d.first_page();
    let a = d
        .insert(
            page,
            0,
            NewNode::new(NodeKind::Frame, "A", kurbo::Size::new(100.0, 100.0)),
        )
        .unwrap();
    let mut n = NewNode::new(NodeKind::Frame, "B", kurbo::Size::new(100.0, 100.0));
    n.transform = kurbo::Affine::translate((200.0, 0.0));
    d.insert(page, 1, n).unwrap();
    let button = d
        .insert(
            a,
            0,
            NewNode::new(
                NodeKind::RoundedRectangle,
                "Button",
                kurbo::Size::new(20.0, 20.0),
            ),
        )
        .unwrap();
    let mut i = Input::new(
        Editor::new(d),
        rf_scene::Viewport {
            pan: kurbo::Vec2::ZERO,
            zoom: 1.0,
        },
    );
    i.set_prototype(true);
    (i, a, button)
}

fn proto_model(ed: &Editor) -> Model<'_> {
    Model {
        prototype: true,
        chat: None,
        ..model(ed)
    }
}

/// Clicks `key`'s widget in the Prototype tab; the Prototype actions.
fn click_proto(i: &Input, ctx: &egui::Context, key: &str) -> Vec<ProtoEdit> {
    let m = proto_model(&i.editor);
    tall_frame(ctx, &m, vec![]);
    let at = rect_of(ctx, key)
        .unwrap_or_else(|| panic!("no widget {key}"))
        .center();
    let press = |pressed| Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    let mut acts = tall_frame(ctx, &m, vec![Event::PointerMoved(at), press(true)]);
    acts.extend(tall_frame(ctx, &m, vec![press(false)]));
    acts.into_iter()
        .filter_map(|a| {
            if let Action::Proto(e) = a {
                Some(e)
            } else {
                None
            }
        })
        .collect()
}

#[test]
fn the_tabs_switch_and_interactions_are_added_opened_and_removed() {
    let (mut i, _, button) = input();
    let ctx = ctx();
    i.set_prototype(false);
    let acts = tall_click(&i.editor, &ctx, "tab Prototype");
    assert_eq!(acts, [Action::Proto(ProtoEdit::Tab(true))]);
    for e in acts {
        let Action::Proto(e) = e else { unreachable!() };
        e.apply(&mut i).unwrap();
    }
    assert!(i.prototype);
    i.editor.select_ids(&[button], false);
    for e in click_proto(&i, &ctx, "proto add interaction") {
        e.apply(&mut i).unwrap();
    }
    let list = i
        .editor
        .doc()
        .get(button)
        .unwrap()
        .proto
        .interactions
        .clone();
    assert_eq!((list.len(), &list[0].trigger), (1, &Trigger::Click));
    // The new interaction opens in its editor.
    tall_frame(&ctx, &proto_model(&i.editor), vec![]);
    assert!(rect_of(&ctx, "proto choice Trigger").is_some());
    assert!(rect_of(&ctx, "proto add action").is_some());
    for e in click_proto(&i, &ctx, "proto remove interaction 0") {
        e.apply(&mut i).unwrap();
    }
    assert!(i
        .editor
        .doc()
        .get(button)
        .unwrap()
        .proto
        .interactions
        .is_empty());
    assert!(
        i.editor.undo() && i.editor.undo() && !i.editor.can_undo(),
        "one step each"
    );
}

#[test]
fn nothing_selected_shows_flows_and_presenter_settings() {
    let (mut i, a, _) = input();
    let ctx = ctx();
    let page = i.editor.current_page();
    i.editor.add_flow(page, a, None).unwrap();
    for e in click_proto(&i, &ctx, "proto hotspot hints") {
        e.apply(&mut i).unwrap();
    }
    assert_eq!(
        i.editor
            .doc()
            .get(page)
            .unwrap()
            .proto
            .settings
            .as_ref()
            .map(|s| s.hotspot_hints),
        Some(false)
    );
    for e in click_proto(&i, &ctx, "proto remove flow 0") {
        e.apply(&mut i).unwrap();
    }
    assert!(i.editor.flows(page).is_empty());
}

#[test]
fn recorded_keys_are_written_as_key_triggers_name_them() {
    let m = egui::Modifiers {
        shift: true,
        ctrl: true,
        ..Default::default()
    };
    assert_eq!(key_text(egui::Key::K, m), "Ctrl+Shift+K");
    assert_eq!(
        key_text(egui::Key::ArrowRight, Default::default()),
        "ArrowRight"
    );
    assert!(rf_model::valid_key(&key_text(egui::Key::Enter, m)));
}
