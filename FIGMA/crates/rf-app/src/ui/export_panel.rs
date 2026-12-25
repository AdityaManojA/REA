//! The Export section at the bottom of the properties panel: a lone selected layer's export
//! settings (scale, file name suffix, format) and a button that exports it.

use egui::{DragValue, RichText, TextEdit, Ui};
use rf_editor::Editor;
use rf_model::{ExportFormat, ExportSetting, MAX_EXPORT_SCALE, MAX_EXPORT_SETTINGS, MAX_SUFFIX_CHARS};

use super::{test_rect, Action, TEXT_WEAK};
use crate::props::PaintEdit;
use crate::files::IoCmd;

/// The setting added by "+": PNG at 1× first, then the last one at the next whole scale.
pub(crate) fn next_setting(current: &[ExportSetting]) -> ExportSetting {
    match current.last() {
        None => ExportSetting::new(ExportFormat::Png, 1.0),
        Some(last) => ExportSetting::new(last.format, (last.scale.floor() + 1.0).min(MAX_EXPORT_SCALE)),
    }
}

/// For a lone selected layer with image fills: how each image fits its box.
pub(super) fn image_section(ui: &mut Ui, ed: &Editor, out: &mut Vec<Action>) {
    let [id] = ed.selection() else { return };
    let Some(node) = ed.doc().get(*id) else { return };
    let images: Vec<(usize, &rf_model::ImagePaint)> = node.fills.iter().enumerate().filter_map(|(i, p)| p.image().map(|ip| (i, ip))).collect();
    if images.is_empty() {
        return;
    }
    ui.add_space(6.0);
    ui.separator();
    ui.label(RichText::new("Image").strong());
    for (i, ip) in images {
        ui.horizontal(|ui| {
            let size = ed.doc().image(&ip.image).map_or_else(|| "missing".into(), |b| format!("{} × {} px", b.width, b.height));
            ui.label(RichText::new(format!("Fill {}: {size}", i + 1)).color(TEXT_WEAK));
            let mut mode = ip.mode;
            egui::ComboBox::from_id_salt(("rf-image-mode", *id, i)).width(64.0).selected_text(mode.name()).show_ui(ui, |ui| {
                for m in rf_model::ImageScaleMode::ALL {
                    ui.selectable_value(&mut mode, m, m.name());
                }
            });
            if mode != ip.mode {
                out.push(Action::Io(IoCmd::ImageMode(i, mode)));
            }
        });
        image_adjust(ui, i, ip, out);
    }
}

/// Exposure, contrast, saturation, temperature and tint sliders of image fill `i`, and a
/// Reset button when any is set. A drag is one undo step.
fn image_adjust(ui: &mut Ui, i: usize, ip: &rf_model::ImagePaint, out: &mut Vec<Action>) {
    for (k, name) in rf_model::ImageAdjust::NAMES.iter().enumerate() {
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            ui.add_sized([72.0, 18.0], egui::Label::new(RichText::new(*name).color(TEXT_WEAK)));
            let mut adjust = ip.adjust;
            let mut v = adjust.values()[k] * 100.0;
            let r = ui.add(egui::Slider::new(&mut v, -100.0..=100.0).step_by(1.0).show_value(true));
            test_rect(ui, &format!("image {i} {}", name.to_lowercase()), r.rect);
            if r.changed() {
                *adjust.value_mut(k) = (v / 100.0).clamp(-1.0, 1.0);
                if adjust != ip.adjust {
                    out.push(Action::Paint { edit: PaintEdit::ImageAdjust(i, adjust), dragging: r.dragged() });
                }
            }
            if r.drag_stopped() {
                out.push(Action::EndGesture);
            }
        });
    }
    if !ip.adjust.is_identity() {
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            let r = ui.button("Reset adjustments");
            test_rect(ui, &format!("image {i} reset"), r.rect);
            if r.clicked() {
                out.push(Action::Paint { edit: PaintEdit::ImageAdjust(i, rf_model::ImageAdjust::default()), dragging: false });
            }
        });
    }
}

