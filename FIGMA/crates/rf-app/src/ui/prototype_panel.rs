//! The Prototype tab of the right panel (wave 6). For the selected layers: their
//! interactions (a list of "trigger → action" rows, each opening an editor of its trigger,
//! actions, destinations, transitions, overlay, scroll and variable settings), a frame's
//! overflow scrolling and a child's behaviour when its frame scrolls. With nothing selected:
//! the page's flows (starting points) and the presenter settings.
//!
//! Several selected layers are edited together when their interactions are the same (else
//! the list shows as mixed: add one to each, or clear them). Text and numbers apply when the
//! field is left or the drag ends, so each change is one undo step.

use egui::{ComboBox, Id, Key, RichText, TextEdit};
use rf_editor::{change_to_targets, destinations, in_scrolling_frame, is_screen, ProtoError};
use rf_model::{
    Branch, Direction, Document, Easing, Expr, Interaction, Overflow, OverlayPosition,
    OverlaySettings, PresentSettings, ProtoAction as PA, ScrollBehavior, Transition,
    TransitionKind, Trigger, VarKind,
};

use super::*;
use crate::input::{Input, Pick};

/// Errors and missing destinations.
const WARN: Color32 = Color32::from_rgb(242, 72, 34);

/// A change made in the Prototype tab.
#[derive(Debug, Clone, PartialEq)]
pub enum ProtoEdit {
    /// Show the Prototype tab (true) or the Design tab.
    Tab(bool),
    /// Replace the interactions of each layer (one undo step for all).
    Interactions(Vec<(NodeId, Vec<Interaction>)>),
    Overflow(Vec<NodeId>, Overflow),
    Scroll(Vec<NodeId>, ScrollBehavior),
    /// A flow on `page` starting at a top-level frame.
    AddFlow {
        page: NodeId,
        start: NodeId,
    },
    RenameFlow {
        page: NodeId,
        index: usize,
        name: String,
    },
    DescribeFlow {
        page: NodeId,
        index: usize,
        text: String,
    },
    FlowStart {
        page: NodeId,
        index: usize,
        start: NodeId,
    },
    RemoveFlow {
        page: NodeId,
        index: usize,
    },
    Settings {
        page: NodeId,
        settings: Option<PresentSettings>,
    },
    /// Wait for a click on a frame to use as a destination.
    Pick(Pick),
}

impl ProtoEdit {
    /// Runs the edit (one undo step, or a change of tab or canvas state).
    pub fn apply(self, input: &mut Input) -> Result<(), ProtoError> {
        let ed = &mut input.editor;
        match self {
            ProtoEdit::Tab(on) => input.set_prototype(on),
            ProtoEdit::Pick(p) => input.start_pick(p),
            ProtoEdit::Interactions(edits) => _ = ed.set_interactions_of(edits)?,
            ProtoEdit::Overflow(ids, o) => _ = ed.set_overflow(&ids, o)?,
            ProtoEdit::Scroll(ids, s) => _ = ed.set_scroll_behavior(&ids, s)?,
            ProtoEdit::AddFlow { page, start } => _ = ed.add_flow(page, start, None)?,
            ProtoEdit::RenameFlow { page, index, name } => _ = ed.rename_flow(page, index, name)?,
            ProtoEdit::DescribeFlow { page, index, text } => {
                _ = ed.describe_flow(page, index, text)?
            }
            ProtoEdit::FlowStart { page, index, start } => {
                _ = ed.set_flow_start(page, index, start)?
            }
            ProtoEdit::RemoveFlow { page, index } => _ = ed.remove_flow(page, index)?,
            ProtoEdit::Settings { page, settings } => {
                _ = ed.set_present_settings(page, settings)?
            }
        }
        Ok(())
    }
}

/// The Design / Prototype tabs at the top of the right panel.
pub(super) fn tabs(ui: &mut Ui, m: &Model, out: &mut Vec<Action>) {
    // Clickable labels: the row is exactly as tall as the "Properties" heading it replaces.
    let row_h = ui.text_style_height(&egui::TextStyle::Body);
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), row_h),
        Layout::left_to_right(Align::Center),
        |ui| {
            for (label, on) in [("Design", false), ("Prototype", true)] {
                let active = m.prototype == on;
                let text =
                    RichText::new(label)
                        .strong()
                        .color(if active { TEXT } else { TEXT_WEAK });
                let r = ui.add(
                    egui::Label::new(if active { text.underline() } else { text })
                        .sense(Sense::click()),
                );
                test_rect(ui, &format!("tab {label}"), r.rect);
                if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !active {
                    out.push(Action::Proto(ProtoEdit::Tab(on)));
                }
            }
        },
    );
}

/// The Prototype tab's content.
pub(super) fn prototype_region(ui: &mut Ui, m: &Model, out: &mut Vec<Action>) {
    let ed = m.editor;
    let doc = ed.doc();
    let ids: Vec<NodeId> = ed
        .selection()
        .iter()
        .copied()
        .filter(|id| !rf_scene::is_page_or_root(doc, *id) && doc.get(*id).is_some())
        .collect();
    if ids.is_empty() {
        return page_section(ui, m, out);
    }
    let cx = Cx {
        doc,
        ids: &ids,
        expr: ed.expr_check(),
    };
    interactions_section(ui, &cx, out);
    scrolling_section(ui, &cx, out);
}

/// What an editor of one selection needs.
struct Cx<'a> {
    doc: &'a Document,
    ids: &'a [NodeId],
    expr: Option<&'a rf_editor::ExprCheck>,
}

