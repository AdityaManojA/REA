//! Find and replace (Ctrl+F): plain-text search over text content and, optionally, layer
//! names; replace in text content. The engine is pure; `show` draws the panel.

use egui::{Align2, Key, Modifiers, RichText};
use kurbo::{Point, Rect, Vec2};
use rf_editor::Editor;
use rf_model::{Document, NodeId, NodeProps};
use rf_scene::Viewport;

use crate::palette::PanelAction;
use crate::ui::{record_rect, Action};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FindOpts {
    pub case_sensitive: bool,
    pub whole_word: bool,
    /// Also search layer names.
    pub names: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Content,
    Name,
}

/// The occurrences in one field of one node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Match {
    pub id: NodeId,
    pub field: Field,
    pub count: usize,
}

fn fold(c: char, case_sensitive: bool) -> char {
    if case_sensitive {
        c
    } else {
        c.to_lowercase().next().unwrap_or(c)
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Non-overlapping occurrences of `needle` in `hay`, left to right, as char index ranges.
pub fn occurrences(hay: &str, needle: &str, opts: FindOpts) -> Vec<(usize, usize)> {
    let h: Vec<char> = hay.chars().collect();
    let n: Vec<char> = needle.chars().map(|c| fold(c, opts.case_sensitive)).collect();
    let mut out = Vec::new();
    if n.is_empty() || n.len() > h.len() {
        return out;
    }
    let mut i = 0;
    while i + n.len() <= h.len() {
        let hit = h[i..i + n.len()].iter().zip(&n).all(|(a, b)| fold(*a, opts.case_sensitive) == *b);
        let bounded = !opts.whole_word
            || ((i == 0 || !is_word(h[i - 1])) && h.get(i + n.len()).is_none_or(|c| !is_word(*c)));
        if hit && bounded {
            out.push((i, i + n.len()));
            i += n.len();
        } else {
            i += 1;
        }
    }
    out
}

/// `text` with every occurrence of `needle` replaced by `with`, and how many there were.
pub fn replace_in(text: &str, needle: &str, with: &str, opts: FindOpts) -> (String, usize) {
    let hits = occurrences(text, needle, opts);
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut at = 0;
    for (a, b) in &hits {
        out.extend(&chars[at..*a]);
        out.push_str(with);
        at = *b;
    }
    out.extend(&chars[at..]);
    (out, hits.len())
}

/// Matches on every page in document order (page by page; back to front, parents before
/// children, hidden layers included): each text node's content, and with `opts.names` each
/// layer's name (page names are not searched).
pub fn find_matches(doc: &Document, needle: &str, opts: FindOpts) -> Vec<Match> {
    let mut out = Vec::new();
    let mut stack: Vec<NodeId> = doc.pages().iter().rev().flat_map(|p| doc.children(*p).iter().rev().copied()).collect();
    while let Some(id) = stack.pop() {
        let Some(n) = doc.get(id) else { continue };
        if let NodeProps::Text(t) = &n.props {
            let count = occurrences(&t.content, needle, opts).len();
            if count > 0 {
                out.push(Match { id, field: Field::Content, count });
            }
        }
        if opts.names {
            let count = occurrences(&n.name, needle, opts).len();
            if count > 0 {
                out.push(Match { id, field: Field::Name, count });
            }
        }
        stack.extend(n.children.iter().rev());
    }
    out
}

/// New content for every text node with a match (for Replace all).
pub fn replace_all(doc: &Document, needle: &str, with: &str, opts: FindOpts) -> Vec<(NodeId, String)> {
    find_matches(doc, needle, FindOpts { names: false, ..opts })
        .into_iter()
        .filter_map(|m| match &doc.get(m.id)?.props {
            NodeProps::Text(t) => Some((m.id, replace_in(&t.content, needle, with, opts).0)),
            _ => None,
        })
        .collect()
}

/// The view after bringing world `bounds` into `canvas`: unchanged when it is already fully
/// visible; else centred at the same zoom, or fitted (as Ctrl+1 does) when it is larger
/// than the canvas at that zoom.
pub fn reveal(view: Viewport, canvas: Rect, bounds: Rect) -> Viewport {
    let visible = Rect::from_points(view.screen_to_world(Point::new(canvas.x0, canvas.y0)), view.screen_to_world(Point::new(canvas.x1, canvas.y1)));
    if visible.union(bounds) == visible {
        return view;
    }
    if bounds.width() * view.zoom > canvas.width() || bounds.height() * view.zoom > canvas.height() {
        return crate::canvas::fit(bounds, canvas).unwrap_or(view);
    }
    let c = bounds.center();
    Viewport { pan: canvas.center().to_vec2() - Vec2::new(c.x, c.y) * view.zoom, zoom: view.zoom }
}

/// The panel's state, kept in egui's memory while it is open.
#[derive(Debug, Clone, Default)]
struct State {
    query: String,
    with: String,
    opts: FindOpts,
    /// Index of the current match.
    current: usize,
    focus: bool,
    /// The search field had the keyboard at the end of the last frame.
    typing: bool,
}

fn state_id() -> egui::Id {
    egui::Id::unique("rf-find")
}

/// Shows the panel with its search field focused.
pub fn open(ctx: &egui::Context) {
    ctx.data_mut(|d| {
        let mut st = d.get_temp::<State>(state_id()).unwrap_or_default();
        st.focus = true;
        d.insert_temp(state_id(), st);
    });
}

/// Draws the panel when it is open.
pub fn show(ctx: &egui::Context, ed: &Editor, out: &mut Vec<Action>) {
    let Some(mut st) = ctx.data(|d| d.get_temp::<State>(state_id())) else { return };
    let doc = ed.doc();
    let matches = find_matches(doc, &st.query, st.opts);
    let mut close = false;
    let go = |st: &mut State, forward: bool, out: &mut Vec<Action>| {
        let n = matches.len();
        if n == 0 {
            return;
        }
        st.current = match (st.current < n, forward) {
            (false, true) => 0,
            (false, false) => n - 1,
            (true, true) => (st.current + 1) % n,
            (true, false) => (st.current + n - 1) % n,
        };
        out.push(Action::Panel(PanelAction::FindGo(matches[st.current].id)));
    };
    egui::Window::new("Find and replace")
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::RIGHT_TOP, [-260.0, 48.0])
        .default_width(260.0)
        .show(ctx, |ui| {
            let field = egui::Id::unique("rf-find-field");
            if ui.memory(|m| m.has_focus(field)) {
                let (prev, next) = ui.input_mut(|i| (i.consume_key(Modifiers::SHIFT, Key::Enter), i.consume_key(Modifiers::NONE, Key::Enter)));
                if prev {
                    go(&mut st, false, out);
                }
                if next {
                    go(&mut st, true, out);
                }
            }
            close |= st.typing && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
            let r = ui.add(egui::TextEdit::singleline(&mut st.query).id(field).hint_text("Find").desired_width(f32::INFINITY));
            record_rect(ui, "find query", r.rect);
            if r.changed() {
                st.current = usize::MAX;
            }
            if std::mem::take(&mut st.focus) {
                r.request_focus();
            }
            st.typing = r.has_focus();
            ui.horizontal(|ui| {
                let r = ui.toggle_value(&mut st.opts.case_sensitive, "Aa").on_hover_text("Match case");
                record_rect(ui, "find case", r.rect);
                let r = ui.toggle_value(&mut st.opts.whole_word, "Word").on_hover_text("Whole words only");
                record_rect(ui, "find word", r.rect);
                let r = ui.toggle_value(&mut st.opts.names, "Names").on_hover_text("Also search layer names");
                record_rect(ui, "find names", r.rect);
            });
            ui.horizontal(|ui| {
                let total: usize = matches.iter().map(|m| m.count).sum();
                let text = match (matches.len(), st.current < matches.len()) {
                    (0, _) if st.query.is_empty() => String::new(),
                    (0, _) => "No matches".into(),
                    (n, true) => format!("{} of {n} layers · {total} matches", st.current + 1),
                    (n, false) => format!("{n} layers · {total} matches"),
                };
                ui.label(RichText::new(text).weak());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let r = ui.add_enabled(!matches.is_empty(), egui::Button::new("Next")).on_hover_text("Enter");
                    record_rect(ui, "find next", r.rect);
                    if r.clicked() {
                        go(&mut st, true, out);
                    }
                    let r = ui.add_enabled(!matches.is_empty(), egui::Button::new("Prev")).on_hover_text("Shift+Enter");
                    record_rect(ui, "find prev", r.rect);
                    if r.clicked() {
                        go(&mut st, false, out);
                    }
                });
            });
            ui.separator();
            let r = ui.add(egui::TextEdit::singleline(&mut st.with).hint_text("Replace with").desired_width(f32::INFINITY));
            record_rect(ui, "find with", r.rect);
            ui.horizontal(|ui| {
                let current = matches.get(st.current).filter(|m| m.field == Field::Content);
                let r = ui.add_enabled(current.is_some(), egui::Button::new("Replace")).on_hover_text("Replace in the current text layer");
                record_rect(ui, "find replace", r.rect);
                if r.clicked() {
                    let node = current.and_then(|m| Some((m.id, doc.get(m.id)?)));
                    if let Some((id, NodeProps::Text(t))) = node.map(|(id, n)| (id, &n.props)) {
                        out.push(Action::Panel(PanelAction::Replace(vec![(id, replace_in(&t.content, &st.query, &st.with, st.opts).0)])));
                    }
                }
                let all = replace_all(doc, &st.query, &st.with, st.opts);
                let r = ui.add_enabled(!all.is_empty(), egui::Button::new("Replace all")).on_hover_text("Every text layer, one undo step (names are not changed)");
                record_rect(ui, "find replace all", r.rect);
                if r.clicked() {
                    out.push(Action::Panel(PanelAction::Replace(all)));
                }
                if ui.button("Close").on_hover_text("Esc").clicked() {
                    close = true;
                }
            });
        });
    ctx.data_mut(|d| {
        if close {
            d.remove::<State>(state_id());
        } else {
            d.insert_temp(state_id(), st);
        }
    });
}

#[cfg(test)]
#[path = "find_tests.rs"]
mod tests;

/// Sets each node's text content (re-measuring its box as typing does) as ONE undo step.
/// False when nothing changed.
pub fn apply_replace(ed: &mut Editor, edits: &[(NodeId, String)]) -> bool {
    if !ed.begin_group("Replace") {
        return false;
    }
    for (id, content) in edits {
        if let Some((mut p, _)) = crate::text::text_props(ed, *id) {
            p.set_content(content.clone());
            crate::text::apply(ed, *id, p);
        }
    }
    ed.end_group()
}
