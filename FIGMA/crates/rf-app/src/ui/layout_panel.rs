//! Auto layout in Properties (wave 4, part 1): direction, wrap, gap, padding (one value or
//! each side), the 3×3 alignment grid and space between for auto-layout frames; width and
//! height sizing (fixed / hug / fill), min / max sizes and absolute position for a layer
//! inside an auto-layout frame (and an auto-layout frame's own hug or fixed sides).
//! Wave 8: grids (columns and rows typed as tracks, a child's cell), wrapping columns,
//! baseline alignment and strokes in layout.
//! Edits apply to every selected node it concerns, keeping each one's other settings.

use egui::{RichText, Sense, Stroke};
use rf_model::{AutoLayout, CrossAlign, GridCell, LayoutDirection, LayoutItem, MainAlign, NodeId, NodeProps, SizeMode, Track, MAX_GRID_TRACKS, MAX_LAYOUT_LENGTH};

use super::paint_panel::field;
use super::{test_rect, Action, Editor, Model, Ui, ACCENT, TEXT_WEAK};
use crate::props::{common, Value};

/// A change made in this section, applied with one undo step per gesture (`dragging`: more
/// values of the same gesture follow; the app folds them, see `Props::session`).
#[derive(Debug, Clone, PartialEq)]
pub enum LayoutEdit {
    /// Shift+A: auto layout for the selected frame, or a new auto-layout frame around the selection.
    Add,
    /// Removes auto layout from the selected frames; positions stay.
    Remove,
    /// New auto layout for each frame.
    Layout { changes: Vec<(NodeId, Option<AutoLayout>)>, dragging: bool },
    /// New layout-item settings for each node (sizing as `Editor::layout_modes` reports it).
    Item { changes: Vec<(NodeId, LayoutItem)>, dragging: bool },
}

impl LayoutEdit {
    /// Runs the edit on the editor: one undo step; false when nothing changed.
    pub fn apply(self, ed: &mut Editor) -> bool {
        match self {
            LayoutEdit::Add => ed.add_layout_selection().is_some(),
            LayoutEdit::Remove => ed.remove_layout_selection(),
            LayoutEdit::Layout { changes, .. } => ed.set_layouts(&changes),
            LayoutEdit::Item { changes, .. } => ed.set_items(&changes),
        }
    }

    /// More values of this gesture follow.
    pub fn dragging(&self) -> bool {
        matches!(self, LayoutEdit::Layout { dragging: true, .. } | LayoutEdit::Item { dragging: true, .. })
    }
}

const SIDES: [&str; 4] = ["left", "top", "right", "bottom"];
const MODES: [(SizeMode, &str); 3] = [(SizeMode::Fixed, "Fixed"), (SizeMode::Hug, "Hug"), (SizeMode::Fill, "Fill")];
const ALIGNS: [&str; 3] = ["start", "center", "end"];

/// Memory key: padding shown per side.
fn sides_key() -> egui::Id {
    egui::Id::unique("rf-layout-padding-sides")
}

/// Draws the section and pushes `Action::LayoutEdit` for what the user changes.
pub(super) fn layout_section(ui: &mut Ui, m: &Model, out: &mut Vec<Action>) {
    let ed = m.editor;
    let doc = ed.doc();
    let sel = ed.selection();
    if sel.is_empty() {
        return;
    }
    let frames: Vec<(NodeId, AutoLayout)> = sel.iter().filter_map(|id| Some((*id, doc.get(*id)?.layout.clone()?))).collect();
    // Nodes whose sizing auto layout uses: inside one, or auto-layout frames themselves.
    let items: Vec<NodeId> = sel.iter().copied().filter(|id| ed.in_auto_layout(*id) || frames.iter().any(|f| f.0 == *id)).collect();
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new("Auto layout").strong());
        if let Some((_, first)) = frames.first() {
            for (dir, name) in [(LayoutDirection::Horizontal, "Row"), (LayoutDirection::Vertical, "Column"), (LayoutDirection::Grid, "Grid")] {
                let r = ui.selectable_label(first.direction == dir, name).on_hover_text("Children side by side, one below the other, or in the cells of a grid");
                test_rect(ui, &format!("layout {}", name.to_lowercase()), r.rect);
                if r.clicked() && first.direction != dir {
                    out.push(layouts(&frames, false, |l| {
                        l.direction = dir;
                        // A new grid: two hugging columns.
                        if dir == LayoutDirection::Grid && l.columns.is_empty() {
                            l.columns = vec![Track::Hug; 2];
                        }
                    }));
                }
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if frames.is_empty() {
                let r = ui.small_button("+").on_hover_text("Add auto layout: to the frame, or around the selection (Shift+A)");
                test_rect(ui, "layout add", r.rect);
                if r.clicked() {
                    out.push(Action::LayoutEdit(LayoutEdit::Add));
                }
            } else {
                let r = ui.small_button("−").on_hover_text("Remove auto layout (layers stay where they are)");
                test_rect(ui, "layout remove", r.rect);
                if r.clicked() {
                    out.push(Action::LayoutEdit(LayoutEdit::Remove));
                }
            }
        });
    });
    if !frames.is_empty() {
        frame_controls(ui, &frames, out);
    }
    if !items.is_empty() {
        item_controls(ui, ed, &items, out);
    }
}