impl Cx<'_> {
    fn first(&self) -> NodeId {
        self.ids[0]
    }

    fn name(&self, id: NodeId) -> String {
        self.doc
            .get(id)
            .map_or_else(|| "Missing destination".into(), |n| n.name.clone())
    }

    /// Replaces the shared interactions list of every selected layer.
    fn set(&self, list: Vec<Interaction>) -> Action {
        Action::Proto(ProtoEdit::Interactions(
            self.ids.iter().map(|id| (*id, list.clone())).collect(),
        ))
    }

    /// The frames directly on the first layer's page, in layer order.
    fn screens(&self) -> Vec<NodeId> {
        let Some(page) = rf_scene::page_of(self.doc, self.first()) else {
            return Vec::new();
        };
        self.doc
            .children(page)
            .iter()
            .copied()
            .filter(|id| is_screen(self.doc, *id))
            .collect()
    }

    /// The layers inside scrolling frames on the first layer's page (scroll-to destinations).
    fn scroll_targets(&self) -> Vec<NodeId> {
        let Some(page) = rf_scene::page_of(self.doc, self.first()) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut stack: Vec<NodeId> = self.doc.children(page).iter().rev().copied().collect();
        while let Some(id) = stack.pop() {
            if in_scrolling_frame(self.doc, id) {
                out.push(id);
            }
            stack.extend(self.doc.children(id).iter().rev().copied());
            if out.len() >= 300 {
                break;
            }
        }
        out
    }

    /// The error of expression `text` (wanting a value of `want`), if any.
    fn expr_error(&self, text: &str, want: Option<VarKind>) -> Option<String> {
        if !rf_model::valid_expr_text(text) {
            return Some("Write an expression".into());
        }
        let kind = match self.expr.map(|c| c(text, self.doc)) {
            Some(Err(e)) => return Some(e),
            Some(Ok(k)) => k,
            None => return None,
        };
        want.filter(|w| *w != kind)
            .map(|w| format!("Needs a {} value", kind_word(w)))
    }
}

fn kind_word(k: VarKind) -> &'static str {
    match k {
        VarKind::Color => "colour",
        VarKind::Number => "number",
        VarKind::String => "text",
        VarKind::Boolean => "true/false",
    }
}

// ---- summaries ----

const TRIGGERS: [&str; 10] = [
    "On click",
    "On drag",
    "While hovering",
    "While pressing",
    "Mouse enter",
    "Mouse leave",
    "Mouse down",
    "Mouse up",
    "After delay",
    "Key",
];

fn trigger_index(t: &Trigger) -> usize {
    match t {
        Trigger::Click => 0,
        Trigger::Drag => 1,
        Trigger::Hover => 2,
        Trigger::Press => 3,
        Trigger::MouseEnter { .. } => 4,
        Trigger::MouseLeave { .. } => 5,
        Trigger::MouseDown { .. } => 6,
        Trigger::MouseUp { .. } => 7,
        Trigger::AfterDelay { .. } => 8,
        Trigger::Key { .. } => 9,
    }
}

fn delay_of(t: &Trigger) -> Option<u32> {
    match t {
        Trigger::MouseEnter { delay_ms }
        | Trigger::MouseLeave { delay_ms }
        | Trigger::MouseDown { delay_ms }
        | Trigger::MouseUp { delay_ms }
        | Trigger::AfterDelay { delay_ms } => Some(*delay_ms),
        _ => None,
    }
}

/// Trigger `index` of `TRIGGERS`, keeping `old`'s delay or key where it has one.
fn trigger_of(index: usize, old: &Trigger) -> Trigger {
    let delay_ms = delay_of(old).unwrap_or(if index == 8 { 800 } else { 0 });
    match index {
        0 => Trigger::Click,
        1 => Trigger::Drag,
        2 => Trigger::Hover,
        3 => Trigger::Press,
        4 => Trigger::MouseEnter { delay_ms },
        5 => Trigger::MouseLeave { delay_ms },
        6 => Trigger::MouseDown { delay_ms },
        7 => Trigger::MouseUp { delay_ms },
        8 => Trigger::AfterDelay { delay_ms },
        _ => Trigger::Key {
            key: if let Trigger::Key { key } = old {
                key.clone()
            } else {
                "Enter".into()
            },
        },
    }
}

fn trigger_text(t: &Trigger) -> String {
    match t {
        Trigger::Key { key } => format!("Key {key}"),
        Trigger::AfterDelay { delay_ms } => format!("After {delay_ms} ms"),
        _ => match delay_of(t) {
            Some(d) if d > 0 => format!("{} ({d} ms)", TRIGGERS[trigger_index(t)]),
            _ => TRIGGERS[trigger_index(t)].into(),
        },
    }
}

const ACTIONS: [&str; 11] = [
    "Navigate to",
    "Back",
    "Scroll to",
    "Open link",
    "Open overlay",
    "Swap overlay",
    "Close overlay",
    "Change to",
    "Set variable",
    "Set variable mode",
    "Conditional",
];

fn action_index(a: &PA) -> usize {
    match a {
        PA::Navigate { .. } => 0,
        PA::Back => 1,
        PA::ScrollTo { .. } => 2,
        PA::OpenLink { .. } => 3,
        PA::OpenOverlay { .. } => 4,
        PA::SwapOverlay { .. } => 5,
        PA::CloseOverlay => 6,
        PA::ChangeTo { .. } => 7,
        PA::SetVariable { .. } => 8,
        PA::SetVariableMode { .. } => 9,
        PA::Conditional { .. } => 10,
    }
}

fn action_text(cx: &Cx, a: &PA) -> String {
    let label = ACTIONS[action_index(a)];
    match a {
        PA::OpenLink { url } => format!("Open {}", shorten(url, 28)),
        PA::SetVariable { variable, .. } => match cx.doc.data().variable(*variable) {
            Some((_, v)) => format!("Set {}", v.name),
            None => "Set (missing variable)".into(),
        },
        PA::Conditional { branches } => format!("If … ({} branches)", branches.len()),
        _ => match rf_editor::destinations(&Interaction {
            trigger: Trigger::Click,
            actions: vec![a.clone()],
        })
        .first()
        {
            Some(to) => format!("{label} {}", cx.name(*to)),
            None => label.into(),
        },
    }
}

fn shorten(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(max - 1).collect::<String>())
    }
}

/// One line for an interaction: "On click → Navigate to Home".
fn summary(cx: &Cx, i: &Interaction) -> String {
    let what = match i.actions.as_slice() {
        [] => "None".to_string(),
        [one] => action_text(cx, one),
        [first, rest @ ..] => format!("{} +{}", action_text(cx, first), rest.len()),
    };
    format!("{}: {what}", trigger_text(&i.trigger))
}

// ---- small fields ----

