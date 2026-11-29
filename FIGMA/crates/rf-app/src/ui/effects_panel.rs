//! The Effects section of the properties panel: drop and inner shadows, layer and background
//! blur. Every control reports a `PaintEdit::Effects`.

use egui::{RichText, Sense, Ui};
use rf_model::{EffectKind, MAX_EFFECTS, MAX_EFFECT_BLUR, MAX_EFFECT_OFFSET, MAX_EFFECT_SPREAD};

use super::paint_panel::field;
use super::{colour, paint_eye, test_rect, Action, TEXT_WEAK};
use crate::effects::{EffectEdit, Effects, ItemEdit, Row};
use crate::props::{PaintEdit, Value};

fn act(edit: EffectEdit, dragging: bool) -> Action {
    Action::Paint { edit: PaintEdit::Effects(edit), dragging }
}

pub(super) fn section(ui: &mut Ui, effects: &Effects, out: &mut Vec<Action>) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new("Effects").strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let tip = if *effects == Effects::Mixed { "Replace the mixed effects with one" } else { "Add an effect" };
            let menu = ui.add_enabled_ui(effects.len() < MAX_EFFECTS, |ui| {
                ui.menu_button("+", |ui| {
                    for kind in EffectKind::ALL {
                        let r = ui.button(kind.name());
                        test_rect(ui, &format!("effect add {}", kind.name()), r.rect);
                        if r.clicked() {
                            out.push(act(EffectEdit::Add(kind), false));
                            ui.close();
                        }
                    }
                })
            });
            let r = menu.inner.response.on_hover_text(tip);
            test_rect(ui, "effect add", r.rect);
            super::styles_panel::style_picker(ui, rf_editor::StyleSlot::Effect, out);
        });
    });
    match effects {
        Effects::Mixed => _ = ui.label(RichText::new("Mixed: + replaces every layer's effects").color(TEXT_WEAK)),
        Effects::Items(rows) => {
            for (i, r) in rows.iter().enumerate() {
                ui.push_id(("effect", i), |ui| row(ui, i, r, out));
            }
        }
    }
}

fn row(ui: &mut Ui, i: usize, r: &Row, out: &mut Vec<Action>) {
    let k = format!("effect {i}");
    let edit = |e: ItemEdit, dragging: bool| act(EffectEdit::Item(i, e), dragging);
    ui.horizontal(|ui| {
        let visible = r.visible != Value::Same(false);
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(16.0, 18.0), Sense::click());
        test_rect(ui, &format!("{k} eye"), rect);
        paint_eye(ui.painter(), rect.shrink2(egui::vec2(1.0, 4.0)), visible, if resp.hovered() { 1.0 } else { 0.7 });
        if resp.on_hover_text(if visible { "Hide" } else { "Show" }).clicked() {
            out.push(edit(ItemEdit::Visible(!visible), false));
        }
        if let Value::Same(c) = r.color {
            out.extend(colour(ui, c, |c| PaintEdit::Effects(EffectEdit::Item(i, ItemEdit::Color(c)))));
        }
        ui.label(match r.kind {
            Value::Same(kind) => kind.name(),
            _ => "Mixed",
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let b = ui.small_button("−").on_hover_text("Remove");
            test_rect(ui, &format!("{k} remove"), b.rect);
            if b.clicked() {
                out.push(act(EffectEdit::Remove(i), false));
            }
        });
    });
    let shadow = matches!(r.kind, Value::Same(EffectKind::DropShadow | EffectKind::InnerShadow));
    ui.horizontal(|ui| {
        ui.add_space(20.0);
        if shadow {
            let o = MAX_EFFECT_OFFSET;
            for (name, value, make) in [("X", r.x, ItemEdit::X as fn(f64) -> ItemEdit), ("Y", r.y, ItemEdit::Y)] {
                ui.label(RichText::new(name).color(TEXT_WEAK));
                if let Some((v, dragging)) = field(ui, &format!("{k} {}", name.to_lowercase()), value, 0.0, -o..=o, 0.5, "", 44.0) {
                    out.push(edit(make(v), dragging));
                }
            }
        }
        ui.label(RichText::new("Blur").color(TEXT_WEAK));
        if let Some((v, dragging)) = field(ui, &format!("{k} blur"), r.blur, 4.0, 0.0..=MAX_EFFECT_BLUR, 0.5, "", 44.0) {
            out.push(edit(ItemEdit::Blur(v), dragging));
        }
    });
    if shadow {
        ui.horizontal(|ui| {
            ui.add_space(20.0);
            ui.label(RichText::new("Spread").color(TEXT_WEAK));
            let s = MAX_EFFECT_SPREAD;
            if let Some((v, dragging)) = field(ui, &format!("{k} spread"), r.spread, 0.0, -s..=s, 0.5, "", 44.0) {
                out.push(edit(ItemEdit::Spread(v), dragging));
            }
        });
    }
    if r.kind == Value::Same(EffectKind::DropShadow) {
        ui.horizontal(|ui| {
            ui.add_space(20.0);
            let mut on = r.show_behind == Value::Same(true);
            let c = ui.checkbox(&mut on, "Show behind transparent areas");
            test_rect(ui, &format!("{k} show behind"), c.rect);
            if c.changed() {
                out.push(edit(ItemEdit::ShowBehind(on), false));
            }
        });
    }
    if r.kind == Value::Same(EffectKind::BackgroundBlur) {
        ui.horizontal(|ui| {
            ui.add_space(20.0);
            let note = ui.label(RichText::new("Not drawn yet: kept in the file").color(TEXT_WEAK).small());
            test_rect(ui, &format!("{k} not drawn"), note.rect);
        });
    }
}