/// `f` applied to every selected frame's layout.
fn layouts(frames: &[(NodeId, AutoLayout)], dragging: bool, f: impl Fn(&mut AutoLayout)) -> Action {
    let changes = frames
        .iter()
        .map(|(id, l)| {
            let mut l = l.clone();
            f(&mut l);
            (*id, Some(l))
        })
        .collect();
    Action::LayoutEdit(LayoutEdit::Layout { changes, dragging })
}

/// The alignment grid, and beside it gap, padding, wrap, space between, baseline and strokes;
/// a grid's columns and rows below.
fn frame_controls(ui: &mut Ui, frames: &[(NodeId, AutoLayout)], out: &mut Vec<Action>) {
    let first = &frames[0].1;
    let all = |f: fn(&AutoLayout) -> f64| common(frames.iter().map(|(_, l)| f(l)));
    let horizontal = first.direction == LayoutDirection::Horizontal;
    let grid = first.direction == LayoutDirection::Grid;
    let range = 0.0..=MAX_LAYOUT_LENGTH;
    let per_side = ui.data(|d| d.get_temp::<bool>(sides_key())).unwrap_or(false);
    ui.horizontal(|ui| {
        align_grid(ui, frames, out);
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Gap").color(TEXT_WEAK));
                if let Some((v, d)) = field(ui, "layout gap", all(|l| l.gap), 0.0, range.clone(), 1.0, "", 44.0) {
                    out.push(layouts(frames, d, |l| l.gap = v));
                }
                if first.wraps() || grid {
                    let name = if horizontal || grid { "Rows" } else { "Cols" };
                    ui.label(RichText::new(name).color(TEXT_WEAK)).on_hover_text(if horizontal || grid { "Space between rows" } else { "Space between columns" });
                    if let Some((v, d)) = field(ui, "layout cross gap", all(|l| l.cross_gap), 0.0, range.clone(), 1.0, "", 44.0) {
                        out.push(layouts(frames, d, |l| l.cross_gap = v));
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("Pad").color(TEXT_WEAK)).on_hover_text("Padding: space inside the frame's edges");
                if !per_side {
                    let same = |l: &AutoLayout| l.padding.iter().all(|p| *p == l.padding[0]).then_some(l.padding[0]);
                    let v = match common(frames.iter().map(|(_, l)| same(l))) {
                        Value::Same(Some(p)) => Value::Same(p),
                        _ => Value::Mixed,
                    };
                    if let Some((v, d)) = field(ui, "layout padding", v, 0.0, range.clone(), 1.0, "", 44.0) {
                        out.push(layouts(frames, d, |l| l.padding = [v; 4]));
                    }
                }
                let r = ui.selectable_label(per_side, "Sides").on_hover_text("Set the padding of each side");
                test_rect(ui, "layout padding sides", r.rect);
                if r.clicked() {
                    ui.data_mut(|d| d.insert_temp(sides_key(), !per_side));
                }
            });
            if !grid {
                ui.horizontal(|ui| {
                    let mut wrap = first.wrap;
                    let r = ui.checkbox(&mut wrap, "Wrap").on_hover_text("Children flow onto further rows (columns) when one is full");
                    test_rect(ui, "layout wrap", r.rect);
                    if r.changed() {
                        out.push(layouts(frames, false, |l| l.wrap = wrap));
                    }
                    let mut between = first.main_align == MainAlign::SpaceBetween;
                    let r = ui.checkbox(&mut between, "Space between").on_hover_text("Auto gap: spread the children out, first and last at the padding");
                    test_rect(ui, "layout space between", r.rect);
                    if r.changed() {
                        out.push(layouts(frames, false, |l| l.main_align = if between { MainAlign::SpaceBetween } else { MainAlign::Start }));
                    }
                });
            }
            ui.horizontal(|ui| {
                if horizontal {
                    let mut baseline = first.cross_align == CrossAlign::Baseline;
                    let r = ui.checkbox(&mut baseline, "Baseline").on_hover_text("Line up the children's first text baselines");
                    test_rect(ui, "layout baseline", r.rect);
                    if r.changed() {
                        out.push(layouts(frames, false, |l| l.cross_align = if baseline { CrossAlign::Baseline } else { CrossAlign::Start }));
                    }
                }
                let mut strokes = first.strokes_in_layout;
                let r = ui.checkbox(&mut strokes, "Strokes").on_hover_text("Include the children's strokes in the layout (the parts outside their boxes)");
                test_rect(ui, "layout strokes", r.rect);
                if r.changed() {
                    out.push(layouts(frames, false, |l| l.strokes_in_layout = strokes));
                }
            });
        });
    });
    if grid {
        tracks_field(ui, frames, true, out);
        tracks_field(ui, frames, false, out);
    }
    if per_side {
        ui.horizontal(|ui| {
            for (i, side) in SIDES.iter().enumerate() {
                let v = common(frames.iter().map(|(_, l)| l.padding[i]));
                let r = ui.label(RichText::new(side[..1].to_uppercase()).color(TEXT_WEAK));
                r.on_hover_text(format!("Padding {side}"));
                if let Some((v, d)) = field(ui, &format!("layout padding {side}"), v, 0.0, range.clone(), 1.0, "", 36.0) {
                    out.push(layouts(frames, d, |l| l.padding[i] = v));
                }
            }
        });
    }
}