/// A text field that applies when it is left (Enter or focus moves; Esc cancels); `check`
/// shows an error under it while typing, and an erroneous text is not applied.
fn text_field(
    ui: &mut Ui,
    key: Id,
    current: &str,
    hint: &str,
    check: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    let kept = ui.data(|d| d.get_temp::<String>(key));
    let mut text = kept.clone().unwrap_or_else(|| current.to_string());
    let r = ui.add(
        TextEdit::singleline(&mut text)
            .hint_text(hint)
            .desired_width(f32::INFINITY),
    );
    record_rect(ui, &format!("proto field {}", hint), r.rect);
    let escaped = ui.input(|i| i.key_pressed(Key::Escape));
    if r.has_focus() && !escaped {
        ui.data_mut(|d| d.insert_temp(key, text.clone()));
    }
    let error = check(&text);
    if let Some(e) = &error {
        ui.label(RichText::new(e).color(WARN).small());
    }
    if r.lost_focus() || escaped {
        ui.data_mut(|d| d.remove::<String>(key));
        return (!escaped && kept.is_some() && text != current && error.is_none()).then_some(text);
    }
    None
}

/// A number field that applies when the drag ends or the typed value is committed.
fn num_field(
    ui: &mut Ui,
    key: Id,
    value: f64,
    range: std::ops::RangeInclusive<f64>,
    speed: f64,
    suffix: &str,
) -> Option<f64> {
    let mut v = ui.data(|d| d.get_temp::<f64>(key)).unwrap_or(value);
    let r = ui.add(
        egui::DragValue::new(&mut v)
            .range(range)
            .speed(speed)
            .max_decimals(2)
            .suffix(suffix)
            .update_while_editing(false),
    );
    if r.dragged() {
        ui.data_mut(|d| d.insert_temp(key, v));
        return None;
    }
    ui.data_mut(|d| d.remove::<f64>(key));
    ((r.drag_stopped() || r.changed()) && v != value && v.is_finite()).then_some(v)
}

/// A dropdown of `items`; the index picked, if it changed.
fn choice(
    ui: &mut Ui,
    key: impl std::hash::Hash + std::fmt::Debug,
    label: &str,
    current: usize,
    items: &[&str],
    enabled: impl Fn(usize) -> bool,
) -> Option<usize> {
    let mut picked = None;
    ui.horizontal(|ui| {
        if !label.is_empty() {
            ui.label(RichText::new(label).color(TEXT_WEAK));
        }
        let shown = items.get(current).copied().unwrap_or("Mixed");
        let r = ComboBox::from_id_salt(key)
            .width(ui.available_width().min(150.0))
            .selected_text(shown)
            .show_ui(ui, |ui| {
                for (i, item) in items.iter().enumerate() {
                    if ui
                        .add_enabled(enabled(i), egui::Button::selectable(i == current, *item))
                        .clicked()
                        && i != current
                    {
                        picked = Some(i);
                    }
                }
            });
        record_rect(ui, &format!("proto choice {label}"), r.response.rect);
    });
    picked
}

/// Preset colours for backgrounds (name, colour).
const BACKGROUNDS: [(&str, Color); 4] = [
    (
        "Black",
        Color {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 1.0,
        },
    ),
    (
        "Dark",
        Color {
            r: 0.12,
            g: 0.12,
            b: 0.13,
            a: 1.0,
        },
    ),
    (
        "Light grey",
        Color {
            r: 0.96,
            g: 0.96,
            b: 0.96,
            a: 1.0,
        },
    ),
    (
        "White",
        Color {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 1.0,
        },
    ),
];
const DIMS: [(&str, Color); 3] = [
    (
        "Black 40%",
        Color {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.4,
        },
    ),
    (
        "Black 70%",
        Color {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.7,
        },
    ),
    (
        "White 70%",
        Color {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 0.7,
        },
    ),
];

/// A dropdown of "None" and `presets`; the colour picked, if it changed. A colour that is
/// not a preset shows as "Custom".
fn colour_choice(
    ui: &mut Ui,
    key: impl std::hash::Hash + std::fmt::Debug,
    label: &str,
    none: &str,
    current: Option<Color>,
    presets: &[(&str, Color)],
) -> Option<Option<Color>> {
    let mut names = vec![none];
    names.extend(presets.iter().map(|p| p.0));
    let at = match current {
        None => 0,
        Some(c) => presets
            .iter()
            .position(|p| p.1 == c)
            .map_or(usize::MAX, |i| i + 1),
    };
    if at == usize::MAX {
        names.push("Custom");
    }
    let at = at.min(names.len() - 1);
    let i = choice(ui, key, label, at, &names, |_| true)?;
    Some(if i == 0 {
        None
    } else {
        Some(presets.get(i - 1)?.1)
    })
}

// ---- interactions ----

fn open_key(first: NodeId) -> Id {
    Id::unique(("rf-proto-open", first))
}

fn interactions_section(ui: &mut Ui, cx: &Cx, out: &mut Vec<Action>) {
    let lists: Vec<&Vec<Interaction>> = cx
        .ids
        .iter()
        .filter_map(|id| cx.doc.get(*id).map(|n| &n.proto.interactions))
        .collect();
    let same = lists.windows(2).all(|w| w[0] == w[1]);
    ui.horizontal(|ui| {
        ui.label(RichText::new("Interactions").strong());
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let r = ui
                .button("+")
                .on_hover_text("Add an interaction (on click, no action yet)");
            test_rect(ui, "proto add interaction", r.rect);
            if r.clicked() {
                let new = Interaction {
                    trigger: Trigger::Click,
                    actions: Vec::new(),
                };
                let edits = cx
                    .ids
                    .iter()
                    .zip(&lists)
                    .map(|(id, l)| {
                        let mut l = (*l).clone();
                        l.push(new.clone());
                        (*id, l)
                    })
                    .collect();
                out.push(Action::Proto(ProtoEdit::Interactions(edits)));
                if same {
                    ui.data_mut(|d| d.insert_temp(open_key(cx.first()), lists[0].len()));
                }
            }
        });
    });
    if !same {
        ui.label(
            RichText::new("Mixed: the selected layers have different interactions")
                .color(TEXT_WEAK),
        );
        let r = ui.button("Clear all");
        test_rect(ui, "proto clear interactions", r.rect);
        if r.clicked() {
            out.push(cx.set(Vec::new()));
        }
        return;
    }
    let list = lists[0];
    if list.is_empty() {
        ui.label(
            RichText::new("None. Add one, or drag the handle on the canvas onto a frame.")
                .color(TEXT_WEAK)
                .small(),
        );
    }
    let open: Option<usize> = ui.data(|d| d.get_temp(open_key(cx.first())));
    for (i, inter) in list.iter().enumerate() {
        let missing = destinations(inter).iter().any(|d| cx.doc.get(*d).is_none());
        ui.horizontal(|ui| {
            let mut text = RichText::new(shorten(&summary(cx, inter), 40));
            if missing {
                text = text.color(WARN);
            }
            let r = ui.add(egui::Button::selectable(open == Some(i), text).truncate());
            test_rect(ui, &format!("proto interaction {i}"), r.rect);
            let r = if missing {
                r.on_hover_text("A destination was deleted: pick another or remove the action")
            } else {
                r
            };
            if r.clicked() {
                ui.data_mut(|d| {
                    d.insert_temp(
                        open_key(cx.first()),
                        if open == Some(i) { usize::MAX } else { i },
                    )
                });
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let r = ui
                    .small_button("−")
                    .on_hover_text("Remove this interaction");
                test_rect(ui, &format!("proto remove interaction {i}"), r.rect);
                if r.clicked() {
                    let mut l = list.clone();
                    l.remove(i);
                    out.push(cx.set(l));
                }
                if i + 1 < list.len() && ui.small_button("▼").on_hover_text("Move down").clicked()
                {
                    let mut l = list.clone();
                    l.swap(i, i + 1);
                    out.push(cx.set(l));
                }
                if i > 0 && ui.small_button("▲").on_hover_text("Move up").clicked() {
                    let mut l = list.clone();
                    l.swap(i, i - 1);
                    out.push(cx.set(l));
                }
            });
        });
        if open == Some(i) {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                let mut edited = inter.clone();
                let mut picks = Vec::new();
                interaction_editor(ui, cx, i, &mut edited, &mut picks);
                if edited != *inter {
                    let mut l = list.clone();
                    l[i] = edited;
                    out.push(cx.set(l));
                }
                out.extend(picks.into_iter().map(|dest| {
                    Action::Proto(ProtoEdit::Pick(Pick {
                        ids: cx.ids.to_vec(),
                        interaction: i,
                        dest,
                    }))
                }));
            });
        }
    }
    ui.add_space(4.0);
}

