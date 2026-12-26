//! The select-layer menu: a right click on the canvas lists every layer under the pointer,
//! front-most first, and a click on a name selects it (Shift adds to the selection).

use egui::{Key, Modifiers, Order, Pos2, Sense};
use rf_editor::Editor;
use rf_model::NodeId;

use crate::ui::{record_rect, Action};

#[derive(Debug, Clone)]
struct Menu {
    at: Pos2,
    ids: Vec<NodeId>,
}

fn state_id() -> egui::Id {
    egui::Id::unique("rf-select-menu")
}

/// Opens the menu at screen position `at` for `ids`; none closes it.
pub fn open(ctx: &egui::Context, at: Pos2, ids: Vec<NodeId>) {
    ctx.data_mut(|d| {
        if ids.is_empty() {
            d.remove::<Menu>(state_id());
        } else {
            d.insert_temp(state_id(), Menu { at, ids });
        }
    });
}

/// A layer's name with the frames and groups it is in, e.g. "Card / Title".
fn path_name(ed: &Editor, id: NodeId) -> String {
    let doc = ed.doc();
    let page = ed.current_page();
    let mut names: Vec<&str> = std::iter::successors(Some(id), |i| doc.get(*i).and_then(|n| n.parent))
        .take_while(|i| *i != page)
        .filter_map(|i| doc.get(i))
        .map(|n| n.name.as_str())
        .collect();
    names.reverse();
    names.join(" / ")
}

pub fn show(ctx: &egui::Context, ed: &Editor, out: &mut Vec<Action>) {
    let Some(menu) = ctx.data(|d| d.get_temp::<Menu>(state_id())) else { return };
    let mut close = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
    let area = egui::Area::new(state_id()).order(Order::Foreground).fixed_pos(menu.at).show(ctx, |ui| {
        egui::Frame::menu(ui.style()).show(ui, |ui| {
            ui.set_min_width(160.0);
            egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                for id in menu.ids.iter().filter(|id| ed.doc().get(**id).is_some()) {
                    let selected = ed.selection().contains(id);
                    let r = ui.add(egui::Button::selectable(selected, path_name(ed, *id)).sense(Sense::click()).truncate());
                    record_rect(ui, &format!("select menu {id:?}"), r.rect);
                    if r.clicked() {
                        out.push(Action::Select { id: *id, add: ui.input(|i| i.modifiers.shift) });
                        close = true;
                    }
                }
            });
        });
    });
    // Left clicks only: the right button that opened the menu is still being released.
    close |= area.response.clicked_elsewhere() && ctx.input(|i| i.pointer.primary_clicked());
    if close {
        open(ctx, menu.at, Vec::new());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, PointerButton, RawInput};
    use rf_render::demo_document;

    #[test]
    fn the_menu_survives_the_right_click_that_opened_it_and_closes_on_a_left_click_away() {
        let ed = Editor::new(demo_document());
        let id = crate::layers::rows(ed.doc(), ed.current_page())[0].id;
        let ctx = egui::Context::default();
        let at = Pos2::new(100.0, 100.0);
        let frame = |events: Vec<Event>| {
            let mut out = Vec::new();
            let raw = RawInput { events, ..Default::default() };
            let mut full = ctx.run_ui(raw, |ui| show(ui.ctx(), &ed, &mut out));
            full.textures_delta.clear();
            ctx.data(|d| d.get_temp::<Menu>(state_id())).is_some()
        };
        let press = |pos, button, pressed| Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE };
        frame(vec![Event::PointerMoved(at), press(at, PointerButton::Secondary, true)]);
        open(&ctx, at, vec![id]);
        assert!(frame(vec![]));
        assert!(frame(vec![press(at, PointerButton::Secondary, false)]), "the release keeps it open");
        assert!(frame(vec![]));
        let away = Pos2::new(600.0, 500.0);
        frame(vec![Event::PointerMoved(away), press(away, PointerButton::Primary, true)]);
        assert!(!frame(vec![press(away, PointerButton::Primary, false)]));
    }
}