/// Nine cells: columns left to right, rows top to bottom. In a row layout columns set the
/// main alignment and rows the cross one; in a column layout the other way round. With space
/// between only the cross alignment changes.
fn align_grid(ui: &mut Ui, frames: &[(NodeId, AutoLayout)], out: &mut Vec<Action>) {
    let l = &frames[0].1;
    // A grid aligns its children in their cells: across by the main alignment.
    let horizontal = l.direction != LayoutDirection::Vertical;
    let main = match l.main_align {
        MainAlign::Start | MainAlign::SpaceBetween => 0,
        MainAlign::Center => 1,
        MainAlign::End => 2,
    };
    let cross = match l.cross_align {
        CrossAlign::Start | CrossAlign::Baseline => 0,
        CrossAlign::Center => 1,
        CrossAlign::End => 2,
    };
    let (cur_col, cur_row) = if horizontal { (main, cross) } else { (cross, main) };
    let cell = 14.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(cell * 3.0, cell * 3.0), Sense::hover());
    ui.painter().rect_stroke(rect, 2.0, Stroke::new(1.0, TEXT_WEAK.gamma_multiply(0.5)), egui::StrokeKind::Inside);
    for (row, row_name) in ALIGNS.iter().enumerate() {
        for (col, col_name) in ALIGNS.iter().enumerate() {
            let r = egui::Rect::from_min_size(rect.min + egui::vec2(col as f32 * cell, row as f32 * cell), egui::vec2(cell, cell));
            let key = format!("layout align {row_name} {col_name}");
            test_rect(ui, &key, r);
            let resp = ui.interact(r, ui.scope_id().with(&key), Sense::click()).on_hover_text("Align the children");
            let on = (col, row) == (cur_col, cur_row) || (l.main_align == MainAlign::SpaceBetween && if horizontal { row == cur_row } else { col == cur_col });
            let colour = if on { ACCENT } else if resp.hovered() { *TEXT_WEAK } else { TEXT_WEAK.gamma_multiply(0.4) };
            ui.painter().circle_filled(r.center(), if on { 3.0 } else { 1.5 }, colour);
            if resp.clicked() {
                let (m, c) = if horizontal { (col, row) } else { (row, col) };
                let mains = [MainAlign::Start, MainAlign::Center, MainAlign::End];
                let crosses = [CrossAlign::Start, CrossAlign::Center, CrossAlign::End];
                out.push(layouts(frames, false, |x| {
                    if x.main_align != MainAlign::SpaceBetween {
                        x.main_align = mains[m];
                    }
                    x.cross_align = crosses[c];
                }));
            }
        }
    }
}