/// The editor of interaction `index` (edited in place); "pick on canvas" requests go to
/// `picks` as destination numbers.
fn interaction_editor(
    ui: &mut Ui,
    cx: &Cx,
    index: usize,
    i: &mut Interaction,
    picks: &mut Vec<usize>,
) {
    let salt = (cx.first(), index);
    if let Some(t) = choice(
        ui,
        ("rf-proto-trigger", salt),
        "Trigger",
        trigger_index(&i.trigger),
        &TRIGGERS,
        |_| true,
    ) {
        i.trigger = trigger_of(t, &i.trigger);
    }
    if let Some(d) = delay_of(&i.trigger) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Delay").color(TEXT_WEAK));
            if let Some(v) = num_field(
                ui,
                Id::unique(("rf-proto-delay", salt)),
                f64::from(d),
                0.0..=f64::from(rf_model::MAX_DELAY_MS),
                10.0,
                " ms",
            ) {
                let ms = v.round() as u32;
                i.trigger = match i.trigger {
                    Trigger::MouseEnter { .. } => Trigger::MouseEnter { delay_ms: ms },
                    Trigger::MouseLeave { .. } => Trigger::MouseLeave { delay_ms: ms },
                    Trigger::MouseDown { .. } => Trigger::MouseDown { delay_ms: ms },
                    Trigger::MouseUp { .. } => Trigger::MouseUp { delay_ms: ms },
                    _ => Trigger::AfterDelay { delay_ms: ms },
                };
            }
        });
    }
    if let Trigger::Key { key } = &mut i.trigger {
        if let Some(k) = key_recorder(ui, Id::unique(("rf-proto-key", salt)), key) {
            *key = k;
        }
    }
    ui.separator();
    let mut counter = 0;
    actions_editor(
        ui,
        cx,
        Id::unique(("rf-proto-actions", salt)),
        &mut i.actions,
        &mut counter,
        picks,
    );
}

/// The key of a key trigger: click the field, then press the key (with any modifiers).
fn key_recorder(ui: &mut Ui, key: Id, current: &str) -> Option<String> {
    let mut picked = None;
    ui.horizontal(|ui| {
        ui.label(RichText::new("Key").color(TEXT_WEAK));
        let mut shown = String::new();
        let r = ui.add(
            TextEdit::singleline(&mut shown)
                .hint_text(format!("{current} (click, then press a key)"))
                .desired_width(f32::INFINITY),
        );
        test_rect(ui, "proto key", r.rect);
        if !r.has_focus() {
            return;
        }
        let pressed = ui.input(|inp| {
            inp.events.iter().find_map(|e| match e {
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => Some(key_text(*key, *modifiers)),
                _ => None,
            })
        });
        if let Some(k) = pressed.filter(|k| rf_model::valid_key(k)) {
            picked = Some(k);
            r.surrender_focus();
        }
        let _ = key;
    });
    picked.filter(|k| k != current)
}

/// A key as a key trigger writes it: modifiers in order, then the key's name.
pub(super) fn key_text(key: Key, m: egui::Modifiers) -> String {
    let mut s = String::new();
    for (on, name) in [
        (m.ctrl, "Ctrl"),
        (m.alt, "Alt"),
        (m.shift, "Shift"),
        (m.mac_cmd, "Meta"),
    ] {
        if on {
            s.push_str(name);
            s.push('+');
        }
    }
    let name = match key.name() {
        "+" => "Plus",
        n => n,
    };
    s.push_str(name);
    // egui's names ("Right", "Esc") as the presenter matches them ("ArrowRight", "Escape").
    rf_proto::normalize_key(&s)
}

/// What an action row asked for.
enum RowOp {
    Remove(usize),
    Up(usize),
}

