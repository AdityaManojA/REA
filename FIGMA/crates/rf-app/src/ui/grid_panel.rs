//! Layout grids of a frame (wave 8): square cells, columns and rows, several per frame, each
//! with its colour. [`grid_rows`] also edits the grids of a layout grid style.
//!
//! Every change reports the whole new list of grids; the editor applies it as one undo step.
//! A number drafts while it is dragged and commits when the drag ends or a typed value is
//! accepted; a colour commits when the pointer is released.

use egui::{Color32, DragValue, Id, RichText, Ui};
use rf_model::{GridAlign, GridKind, LayoutGrid, NodeKind, MAX_GRID_CELL, MAX_LAYOUT_GRIDS, MIN_GRID_CELL};

use super::{from_c32, styles_panel, test_rect, to_c32, Action, Model, TEXT_WEAK};

/// The layout grids of a single selected frame, with the style picker and the add menu.
pub(super) fn grid_section(ui: &mut Ui, m: &Model, out: &mut Vec<Action>) {
    let &[id] = m.editor.selection() else { return };
    let Some(n) = m.editor.doc().get(id).filter(|n| n.kind == NodeKind::Frame) else { return };
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new("Layout grid").strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            styles_panel::style_picker(ui, rf_editor::StyleSlot::Grid, out);
            let menu = ui.menu_button("+", |ui| {
                for (label, kind) in [("Grid", GridKind::Cells), ("Columns", GridKind::Columns), ("Rows", GridKind::Rows)] {
                    let r = ui.add_enabled(n.layout_grids.len() < MAX_LAYOUT_GRIDS, egui::Button::new(label));
                    test_rect(ui, &format!("grid add {label}"), r.rect);
                    if r.clicked() {
                        let mut grids = n.layout_grids.clone();
                        grids.push(new_grid(kind));
                        out.push(Action::SetGrids { id, grids });
                        ui.close();
                    }
                }
            });
            let r = menu.response.on_hover_text("Add a grid, columns or rows over the frame (Ctrl+' shows or hides all)");
            test_rect(ui, "grid add", r.rect);
        });
    });
    grid_rows(ui, Id::unique(("rf-grid", id)), &n.layout_grids, &|grids| Action::SetGrids { id, grids }, out);
}

fn new_grid(kind: GridKind) -> LayoutGrid {
    match kind {
        GridKind::Cells => LayoutGrid::default(),
        _ => LayoutGrid::tracks_of(kind),
    }
}

/// A number field that reports a value once: when a drag ends or a typed value is accepted.
fn number(ui: &mut Ui, key: &str, draft: Id, value: f64, range: std::ops::RangeInclusive<f64>, auto_at_zero: bool) -> Option<f64> {
    let mut v = ui.data(|d| d.get_temp::<f64>(draft)).unwrap_or(value);
    let mut dv = DragValue::new(&mut v).speed(0.25).range(range).max_decimals(2).update_while_editing(false);
    if auto_at_zero {
        dv = dv.custom_formatter(|n, _| if n == 0.0 { "Auto".to_string() } else { format!("{n}") });
    }
    let r = ui.add_sized([56.0, 20.0], dv);
    test_rect(ui, key, r.rect);
    if r.dragged() {
        ui.data_mut(|d| d.insert_temp(draft, v));
        return None;
    }
    ui.data_mut(|d| d.remove::<f64>(draft));
    ((r.drag_stopped() || r.changed()) && v != value).then_some(v)
}

