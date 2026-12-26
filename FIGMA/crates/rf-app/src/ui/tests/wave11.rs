//! Wave 11 controls driven with simulated input: image adjustments, the record button of a
//! flow, and the Libraries and Scripts windows.

use super::*;
use rf_model::{AssetKind, Document, ImagePaint, ImageScaleMode, NewNode, Paint};

use crate::libraries::{AssetView, LibView, LibraryCmd};
use crate::palette::PanelAction;
use crate::props::PaintEdit;
use crate::scripts_panel::ScriptCmd;

/// Clicks `key` in a tall frame with model `m`; the actions without `EndGesture`.
fn click_in(ctx: &egui::Context, m: &Model, key: &str) -> Vec<Action> {
    // Windows settle their size and place over the first frames.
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
fn image_fills_show_adjustment_sliders_and_reset() {
    let mut d = Document::new(1);
    let page = d.first_page();
    let mut n = NewNode::new(NodeKind::RoundedRectangle, "Photo", kurbo::Size::new(100.0, 100.0));
    let adjust = rf_model::ImageAdjust { exposure: 0.5, ..Default::default() };
    n.fills = vec![Paint::Image(ImagePaint { adjust, ..ImagePaint::new(rf_model::ImageId::of(b"x"), ImageScaleMode::Fill) })];
    let id = d.insert(page, 0, n).unwrap();
    let mut ed = Editor::new(d);
    ed.select_ids(&[id], false);
    let ctx = ctx();
    tall_frame(&ctx, &model(&ed), vec![]);
    for name in ["exposure", "contrast", "saturation", "temperature", "tint"] {
        assert!(rect_of(&ctx, &format!("image 0 {name}")).is_some(), "{name} slider");
    }
    let acts = click_in(&ctx, &model(&ed), "image 0 reset");
    assert!(acts.contains(&Action::Paint { edit: PaintEdit::ImageAdjust(0, rf_model::ImageAdjust::default()), dragging: false }), "{acts:?}");
}

#[test]
fn a_flow_has_a_record_button() {
    let mut d = Document::new(1);
    let page = d.first_page();
    let a = d.insert(page, 0, NewNode::new(NodeKind::Frame, "A", kurbo::Size::new(100.0, 100.0))).unwrap();
    let mut ed = Editor::new(d);
    ed.add_flow(page, a, Some("Onboarding".into())).unwrap();
    let ctx = ctx();
    let mut m = model(&ed);
    m.prototype = true;
    let acts = click_in(&ctx, &m, "proto record flow 0");
    assert!(acts.contains(&Action::Io(crate::files::IoCmd::RecordGif(Some("Onboarding".into())))), "{acts:?}");
}

#[test]
fn libraries_window_lists_assets_and_sends_commands() {
    let ed = Editor::new(Document::new(1));
    let ctx = ctx();
    let asset = |name: &str, imported, changed| AssetView { kind: AssetKind::Component, id: NodeId { session: 5, seq: 1 }, name: name.into(), imported, changed };
    let lib = LibView { id: "lib".into(), name: "UI kit".into(), path: "ui.rf".into(), problem: String::new(), assets: vec![asset("Button", false, false), asset("Card", true, true)] };
    crate::libraries::set_view(&ctx, vec![lib], true);
    assert!(crate::libraries::is_open(&ctx));
    let m = model(&ed);
    let acts = click_in(&ctx, &m, "libraries use Button");
    assert!(acts.contains(&Action::Panel(PanelAction::Library(LibraryCmd::Import { library: "lib".into(), kind: AssetKind::Component, id: NodeId { session: 5, seq: 1 } }))), "{acts:?}");
    let acts = click_in(&ctx, &m, "libraries update all");
    assert!(acts.contains(&Action::Panel(PanelAction::Library(LibraryCmd::UpdateAll))));
    let acts = click_in(&ctx, &m, "libraries publish");
    assert!(acts.contains(&Action::Panel(PanelAction::Library(LibraryCmd::Publish(true)))));
    let acts = click_in(&ctx, &m, "libraries link");
    assert!(acts.contains(&Action::Panel(PanelAction::Library(LibraryCmd::Link))));
}

#[test]
fn scripts_window_saves_and_runs_the_edited_script() {
    let mut ed = Editor::new(Document::new(1));
    ed.set_scripts(vec![rf_model::Script { name: "Grid".into(), source: "[]".into() }]);
    let ctx = ctx();
    crate::scripts_panel::toggle(&ctx);
    assert!(crate::scripts_panel::is_open(&ctx));
    let m = model(&ed);
    click_in(&ctx, &m, "scripts item 0");
    let acts = click_in(&ctx, &m, "scripts run");
    assert!(acts.contains(&Action::Panel(PanelAction::Script(ScriptCmd::Run { name: "Grid".into(), source: "[]".into() }))), "{acts:?}");
    let acts = click_in(&ctx, &m, "scripts save");
    assert!(acts.contains(&Action::Panel(PanelAction::Script(ScriptCmd::Save { index: Some(0), name: "Grid".into(), source: "[]".into() }))), "{acts:?}");
    let acts = click_in(&ctx, &m, "scripts delete");
    assert!(acts.contains(&Action::Panel(PanelAction::Script(ScriptCmd::Delete(0)))));
}