/// The actions of an interaction or a branch, each with its editor; add, remove, reorder.
/// `counter` numbers the destinations in order (see `rf_editor::destinations`).
fn actions_editor(
    ui: &mut Ui,
    cx: &Cx,
    key: Id,
    actions: &mut Vec<PA>,
    counter: &mut usize,
    picks: &mut Vec<usize>,
) {
    let mut op = None;
    let n = actions.len();
    for (k, a) in actions.iter_mut().enumerate() {
        let key = key.with(k);
        ui.horizontal(|ui| {
            ui.label(RichText::new(ACTIONS[action_index(a)]).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let r = ui.small_button("−").on_hover_text("Remove this action");
                test_rect(ui, &format!("proto remove action {k}"), r.rect);
                if r.clicked() {
                    op = Some(RowOp::Remove(k));
                }
                if k > 0 && ui.small_button("▲").on_hover_text("Move up").clicked() {
                    op = Some(RowOp::Up(k));
                }
                let _ = n;
            });
        });
        action_editor(ui, cx, key, a, counter, picks);
        ui.add_space(2.0);
    }
    match op {
        Some(RowOp::Remove(k)) => _ = actions.remove(k),
        Some(RowOp::Up(k)) => actions.swap(k, k - 1),
        None => {}
    }
    let mut add = None;
    let r = ComboBox::from_id_salt(key.with("add"))
        .width(150.0)
        .selected_text("+ Add action")
        .show_ui(ui, |ui| {
            for (i, label) in ACTIONS.iter().enumerate() {
                let made = new_action(cx, i);
                if ui
                    .add_enabled(made.is_some(), egui::Button::selectable(false, *label))
                    .clicked()
                {
                    add = made;
                }
            }
        });
    test_rect(ui, "proto add action", r.response.rect);
    if let Some(a) = add {
        actions.push(a);
    }
}

/// A new action of kind `ACTIONS[i]` with a first destination, variable or mode; `None`
/// when there is nothing to point it at.
fn new_action(cx: &Cx, i: usize) -> Option<PA> {
    let transition = Transition::default();
    let screens = cx.screens();
    let own = rf_scene::page_of(cx.doc, cx.first()).and_then(|p| {
        std::iter::successors(Some(cx.first()), |c| cx.doc.get(*c).and_then(|n| n.parent))
            .find(|c| cx.doc.get(*c).is_some_and(|n| n.parent == Some(p)))
    });
    let screen = screens
        .iter()
        .copied()
        .find(|s| Some(*s) != own)
        .or(screens.first().copied());
    let data = cx.doc.data();
    Some(match i {
        0 => PA::Navigate {
            to: screen?,
            transition,
            preserve_scroll: false,
        },
        1 => PA::Back,
        2 => PA::ScrollTo {
            to: *cx.scroll_targets().first()?,
            transition,
            offset: [0.0, 0.0],
        },
        3 => PA::OpenLink {
            url: "https://example.com".into(),
        },
        4 => PA::OpenOverlay {
            to: screen?,
            transition,
            overlay: OverlaySettings::default(),
        },
        5 => PA::SwapOverlay {
            to: screen?,
            transition,
        },
        6 => PA::CloseOverlay,
        7 => PA::ChangeTo {
            to: *change_to_targets(cx.doc, cx.first()).first()?,
            transition,
        },
        8 => {
            let (c, v) = data
                .variables
                .iter()
                .find_map(|c| c.variables.first().map(|v| (c, v)))?;
            PA::SetVariable {
                variable: v.id,
                value: Expr(default_value(&c.name, &v.name, v.kind)),
            }
        }
        9 => {
            let c = data.variables.first()?;
            PA::SetVariableMode {
                collection: c.id,
                mode: c.modes.first()?.id,
            }
        }
        _ => PA::Conditional {
            branches: vec![
                Branch {
                    condition: Some(Expr("true".into())),
                    actions: Vec::new(),
                },
                Branch {
                    condition: None,
                    actions: Vec::new(),
                },
            ],
        },
    })
}

/// A variable as expressions name it.
fn var_ref(collection: &str, name: &str) -> String {
    format!("{{{collection}/{name}}}")
}

/// A starting value for "set variable": flips a boolean, counts a number up, keeps the rest.
fn default_value(collection: &str, name: &str, kind: VarKind) -> String {
    let r = var_ref(collection, name);
    match kind {
        VarKind::Boolean => format!("not {r}"),
        VarKind::Number => format!("{r} + 1"),
        _ => r,
    }
}

/// The settings of one action, edited in place.
fn action_editor(
    ui: &mut Ui,
    cx: &Cx,
    key: Id,
    a: &mut PA,
    counter: &mut usize,
    picks: &mut Vec<usize>,
) {
    match a {
        PA::Navigate {
            to,
            transition,
            preserve_scroll,
        } => {
            destination(ui, cx, key, to, cx.screens(), counter, picks);
            transition_editor(ui, key, transition);
            ui.checkbox(preserve_scroll, "Keep scroll position");
        }
        PA::ScrollTo {
            to,
            transition,
            offset,
        } => {
            destination(ui, cx, key, to, cx.scroll_targets(), counter, picks);
            transition_editor(ui, key, transition);
            offset_row(ui, key, "Offset", offset);
        }
        PA::OpenLink { url } => {
            let check =
                |t: &str| (!rf_model::valid_url(t)).then(|| "An http or https link".to_string());
            if let Some(u) = text_field(ui, key.with("url"), url, "https://…", check) {
                *url = u;
            }
        }
        PA::OpenOverlay {
            to,
            transition,
            overlay,
        } => {
            destination(ui, cx, key, to, cx.screens(), counter, picks);
            transition_editor(ui, key, transition);
            overlay_editor(ui, key, overlay);
        }
        PA::SwapOverlay { to, transition } => {
            destination(ui, cx, key, to, cx.screens(), counter, picks);
            transition_editor(ui, key, transition);
        }
        PA::ChangeTo { to, transition } => {
            destination(
                ui,
                cx,
                key,
                to,
                change_to_targets(cx.doc, cx.first()),
                counter,
                picks,
            );
            transition_editor(ui, key, transition);
        }
        PA::SetVariable { variable, value } => {
            let vars: Vec<(rf_model::VariableId, String, VarKind)> = cx
                .doc
                .data()
                .variables
                .iter()
                .flat_map(|c| {
                    c.variables
                        .iter()
                        .map(move |v| (v.id, format!("{}/{}", c.name, v.name), v.kind))
                })
                .collect();
            let names: Vec<&str> = vars.iter().map(|v| v.1.as_str()).collect();
            let at = vars
                .iter()
                .position(|v| v.0 == *variable)
                .unwrap_or(usize::MAX);
            if let Some(i) = choice(ui, key.with("var"), "Variable", at, &names, |_| true) {
                *variable = vars[i].0;
            }
            let want = vars.iter().find(|v| v.0 == *variable).map(|v| v.2);
            ui.label(RichText::new("To").color(TEXT_WEAK));
            if let Some(t) = text_field(ui, key.with("value"), &value.0, "count + 1", |t| {
                cx.expr_error(t, want)
            }) {
                value.0 = t;
            }
        }
        PA::SetVariableMode { collection, mode } => {
            let cols = &cx.doc.data().variables;
            let names: Vec<&str> = cols.iter().map(|c| c.name.as_str()).collect();
            let at = cols
                .iter()
                .position(|c| c.id == *collection)
                .unwrap_or(usize::MAX);
            if let Some(i) = choice(ui, key.with("col"), "Collection", at, &names, |_| true) {
                *collection = cols[i].id;
                *mode = cols[i].modes[0].id;
            }
            if let Some(c) = cols.iter().find(|c| c.id == *collection) {
                let names: Vec<&str> = c.modes.iter().map(|m| m.name.as_str()).collect();
                let at = c
                    .modes
                    .iter()
                    .position(|m| m.id == *mode)
                    .unwrap_or(usize::MAX);
                if let Some(i) = choice(ui, key.with("mode"), "Mode", at, &names, |_| true) {
                    *mode = c.modes[i].id;
                }
            }
        }
        PA::Conditional { branches } => conditional_editor(ui, cx, key, branches, counter, picks),
        PA::Back | PA::CloseOverlay => {}
    }
}

