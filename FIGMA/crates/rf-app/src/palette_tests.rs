use super::*;
use crate::commands::for_key;
use crate::files::IoCmd;
use crate::input::{AppCommand, EditCmd, FileAction, KeyIn, Mods, Tool, ViewToggle};
use rf_editor::{AlignMode, Axis, ZOrder};
use crate::ui::PageCmd;
use egui::{Event, RawInput};
use rf_render::demo_document;

#[test]
fn fuzzy_scores_prefer_prefixes_and_word_starts() {
    assert_eq!(score("xyz", "Duplicate"), None);
    assert_eq!(score("", "Duplicate"), Some(0));
    assert!(score("DUP", "Duplicate").is_some(), "case-insensitive");
    assert!(score("group", "Group").unwrap() > score("group", "Ungroup").unwrap(), "prefix");
    assert!(score("ar", "Align right").unwrap() > score("ar", "Bring forward").unwrap(), "word starts");
    assert!(score("zi", "Zoom in").unwrap() > score("zi", "Zoom to fit").unwrap());
    let cmds = commands();
    let first = |q: &str| cmds[filter(&cmds, q)[0]].id;
    assert_eq!(first("group"), "edit.group");
    assert_eq!(first("align left"), "align.left");
    assert_eq!(first("dup"), "edit.duplicate");
    assert_eq!(first("fit"), "view.fit");
    assert_eq!(first("ver"), "file.history", "prefix of a word");
    assert_eq!(first("save ver"), "file.save_version");
    assert_eq!(filter(&cmds, "").len(), cmds.len(), "empty query lists every command in order");
    assert_eq!(filter(&cmds, "")[0], 0);
}

#[test]
fn ids_are_unique_and_commands_need_what_they_act_on() {
    let cmds = commands();
    let mut ids: Vec<_> = cmds.iter().map(|c| c.id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), cmds.len());
    let ed = Editor::new(demo_document());
    let enabled = |ed: &Editor, id: &str| cmds.iter().find(|c| c.id == id).unwrap().when.holds(ed);
    assert!(!enabled(&ed, "edit.duplicate") && !enabled(&ed, "edit.undo") && !enabled(&ed, "align.distribute_h"));
    assert!(enabled(&ed, "edit.paste") && enabled(&ed, "tool.rectangle"));
    // Page commands; some need a second page.
    for id in ["page.add", "page.duplicate", "page.delete", "page.prev", "page.next", "page.move_up", "page.move_down", "help.shortcuts"] {
        assert!(cmds.iter().any(|c| c.id == id), "{id} is in the palette");
    }
    assert!(enabled(&ed, "page.add") && !enabled(&ed, "page.delete") && !enabled(&ed, "page.next"));
    let mut ed = ed;
    ed.add_page(None);
    assert!(enabled(&ed, "page.delete") && enabled(&ed, "page.prev") && enabled(&ed, "page.move_up"));
}

#[test]
fn shortcuts() {
    let m = |ctrl, shift, alt| Mods { ctrl, shift, alt };
    let shortcut = |k, mods| match for_key(k, mods).map(|c| c.action) {
        Some(Action::Panel(p)) => Some(p),
        _ => None,
    };
    assert_eq!(shortcut(KeyIn::Char('k'), m(true, false, false)), Some(PanelAction::Palette));
    assert_eq!(shortcut(KeyIn::Char('/'), m(true, true, false)), Some(PanelAction::Palette), "Shift+7 layouts");
    assert_eq!(shortcut(KeyIn::Char('f'), m(true, false, false)), Some(PanelAction::Find));
    assert_eq!(shortcut(KeyIn::Char('s'), m(true, false, true)), Some(PanelAction::SaveVersion));
    assert_eq!(shortcut(KeyIn::Char('s'), m(true, false, false)), None, "plain Ctrl+S saves");
    assert_eq!(shortcut(KeyIn::Char('k'), m(false, false, false)), None);
    assert_eq!(shortcut(KeyIn::F1, m(false, false, false)), Some(PanelAction::Shortcuts));
}

