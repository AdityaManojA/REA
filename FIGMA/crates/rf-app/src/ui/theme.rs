//! The interface's two palettes. A `Themed` colour reads as the dark or the light one,
//! whichever theme is on, so code that paints with `TEXT` or `PANEL` follows the setting.

use std::sync::atomic::{AtomicBool, Ordering};

use egui::{Color32, Stroke};

static LIGHT: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Copy)]
pub struct Themed {
    dark: Color32,
    light: Color32,
}

impl std::ops::Deref for Themed {
    type Target = Color32;

    fn deref(&self) -> &Color32 {
        if is_light() {
            &self.light
        } else {
            &self.dark
        }
    }
}

impl From<Themed> for Color32 {
    fn from(t: Themed) -> Color32 {
        *t
    }
}

const fn themed(dark: [u8; 3], light: [u8; 3]) -> Themed {
    Themed { dark: Color32::from_rgb(dark[0], dark[1], dark[2]), light: Color32::from_rgb(light[0], light[1], light[2]) }
}

pub const PANEL: Themed = themed([44, 44, 46], [246, 246, 248]);
pub const PANEL_DARK: Themed = themed([36, 36, 38], [255, 255, 255]);
pub const WIDGET: Themed = themed([58, 58, 61], [229, 229, 233]);
pub const HOVER: Themed = themed([70, 70, 74], [214, 214, 220]);
pub const TEXT: Themed = themed([226, 226, 230], [30, 30, 34]);
pub const TEXT_WEAK: Themed = themed([150, 150, 156], [98, 98, 106]);
pub const EDGE: Themed = themed([30, 30, 32], [208, 208, 214]);
/// Behind selected and pressed widgets, under `TEXT`.
const PICKED: Themed = themed([24, 119, 242], [173, 207, 250]);

pub fn is_light() -> bool {
    LIGHT.load(Ordering::Relaxed)
}

/// Turns the light theme on or off and restyles `ctx`.
pub fn set_light(ctx: &egui::Context, light: bool) {
    LIGHT.store(light, Ordering::Relaxed);
    apply(ctx);
}

/// Styles `ctx` for the theme that is on.
pub fn apply(ctx: &egui::Context) {
    let theme = if is_light() { egui::Theme::Light } else { egui::Theme::Dark };
    ctx.set_theme(theme);
    let mut v = theme.default_visuals();
    v.panel_fill = *PANEL;
    v.window_fill = *PANEL;
    v.extreme_bg_color = *PANEL_DARK;
    v.faint_bg_color = *PANEL_DARK;
    v.override_text_color = Some(*TEXT);
    v.selection.bg_fill = *PICKED;
    v.selection.stroke = Stroke::new(1.0, TEXT);
    v.hyperlink_color = super::ACCENT;
    v.widgets.inactive.weak_bg_fill = *WIDGET;
    v.widgets.inactive.bg_fill = *WIDGET;
    v.widgets.hovered.weak_bg_fill = *HOVER;
    v.widgets.hovered.bg_fill = *HOVER;
    v.widgets.active.weak_bg_fill = *PICKED;
    v.widgets.active.bg_fill = *PICKED;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, EDGE);
    ctx.set_visuals_of(theme, v);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_light_theme_swaps_the_palette_and_stays_readable() {
        let ctx = egui::Context::default();
        let contrast = || {
            let c = |c: Color32| rf_model::Color { r: f32::from(c.r()) / 255.0, g: f32::from(c.g()) / 255.0, b: f32::from(c.b()) / 255.0, a: 1.0 };
            [TEXT, TEXT_WEAK].map(|t| crate::contrast::ratio(c(*t), c(*PANEL)))
        };
        assert!(contrast()[0] > 7.0);
        set_light(&ctx, true);
        assert_eq!(ctx.style_of(egui::Theme::Light).visuals.panel_fill, Color32::from_rgb(246, 246, 248));
        let [text, weak] = contrast();
        set_light(&ctx, false);
        assert!(text > 7.0 && weak > 4.5, "{text} {weak}");
        assert_eq!(*PANEL, Color32::from_rgb(44, 44, 46));
    }
}