fn conditional_editor(
    ui: &mut Ui,
    cx: &Cx,
    key: Id,
    branches: &mut Vec<Branch>,
    counter: &mut usize,
    picks: &mut Vec<usize>,
) {
    let mut remove = None;
    let n = branches.len();
    for (b, branch) in branches.iter_mut().enumerate() {
        let key = key.with(("branch", b));
        ui.horizontal(|ui| {
            let label = match (&branch.condition, b) {
                (None, _) => "Else",
                (Some(_), 0) => "If",
                _ => "Else if",
            };
            ui.label(RichText::new(label).strong());
            if n > 1
                && ui
                    .small_button("−")
                    .on_hover_text("Remove this branch")
                    .clicked()
            {
                remove = Some(b);
            }
        });
        if let Some(c) = &mut branch.condition {
            if let Some(t) = text_field(ui, key.with("cond"), &c.0, "count > 1", |t| {
                cx.expr_error(t, Some(VarKind::Boolean))
            }) {
                c.0 = t;
            }
        }
        ui.indent(key.with("in"), |ui| {
            actions_editor(
                ui,
                cx,
                key.with("actions"),
                &mut branch.actions,
                counter,
                picks,
            )
        });
    }
    if let Some(b) = remove {
        branches.remove(b);
        // Only the last branch may be else; a lone else becomes an if.
        if branches.len() == 1 {
            branches[0]
                .condition
                .get_or_insert_with(|| Expr("true".into()));
        }
    }
    let has_else = branches.last().is_some_and(|b| b.condition.is_none());
    ui.horizontal(|ui| {
        if ui.small_button("+ Else if").clicked() {
            let at = if has_else {
                branches.len() - 1
            } else {
                branches.len()
            };
            branches.insert(
                at,
                Branch {
                    condition: Some(Expr("true".into())),
                    actions: Vec::new(),
                },
            );
        }
        if !has_else && ui.small_button("+ Else").clicked() {
            branches.push(Branch {
                condition: None,
                actions: Vec::new(),
            });
        }
    });
}

/// The destination of an action: a dropdown of `options` by name, and "pick on canvas".
fn destination(
    ui: &mut Ui,
    cx: &Cx,
    key: Id,
    to: &mut NodeId,
    options: Vec<NodeId>,
    counter: &mut usize,
    picks: &mut Vec<usize>,
) {
    let k = *counter;
    *counter += 1;
    let missing = cx.doc.get(*to).is_none();
    ui.horizontal(|ui| {
        let shown = if missing {
            RichText::new("Missing destination").color(WARN)
        } else {
            RichText::new(shorten(&cx.name(*to), 22))
        };
        let r = ComboBox::from_id_salt(key.with("to"))
            .width(ui.available_width().min(150.0) - 28.0)
            .selected_text(shown)
            .show_ui(ui, |ui| {
                if options.is_empty() {
                    ui.label(RichText::new("Nothing to go to").color(TEXT_WEAK));
                }
                for o in &options {
                    if ui
                        .add(egui::Button::selectable(
                            *o == *to,
                            shorten(&cx.name(*o), 30),
                        ))
                        .clicked()
                    {
                        *to = *o;
                    }
                }
            });
        test_rect(ui, &format!("proto destination {k}"), r.response.rect);
        let r = ui
            .small_button("Pick")
            .on_hover_text("Pick the destination on the canvas");
        test_rect(ui, &format!("proto pick {k}"), r.rect);
        if r.clicked() {
            picks.push(k);
        }
    });
}

const KINDS: [(TransitionKind, &str); 8] = [
    (TransitionKind::Instant, "Instant"),
    (TransitionKind::Dissolve, "Dissolve"),
    (TransitionKind::SmartAnimate, "Smart animate"),
    (TransitionKind::MoveIn, "Move in"),
    (TransitionKind::MoveOut, "Move out"),
    (TransitionKind::Push, "Push"),
    (TransitionKind::SlideIn, "Slide in"),
    (TransitionKind::SlideOut, "Slide out"),
];
const DIRECTIONS: [(Direction, &str); 4] = [
    (Direction::Left, "Left"),
    (Direction::Right, "Right"),
    (Direction::Up, "Up"),
    (Direction::Down, "Down"),
];
const EASINGS: [(Easing, &str); 11] = [
    (Easing::Linear, "Linear"),
    (Easing::EaseIn, "Ease in"),
    (Easing::EaseOut, "Ease out"),
    (Easing::EaseInOut, "Ease in and out"),
    (Easing::EaseInBack, "Ease in back"),
    (Easing::EaseOutBack, "Ease out back"),
    (Easing::EaseInOutBack, "Ease in and out back"),
    (Easing::GENTLE, "Spring: gentle"),
    (Easing::QUICK, "Spring: quick"),
    (Easing::BOUNCY, "Spring: bouncy"),
    (Easing::SLOW, "Spring: slow"),
];

