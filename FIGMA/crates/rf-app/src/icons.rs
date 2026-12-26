//! The Icons panel: a searchable set of open-licensed icons, placed on the canvas as
//! editable vector layers through the SVG importer.
//!
//! Bundled: 225 icons of Lucide (ISC; some derived from Feather, MIT), one per line in
//! `assets/icons/lucide.txt` as `name<TAB>inner SVG elements` on Lucide's 24 x 24 grid
//! (2-unit round strokes, no fill); the licence is `assets/icons/LUCIDE-LICENSE.txt`.

use std::sync::OnceLock;

use egui::{Color32, Key, Modifiers, Pos2, RichText, Sense, Stroke};
use kurbo::{Affine, BezPath, Point};

use crate::input::Input;
use crate::palette::{score, PanelAction};
use crate::ui::Action;

const LUCIDE: &str = include_str!("../../../assets/icons/lucide.txt");
/// The icon set's name, shown in the panel and used in layer names.
pub const SET: &str = "Lucide";
/// Placed icons are drawn in this colour (the default text colour of the fill swatches).
const COLOR: &str = "#1A1A1A";
/// Preview cell size in the panel, points.
const CELL: f32 = 36.0;

/// Every bundled icon: (name, inner SVG elements).
pub fn icons() -> impl Iterator<Item = (&'static str, &'static str)> {
    LUCIDE.lines().filter_map(|l| l.split_once('\t'))
}

/// A complete SVG document for an icon's elements, `COLOR` strokes on the 24 x 24 grid.
pub fn icon_svg(body: &str) -> String {
    let body = body.replace("currentColor", COLOR);
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="{COLOR}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"#
    )
}

/// Names of the icons matching `query` (fuzzy, as the palette; "-" counts as a space),
/// best first; every icon in name order for an empty query.
pub fn search(query: &str) -> Vec<&'static str> {
    let mut hits: Vec<(u32, &str)> = icons().filter_map(|(n, _)| score(query, &n.replace('-', " ")).map(|s| (s, n))).collect();
    hits.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(b.1)));
    hits.into_iter().map(|(_, n)| n).collect()
}

/// Places icon `name` centred on `at` as one undo step: a group of editable vectors named
/// "<set> / <name>", selected. Returns a notice for the status line.
pub fn place(input: &mut Input, name: &str, at: Point) -> Option<String> {
    let Some((_, body)) = icons().find(|(n, _)| *n == name) else { return Some(format!("No icon named {name}")) };
    let report = crate::import::place_svg(input, &icon_svg(body), &format!("{SET} / {name}"), at);
    report.notice()
}

/// An icon's name and its outlines as polylines on the 24 x 24 grid.
type Preview = (&'static str, Vec<Vec<Pos2>>);

/// Every icon's preview (built once).
fn previews() -> &'static Vec<Preview> {
    static CACHE: OnceLock<Vec<Preview>> = OnceLock::new();
    CACHE.get_or_init(|| icons().map(|(name, body)| (name, outline(body))).collect())
}

fn outline(body: &str) -> Vec<Vec<Pos2>> {
    let Ok(imp) = rf_io::import_svg(&icon_svg(body), "icon") else { return Vec::new() };
    let mut out = Vec::new();
    let mut stack = vec![imp.group];
    while let Some(id) = stack.pop() {
        stack.extend(imp.doc.children(id).iter().copied());
        let (Some(node), Some(world)) = (imp.doc.get(id), rf_scene::world_transform(&imp.doc, id)) else { continue };
        if imp.doc.children(id).is_empty() {
            polylines(&(world * rf_model::local_path(node)), Affine::IDENTITY, &mut out);
        }
    }
    out
}

fn polylines(path: &BezPath, t: Affine, out: &mut Vec<Vec<Pos2>>) {
    let mut line: Vec<Pos2> = Vec::new();
    kurbo::flatten(path, 0.1, |el| {
        let p = |q: Point| {
            let q = t * q;
            Pos2::new(q.x as f32, q.y as f32)
        };
        match el {
            kurbo::PathEl::MoveTo(q) => {
                if line.len() > 1 {
                    out.push(std::mem::take(&mut line));
                }
                line = vec![p(q)];
            }
            kurbo::PathEl::LineTo(q) => line.push(p(q)),
            kurbo::PathEl::ClosePath => {
                if let Some(first) = line.first().copied() {
                    line.push(first);
                }
            }
            _ => {}
        }
    });
    if line.len() > 1 {
        out.push(line);
    }
}

#[derive(Debug, Clone, Default)]
struct State {
    query: String,
    focus: bool,
}

fn state_id() -> egui::Id {
    egui::Id::unique("rf-icons")
}

/// Shows the panel, or hides it when it is open.
pub fn toggle(ctx: &egui::Context) {
    ctx.data_mut(|d| {
        if d.get_temp::<State>(state_id()).is_some() {
            d.remove::<State>(state_id());
        } else {
            d.insert_temp(state_id(), State { focus: true, ..State::default() });
        }
    });
}

#[cfg(test)]
pub fn is_open(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<State>(state_id()).is_some())
}