/// Every user-triggerable action is in the table. Adding a variant to `Action` (or to the
/// command enums) fails to compile here until it is classified.
#[test]
fn table_covers_every_command() {
    let cmds = commands();
    let has = |a: &Action| cmds.iter().any(|c| c.action == *a);
    let tools = [Tool::Select, Tool::Frame, Tool::Section, Tool::Rectangle, Tool::Ellipse, Tool::Polygon, Tool::Star, Tool::Line, Tool::Text, Tool::Pen];
    let files = [FileAction::New, FileAction::Open, FileAction::Save, FileAction::SaveAs, FileAction::ExportPng];
    let aligns = [AlignMode::Left, AlignMode::HCenter, AlignMode::Right, AlignMode::Top, AlignMode::VMiddle, AlignMode::Bottom];
    let orders = [ZOrder::Forward, ZOrder::Backward, ZOrder::Front, ZOrder::Back];
    let axes = [Axis::Horizontal, Axis::Vertical];
    let views = [ViewToggle::Rulers, ViewToggle::Guides, ViewToggle::LayoutGrids, ViewToggle::SnapObjects, ViewToggle::SnapPixels];
    let mut edits: Vec<EditCmd> = vec![EditCmd::Group, EditCmd::Ungroup, EditCmd::Duplicate, EditCmd::Delete];
    edits.extend(aligns.map(EditCmd::Align));
    edits.extend(orders.map(EditCmd::Order));
    edits.extend(axes.map(EditCmd::Flip));
    edits.extend(axes.map(EditCmd::Distribute));
    edits.extend(rf_editor::BoolOp::ALL.map(EditCmd::Boolean));
    edits.extend([EditCmd::Mask, EditCmd::Flatten, EditCmd::OutlineStroke]);
    edits.extend([EditCmd::CreateComponent, EditCmd::Detach, EditCmd::GoToMain, EditCmd::ResetOverrides]);
    // Exhaustive: a new variant of any of these enums must be listed above.
    for t in tools {
        match t {
            Tool::Select | Tool::Frame | Tool::Section | Tool::Rectangle | Tool::Ellipse | Tool::Polygon | Tool::Star | Tool::Line | Tool::Text | Tool::Pen => {}
        }
    }
    for f in files {
        match f {
            FileAction::New | FileAction::Open | FileAction::Save | FileAction::SaveAs | FileAction::ExportPng => {}
        }
    }
    for e in &edits {
        match e {
            EditCmd::Align(_) | EditCmd::Distribute(_) | EditCmd::Flip(_) | EditCmd::Order(_) | EditCmd::Group | EditCmd::Ungroup | EditCmd::Duplicate | EditCmd::Delete => {}
            EditCmd::Boolean(_) | EditCmd::Mask | EditCmd::Flatten | EditCmd::OutlineStroke => {}
            EditCmd::CreateComponent | EditCmd::Detach | EditCmd::GoToMain | EditCmd::ResetOverrides => {}
        }
    }
    for v in views {
        match v {
            ViewToggle::Rulers | ViewToggle::Guides | ViewToggle::LayoutGrids | ViewToggle::SnapObjects | ViewToggle::SnapPixels => {}
        }
    }
    let app = [AppCommand::Copy, AppCommand::Cut, AppCommand::Paste, AppCommand::PasteInPlace];
    for a in app {
        let listed = match a {
            AppCommand::Copy | AppCommand::Cut | AppCommand::Paste | AppCommand::PasteInPlace => has(&Action::Command(a)),
        };
        assert!(listed, "{a:?}");
    }
    let mut wanted: Vec<Action> = vec![Action::Undo, Action::Redo, Action::ZoomIn, Action::ZoomOut, Action::Zoom100, Action::Fit];
    wanted.extend(tools.map(Action::Tool));
    wanted.extend(files.map(Action::File));
    wanted.extend(edits.into_iter().map(Action::Edit));
    wanted.extend(views.map(Action::View));
    // Per-node export commands take a node and settings: they are panel controls.
    for io in [IoCmd::PlaceImage, IoCmd::Import, IoCmd::CopyAsPng, IoCmd::CopyAsSvg, IoCmd::Print] {
        match io {
            IoCmd::PlaceImage | IoCmd::Import | IoCmd::CopyAsPng | IoCmd::CopyAsSvg | IoCmd::Print | IoCmd::SetExport(..) | IoCmd::ExportNode(_) | IoCmd::ImageMode(..) | IoCmd::ExportTokens(_) | IoCmd::ImportTokens => {}
        }
        wanted.push(Action::Io(io));
    }
    for p in [PanelAction::Palette, PanelAction::Find, PanelAction::SaveVersion, PanelAction::History, PanelAction::SelectAll, PanelAction::Shortcuts, PanelAction::Variables, PanelAction::Icons, PanelAction::SpellToggle, PanelAction::SpellDictionary] {
        wanted.push(Action::Panel(p));
    }
    // Page commands on the current page; the per-page ones (a page row's menu) are not listed.
    let pages = [PageCmd::Add, PageCmd::Duplicate(None), PageCmd::Delete(None), PageCmd::Prev, PageCmd::Next, PageCmd::Move(None, -1), PageCmd::Move(None, 1)];
    for p in pages {
        match p {
            PageCmd::Add | PageCmd::Duplicate(_) | PageCmd::Delete(_) | PageCmd::Prev | PageCmd::Next | PageCmd::Move(..) | PageCmd::Go(_) => {}
        }
        wanted.push(Action::Page(p));
    }
    wanted.push(Action::AssistantAccess);
    wanted.push(Action::Chat(crate::assistant_panel::ChatCmd::Toggle));
    wanted.push(Action::Present);
    // Inspect: the mode and the selection's code; per-node handoff edits and assets are panel controls.
    use crate::inspect::InspectCmd;
    for i in [InspectCmd::Toggle, InspectCmd::CopyCss(rf_io::CssUnit::Px), InspectCmd::ExportCode(rf_io::CssUnit::Px), InspectCmd::ExportReact(rf_io::CssUnit::Px)] {
        wanted.push(Action::Inspect(i));
    }
    for a in &wanted {
        // Exhaustive over `Action`: commands are listed, per-node edits are not.
        let command = match a {
            Action::File(_) | Action::Undo | Action::Redo | Action::Tool(_) | Action::ZoomOut | Action::ZoomIn | Action::Zoom100 | Action::Fit => true,
            Action::Edit(_) | Action::Command(_) | Action::View(_) | Action::Panel(_) | Action::AssistantAccess | Action::Present => true,
            Action::Inspect(i) => matches!(i, InspectCmd::Toggle | InspectCmd::CopyCss(_) | InspectCmd::ExportCode(_) | InspectCmd::ExportReact(_)),
            Action::Page(p) => !matches!(p, PageCmd::Go(_) | PageCmd::Duplicate(Some(_)) | PageCmd::Delete(Some(_)) | PageCmd::Move(Some(_), _)),
            Action::Io(c) => !matches!(c, IoCmd::SetExport(..) | IoCmd::ExportNode(_) | IoCmd::ImageMode(..) | IoCmd::ExportTokens(_) | IoCmd::ImportTokens),
            Action::Select { .. } | Action::SetVisible { .. } | Action::SetLocked { .. } | Action::Rename { .. } => false,
            Action::SetGrids { .. } | Action::Structure(_) => false,
            Action::LayoutEdit(_) | Action::StyleEdit(_) | Action::ComponentEdit(_) | Action::VariableEdit(_) => false,
            Action::TextBegin(_) | Action::TextContent { .. } | Action::TextCommit | Action::TextStyle { .. } => false,
            Action::Geometry { .. } | Action::Paint { .. } | Action::EndGesture => false,
            // The Prototype tab's controls (and its tab switch) are panel controls.
            Action::Proto(_) => false,
            // The assistant panel's toggle is a command; its other controls are panel controls.
            Action::Chat(c) => *c == crate::assistant_panel::ChatCmd::Toggle,
        };
        assert!(command && has(a), "{a:?} is missing from the command table");
    }
}