/// Columns or rows of the grids as typed tracks (`100 hug 1fr`), applied when the field
/// lets go and every track is valid.
fn tracks_field(ui: &mut Ui, frames: &[(NodeId, AutoLayout)], columns: bool, out: &mut Vec<Action>) {
    let get = |l: &AutoLayout| if columns { l.columns.clone() } else { l.rows.clone() };
    let shown = match common(frames.iter().map(|(_, l)| get(l))) {
        Value::Same(t) => t.iter().map(Track::label).collect::<Vec<_>>().join(" "),
        _ => String::new(),
    };
    let name = if columns { "columns" } else { "rows" };
    ui.horizontal(|ui| {
        ui.label(RichText::new(if columns { "Cols" } else { "Rows" }).color(TEXT_WEAK));
        // The typed text lives in egui's memory while the field has focus.
        let id = ui.make_persistent_id(("rf-layout-tracks", name));
        let mut text = ui.data_mut(|m| m.get_temp::<String>(id)).unwrap_or(shown);
        let hint = if columns { "e.g. 100 hug 1fr" } else { "hug" };
        let r = ui
            .add(egui::TextEdit::singleline(&mut text).desired_width(150.0).hint_text(hint))
            .on_hover_text("Sizes: a number (fixed), hug (fits its children) or 1fr (a share of the room left)");
        test_rect(ui, &format!("layout {name}"), r.rect);
        if r.has_focus() {
            ui.data_mut(|m| m.insert_temp(id, text.clone()));
        } else {
            ui.data_mut(|m| m.remove::<String>(id));
        }
        if r.lost_focus() {
            match parse_tracks(&text) {
                Some(t) => out.push(layouts(frames, false, |l| if columns { l.columns = t.clone() } else { l.rows = t.clone() })),
                None => _ = ui.label(RichText::new("numbers, hug or 1fr").color(TEXT_WEAK).small()),
            }
        }
    });
}

/// Tracks separated by spaces or commas; `None` when one is not valid or there are too many.
pub(super) fn parse_tracks(text: &str) -> Option<Vec<Track>> {
    let t: Vec<Track> = text.split([' ', ',']).filter(|s| !s.is_empty()).map(Track::parse).collect::<Option<_>>()?;
    (t.len() <= usize::from(MAX_GRID_TRACKS) && t.iter().all(Track::is_valid)).then_some(t)
}

