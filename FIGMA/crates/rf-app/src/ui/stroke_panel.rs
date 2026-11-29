//! The options under each stroke row: alignment, caps, joins, dashes, arrowheads and
//! per-side widths. Each control reports an `ItemEdit` on that stroke of every selected node.

use egui::{RichText, Ui};
use rf_model::{format_dashes, parse_dashes, ArrowHead, StrokeAlign, StrokeCap, StrokeJoin, StrokeSides, MAX_MITER_LIMIT, MIN_MITER_LIMIT};

use super::paint_panel::{act, field};
use super::{test_rect, Action, TEXT_WEAK};
use crate::appearance::{AppearanceEdit, Dashes, ItemEdit, ListKind, Side, StrokeOptions};
use crate::props::Value;

/// What the selected nodes are, for the options that apply to some shapes only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Shape {
    pub open_paths: bool,
    pub per_side: bool,
}

/// Dash and gap of a newly dashed stroke.
const NEW_DASHES: [f64; 2] = [4.0, 4.0];

fn label(ui: &mut Ui, text: &str) {
    ui.add_sized([44.0, 18.0], egui::Label::new(RichText::new(text).color(TEXT_WEAK)));
}

/// A drop-down recorded as `key`, its entries as `key <name>`.
fn pick<T: Copy + PartialEq>(ui: &mut Ui, key: &str, value: Value<T>, items: &[(T, &str)], width: f32, out: &mut Option<T>) {
    let text = match value {
        Value::Same(v) => items.iter().find(|(t, _)| *t == v).map_or("?", |(_, n)| n),
        _ => "Mixed",
    };
    let combo = egui::ComboBox::from_id_salt(key).width(width).selected_text(text).show_ui(ui, |ui| {
        for (t, name) in items {
            let r = ui.selectable_label(value == Value::Same(*t), *name);
            test_rect(ui, &format!("{key} {name}"), r.rect);
            if r.clicked() {
                *out = Some(*t);
            }
        }
    });
    test_rect(ui, key, combo.response.rect);
}

const ARROWS: [(ArrowHead, &str); 5] = [
    (ArrowHead::None, "None"),
    (ArrowHead::Line, "Line"),
    (ArrowHead::Triangle, "Triangle"),
    (ArrowHead::Circle, "Circle"),
    (ArrowHead::Square, "Square"),
];

pub(super) fn options(ui: &mut Ui, i: usize, o: &StrokeOptions, shape: Shape, out: &mut Vec<Action>) {
    let k = format!("stroke {i}");
    let edit = |e: ItemEdit, dragging: bool| act(AppearanceEdit::Item(ListKind::Stroke, i, e), dragging);
    // Alignment (closed shapes only: open paths are always centred).
    if !shape.open_paths {
        ui.horizontal(|ui| {
            ui.add_space(20.0);
            label(ui, "Align");
            for (a, name, tip) in [
                (StrokeAlign::Inside, "Inside", "Inside the outline"),
                (StrokeAlign::Center, "Center", "Centred on the outline"),
                (StrokeAlign::Outside, "Outside", "Outside the outline"),
            ] {
                let r = ui.selectable_label(o.align == Value::Same(a), name).on_hover_text(tip);
                test_rect(ui, &format!("{k} align {name}"), r.rect);
                if r.clicked() {
                    out.push(edit(ItemEdit::Align(a), false));
                }
            }
        });
    }
    // Caps and joins.
    ui.horizontal(|ui| {
        ui.add_space(20.0);
        label(ui, "Cap");
        let mut cap = None;
        pick(ui, &format!("{k} cap"), o.cap, &[(StrokeCap::Butt, "Butt"), (StrokeCap::Round, "Round"), (StrokeCap::Square, "Square")], 56.0, &mut cap);
        out.extend(cap.map(|c| edit(ItemEdit::Cap(c), false)));
        let mut join = None;
        pick(ui, &format!("{k} join"), o.join, &[(StrokeJoin::Miter, "Miter"), (StrokeJoin::Round, "Round"), (StrokeJoin::Bevel, "Bevel")], 56.0, &mut join);
        out.extend(join.map(|j| edit(ItemEdit::Join(j), false)));
    });
    if o.join == Value::Same(StrokeJoin::Miter) {
        ui.horizontal(|ui| {
            ui.add_space(20.0);
            label(ui, "Miter");
            let r = MIN_MITER_LIMIT..=MAX_MITER_LIMIT;
            if let Some((v, dragging)) = field(ui, &format!("{k} miter"), o.miter_limit, 4.0, r, 0.1, "", 52.0) {
                out.push(edit(ItemEdit::MiterLimit(v), dragging));
            }
        });
    }
    dashes(ui, &k, &o.dashes, &edit, out);
    if shape.open_paths {
        ui.horizontal(|ui| {
            ui.add_space(20.0);
            label(ui, "Arrows");
            let mut start = None;
            pick(ui, &format!("{k} start"), o.start_arrow, &ARROWS, 64.0, &mut start);
            out.extend(start.map(|a| edit(ItemEdit::StartArrow(a), false)));
            let mut end = None;
            pick(ui, &format!("{k} end"), o.end_arrow, &ARROWS, 64.0, &mut end);
            out.extend(end.map(|a| edit(ItemEdit::EndArrow(a), false)));
        });
    }
    if shape.per_side {
        sides(ui, &k, &o.sides, &edit, out);
    }
}

