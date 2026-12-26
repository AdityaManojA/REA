//! Renaming several layers at once: a match and a replacement, with numbering. In the
//! replacement `$&` is the layer's current name, `$n` a number counting up down the layers
//! list and `$N` one counting down; repeating the letter pads with zeros (`$nn` gives 01).
//! An empty match renames the whole name. Applying is one undo step.

use egui::{Align2, Key, Modifiers, RichText};
use rf_editor::Editor;
use rf_model::NodeId;

use crate::palette::PanelAction;
use crate::ui::{record_rect, Action};

/// `replacement` with its `$` codes filled in for a layer called `name`.
fn expand(replacement: &str, name: &str, up: u64, down: u64) -> String {
    let mut out = String::new();
    let mut chars = replacement.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, chars.peek()) {
            ('$', Some('&')) => {
                chars.next();
                out.push_str(name);
            }
            ('$', Some(&code @ ('n' | 'N'))) => {
                let mut width = 0;
                while chars.next_if_eq(&code).is_some() {
                    width += 1;
                }
                let n = if code == 'n' { up } else { down };
                out.push_str(&format!("{n:0width$}"));
            }
            _ => out.push(c),
        }
    }
    out
}

/// The new names of `layers` (in layers-list order), numbered from `start`. Only the layers
/// containing `matching` are renamed and counted; names that do not change are left out.
pub fn new_names(layers: &[(NodeId, String)], matching: &str, replacement: &str, start: u64) -> Vec<(NodeId, String)> {
    if matching.is_empty() && replacement.is_empty() {
        return Vec::new();
    }
    let hit: Vec<&(NodeId, String)> = layers.iter().filter(|(_, n)| n.contains(matching)).collect();
    let total = hit.len() as u64;
    hit.iter()
        .zip(0..)
        .filter_map(|((id, name), i)| {
            let with = expand(replacement, name, start.saturating_add(i), start.saturating_add(total - 1 - i));
            let new = if matching.is_empty() { with } else { name.replace(matching, &with) };
            let new = new.trim();
            (!new.is_empty() && new != name).then(|| (*id, new.to_string()))
        })
        .collect()
}

/// The selected layers with their names, in the order of the layers list.
pub fn selected_layers(ed: &Editor) -> Vec<(NodeId, String)> {
    let rows = crate::layers::rows(ed.doc(), ed.current_page());
    rows.into_iter().filter(|r| ed.selection().contains(&r.id)).map(|r| (r.id, r.name)).collect()
}

/// Renames each layer as ONE undo step. False when nothing changed.
pub fn apply(ed: &mut Editor, names: &[(NodeId, String)]) -> bool {
    if !ed.begin_group("Rename layers") {
        return false;
    }
    for (id, name) in names {
        ed.rename(*id, name.clone());
    }
    ed.end_group()
}

#[derive(Debug, Clone)]
struct State {
    matching: String,
    replacement: String,
    start: u64,
    focus: bool,
}

fn state_id() -> egui::Id {
    egui::Id::unique("rf-rename-layers")
}

pub fn open(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(state_id(), State { matching: String::new(), replacement: String::new(), start: 1, focus: true }));
}