/// Splits documentation like "Ctrl+C / X / V; Ctrl+Shift+V" into single shortcuts.
fn documented(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    // Separators, except right after a modifier's '+' ("Ctrl+;" is a shortcut).
    let mut chunks = vec![String::new()];
    let mut prev = ' ';
    for ch in text.chars() {
        if "|;\n·,()".contains(ch) && prev != '+' {
            chunks.push(String::new());
        } else {
            chunks.last_mut().unwrap().push(ch);
        }
        prev = ch;
    }
    for chunk in &chunks {
        for part in chunk.split(" or ") {
            let mut prefix = String::new();
            for key in part.split(" / ") {
                let key = key.trim().trim_matches('`').trim();
                let key = key.split_whitespace().next().unwrap_or("");
                if key.contains('+') {
                    prefix = key[..key.rfind('+').unwrap() + 1].to_string();
                    out.push(key.to_string());
                } else if !key.is_empty() {
                    out.push(format!("{prefix}{key}"));
                }
            }
        }
    }
    out
}

/// Shortcuts added in wave 10, for the README's update when the wave is marked done.
const NOT_YET_IN_README: [&str; 1] = ["Ctrl+P"];

#[test]
fn every_shortcut_is_documented_in_the_readme() {
    let readme = documented(include_str!("../../../README.md"));
    for c in commands().iter().filter(|c| !c.keys.is_empty() && !NOT_YET_IN_README.contains(&c.keys)) {
        assert!(readme.iter().any(|k| k == c.keys), "README does not list {} ({})", c.keys, c.label);
    }
}