pub(super) fn export_section(ui: &mut Ui, ed: &Editor, out: &mut Vec<Action>) {
    let [id] = ed.selection() else { return };
    let Some(node) = ed.doc().get(*id) else { return };
    let id = *id;
    let settings = &node.export_settings;
    ui.add_space(6.0);
    ui.separator();
    ui.horizontal(|ui| {
        ui.label(RichText::new("Export").strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let r = ui.add_enabled(settings.len() < MAX_EXPORT_SETTINGS, egui::Button::new("+")).on_hover_text("Add an export setting");
            test_rect(ui, "export add", r.rect);
            if r.clicked() {
                let mut s = settings.clone();
                s.push(next_setting(settings));
                out.push(Action::Io(IoCmd::SetExport(id, s)));
            }
        });
    });
    for (i, setting) in settings.iter().enumerate() {
        ui.horizontal(|ui| {
            let edit = |f: &dyn Fn(&mut ExportSetting)| {
                let mut s = settings.clone();
                f(&mut s[i]);
                Action::Io(IoCmd::SetExport(id, s))
            };
            let mut scale = setting.scale;
            let r = ui.add_sized([52.0, 20.0], DragValue::new(&mut scale).range(0.1..=MAX_EXPORT_SCALE).speed(0.0).max_decimals(2).suffix("x"))
                .on_hover_text("Scale: click and type, e.g. 0.5, 2 or 3 (up to 8). PDF pages are vector: no scale");
            test_rect(ui, &format!("export scale {i}"), r.rect);
            if r.changed() && scale != setting.scale {
                out.push(edit(&|s| s.scale = scale));
            }
            // The suffix is edited in a buffer and applied when the field lets go.
            let key = egui::Id::unique(("rf-export-suffix", id, i));
            let mut text = ui.data(|d| d.get_temp::<String>(key)).unwrap_or_else(|| setting.suffix.clone());
            let r = ui.add(TextEdit::singleline(&mut text).desired_width(64.0).hint_text("suffix").char_limit(MAX_SUFFIX_CHARS));
            test_rect(ui, &format!("export suffix {i}"), r.rect);
            if r.has_focus() {
                ui.data_mut(|d| d.insert_temp(key, text.clone()));
            }
            if r.lost_focus() {
                ui.data_mut(|d| d.remove::<String>(key));
                let clean: String = text.chars().filter(|c| !c.is_control() && !"/\\:*?\"<>|".contains(*c)).collect();
                if clean != setting.suffix {
                    out.push(edit(&|s| s.suffix = clean.clone()));
                }
            }
            let mut format = setting.format;
            egui::ComboBox::from_id_salt(("rf-export-format", id, i)).width(52.0).selected_text(format.name()).show_ui(ui, |ui| {
                for f in ExportFormat::ALL {
                    ui.selectable_value(&mut format, f, f.name());
                }
            });
            if format != setting.format {
                out.push(edit(&|s| s.format = format));
            }
            let r = ui.button("−").on_hover_text("Remove");
            test_rect(ui, &format!("export remove {i}"), r.rect);
            if r.clicked() {
                let mut s = settings.clone();
                s.remove(i);
                out.push(Action::Io(IoCmd::SetExport(id, s)));
            }
        });
    }
    if settings.is_empty() {
        ui.label(RichText::new("Add a setting to export this layer as PNG, JPG, SVG or PDF").color(TEXT_WEAK).small());
    } else {
        let name: String = node.name.chars().take(24).collect();
        let r = ui.button(format!("Export {name}"));
        test_rect(ui, "export run", r.rect);
        if r.on_hover_text("Choose a folder; one file per setting").clicked() {
            out.push(Action::Io(IoCmd::ExportNode(id)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plus_adds_png_at_1x_then_the_next_whole_scale() {
        let first = next_setting(&[]);
        assert_eq!((first.format, first.scale), (ExportFormat::Png, 1.0));
        let next = next_setting(&[ExportSetting::new(ExportFormat::Jpg, 2.5)]);
        assert_eq!((next.format, next.scale), (ExportFormat::Jpg, 3.0));
        assert_eq!(next_setting(&[ExportSetting::new(ExportFormat::Png, 8.0)]).scale, 8.0);
    }
}
