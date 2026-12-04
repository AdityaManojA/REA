//! The assistant panel (wave 7): toggle, quick actions, Enter to send.

use super::*;
use crate::assistant_panel::{Chat, ChatCmd, QUICK};
use std::sync::Arc;

fn chat() -> Chat {
    let mut c = Chat::new(Arc::new(|| {}));
    c.open = true;
    c
}

#[test]
fn the_top_bar_button_toggles_the_panel() {
    let ed = Editor::new(demo_document());
    let ctx = ctx();
    assert_eq!(
        click_widget(&ctx, &model(&ed), "assistant panel toggle"),
        [Action::Chat(ChatCmd::Toggle)]
    );
}

#[test]
fn quick_actions_send_their_request_for_a_selection_only() {
    let mut ed = Editor::new(demo_document());
    let ctx = ctx();
    let c = chat();
    let key = format!("chat quick {}", QUICK[0].0);
    assert!(
        click_widget(
            &ctx,
            &Model {
                chat: Some(&c),
                ..model(&ed)
            },
            &key
        )
        .is_empty(),
        "nothing selected"
    );
    ed.select_all();
    let acts = click_widget(
        &ctx,
        &Model {
            chat: Some(&c),
            ..model(&ed)
        },
        &key,
    );
    assert_eq!(acts, [Action::Chat(ChatCmd::Send(QUICK[0].1.to_string()))]);
}

#[test]
fn enter_sends_the_typed_request() {
    let ed = Editor::new(demo_document());
    let ctx = ctx();
    let c = chat();
    let m = Model {
        chat: Some(&c),
        ..model(&ed)
    };
    // The bottom of the panel knows its height from the second frame on.
    frame(&ctx, &m, egui::vec2(W, H), vec![]);
    assert!(click_widget(&ctx, &m, "chat input").is_empty());
    frame(
        &ctx,
        &m,
        egui::vec2(W, H),
        vec![Event::Text("make it red".into())],
    );
    let acts = frame(&ctx, &m, egui::vec2(W, H), vec![key(egui::Key::Enter)])
        .0
        .actions;
    assert!(
        acts.contains(&Action::Chat(ChatCmd::Send("make it red".into()))),
        "{acts:?}"
    );
}