fn transition_editor(ui: &mut Ui, key: Id, t: &mut Transition) {
    let names: Vec<&str> = KINDS.iter().map(|k| k.1).collect();
    let at = KINDS.iter().position(|k| k.0 == t.kind).unwrap_or(0);
    if let Some(i) = choice(ui, key.with("kind"), "Animation", at, &names, |_| true) {
        t.kind = KINDS[i].0;
    }
    if t.kind == TransitionKind::Instant {
        return;
    }
    if matches!(
        t.kind,
        TransitionKind::MoveIn
            | TransitionKind::MoveOut
            | TransitionKind::Push
            | TransitionKind::SlideIn
            | TransitionKind::SlideOut
    ) {
        let names: Vec<&str> = DIRECTIONS.iter().map(|d| d.1).collect();
        let at = DIRECTIONS
            .iter()
            .position(|d| d.0 == t.direction)
            .unwrap_or(0);
        if let Some(i) = choice(ui, key.with("dir"), "Direction", at, &names, |_| true) {
            t.direction = DIRECTIONS[i].0;
        }
    }
    let mut names: Vec<&str> = EASINGS.iter().map(|e| e.1).collect();
    names.extend(["Custom bezier", "Custom spring"]);
    let at = EASINGS
        .iter()
        .position(|e| e.0 == t.easing)
        .unwrap_or(match t.easing {
            Easing::Bezier { .. } => EASINGS.len(),
            _ => EASINGS.len() + 1,
        });
    if let Some(i) = choice(ui, key.with("easing"), "Easing", at, &names, |_| true) {
        t.easing = match i {
            i if i < EASINGS.len() => EASINGS[i].0,
            i if i == EASINGS.len() => Easing::Bezier {
                points: [0.42, 0.0, 0.58, 1.0],
            },
            _ => Easing::Spring {
                mass: 1.0,
                stiffness: 200.0,
                damping: 18.0,
            },
        };
    }
    match &mut t.easing {
        Easing::Bezier { points } => {
            ui.horizontal(|ui| {
                for (n, p) in points.iter_mut().enumerate() {
                    let range = if n % 2 == 0 { 0.0..=1.0 } else { -10.0..=10.0 };
                    if let Some(v) =
                        num_field(ui, key.with(("bez", n)), f64::from(*p), range, 0.01, "")
                    {
                        *p = v as f32;
                    }
                }
            });
        }
        Easing::Spring {
            mass,
            stiffness,
            damping,
        } => {
            ui.horizontal(|ui| {
                for (label, v, max) in [
                    ("Mass", mass, 1000.0),
                    ("Stiffness", stiffness, 10_000.0),
                    ("Damping", damping, 1000.0),
                ] {
                    ui.label(RichText::new(label).color(TEXT_WEAK).small());
                    if let Some(n) =
                        num_field(ui, key.with(label), f64::from(*v), 0.01..=max, 1.0, "")
                    {
                        *v = n as f32;
                    }
                }
            });
        }
        _ => {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Duration").color(TEXT_WEAK));
                if let Some(v) = num_field(
                    ui,
                    key.with("dur"),
                    f64::from(t.duration_ms),
                    0.0..=f64::from(rf_model::MAX_DURATION_MS),
                    10.0,
                    " ms",
                ) {
                    t.duration_ms = v.round() as u32;
                }
            });
        }
    }
}

fn offset_row(ui: &mut Ui, key: Id, label: &str, offset: &mut [f64; 2]) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).color(TEXT_WEAK));
        for (n, axis) in ["X ", "Y "].iter().enumerate() {
            let m = rf_model::MAX_PROTO_OFFSET;
            if let Some(v) = num_field(ui, key.with((label, n)), offset[n], -m..=m, 1.0, "") {
                offset[n] = v;
            }
            let _ = axis;
        }
    });
}

const POSITIONS: [&str; 8] = [
    "Centre",
    "Top left",
    "Top centre",
    "Top right",
    "Bottom left",
    "Bottom centre",
    "Bottom right",
    "Manual",
];

fn overlay_editor(ui: &mut Ui, key: Id, o: &mut OverlaySettings) {
    let at = match o.position {
        OverlayPosition::Center => 0,
        OverlayPosition::TopLeft => 1,
        OverlayPosition::TopCenter => 2,
        OverlayPosition::TopRight => 3,
        OverlayPosition::BottomLeft => 4,
        OverlayPosition::BottomCenter => 5,
        OverlayPosition::BottomRight => 6,
        OverlayPosition::Manual { .. } => 7,
    };
    if let Some(i) = choice(ui, key.with("pos"), "Position", at, &POSITIONS, |_| true) {
        o.position = [
            OverlayPosition::Center,
            OverlayPosition::TopLeft,
            OverlayPosition::TopCenter,
            OverlayPosition::TopRight,
            OverlayPosition::BottomLeft,
            OverlayPosition::BottomCenter,
            OverlayPosition::BottomRight,
            OverlayPosition::Manual { offset: [0.0, 0.0] },
        ][i];
    }
    if let OverlayPosition::Manual { offset } = &mut o.position {
        offset_row(ui, key, "Offset", offset);
    }
    ui.checkbox(&mut o.close_on_outside, "Close when clicking outside");
    if let Some(c) = colour_choice(
        ui,
        key.with("bg"),
        "Background",
        "None",
        o.background,
        &DIMS,
    ) {
        o.background = c;
    }
}

// ---- scrolling ----

fn scrolling_section(ui: &mut Ui, cx: &Cx, out: &mut Vec<Action>) {
    let nodes: Vec<&rf_model::Node> = cx.ids.iter().filter_map(|id| cx.doc.get(*id)).collect();
    let frames = nodes.iter().all(|n| n.kind == NodeKind::Frame);
    let in_frames = nodes.iter().all(|n| {
        n.parent
            .and_then(|p| cx.doc.get(p))
            .is_some_and(|p| p.kind == NodeKind::Frame)
    });
    if !(frames || in_frames) {
        return;
    }
    ui.separator();
    ui.label(RichText::new("Scrolling").strong());
    if frames {
        const O: [(Overflow, &str); 4] = [
            (Overflow::None, "No scrolling"),
            (Overflow::Horizontal, "Horizontal"),
            (Overflow::Vertical, "Vertical"),
            (Overflow::Both, "Both directions"),
        ];
        let names: Vec<&str> = O.iter().map(|o| o.1).collect();
        let first = nodes[0].proto.overflow;
        let at = if nodes.iter().all(|n| n.proto.overflow == first) {
            O.iter().position(|o| o.0 == first).unwrap_or(0)
        } else {
            usize::MAX
        };
        if let Some(i) = choice(
            ui,
            ("rf-proto-overflow", cx.first()),
            "Overflow",
            at,
            &names,
            |_| true,
        ) {
            out.push(Action::Proto(ProtoEdit::Overflow(cx.ids.to_vec(), O[i].0)));
        }
    }
    if in_frames {
        const S: [(ScrollBehavior, &str); 3] = [
            (ScrollBehavior::Scrolls, "Scroll with parent"),
            (ScrollBehavior::Fixed, "Fixed"),
            (ScrollBehavior::Sticky, "Sticky"),
        ];
        let names: Vec<&str> = S.iter().map(|s| s.1).collect();
        let first = nodes[0].proto.scroll;
        let at = if nodes.iter().all(|n| n.proto.scroll == first) {
            S.iter().position(|s| s.0 == first).unwrap_or(0)
        } else {
            usize::MAX
        };
        if let Some(i) = choice(
            ui,
            ("rf-proto-scroll", cx.first()),
            "Position",
            at,
            &names,
            |_| true,
        ) {
            out.push(Action::Proto(ProtoEdit::Scroll(cx.ids.to_vec(), S[i].0)));
        }
    }
}

