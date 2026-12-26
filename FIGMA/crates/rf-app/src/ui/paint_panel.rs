//! The Layer (opacity, blend mode), Fill and Stroke sections of the properties panel. Rows
//! are listed top first, as in the layers list; every control reports a `PaintEdit`.

use egui::{Color32, DragValue, Mesh, Pos2, RichText, Sense, Ui};
use rf_model::{BlendMode, Color, GradientStop, PaintKind, MAX_GRADIENT_STOPS, MAX_PAINTS, MIN_GRADIENT_STOPS};

use super::{colour, paint_eye, test_rect, to_c32, Action, HOVER, TEXT, TEXT_WEAK};
use crate::appearance::{Appearance, AppearanceEdit, Item, ItemEdit, List, ListKind};
use rf_editor::StyleSlot;
use crate::input::PALETTE;
use crate::props::{PaintEdit, Value};

pub(super) fn act(edit: AppearanceEdit, dragging: bool) -> Action {
    Action::Paint { edit: PaintEdit::Appearance(edit), dragging }
}

/// A number field recorded for tests under `key`; `mixed` shows "Mixed".
#[allow(clippy::too_many_arguments)]
pub(super) fn field(ui: &mut Ui, key: &str, value: Value<f64>, default: f64, range: std::ops::RangeInclusive<f64>, speed: f64, suffix: &str, width: f32) -> Option<(f64, bool)> {
    let (mut v, mixed) = match value {
        Value::Same(v) => (v, false),
        _ => (default, true),
    };
    let start = v;
    let mut dv = DragValue::new(&mut v).speed(speed).range(range).max_decimals(1).suffix(suffix).update_while_editing(false);
    if mixed {
        dv = dv.custom_formatter(|_, _| "Mixed".to_string());
    }
    let resp = ui.add_sized([width, 20.0], dv);
    test_rect(ui, key, resp.rect);
    (resp.changed() && v != start).then(|| (v, resp.dragged()))
}

fn percent(value: Value<f32>) -> Value<f64> {
    match value {
        Value::Same(v) => Value::Same((f64::from(v) * 100.0).round()),
        Value::Mixed => Value::Mixed,
        Value::None => Value::None,
    }
}

#[derive(Clone, Copy)]
enum Glyph {
    Up,
    Down,
    Minus,
}

/// A small drawn icon button recorded under `key` (the UI font has no arrow glyphs).
fn icon(ui: &mut Ui, key: &str, glyph: Glyph, tip: &str, enabled: bool) -> bool {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (r, resp) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), sense);
    test_rect(ui, key, r);
    if enabled && resp.hovered() {
        ui.painter().rect_filled(r, 3.0, HOVER);
    }
    let color = if enabled { *TEXT } else { TEXT_WEAK.gamma_multiply(0.5) };
    let (c, h) = (r.center(), 3.5);
    let p = ui.painter();
    match glyph {
        Glyph::Up => _ = p.add(egui::Shape::convex_polygon(vec![c + egui::vec2(0.0, -h), c + egui::vec2(h, h), c + egui::vec2(-h, h)], color, egui::Stroke::NONE)),
        Glyph::Down => _ = p.add(egui::Shape::convex_polygon(vec![c + egui::vec2(-h, -h), c + egui::vec2(h, -h), c + egui::vec2(0.0, h)], color, egui::Stroke::NONE)),
        Glyph::Minus => _ = p.line_segment([c - egui::vec2(h + 0.5, 0.0), c + egui::vec2(h + 0.5, 0.0)], egui::Stroke::new(1.5, color)),
    }
    enabled && resp.on_hover_text(tip).clicked()
}

/// A small text button recorded under `key`.
fn button(ui: &mut Ui, key: &str, text: &str, tip: &str, enabled: bool) -> bool {
    let r = ui.add_enabled(enabled, egui::Button::new(text).small()).on_hover_text(tip);
    test_rect(ui, key, r.rect);
    r.clicked()
}

pub(super) fn appearance(ui: &mut Ui, a: &Appearance, out: &mut Vec<Action>) {
    layer(ui, a, out);
    let shape = super::stroke_panel::Shape { open_paths: a.open_paths, per_side: a.per_side };
    list(ui, ListKind::Fill, &a.fills, shape, out);
    swatches(ui, out);
    list(ui, ListKind::Stroke, &a.strokes, shape, out);
}

fn layer(ui: &mut Ui, a: &Appearance, out: &mut Vec<Action>) {
    ui.add_space(4.0);
    ui.label(RichText::new("Layer").strong());
    ui.horizontal(|ui| {
        ui.label(RichText::new("Opacity").color(TEXT_WEAK)).on_hover_text("Keys 1–9 set 10–90%, 0 sets 100%");
        if let Some((v, dragging)) = field(ui, "layer opacity", percent(a.opacity), 100.0, 0.0..=100.0, 1.0, "%", 56.0) {
            out.push(act(AppearanceEdit::Opacity((v / 100.0) as f32), dragging));
        }
        let text = match a.blend {
            Value::Same(b) => b.name(),
            _ => "Mixed",
        };
        let combo = egui::ComboBox::from_id_salt("rf-blend").width(96.0).selected_text(text).show_ui(ui, |ui| {
            for b in BlendMode::ALL {
                let r = ui.selectable_label(a.blend == Value::Same(b), b.name());
                test_rect(ui, &format!("blend {}", b.name()), r.rect);
                if r.clicked() {
                    out.push(act(AppearanceEdit::Blend(b), false));
                }
            }
        });
        test_rect(ui, "blend", combo.response.rect);
    });
}