pub fn show(ctx: &egui::Context, ed: &Editor, out: &mut Vec<Action>) {
    let Some(mut st) = ctx.data(|d| d.get_temp::<State>(state_id())) else { return };
    let layers = selected_layers(ed);
    if layers.is_empty() {
        ctx.data_mut(|d| d.remove::<State>(state_id()));
        return;
    }
    let mut close = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
    egui::Window::new("Rename layers").resizable(false).collapsible(false).anchor(Align2::CENTER_TOP, [0.0, 72.0]).show(ctx, |ui| {
        ui.set_width(320.0);
        let mut enter = false;
        let mut field = |ui: &mut egui::Ui, key: &str, label: &str, text: &mut String, hint: &str, focus: bool| {
            ui.label(label);
            let r = ui.add(egui::TextEdit::singleline(text).hint_text(hint).desired_width(f32::INFINITY));
            record_rect(ui, key, r.rect);
            if focus {
                r.request_focus();
            }
            enter |= r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        };
        let focus = std::mem::take(&mut st.focus);
        field(ui, "rename match", "Match (empty: the whole name)", &mut st.matching, "text to find", false);
        field(ui, "rename with", "Rename to", &mut st.replacement, "e.g. Icon $nn", focus);
        ui.horizontal(|ui| {
            ui.label("Start at");
            ui.add(egui::DragValue::new(&mut st.start).speed(0.2));
        });
        ui.label(RichText::new("$& current name, $n counts up, $N counts down, $nn pads with zeros").small().weak());
        let names = new_names(&layers, &st.matching, &st.replacement, st.start);
        ui.separator();
        for (id, new) in names.iter().take(5) {
            let old = layers.iter().find(|l| l.0 == *id).map_or("", |l| &l.1);
            ui.label(format!("{old}  to  {new}"));
        }
        ui.label(RichText::new(format!("{} of {} layers change", names.len(), layers.len())).weak());
        ui.horizontal(|ui| {
            let r = ui.add_enabled(!names.is_empty(), egui::Button::new("Rename"));
            record_rect(ui, "rename apply", r.rect);
            if (r.clicked() || enter) && !names.is_empty() {
                out.push(Action::Panel(PanelAction::RenameLayers(names.clone())));
                close = true;
            }
            close |= ui.button("Cancel").clicked();
        });
    });
    ctx.data_mut(|d| {
        if close {
            d.remove::<State>(state_id());
        } else {
            d.insert_temp(state_id(), st);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use rf_render::demo_document;

    fn layers(names: &[&str]) -> Vec<(NodeId, String)> {
        let mut doc = rf_model::Document::new(1);
        let root = doc.first_page();
        names
            .iter()
            .map(|n| {
                let node = rf_model::NewNode::new(rf_model::NodeKind::Ellipse, *n, kurbo::Size::new(1.0, 1.0));
                (doc.insert(root, 0, node).unwrap(), n.to_string())
            })
            .collect()
    }

    fn names(out: Vec<(NodeId, String)>) -> Vec<String> {
        out.into_iter().map(|(_, n)| n).collect()
    }

    #[test]
    fn match_replace_and_numbering() {
        let l = layers(&["Icon copy", "Icon", "Label"]);
        assert_eq!(names(new_names(&l, "Icon", "Glyph", 1)), ["Glyph copy", "Glyph"]);
        assert_eq!(names(new_names(&l, "", "Item $n", 1)), ["Item 1", "Item 2", "Item 3"]);
        assert_eq!(names(new_names(&l, "", "Item $N", 1)), ["Item 3", "Item 2", "Item 1"]);
        assert_eq!(names(new_names(&l, "", "$& $nnn", 9)), ["Icon copy 009", "Icon 010", "Label 011"]);
        assert_eq!(names(new_names(&l, "Icon", "$&", 1)), ["Icon copy copy"], "$& is the whole current name; no change is left out");
        assert!(new_names(&l, "", "", 1).is_empty());
        assert!(new_names(&l, "Label", "  ", 1).is_empty(), "a name cannot become empty");
        assert_eq!(names(new_names(&l, "Label", "$ $x", 1)), ["$ $x"]);
    }

    #[test]
    fn applying_is_one_undo_step() {
        let mut ed = Editor::new(demo_document());
        ed.select_all();
        let layers = selected_layers(&ed);
        assert!(!layers.is_empty());
        let changes = new_names(&layers, "", "Layer $n", 1);
        assert!(apply(&mut ed, &changes));
        assert_eq!(selected_layers(&ed)[0].1, "Layer 1");
        assert!(ed.undo());
        assert_eq!(selected_layers(&ed), layers);
        assert!(!ed.can_undo());
    }
}