// ---- nothing selected: flows and presenter settings ----

const DEVICES: [&str; 4] = ["None", "Phone", "Tablet", "Desktop"];

fn page_section(ui: &mut Ui, m: &Model, out: &mut Vec<Action>) {
    let doc = m.editor.doc();
    let page = m.editor.current_page();
    let Some(p) = doc.get(page) else { return };
    let screens: Vec<NodeId> = doc
        .children(page)
        .iter()
        .copied()
        .filter(|id| is_screen(doc, *id))
        .collect();
    let name = |id: NodeId| doc.get(id).map_or_else(String::new, |n| n.name.clone());
    ui.horizontal(|ui| {
        ui.label(RichText::new("Flows").strong())
            .on_hover_text("Starting points of this page's prototype");
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let r = ComboBox::from_id_salt("rf-proto-add-flow")
                .width(110.0)
                .selected_text("+ Flow")
                .show_ui(ui, |ui| {
                    if screens.is_empty() {
                        ui.label(RichText::new("Add a frame first").color(TEXT_WEAK));
                    }
                    for s in &screens {
                        if ui
                            .add(egui::Button::selectable(false, shorten(&name(*s), 30)))
                            .clicked()
                        {
                            out.push(Action::Proto(ProtoEdit::AddFlow { page, start: *s }));
                        }
                    }
                });
            test_rect(ui, "proto add flow", r.response.rect);
        });
    });
    if p.proto.flows.is_empty() {
        ui.label(
            RichText::new("None yet: add one starting at a frame.")
                .color(TEXT_WEAK)
                .small(),
        );
    }
    for (index, f) in p.proto.flows.iter().enumerate() {
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.horizontal(|ui| {
                let key = Id::unique(("rf-proto-flow-name", page, index));
                if let Some(n) = text_field(ui, key, &f.name, "Flow name", |t| {
                    (!rf_model::valid_flow_name(t)).then(|| "Give it a name".into())
                }) {
                    out.push(Action::Proto(ProtoEdit::RenameFlow {
                        page,
                        index,
                        name: n,
                    }));
                }
            });
            ui.horizontal(|ui| {
                let names: Vec<String> = screens.iter().map(|s| shorten(&name(*s), 30)).collect();
                let names: Vec<&str> = names.iter().map(String::as_str).collect();
                let at = screens
                    .iter()
                    .position(|s| *s == f.start)
                    .unwrap_or(usize::MAX);
                if let Some(i) = choice(
                    ui,
                    ("rf-proto-flow-start", page, index),
                    "Starts at",
                    at,
                    &names,
                    |_| true,
                ) {
                    out.push(Action::Proto(ProtoEdit::FlowStart {
                        page,
                        index,
                        start: screens[i],
                    }));
                }
                let r = ui.small_button("−").on_hover_text("Remove this flow");
                test_rect(ui, &format!("proto remove flow {index}"), r.rect);
                if r.clicked() {
                    out.push(Action::Proto(ProtoEdit::RemoveFlow { page, index }));
                }
            });
            ui.horizontal(|ui| {
                let r = ui.small_button("Record GIF").on_hover_text("Play this flow for a few seconds and save it as an animated GIF");
                test_rect(ui, &format!("proto record flow {index}"), r.rect);
                if r.clicked() {
                    out.push(Action::Io(crate::files::IoCmd::RecordGif(Some(f.name.clone()))));
                }
            });
            let key = Id::unique(("rf-proto-flow-desc", page, index));
            let check = |t: &str| {
                (t.chars().count() > rf_model::MAX_FLOW_DESCRIPTION_CHARS)
                    .then(|| "Too long".into())
            };
            if let Some(t) = text_field(ui, key, &f.description, "Description", check) {
                out.push(Action::Proto(ProtoEdit::DescribeFlow {
                    page,
                    index,
                    text: t,
                }));
            }
        });
    }
    ui.separator();
    ui.label(RichText::new("Presenter").strong());
    let s = p.proto.settings.clone().unwrap_or(PresentSettings {
        device: None,
        background: None,
        hotspot_hints: true,
    });
    let set = |s: PresentSettings| {
        Action::Proto(ProtoEdit::Settings {
            page,
            settings: Some(s),
        })
    };
    let at = s.device.as_deref().map_or(0, |d| {
        DEVICES.iter().position(|x| *x == d).unwrap_or(usize::MAX)
    });
    if let Some(i) = choice(ui, "rf-proto-device", "Device", at, &DEVICES, |_| true) {
        out.push(set(PresentSettings {
            device: (i > 0).then(|| DEVICES[i].to_string()),
            ..s.clone()
        }));
    }
    if let Some(c) = colour_choice(
        ui,
        "rf-proto-present-bg",
        "Background",
        "Default",
        s.background,
        &BACKGROUNDS,
    ) {
        out.push(set(PresentSettings {
            background: c,
            ..s.clone()
        }));
    }
    let mut hints = s.hotspot_hints;
    let r = ui
        .checkbox(&mut hints, "Show hotspot hints")
        .on_hover_text("Outline the layers that have interactions after a click that does nothing");
    test_rect(ui, "proto hotspot hints", r.rect);
    if r.changed() {
        out.push(set(PresentSettings {
            hotspot_hints: hints,
            ..s
        }));
    }
}