/// One number of a cell: test key, label, tooltip, its value as shown and how to set it.
type CellPart = (&'static str, &'static str, &'static str, fn(&GridCell) -> u16, fn(&mut GridCell, u16));

/// A grid child's cell: automatic (the next free one), or column, row and spans (shown from 1).
fn cell_controls(ui: &mut Ui, ed: &Editor, items: &[NodeId], out: &mut Vec<Action>) {
    let doc = ed.doc();
    let cells: Vec<Option<GridCell>> = items.iter().filter_map(|id| doc.get(*id).map(|n| n.item.cell)).collect();
    let fixed = cells.iter().all(Option::is_some);
    ui.horizontal(|ui| {
        ui.label(RichText::new("Cell").color(TEXT_WEAK));
        let mut auto = !fixed;
        let r = ui.checkbox(&mut auto, "Auto").on_hover_text("Placed in the next free cell; off: in the cell given");
        test_rect(ui, "layout cell auto", r.rect);
        if r.changed() {
            // Pinned where it sits now.
            let changes = items
                .iter()
                .filter_map(|id| {
                    let mut it = ed.doc().get(*id)?.item;
                    (it.size_h, it.size_v) = ed.layout_modes(*id)?;
                    it.cell = if auto { None } else { ed.grid_cell(*id) };
                    Some((*id, it))
                })
                .collect();
            out.push(Action::LayoutEdit(LayoutEdit::Item { changes, dragging: false }));
        }
        if !fixed {
            return;
        }
        let max = f64::from(MAX_GRID_TRACKS);
        let parts: [CellPart; 4] = [
            ("col", "Col", "Column", |c| c.column + 1, |c, v| c.column = v - 1),
            ("row", "Row", "Row", |c| c.row + 1, |c, v| c.row = v - 1),
            ("col span", "Span", "Columns spanned", |c| c.column_span, |c, v| c.column_span = v),
            ("row span", "x", "Rows spanned", |c| c.row_span, |c, v| c.row_span = v),
        ];
        for (key, label, tip, get, set) in parts {
            let v = common(cells.iter().flatten().map(|c| f64::from(get(c))));
            ui.label(RichText::new(label).color(TEXT_WEAK)).on_hover_text(tip);
            if let Some((v, d)) = field(ui, &format!("layout cell {key}"), v, 1.0, 1.0..=max, 0.1, "", 30.0) {
                out.push(items_edit(ed, items, d, |it| {
                    if let Some(c) = &mut it.cell {
                        set(c, v.round() as u16);
                        // Kept within the grid's limit.
                        c.column_span = c.column_span.min(MAX_GRID_TRACKS - c.column.min(MAX_GRID_TRACKS - 1));
                        c.row_span = c.row_span.min(MAX_GRID_TRACKS - c.row.min(MAX_GRID_TRACKS - 1));
                        c.column = c.column.min(MAX_GRID_TRACKS - c.column_span);
                        c.row = c.row.min(MAX_GRID_TRACKS - c.row_span);
                    }
                }));
            }
        }
    });
}

/// `items` with sizing as layout sees it (what `Editor::set_items` takes), each changed by `f`.
fn items_edit(ed: &Editor, items: &[NodeId], dragging: bool, f: impl Fn(&mut LayoutItem)) -> Action {
    let changes = items
        .iter()
        .filter_map(|id| {
            let mut it = ed.doc().get(*id)?.item;
            (it.size_h, it.size_v) = ed.layout_modes(*id)?;
            f(&mut it);
            Some((*id, it))
        })
        .collect();
    Action::LayoutEdit(LayoutEdit::Item { changes, dragging })
}

fn item_controls(ui: &mut Ui, ed: &Editor, items: &[NodeId], out: &mut Vec<Action>) {
    let doc = ed.doc();
    let Some(n) = doc.get(items[0]) else { return };
    let Some((mw, mh)) = ed.layout_modes(items[0]) else { return };
    // Hug: an auto-layout frame or a text; Fill: inside an auto-layout frame.
    let can_hug = items.iter().all(|id| doc.get(*id).is_some_and(|n| n.layout.is_some() || matches!(n.props, NodeProps::Text(_))));
    let can_fill = items.iter().all(|id| ed.in_auto_layout(*id));
    let any_limit = items.iter().filter_map(|id| doc.get(*id)).any(|n| [n.item.min_w, n.item.max_w, n.item.min_h, n.item.max_h].iter().any(Option::is_some));
    let limits = any_limit || ui.data(|d| d.get_temp::<bool>(limits_key())).unwrap_or(false);
    ui.horizontal(|ui| {
        for (axis, name, current) in [("w", "W", mw), ("h", "H", mh)] {
            ui.label(RichText::new(name).color(TEXT_WEAK)).on_hover_text(if axis == "w" { "Width" } else { "Height" });
            let key = format!("layout {axis} mode");
            let label = MODES.iter().find(|m| m.0 == current).map_or("Fixed", |m| m.1);
            let combo = egui::ComboBox::from_id_salt(("rf-layout-mode", axis)).width(52.0).selected_text(label).show_ui(ui, |ui| {
                for (mode, text) in MODES {
                    let allowed = match mode {
                        SizeMode::Fixed => true,
                        SizeMode::Hug => can_hug,
                        SizeMode::Fill => can_fill,
                    };
                    let r = ui.add_enabled(allowed, egui::Button::selectable(mode == current, text));
                    test_rect(ui, &format!("{key} {text}"), r.rect);
                    if r.clicked() && mode != current {
                        out.push(items_edit(ed, items, false, |it| if axis == "w" { it.size_h = mode } else { it.size_v = mode }));
                    }
                }
            });
            test_rect(ui, &key, combo.response.rect);
        }
        let r = ui.selectable_label(limits, "Min/max").on_hover_text("Smallest and largest sizes");
        test_rect(ui, "layout limits", r.rect);
        if r.clicked() && !any_limit {
            ui.data_mut(|d| d.insert_temp(limits_key(), !limits));
        }
    });
    if limits {
        for axis in ["w", "h"] {
            ui.horizontal(|ui| {
                ui.label(RichText::new(axis.to_uppercase()).color(TEXT_WEAK));
                limit(ui, ed, items, axis, true, out);
                limit(ui, ed, items, axis, false, out);
            });
        }
    }
    let in_grid = |id: &NodeId| {
        let parent = doc.get(*id).and_then(|n| n.parent).and_then(|p| doc.get(p));
        parent.and_then(|p| p.layout.as_ref()).is_some_and(|l| l.direction == LayoutDirection::Grid)
    };
    if items.iter().all(|id| in_grid(id) && doc.get(*id).is_some_and(|n| !n.item.absolute)) {
        cell_controls(ui, ed, items, out);
    }
    if can_fill {
        let mut absolute = n.item.absolute;
        let r = ui.checkbox(&mut absolute, "Absolute position").on_hover_text("Ignore auto layout: placed freely, following its constraints");
        test_rect(ui, "layout absolute", r.rect);
        if r.changed() {
            out.push(items_edit(ed, items, false, |it| it.absolute = absolute));
        }
    }
}

/// Memory key: the min / max rows shown though no limit is set.
fn limits_key() -> egui::Id {
    egui::Id::unique("rf-layout-limits")
}

/// A min or max checkbox with its value: checking it starts at the first node's size.
fn limit(ui: &mut Ui, ed: &Editor, items: &[NodeId], axis: &str, min: bool, out: &mut Vec<Action>) {
    let get = |it: &LayoutItem| match (axis, min) {
        ("w", true) => it.min_w,
        ("w", false) => it.max_w,
        (_, true) => it.min_h,
        (_, false) => it.max_h,
    };
    let set = move |it: &mut LayoutItem, v: Option<f64>| match (axis == "w", min) {
        (true, true) => it.min_w = v,
        (true, false) => it.max_w = v,
        (false, true) => it.min_h = v,
        (false, false) => it.max_h = v,
    };
    let doc = ed.doc();
    let Some(first) = doc.get(items[0]) else { return };
    let value = common(items.iter().filter_map(|id| doc.get(*id).map(|n| get(&n.item))));
    let which = if min { "min" } else { "max" };
    let key = format!("layout {which} {axis}");
    let mut on = matches!(value, Value::Same(Some(_)) | Value::Mixed);
    let r = ui.checkbox(&mut on, which).on_hover_text(if min { "Never smaller than this" } else { "Never larger than this" });
    test_rect(ui, &key, r.rect);
    if r.changed() {
        let start = if axis == "w" { first.size.width } else { first.size.height };
        let v = on.then_some(start.clamp(0.0, MAX_LAYOUT_LENGTH));
        out.push(items_edit(ed, items, false, |it| {
            set(it, v);
            // Keep min <= max.
            let (lo, hi) = if axis == "w" { (it.min_w, it.max_w) } else { (it.min_h, it.max_h) };
            if let (Some(lo), Some(hi)) = (lo, hi) {
                if lo > hi {
                    set(it, Some(if min { hi } else { lo }));
                }
            }
        }));
    }
    let shown = match value {
        Value::Same(Some(v)) => Value::Same(v),
        Value::Mixed => Value::Mixed,
        _ => return,
    };
    if let Some((v, d)) = field(ui, &format!("{key} value"), shown, 0.0, 0.0..=MAX_LAYOUT_LENGTH, 1.0, "", 44.0) {
        out.push(items_edit(ed, items, d, |it| {
            let (lo, hi) = if axis == "w" { (it.min_w, it.max_w) } else { (it.min_h, it.max_h) };
            // Kept within the other limit.
            let v = if min { hi.map_or(v, |h| v.min(h)) } else { lo.map_or(v, |l| v.max(l)) };
            set(it, Some(v));
        }));
    }
}