/// One row of controls per grid: kind, colour and remove, then the grid's numbers.
pub(super) fn grid_rows(ui: &mut Ui, key: Id, grids: &[LayoutGrid], on_change: &dyn Fn(Vec<LayoutGrid>) -> Action, out: &mut Vec<Action>) {
    let mut change: Option<Vec<LayoutGrid>> = None;
    for (i, g) in grids.iter().enumerate() {
        let mut new = *g;
        let name = match g.kind {
            GridKind::Cells => "Grid",
            GridKind::Columns => "Columns",
            GridKind::Rows => "Rows",
        };
        ui.horizontal(|ui| {
            ui.label(RichText::new(name).color(TEXT_WEAK));
            let draft = key.with(("colour", i));
            let mut c32 = ui.data(|d| d.get_temp::<Color32>(draft)).unwrap_or_else(|| to_c32(g.color));
            let r = egui::color_picker::color_edit_button_srgba(ui, &mut c32, egui::color_picker::Alpha::OnlyBlend);
            test_rect(ui, &format!("grid colour {i}"), r.rect);
            if r.changed() {
                ui.data_mut(|d| d.insert_temp(draft, c32));
            }
            if !ui.input(|i| i.pointer.any_down()) && ui.data(|d| d.get_temp::<Color32>(draft)).is_some() {
                ui.data_mut(|d| d.remove_temp::<Color32>(draft));
                new.color = from_c32(c32);
            }
            let x = ui.small_button("Remove");
            test_rect(ui, &format!("grid remove {i}"), x.rect);
            if x.clicked() {
                let mut rest = grids.to_vec();
                rest.remove(i);
                change = Some(rest);
            }
        });
        let k = |field: &str| key.with((field, i));
        ui.horizontal_wrapped(|ui| {
            if g.kind == GridKind::Cells {
                ui.label(RichText::new("Size").color(TEXT_WEAK));
                if let Some(v) = number(ui, &format!("grid cell {i}"), k("cell"), g.cell, MIN_GRID_CELL..=MAX_GRID_CELL, false) {
                    new.cell = v;
                }
                return;
            }
            let rows = g.kind == GridKind::Rows;
            ui.label(RichText::new("Count").color(TEXT_WEAK));
            if let Some(v) = number(ui, &format!("grid count {i}"), k("count"), f64::from(g.count.unwrap_or(0)), 0.0..=200.0, true) {
                new.count = (v >= 1.0).then_some(v as u32);
            }
            let labels = if rows { ["Stretch", "Top", "Center", "Bottom"] } else { ["Stretch", "Left", "Center", "Right"] };
            let aligns = [GridAlign::Stretch, GridAlign::Start, GridAlign::Center, GridAlign::End];
            let current = labels[aligns.iter().position(|a| *a == g.align).unwrap_or(0)];
            let combo = egui::ComboBox::from_id_salt(k("align")).selected_text(current).width(70.0).show_ui(ui, |ui| {
                for (a, l) in aligns.into_iter().zip(labels) {
                    let r = ui.selectable_label(g.align == a, l);
                    test_rect(ui, &format!("grid align {i} {l}"), r.rect);
                    if r.clicked() {
                        new.align = a;
                    }
                }
            });
            test_rect(ui, &format!("grid align {i}"), combo.response.rect);
            if g.align != GridAlign::Stretch || g.count.is_none() {
                ui.label(RichText::new(if rows { "Height" } else { "Width" }).color(TEXT_WEAK));
                if let Some(v) = number(ui, &format!("grid size {i}"), k("size"), g.size, MIN_GRID_CELL..=100_000.0, false) {
                    new.size = v;
                }
            }
            if g.align != GridAlign::Center {
                ui.label(RichText::new(if g.align == GridAlign::Stretch { "Margin" } else { "Offset" }).color(TEXT_WEAK));
                if let Some(v) = number(ui, &format!("grid margin {i}"), k("margin"), g.margin, 0.0..=100_000.0, false) {
                    new.margin = v;
                }
            }
            ui.label(RichText::new("Gutter").color(TEXT_WEAK));
            if let Some(v) = number(ui, &format!("grid gutter {i}"), k("gutter"), g.gutter, 0.0..=100_000.0, false) {
                new.gutter = v;
            }
        });
        if new != *g && change.is_none() {
            let mut all = grids.to_vec();
            all[i] = new;
            change = Some(all);
        }
    }
    out.extend(change.map(on_change));
}