fn key(kind: ListKind) -> &'static str {
    match kind {
        ListKind::Fill => "fill",
        ListKind::Stroke => "stroke",
    }
}

fn list(ui: &mut Ui, kind: ListKind, list: &List, shape: super::stroke_panel::Shape, out: &mut Vec<Action>) {
    let k = key(kind);
    let title = if kind == ListKind::Fill { "Fill" } else { "Stroke" };
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let tip = if *list == List::Mixed { format!("Replace the mixed {k}s with one") } else { format!("Add a {k}") };
            if button(ui, &format!("{k} add"), "+", &tip, list.len() < MAX_PAINTS) {
                out.push(act(AppearanceEdit::Add(kind), false));
            }
            super::styles_panel::style_picker(ui, if kind == ListKind::Fill { StyleSlot::Fill } else { StyleSlot::Stroke }, out);
        });
    });
    match list {
        List::Mixed => _ = ui.label(RichText::new(format!("Mixed: + replaces every layer's {k}s")).color(TEXT_WEAK)),
        List::Items(items) => {
            for i in (0..items.len()).rev() {
                ui.push_id((k, i), |ui| {
                    row(ui, kind, i, &items[i], items.len(), out);
                    if let Some(o) = &items[i].stroke {
                        super::stroke_panel::options(ui, i, o, shape, out);
                    }
                });
            }
        }
    }
}

fn row(ui: &mut Ui, kind: ListKind, i: usize, it: &Item, len: usize, out: &mut Vec<Action>) {
    let k = format!("{} {i}", key(kind));
    let edit = |e: ItemEdit, dragging: bool| act(AppearanceEdit::Item(kind, i, e), dragging);
    ui.horizontal(|ui| {
        // Visibility.
        let visible = it.visible != Value::Same(false);
        let (r, resp) = ui.allocate_exact_size(egui::vec2(16.0, 18.0), Sense::click());
        test_rect(ui, &format!("{k} eye"), r);
        paint_eye(ui.painter(), r.shrink2(egui::vec2(1.0, 4.0)), visible, if resp.hovered() { 1.0 } else { 0.7 });
        if resp.on_hover_text(if visible { "Hide" } else { "Show" }).clicked() {
            out.push(edit(ItemEdit::Visible(!visible), false));
        }
        // Colour (solid) or a gradient preview.
        match (it.kind, it.color, &it.stops) {
            (Value::Same(PaintKind::Solid), Value::Same(c), _) => out.extend(colour(ui, c, |c| PaintEdit::Appearance(AppearanceEdit::Item(kind, i, ItemEdit::Color(c))))),
            (Value::Same(_), _, Value::Same(stops)) => gradient_swatch(ui, stops),
            _ => _ = ui.label(RichText::new("Mixed").color(TEXT_WEAK)),
        }
        // Type.
        let text = match it.kind {
            Value::Same(t) => t.name(),
            _ => "Mixed",
        };
        let combo = egui::ComboBox::from_id_salt("type").width(62.0).selected_text(text).show_ui(ui, |ui| {
            for t in PaintKind::ALL {
                let r = ui.selectable_label(it.kind == Value::Same(t), t.name());
                test_rect(ui, &format!("{k} type {}", t.name()), r.rect);
                if r.clicked() {
                    out.push(edit(ItemEdit::Kind(t), false));
                }
            }
        });
        test_rect(ui, &format!("{k} type"), combo.response.rect);
        if let Some((v, dragging)) = field(ui, &format!("{k} opacity"), percent(it.opacity), 100.0, 0.0..=100.0, 1.0, "%", 50.0) {
            out.push(edit(ItemEdit::Opacity((v / 100.0) as f32), dragging));
        }
    });
    ui.horizontal(|ui| {
        ui.add_space(20.0);
        if icon(ui, &format!("{k} up"), Glyph::Up, "Move up", i + 1 < len) {
            out.push(act(AppearanceEdit::Move(kind, i, i + 1), false));
        }
        if icon(ui, &format!("{k} down"), Glyph::Down, "Move down", i > 0) {
            out.push(act(AppearanceEdit::Move(kind, i, i - 1), false));
        }
        if icon(ui, &format!("{k} remove"), Glyph::Minus, "Remove", true) {
            out.push(act(AppearanceEdit::Remove(kind, i), false));
        }
        if kind == ListKind::Stroke {
            ui.label(RichText::new("Width").color(TEXT_WEAK));
            if let Some((v, dragging)) = field(ui, &format!("{k} width"), it.width, 1.0, 0.0..=10_000.0, 0.1, "", 52.0) {
                out.push(edit(ItemEdit::Width(v), dragging));
            }
        }
        if matches!(it.kind, Value::Same(PaintKind::Linear | PaintKind::Angular)) {
            ui.label(RichText::new("Angle°").color(TEXT_WEAK));
            if let Some((v, dragging)) = field(ui, &format!("{k} angle"), it.angle, 0.0, -360.0..=360.0, 1.0, "", 48.0) {
                out.push(edit(ItemEdit::Angle(v), dragging));
            }
        }
    });
    if matches!(it.kind, Value::Same(PaintKind::Linear | PaintKind::Radial | PaintKind::Angular)) {
        stops(ui, kind, i, &it.stops, out);
    }
}

