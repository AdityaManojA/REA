//! The presenter's bar (wave 6): flow picker, restart, back, the frame on screen, device,
//! zoom and Close; hotspot hints and opened links over the prototype.

use egui::{Layout, Pos2, Rect, Stroke, StrokeKind, Ui};
use rf_model::NodeId;

use super::{test_rect, ACCENT, TEXT_WEAK};
use crate::present::{PresentAction, Zoom, DEVICES};

/// What the bar shows, read from the presenter once per frame.
pub struct PresentModel {
    pub flows: Vec<(String, NodeId)>,
    pub screen: NodeId,
    pub screen_name: String,
    pub can_back: bool,
    pub device: Option<String>,
    pub zoom: Zoom,
    /// Hotspot outlines (logical pixels), while hints show.
    pub hints: Vec<kurbo::Rect>,
    /// Links the prototype opened.
    pub links: Vec<String>,
}

/// Lays out the presenter for one frame: its actions and the area left for the prototype.
pub fn panels(ui: &mut Ui, m: &PresentModel) -> (Vec<PresentAction>, kurbo::Rect) {
    let mut out = Vec::new();
    egui::Panel::top("rf-present")
        .resizable(false)
        .show(ui, |ui| bar(ui, m, &mut out));
    let r = ui.available_rect_before_wrap();
    let painter = ui.painter_at(r);
    for h in &m.hints {
        let h = Rect::from_min_max(
            Pos2::new(h.x0 as f32, h.y0 as f32),
            Pos2::new(h.x1 as f32, h.y1 as f32),
        );
        painter.rect_filled(h, 2.0, ACCENT.gamma_multiply(0.15));
        painter.rect_stroke(h, 2.0, Stroke::new(2.0, ACCENT), StrokeKind::Outside);
    }
    if !m.links.is_empty() {
        egui::Window::new("Link")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -24.0])
            .show(ui.ctx(), |ui| {
                ui.label("The prototype opened a link (use Open if the browser did not show it):");
                for l in &m.links {
                    ui.horizontal(|ui| {
                        ui.monospace(l);
                        if ui.button("Open").clicked() {
                            crate::files::open_url(l);
                        }
                        if ui.button("Copy").clicked() {
                            ui.ctx().copy_text(l.clone());
                        }
                    });
                }
                if ui.button("Dismiss").clicked() {
                    out.push(PresentAction::DismissLinks);
                }
            });
    }
    let area = kurbo::Rect::new(
        r.min.x.into(),
        r.min.y.into(),
        r.max.x.into(),
        r.max.y.into(),
    );
    (out, area)
}

fn bar(ui: &mut Ui, m: &PresentModel, out: &mut Vec<PresentAction>) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if !m.flows.is_empty() {
            let current = m
                .flows
                .iter()
                .find(|(_, s)| *s == m.screen)
                .map_or("Flows", |(n, _)| n.as_str());
            egui::ComboBox::from_id_salt("rf-present-flow")
                .selected_text(current)
                .show_ui(ui, |ui| {
                    for (name, start) in &m.flows {
                        if ui.selectable_label(false, name).clicked() {
                            out.push(PresentAction::Flow(*start));
                        }
                    }
                });
        }
        let r = ui
            .button("Restart")
            .on_hover_text("Start the prototype again");
        test_rect(ui, "present restart", r.rect);
        if r.clicked() {
            out.push(PresentAction::Restart);
        }
        if ui
            .add_enabled(m.can_back, egui::Button::new("Back"))
            .on_hover_text("Close the top overlay, else the previous screen")
            .clicked()
        {
            out.push(PresentAction::Back);
        }
        ui.separator();
        ui.label(egui::RichText::new(&m.screen_name).strong());
        ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
            let r = ui.button("Close").on_hover_text("Back to the editor (Esc)");
            test_rect(ui, "present close", r.rect);
            if r.clicked() {
                out.push(PresentAction::Close);
            }
            ui.separator();
            for (label, z) in [("100%", Zoom::Actual), ("Fit", Zoom::Fit)] {
                if ui
                    .add(egui::Button::new(label).selected(m.zoom == z))
                    .clicked()
                {
                    out.push(PresentAction::Zoom(z));
                }
            }
            let device = m.device.clone().unwrap_or_else(|| "No device".into());
            egui::ComboBox::from_id_salt("rf-present-device")
                .selected_text(device)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(m.device.is_none(), "No device")
                        .clicked()
                    {
                        out.push(PresentAction::Device(None));
                    }
                    for (name, ..) in DEVICES {
                        if ui
                            .selectable_label(m.device.as_deref() == Some(name), name)
                            .clicked()
                        {
                            out.push(PresentAction::Device(Some(name.to_string())));
                        }
                    }
                });
            ui.label(egui::RichText::new("Device").color(TEXT_WEAK));
        });
    });
    ui.add_space(2.0);
}
