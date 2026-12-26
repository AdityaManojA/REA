//! Rulers along the canvas's top and left edges, and the numbers next to the overlay
//! (distances, gaps, the dragged guide's position). Drawn with the UI painter over the
//! canvas so text stays crisp at any zoom; the lines themselves are in the vello overlay.

use crate::ui::theme::{EDGE, PANEL_DARK};
use egui::{Align2, Color32, FontId, Painter, Pos2, Rect, Stroke};
use kurbo::Point;
use rf_scene::snap::ruler_step;
use rf_scene::Viewport;

use crate::input::{Label, LabelKind, ViewOpts, RULER_PX};

/// The auto-layout insertion line (the selection blue).
const DROP: Color32 = Color32::from_rgb(24, 119, 242);
const TICK: Color32 = Color32::from_rgb(120, 120, 126);
const EXTENT: Color32 = Color32::from_rgba_premultiplied(24, 60, 121, 128);
const MEASURE: Color32 = Color32::from_rgb(242, 72, 34); // = rf_render::MEASURE_COLOR
const SNAP: Color32 = Color32::from_rgb(255, 0, 170); // = rf_render::SNAP_COLOR
/// Labelled ticks are at least this far apart, logical pixels.
const LABEL_GAP_PX: f64 = 60.0;

/// What the canvas marks need from the app for one frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Marks {
    /// Logical pixels (the same space as the UI).
    pub view: Viewport,
    pub opts: ViewOpts,
    /// World point shown as 0 on the rulers.
    pub origin: Point,
    /// World bounds of the selection, highlighted on the rulers.
    pub selection: Option<kurbo::Rect>,
    pub labels: Vec<Label>,
    /// Where moved layers would go in an auto-layout frame: an insertion line (world).
    pub drop_hint: Option<kurbo::Rect>,
}

impl Default for Marks {
    fn default() -> Self {
        Marks {
            view: Viewport { pan: kurbo::Vec2::ZERO, zoom: 1.0 },
            opts: ViewOpts::default(),
            origin: Point::ZERO,
            selection: None,
            labels: Vec::new(),
            drop_hint: None,
        }
    }
}

/// Ticks between labelled ones: 5 for 1-steps and 5-steps, 4 for 2-steps (so minor ticks
/// fall on round numbers).
fn minor_count(step: f64) -> u32 {
    let lead = step / 10f64.powf(step.log10().floor());
    if (lead - 2.0).abs() < 1e-6 {
        4
    } else {
        5
    }
}

/// A ruler number: as many decimals as the step needs, and never "-0".
pub fn ruler_text(v: f64, step: f64) -> String {
    let decimals = if step >= 1.0 { 0 } else { (-step.log10()).ceil() as usize };
    let s = format!("{v:.decimals$}");
    if s.trim_start_matches('-').chars().all(|c| c == '0' || c == '.') {
        s.trim_start_matches('-').to_string()
    } else {
        s
    }
}

/// World values of the ticks in `lo..=hi` (world) with labelled ones flagged.
pub fn ticks(lo: f64, hi: f64, step: f64) -> Vec<(f64, bool)> {
    let n = minor_count(step);
    let minor = step / f64::from(n);
    let first = (lo / minor).ceil() as i64;
    let last = (hi / minor).floor() as i64;
    if last < first || last - first > 10_000 {
        return Vec::new();
    }
    (first..=last).map(|k| (k as f64 * minor, k.rem_euclid(i64::from(n)) == 0)).collect()
}

/// Paints the labels and, when shown, both rulers inside `canvas`.
pub fn paint(p: &Painter, canvas: Rect, m: &Marks) {
    if let Some(r) = m.drop_hint {
        // At least 2 px thick, whatever the zoom.
        let s = m.view.to_affine().transform_rect_bbox(r);
        let (c, half) = (Pos2::new(s.center().x as f32, s.center().y as f32), egui::vec2((s.width() as f32).max(2.0) / 2.0, (s.height() as f32).max(2.0) / 2.0));
        p.rect_filled(Rect::from_center_size(c, half * 2.0), 1.0, DROP);
    }
    for l in &m.labels {
        label(p, &m.view, l);
    }
    if m.opts.rulers {
        rulers(p, canvas, m);
    }
}

fn label(p: &Painter, view: &Viewport, l: &Label) {
    let s = view.to_affine() * l.at;
    let at = Pos2::new(s.x as f32, s.y as f32);
    if l.kind == LabelKind::Section {
        _ = p.text(at - egui::vec2(0.0, 4.0), Align2::LEFT_BOTTOM, &l.text, FontId::proportional(12.0), Color32::from_gray(170));
        return;
    }
    let fill = match l.kind {
        LabelKind::Measure | LabelKind::Guide => MEASURE,
        LabelKind::Gap => SNAP,
        // A flow's starting point: the selection blue.
        LabelKind::Flow | LabelKind::Section => DROP,
    };
    let galley = p.layout_no_wrap(l.text.clone(), FontId::proportional(10.0), Color32::WHITE);
    let r = Rect::from_center_size(at, galley.size() + egui::vec2(8.0, 4.0));
    p.rect_filled(r, 3.0, fill);
    p.galley(r.center() - galley.size() / 2.0, galley, Color32::WHITE);
}

