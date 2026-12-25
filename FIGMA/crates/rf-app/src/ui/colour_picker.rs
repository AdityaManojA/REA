//! The colour swatch button and its picker: egui's square and hue slider, then numbers in
//! Hex, RGB, HSL, HSB or OKLCH, and an eyedropper that takes a colour from the canvas.
//!
//! The eyedropper's state lives in egui's memory: the button that asked for it, and the
//! colour once the app has read it off the canvas (`picked`).

use egui::{Color32, Context, DragValue, Id, Popup, PopupCloseBehavior, Response, Sense, Stroke, StrokeKind, Ui};

use super::test_rect;
use crate::colour_space as cs;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Model {
    #[default]
    Hex,
    Rgb,
    Hsl,
    Hsb,
    Oklch,
}

impl Model {
    const ALL: [(Model, &'static str); 5] = [(Model::Hex, "Hex"), (Model::Rgb, "RGB"), (Model::Hsl, "HSL"), (Model::Hsb, "HSB"), (Model::Oklch, "OKLCH")];

    /// Field names, their ranges and the factor from the stored 0..1 value to the shown one.
    fn fields(self) -> [(&'static str, f32, f32); 3] {
        match self {
            Model::Hex | Model::Rgb => [("R", 255.0, 255.0), ("G", 255.0, 255.0), ("B", 255.0, 255.0)],
            Model::Hsl => [("H", 360.0, 1.0), ("S", 100.0, 100.0), ("L", 100.0, 100.0)],
            Model::Hsb => [("H", 360.0, 1.0), ("S", 100.0, 100.0), ("B", 100.0, 100.0)],
            Model::Oklch => [("L", 100.0, 100.0), ("C", 0.4, 1.0), ("H", 360.0, 1.0)],
        }
    }

    fn components(self, rgb: [f32; 3]) -> [f32; 3] {
        match self {
            Model::Hex | Model::Rgb => rgb,
            Model::Hsl => cs::rgb_to_hsl(rgb),
            Model::Hsb => cs::rgb_to_hsb(rgb),
            Model::Oklch => cs::rgb_to_oklch(rgb),
        }
    }

    fn to_rgb(self, v: [f32; 3]) -> [f32; 3] {
        match self {
            Model::Hex | Model::Rgb => v,
            Model::Hsl => cs::hsl_to_rgb(v),
            Model::Hsb => cs::hsb_to_rgb(v),
            Model::Oklch => cs::oklch_to_rgb(v),
        }
    }
}

/// The numbers being edited: kept while they still give the colour, so a hue is not lost on
/// a grey and values do not creep with 8-bit rounding.
#[derive(Debug, Clone, Copy)]
struct Draft {
    colour: Color32,
    model: Model,
    values: [f32; 3],
}

#[derive(Debug, Clone, Copy)]
struct Eyedropper {
    button: Id,
    picked: Option<[u8; 3]>,
}

fn eyedropper_id() -> Id {
    Id::unique("rf-eyedropper")
}

/// The eyedropper is waiting for a click on the canvas.
pub fn picking(ctx: &Context) -> bool {
    ctx.data(|d| d.get_temp::<Eyedropper>(eyedropper_id())).is_some_and(|e| e.picked.is_none())
}

/// Gives the waiting button the canvas colour.
pub fn picked(ctx: &Context, rgb: [u8; 3]) {
    ctx.data_mut(|d| {
        if let Some(e) = d.get_temp::<Eyedropper>(eyedropper_id()) {
            d.insert_temp(eyedropper_id(), Eyedropper { picked: Some(rgb), ..e });
        }
    });
}

pub fn cancel(ctx: &Context) {
    ctx.data_mut(|d| d.remove::<Eyedropper>(eyedropper_id()));
}

fn parse_hex(text: &str) -> Option<([u8; 3], Option<u8>)> {
    let t = text.trim().trim_start_matches('#');
    if !t.is_ascii() || !matches!(t.len(), 3 | 6 | 8) {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&t[i..i + 2], 16).ok();
    if t.len() == 3 {
        let n = |i: usize| u8::from_str_radix(&t[i..i + 1], 16).ok().map(|v| v * 17);
        return Some(([n(0)?, n(1)?, n(2)?], None));
    }
    let alpha = if t.len() == 8 { Some(byte(6)?) } else { None };
    Some(([byte(0)?, byte(2)?, byte(4)?], alpha))
}

/// Hex, RGB, HSL, HSB or OKLCH numbers and alpha for `c`. True when `c` changed.
fn numbers(ui: &mut Ui, key: Id, c: &mut Color32) -> bool {
    let mode_id = Id::unique("rf-colour-model");
    let mut model = ui.data(|d| d.get_temp::<Model>(mode_id)).unwrap_or_default();
    ui.horizontal(|ui| {
        for (m, name) in Model::ALL {
            let r = ui.selectable_label(model == m, name);
            test_rect(ui, &format!("colour model {name}"), r.rect);
            if r.clicked() {
                model = m;
                ui.data_mut(|d| d.insert_temp(mode_id, m));
            }
        }
    });
    let start = *c;
    let [r, g, b, mut a] = c.to_srgba_unmultiplied();
    let mut rgb = [r, g, b];
    ui.horizontal(|ui| {
        if model == Model::Hex {
            let id = key.with("hex");
            let mut text = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| format!("{r:02X}{g:02X}{b:02X}"));
            let field = ui.add(egui::TextEdit::singleline(&mut text).desired_width(80.0));
            test_rect(ui, "colour hex", field.rect);
            if field.changed() {
                if let Some((new, alpha)) = parse_hex(&text) {
                    // A short form while still typing six digits is not applied.
                    if text.trim().trim_start_matches('#').len() >= 6 {
                        rgb = new;
                        a = alpha.unwrap_or(a);
                    }
                }
            }
            if field.lost_focus() {
                if let Some((new, alpha)) = parse_hex(&text) {
                    rgb = new;
                    a = alpha.unwrap_or(a);
                }
            }
            // Asked before `data_mut`: `has_focus` locks the same memory.
            let typing = field.has_focus();
            ui.data_mut(|d| {
                if typing {
                    d.insert_temp(id, text);
                } else {
                    d.remove::<String>(id);
                }
            });
        } else {
            let unit = rgb.map(|v| f32::from(v) / 255.0);
            let draft = ui.data(|d| d.get_temp::<Draft>(key)).filter(|d| d.colour == start && d.model == model);
            let mut values = draft.map_or_else(|| model.components(unit), |d| d.values);
            let mut edited = false;
            for (i, (name, max, scale)) in model.fields().into_iter().enumerate() {
                ui.label(name);
                let mut shown = values[i] * scale;
                let (speed, decimals) = if max < 1.0 { (0.002, 3) } else { (0.5, 0) };
                let field = ui.add(DragValue::new(&mut shown).range(0.0..=max).speed(speed).max_decimals(decimals));
                test_rect(ui, &format!("colour field {i}"), field.rect);
                if field.changed() {
                    values[i] = shown / scale;
                    edited = true;
                }
            }
            if edited {
                rgb = model.to_rgb(values).map(|v| (v * 255.0).round() as u8);
            }
            let colour = Color32::from_rgba_unmultiplied(rgb[0], rgb[1], rgb[2], a);
            ui.data_mut(|d| d.insert_temp(key, Draft { colour, model, values }));
        }
    });
    ui.horizontal(|ui| {
        ui.label("Alpha");
        let mut percent = f32::from(a) / 2.55;
        let field = ui.add(DragValue::new(&mut percent).range(0.0..=100.0).max_decimals(0).suffix("%"));
        if field.changed() {
            a = (percent * 2.55).round() as u8;
        }
    });
    let new = Color32::from_rgba_unmultiplied(rgb[0], rgb[1], rgb[2], a);
    let changed = new != start && (rgb != [r, g, b] || a != start.a());
    if changed {
        *c = new;
    }
    changed
}

/// A swatch that opens the picker; like egui's colour button, `changed()` reports an edit.
pub fn button(ui: &mut Ui, c: &mut Color32) -> Response {
    let size = ui.spacing().interact_size;
    let (rect, mut response) = ui.allocate_exact_size(size, Sense::click());
    let popup_id = response.id.with("popup");
    if ui.is_rect_visible(rect) {
        let visuals = ui.style().interact(&response);
        egui::color_picker::show_color_at(ui.painter(), *c, rect.shrink(1.0));
        ui.painter().rect_stroke(rect.shrink(1.0), 2.0, Stroke::new(1.0, visuals.bg_fill), StrokeKind::Outside);
    }
    if let Some(e) = ui.data(|d| d.get_temp::<Eyedropper>(eyedropper_id())).filter(|e| e.button == response.id) {
        if let Some([r, g, b]) = e.picked {
            cancel(ui.ctx());
            *c = Color32::from_rgba_unmultiplied(r, g, b, c.a());
            response.mark_changed();
        }
    }
    let button = response.id;
    Popup::menu(&response).id(popup_id).close_behavior(PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        ui.spacing_mut().slider_width = 275.0;
        let mut changed = egui::color_picker::color_picker_color32(ui, c, egui::color_picker::Alpha::OnlyBlend);
        ui.separator();
        changed |= numbers(ui, popup_id, c);
        let pick = ui.button("Eyedropper").on_hover_text("Then click a colour on the canvas (Esc cancels)");
        test_rect(ui, "eyedropper", pick.rect);
        if pick.clicked() {
            ui.data_mut(|d| d.insert_temp(eyedropper_id(), Eyedropper { button, picked: None }));
            Popup::close_id(ui.ctx(), popup_id);
        }
        if changed {
            response.mark_changed();
        }
    });
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_is_read_in_three_six_and_eight_digits() {
        assert_eq!(parse_hex("#f00"), Some(([255, 0, 0], None)));
        assert_eq!(parse_hex("1a2B3c"), Some(([26, 43, 60], None)));
        assert_eq!(parse_hex("#00000080"), Some(([0, 0, 0], Some(128))));
        for bad in ["", "12", "12345", "gggggg", "é1234"] {
            assert_eq!(parse_hex(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_picked_colour_reaches_the_button_that_asked_and_reports_a_change() {
        let ctx = Context::default();
        let mut c = Color32::BLACK;
        let run = |c: &mut Color32| {
            let mut changed = false;
            let mut id = None;
            let mut full = ctx.run_ui(Default::default(), |ui| {
                let r = button(ui, c);
                (changed, id) = (r.changed(), Some(r.id));
            });
            full.textures_delta.clear();
            (changed, id.unwrap())
        };
        let (_, id) = run(&mut c);
        ctx.data_mut(|d| d.insert_temp(eyedropper_id(), Eyedropper { button: id, picked: None }));
        assert!(picking(&ctx));
        picked(&ctx, [1, 2, 3]);
        assert!(!picking(&ctx));
        assert!(run(&mut c).0);
        assert_eq!(c, Color32::from_rgb(1, 2, 3));
        assert!(!run(&mut c).0, "taken once");
    }
}