/// The stops editor: colour and offset per stop, remove, add.
fn stops(ui: &mut Ui, kind: ListKind, i: usize, stops: &Value<Vec<GradientStop>>, out: &mut Vec<Action>) {
    let k = format!("{} {i}", key(kind));
    let item = move |e: ItemEdit| PaintEdit::Appearance(AppearanceEdit::Item(kind, i, e));
    let edit = |e: ItemEdit, dragging: bool| Action::Paint { edit: item(e), dragging };
    let Value::Same(stops) = stops else {
        ui.horizontal(|ui| {
            ui.add_space(20.0);
            ui.label(RichText::new("Mixed stops").color(TEXT_WEAK));
        });
        return;
    };
    for (j, s) in stops.iter().enumerate() {
        ui.horizontal(|ui| {
            ui.add_space(20.0);
            ui.label(RichText::new(format!("Stop {}", j + 1)).color(TEXT_WEAK).small());
            out.extend(colour(ui, s.color, |c| item(ItemEdit::StopColor(j, c))));
            let offset = Value::Same((f64::from(s.offset) * 100.0).round());
            if let Some((v, dragging)) = field(ui, &format!("{k} stop {j}"), offset, 0.0, 0.0..=100.0, 0.5, "%", 50.0) {
                out.push(edit(ItemEdit::StopOffset(j, (v / 100.0) as f32), dragging));
            }
            if icon(ui, &format!("{k} stop {j} remove"), Glyph::Minus, "Remove stop", stops.len() > MIN_GRADIENT_STOPS) {
                out.push(edit(ItemEdit::RemoveStop(j), false));
            }
        });
    }
    ui.horizontal(|ui| {
        ui.add_space(20.0);
        if button(ui, &format!("{k} add stop"), "+ Stop", "Add a stop in the widest gap", stops.len() < MAX_GRADIENT_STOPS) {
            out.push(edit(ItemEdit::AddStop, false));
        }
    });
}

/// A small left-to-right preview of the stops.
fn gradient_swatch(ui: &mut Ui, stops: &[GradientStop]) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(32.0, 16.0), Sense::hover());
    let mut mesh = Mesh::default();
    let x = |o: f32| r.left() + o.clamp(0.0, 1.0) * r.width();
    let mut push = |x0: f32, x1: f32, a: Color32, b: Color32| {
        let i = mesh.vertices.len() as u32;
        mesh.colored_vertex(Pos2::new(x0, r.top()), a);
        mesh.colored_vertex(Pos2::new(x1, r.top()), b);
        mesh.colored_vertex(Pos2::new(x1, r.bottom()), b);
        mesh.colored_vertex(Pos2::new(x0, r.bottom()), a);
        mesh.add_triangle(i, i + 1, i + 2);
        mesh.add_triangle(i, i + 2, i + 3);
    };
    if let (Some(f), Some(l)) = (stops.first(), stops.last()) {
        push(r.left(), x(f.offset), to_c32(f.color), to_c32(f.color));
        for w in stops.windows(2) {
            push(x(w[0].offset), x(w[1].offset), to_c32(w[0].color), to_c32(w[1].color));
        }
        push(x(l.offset), r.right(), to_c32(l.color), to_c32(l.color));
    }
    ui.painter().add(mesh);
    ui.painter().rect_stroke(r, 1.0, egui::Stroke::new(1.0, TEXT_WEAK), egui::StrokeKind::Inside);
}

/// One click sets the selection's fill to a palette colour (replacing its fills).
fn swatches(ui: &mut Ui, out: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        for (i, [r, g, b]) in PALETTE.into_iter().enumerate() {
            let (rect, resp) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), Sense::click());
            test_rect(ui, &format!("swatch {i}"), rect);
            ui.painter().rect_filled(rect, 2.0, Color32::from_rgb(r, g, b));
            if resp.hovered() {
                ui.painter().rect_stroke(rect, 2.0, egui::Stroke::new(1.0, Color32::WHITE), egui::StrokeKind::Outside);
            }
            if resp.on_hover_text("Set the fill to this colour").clicked() {
                let f = |v: u8| f32::from(v) / 255.0;
                out.push(Action::Paint { edit: PaintEdit::Fill(Color { r: f(r), g: f(g), b: f(b), a: 1.0 }), dragging: false });
            }
        }
    });
}