fn dashes(ui: &mut Ui, k: &str, value: &Value<Vec<f64>>, edit: &dyn Fn(ItemEdit, bool) -> Action, out: &mut Vec<Action>) {
    let dashed = matches!(value, Value::Same(d) if !d.is_empty());
    ui.horizontal(|ui| {
        ui.add_space(20.0);
        let mut on = dashed;
        let r = ui.checkbox(&mut on, if *value == Value::Mixed { "Dashed (mixed)" } else { "Dashed" });
        test_rect(ui, &format!("{k} dashed"), r.rect);
        if r.clicked() {
            let d = if on { Dashes::new(&NEW_DASHES) } else { Dashes::new(&[]) };
            out.extend(d.map(|d| edit(ItemEdit::Dashes(d), false)));
        }
    });
    let Value::Same(d) = value else { return };
    if d.is_empty() {
        return;
    }
    if d.len() == 2 {
        ui.horizontal(|ui| {
            ui.add_space(20.0);
            for (j, name) in [(0, "Dash"), (1, "Gap")] {
                label(ui, name);
                if let Some((v, dragging)) = field(ui, &format!("{k} {}", name.to_lowercase()), Value::Same(d[j]), 4.0, 0.1..=1000.0, 0.1, "", 44.0) {
                    let mut new = d.clone();
                    new[j] = v;
                    out.extend(Dashes::new(&new).map(|d| edit(ItemEdit::Dashes(d), dragging)));
                }
            }
        });
    }
    ui.horizontal(|ui| {
        ui.add_space(20.0);
        label(ui, "Pattern");
        // The typed text lives in egui's memory while the field has focus; it is applied
        // when the field lets go (Enter, click away) and is a valid pattern.
        let id = ui.make_persistent_id((k, "pattern"));
        let mut text = ui.data_mut(|m| m.get_temp::<String>(id)).unwrap_or_else(|| format_dashes(d));
        let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(110.0)).on_hover_text("On and off lengths, e.g. 8, 4, 2, 4 (2 to 8 values)");
        test_rect(ui, &format!("{k} pattern"), r.rect);
        if r.has_focus() {
            ui.data_mut(|m| m.insert_temp(id, text.clone()));
        } else {
            ui.data_mut(|m| m.remove::<String>(id));
        }
        if r.lost_focus() {
            match parse_dashes(&text) {
                Some(v) if v != *d => out.extend(Dashes::new(&v).map(|d| edit(ItemEdit::Dashes(d), false))),
                Some(_) => {}
                None => _ = ui.label(RichText::new("2–8 positive lengths").color(TEXT_WEAK).small()),
            }
        }
    });
}

fn sides(ui: &mut Ui, k: &str, value: &Value<Option<StrokeSides>>, edit: &dyn Fn(ItemEdit, bool) -> Action, out: &mut Vec<Action>) {
    let on = matches!(value, Value::Same(Some(_)));
    ui.horizontal(|ui| {
        ui.add_space(20.0);
        let mut check = on;
        let r = ui.checkbox(&mut check, if *value == Value::Mixed { "Per side (mixed)" } else { "Per side" });
        test_rect(ui, &format!("{k} per side"), r.rect);
        if r.clicked() {
            out.push(edit(ItemEdit::PerSide(check), false));
        }
    });
    let Value::Same(Some(s)) = value else { return };
    ui.horizontal(|ui| {
        ui.add_space(20.0);
        for (side, name, v) in [(Side::Top, "T", s.top), (Side::Right, "R", s.right), (Side::Bottom, "B", s.bottom), (Side::Left, "L", s.left)] {
            ui.label(RichText::new(name).color(TEXT_WEAK));
            if let Some((v, dragging)) = field(ui, &format!("{k} side {name}"), Value::Same(v), 1.0, 0.0..=10_000.0, 0.1, "", 34.0) {
                out.push(edit(ItemEdit::SideWidth(side, v), dragging));
            }
        }
    });
}