fn run_palette(ctx: &egui::Context, ed: &Editor, events: Vec<Event>) -> Vec<Action> {
    let mut out = Vec::new();
    let raw = RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0))), events, ..Default::default() };
    let mut full = ctx.run_ui(raw, |ui| show(ui.ctx(), ed, &mut out));
    full.textures_delta.clear();
    out
}

fn key(k: Key) -> Event {
    Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }
}

#[test]
fn enter_runs_the_selected_enabled_command_and_esc_closes() {
    let mut ed = Editor::new(demo_document());
    let ctx = egui::Context::default();
    toggle(&ctx);
    assert!(is_open(&ctx));
    run_palette(&ctx, &ed, vec![]);
    run_palette(&ctx, &ed, vec![Event::Text("ungroup".into())]);
    // Nothing selected: Ungroup is disabled, so Enter runs nothing and closes.
    assert_eq!(run_palette(&ctx, &ed, vec![key(Key::Enter)]), []);
    assert!(!is_open(&ctx));
    let first = ed.doc().children(ed.doc().first_page())[0];
    ed.select_ids(&[first], false);
    toggle(&ctx);
    run_palette(&ctx, &ed, vec![]);
    run_palette(&ctx, &ed, vec![Event::Text("dup".into())]);
    assert_eq!(run_palette(&ctx, &ed, vec![key(Key::Enter)]), [Action::Edit(EditCmd::Duplicate)]);
    // Arrows move the selection; Esc closes without running anything.
    toggle(&ctx);
    run_palette(&ctx, &ed, vec![]);
    run_palette(&ctx, &ed, vec![Event::Text("zoom".into())]);
    run_palette(&ctx, &ed, vec![key(Key::ArrowDown)]);
    assert_eq!(run_palette(&ctx, &ed, vec![key(Key::Enter)]), [Action::ZoomOut], "second zoom command");
    toggle(&ctx);
    run_palette(&ctx, &ed, vec![]);
    assert_eq!(run_palette(&ctx, &ed, vec![key(Key::Escape)]), []);
    assert!(!is_open(&ctx));
}