/// Draws the panel when it is open; a clicked icon (or Enter: the first match) is placed.
pub fn show(ctx: &egui::Context, out: &mut Vec<Action>) {
    let Some(mut st) = ctx.data(|d| d.get_temp::<State>(state_id())) else { return };
    let mut open = true;
    egui::Window::new("Icons").open(&mut open).collapsible(false).resizable(true).default_size([300.0, 420.0]).show(ctx, |ui| {
        // Enter in the field places the best match (taken before the field drops focus on it).
        let field = egui::Id::unique("rf-icons-field");
        let enter = ui.memory(|m| m.has_focus(field)) && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
        let r = ui.add(egui::TextEdit::singleline(&mut st.query).id(field).hint_text("Search icons").desired_width(f32::INFINITY));
        crate::ui::record_rect(ui, "icons query", r.rect);
        if std::mem::take(&mut st.focus) {
            r.request_focus();
        }
        let hits = search(&st.query);
        if let Some(name) = hits.first().filter(|_| enter) {
            out.push(Action::Panel(PanelAction::PlaceIcon((*name).to_string())));
        }
        ui.label(RichText::new(format!("{} icons from {SET} (ISC licence). Click one to place it as vectors.", hits.len())).weak().small());
        ui.separator();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(2.0, 2.0);
                for name in &hits {
                    let lines = previews().iter().find(|(n, _)| n == name).map(|(_, l)| l.as_slice()).unwrap_or(&[]);
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(CELL, CELL), Sense::click());
                    crate::ui::access::info(&resp, egui::Role::Button, name, None);
                    crate::ui::record_rect(ui, &format!("icon {name}"), rect);
                    if resp.hovered() || resp.has_focus() {
                        ui.painter().rect_filled(rect, 3.0, Color32::from_gray(70));
                    }
                    let s = (CELL - 12.0) / 24.0;
                    let at = |p: &Pos2| rect.min + egui::vec2(6.0 + p.x * s, 6.0 + p.y * s);
                    for l in lines {
                        ui.painter().add(egui::Shape::line(l.iter().map(at).collect(), Stroke::new(1.3, Color32::from_gray(225))));
                    }
                    if resp.on_hover_text(*name).clicked() {
                        out.push(Action::Panel(PanelAction::PlaceIcon((*name).to_string())));
                    }
                }
            });
        });
    });
    ctx.data_mut(|d| {
        if open {
            d.insert_temp(state_id(), st);
        } else {
            d.remove::<State>(state_id());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use rf_render::demo_document;

    #[test]
    fn the_set_is_bundled_with_its_licence_and_parses() {
        assert!(icons().count() >= 200);
        let licence = include_str!("../../../assets/icons/LUCIDE-LICENSE.txt");
        assert!(licence.starts_with("ISC License"));
        for (name, body) in icons() {
            assert!(!name.is_empty() && !body.contains("<script") && !body.contains("href"), "{name}");
            assert!(rf_io::import_svg(&icon_svg(body), name).is_ok(), "{name} imports");
        }
        assert!(previews().iter().all(|(n, l)| !l.is_empty() || *n == "x"), "every icon has a preview");
    }

    #[test]
    fn search_is_fuzzy_on_words() {
        assert_eq!(search("arrow left").first(), Some(&"arrow-left"));
        assert_eq!(search("trash").first(), Some(&"trash"));
        assert!(search("zzzz").is_empty());
        assert_eq!(search("").len(), icons().count());
    }

    #[test]
    fn an_icon_is_placed_as_editable_vectors_in_one_step() {
        let mut i = Input::new(rf_editor::Editor::new(demo_document()), rf_scene::Viewport { pan: kurbo::Vec2::ZERO, zoom: 1.0 });
        assert!(!i.editor.can_undo());
        assert_eq!(place(&mut i, "house", Point::new(100.0, 100.0)), None);
        let sel = i.editor.selection().to_vec();
        assert_eq!(sel.len(), 1);
        let doc = i.editor.doc();
        let group = doc.get(sel[0]).unwrap();
        assert_eq!(group.name, "Lucide / house");
        assert!(!doc.children(sel[0]).is_empty());
        let b = rf_scene::node_bounds(doc, sel[0]).unwrap();
        assert!((b.center().x - 100.0).abs() < 1.0 && b.width() <= 24.0, "{b:?}");
        assert!(i.editor.can_undo());
        i.editor.undo();
        assert!(i.editor.selection().is_empty() || i.editor.doc().get(sel[0]).is_none());
        assert!(place(&mut i, "no-such-icon", Point::ZERO).is_some());
    }

    #[test]
    fn clicking_an_icon_asks_to_place_it() {
        let ctx = egui::Context::default();
        toggle(&ctx);
        assert!(is_open(&ctx));
        let run = |events: Vec<egui::Event>| {
            let mut out = Vec::new();
            let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1000.0, 700.0))), events, ..Default::default() };
            let mut full = ctx.run_ui(raw, |ui| show(ui.ctx(), &mut out));
            full.textures_delta.clear();
            out
        };
        run(vec![]);
        run(vec![egui::Event::Text("house".into())]);
        let enter = egui::Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        assert_eq!(run(vec![enter]), [Action::Panel(PanelAction::PlaceIcon("house".into()))]);
    }
}