fn rulers(p: &Painter, canvas: Rect, m: &Marks) {
    let w = RULER_PX as f32;
    let top = Rect::from_min_max(canvas.min, Pos2::new(canvas.max.x, canvas.min.y + w));
    let left = Rect::from_min_max(canvas.min, Pos2::new(canvas.min.x + w, canvas.max.y));
    p.rect_filled(top, 0.0, *PANEL_DARK);
    p.rect_filled(left, 0.0, *PANEL_DARK);
    let v = &m.view;
    let sx = |wx: f64| (wx * v.zoom + v.pan.x) as f32;
    let sy = |wy: f64| (wy * v.zoom + v.pan.y) as f32;
    if let Some(s) = m.selection {
        p.rect_filled(Rect::from_x_y_ranges(sx(s.x0)..=sx(s.x1), top.y_range()), 0.0, EXTENT);
        p.rect_filled(Rect::from_x_y_ranges(left.x_range(), sy(s.y0)..=sy(s.y1)), 0.0, EXTENT);
    }
    let step = ruler_step(v.zoom, LABEL_GAP_PX);
    let font = FontId::proportional(9.0);
    let tick = Stroke::new(1.0, TICK);
    // Top ruler: world x of its visible span, relative to the origin.
    let wx = |s: f32| (f64::from(s) - v.pan.x) / v.zoom - m.origin.x;
    for (x, major) in ticks(wx(top.min.x + w), wx(top.max.x), step) {
        let px = sx(x + m.origin.x).round() + 0.5;
        let len = if major { w * 0.6 } else { w * 0.25 };
        p.line_segment([Pos2::new(px, top.max.y - len), Pos2::new(px, top.max.y)], tick);
        if major {
            p.text(Pos2::new(px + 3.0, top.min.y + 1.0), Align2::LEFT_TOP, ruler_text(x, step), font.clone(), *crate::ui::theme::TEXT_WEAK);
        }
    }
    // Left ruler: numbers turned to read bottom to top.
    let wy = |s: f32| (f64::from(s) - v.pan.y) / v.zoom - m.origin.y;
    for (y, major) in ticks(wy(left.min.y + w), wy(left.max.y), step) {
        let py = sy(y + m.origin.y).round() + 0.5;
        let len = if major { w * 0.6 } else { w * 0.25 };
        p.line_segment([Pos2::new(left.max.x - len, py), Pos2::new(left.max.x, py)], tick);
        if major {
            let galley = p.layout_no_wrap(ruler_text(y, step), font.clone(), *crate::ui::theme::TEXT_WEAK);
            let at = Pos2::new(left.min.x + 1.0, py - 3.0);
            p.add(egui::epaint::TextShape::new(at, galley, *crate::ui::theme::TEXT_WEAK).with_angle(-std::f32::consts::FRAC_PI_2));
        }
    }
    let edge = Stroke::new(1.0, EDGE);
    p.line_segment([Pos2::new(top.min.x, top.max.y - 0.5), Pos2::new(top.max.x, top.max.y - 0.5)], edge);
    p.line_segment([Pos2::new(left.max.x - 0.5, left.min.y), Pos2::new(left.max.x - 0.5, left.max.y)], edge);
    // The corner where they meet.
    p.rect_filled(Rect::from_min_size(canvas.min, egui::vec2(w, w)), 0.0, *PANEL_DARK);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ruler_numbers_and_ticks() {
        assert_eq!(ruler_text(100.0, 50.0), "100");
        assert_eq!(ruler_text(-0.0001, 0.2), "0.0");
        assert_eq!(ruler_text(0.25, 0.05), "0.25");
        assert_eq!(ruler_text(-150.0, 50.0), "-150");
        // Step 100: a tick every 20, labelled every 100.
        let t = ticks(-30.0, 210.0, 100.0);
        assert_eq!(t.first(), Some(&(-20.0, false)));
        assert!(t.contains(&(0.0, true)) && t.contains(&(100.0, true)) && t.contains(&(200.0, true)));
        assert_eq!(t.iter().filter(|(_, m)| *m).count(), 3);
        // Step 2: minor ticks on whole numbers.
        assert_eq!(ticks(0.0, 4.0, 2.0), vec![(0.0, true), (0.5, false), (1.0, false), (1.5, false), (2.0, true), (2.5, false), (3.0, false), (3.5, false), (4.0, true)]);
        assert!(ticks(0.0, 1e12, 1.0).is_empty(), "never millions of ticks");
    }
}
