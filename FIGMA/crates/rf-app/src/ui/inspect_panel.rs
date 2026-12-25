//! The right panel in Inspect mode (wave 5): read-only properties of the selected layer for
//! developers (size and position relative to the frame around it, auto layout, colours in
//! hex / RGB / HSL with their style or variable, typography, effects, CSS with a copy
//! button), its annotations and dev links (editable here), the ready-for-handoff mark of
//! top-level frames, and an Assets list with export buttons.

use egui::{RichText, Ui};
use rf_io::{format_color, ColorFormat, CssNames, CssUnit};
use rf_model::{
    handoff_status, Annotation, BindField, DevLink, Document, Effect, Handoff, HandoffStatus,
    LineHeight, Node, NodeId, NodeKind, NodeProps, Paint, CALLOUT_PROPERTIES,
};
use rf_scene::measure::{parent_frame, relative_bounds};

use super::{test_rect, Action, Model, ACCENT, TEXT_WEAK};
use crate::inspect::{AssetKind, InspectCmd};

/// Icons: vector shapes at most this big on both sides (world units).
const ICON_MAX: f64 = 64.0;

/// Panel state kept in egui's memory: display choices and the add / edit forms.
#[derive(Debug, Clone, Default)]
struct State {
    format: ColorFormat,
    rem: bool,
    note: String,
    note_props: Vec<String>,
    link_title: String,
    link_url: String,
    /// The annotation being edited (index) and its text.
    editing: Option<(NodeId, usize, String)>,
    error: Option<String>,
}

fn key() -> egui::Id {
    egui::Id::unique("rf-inspect-panel")
}

fn weak(text: impl Into<String>) -> RichText {
    RichText::new(text.into()).color(TEXT_WEAK)
}

fn n2(v: f64) -> String {
    let r = (v * 100.0).round() / 100.0;
    if r == r.trunc() {
        format!("{r:.0}")
    } else {
        format!("{r}")
    }
}

/// Two-column rows: a weak label and a selectable value.
fn row(ui: &mut Ui, label: &str, value: impl Into<String>) {
    ui.label(weak(label));
    ui.add(egui::Label::new(value.into()).selectable(true));
    ui.end_row();
}

fn heading(ui: &mut Ui, text: &str) {
    ui.add_space(6.0);
    ui.separator();
    ui.label(RichText::new(text).strong());
}

/// The whole Inspect region of the side panel.
pub(super) fn inspect_region(ui: &mut Ui, m: &Model, out: &mut Vec<Action>) {
    let mut st = ui.data(|d| d.get_temp::<State>(key())).unwrap_or_default();
    let ed = m.editor;
    let doc = ed.doc();
    ui.label(weak(
        "Read-only canvas: select and hover to measure. Shift+D goes back to Design.",
    ));
    match ed.selection() {
        [] => ready_list(ui, doc, ed.current_page(), out),
        [one] => {
            if let Some(n) = doc.get(*one) {
                node_sections(ui, doc, n, &mut st, out);
            }
        }
        many => {
            ui.label(weak(format!(
                "{} layers selected: select one to inspect it",
                many.len()
            )));
            let unit = if st.rem {
                CssUnit::Rem(16.0)
            } else {
                CssUnit::Px
            };
            let r = ui.button("Copy CSS of all");
            test_rect(ui, "inspect copy all", r.rect);
            if r.clicked() {
                out.push(Action::Inspect(InspectCmd::CopyCss(unit)));
            }
        }
    }
    let root = match ed.selection() {
        [one] => *one,
        _ => ed.current_page(),
    };
    assets(ui, doc, root, out);
    ui.data_mut(|d| d.insert_temp(key(), st));
}

/// Nothing selected: the page's top-level frames that are marked ready, with "Changed".
fn ready_list(ui: &mut Ui, doc: &Document, page: NodeId, out: &mut Vec<Action>) {
    heading(ui, "Ready for handoff");
    let mut any = false;
    for &id in doc.children(page) {
        let Some(status) = handoff_status(doc, id).filter(|s| *s != HandoffStatus::NotReady) else {
            continue;
        };
        any = true;
        ui.horizontal(|ui| {
            let name = doc.get(id).map_or("", |n| n.name.as_str());
            if ui.link(name).clicked() {
                out.push(Action::Select { id, add: false });
            }
            if status == HandoffStatus::Changed {
                ui.label(RichText::new("Changed").color(egui::Color32::from_rgb(255, 160, 60)));
            }
        });
    }
    if !any {
        ui.label(weak(
            "No frame on this page is marked ready. Select a frame to mark it.",
        ));
    }
}

/// WCAG contrast of a text layer against what is behind it.
fn contrast_section(ui: &mut Ui, doc: &Document, id: NodeId) {
    heading(ui, "Contrast");
    let Some(c) = crate::contrast::of_text(doc, id) else {
        ui.label(weak("Cannot be judged: an image behind, or no single text colour."));
        return;
    };
    let verdict = |ok| if ok { "pass" } else { "fail" };
    // Cut, not rounded: 4.497 must not read as 4.50 and fail.
    let shown = (c.ratio * 100.0).floor() / 100.0;
    let r = ui.label(format!("{shown:.2} : 1   AA {}   AAA {}", verdict(c.aa()), verdict(c.aaa())));
    test_rect(ui, "inspect contrast", r.rect);
    let size = if c.large { "Large text: AA needs 3, AAA 4.5" } else { "Normal text: AA needs 4.5, AAA 7" };
    ui.label(weak(size).small());
}

fn node_sections(ui: &mut Ui, doc: &Document, n: &Node, st: &mut State, out: &mut Vec<Action>) {
    let names = CssNames::new(doc);
    ui.add_space(4.0);
    ui.label(RichText::new(&n.name).strong().size(14.0));
    ui.label(weak(format!("{:?}", n.kind)));
    ready_row(ui, doc, n, out);
    layout_section(ui, doc, n);
    colours_section(ui, doc, n, &names, st);
    if let NodeProps::Text(t) = &n.props {
        contrast_section(ui, doc, n.id);
        heading(ui, "Typography");
        egui::Grid::new("rf-inspect-type")
            .num_columns(2)
            .spacing([8.0, 2.0])
            .show(ui, |ui| {
                if let Some(s) = n.style_refs.text.and_then(|s| doc.data().style(s)) {
                    row(ui, "Style", &s.name);
                }
                row(
                    ui,
                    "Family",
                    if t.family.is_empty() {
                        rf_render::DEFAULT_FAMILY
                    } else {
                        &t.family
                    },
                );
                row(
                    ui,
                    "Weight",
                    format!("{}{}", t.weight, if t.italic { " italic" } else { "" }),
                );
                row(ui, "Size", n2(t.font_size));
                let lh = match t.line_height {
                    LineHeight::Auto => "Auto".to_string(),
                    LineHeight::Percent(p) => format!("{}%", n2(f64::from(p))),
                    LineHeight::Px(v) => n2(f64::from(v)),
                };
                row(ui, "Line height", lh);
                row(ui, "Letter spacing", n2(f64::from(t.letter_spacing)));
                row(ui, "Align", format!("{:?}", t.align));
                if t.case != rf_model::TextCase::Original || t.underline || t.strikethrough {
                    let deco = [
                        (t.underline, "underline"),
                        (t.strikethrough, "strikethrough"),
                    ]
                    .iter()
                    .filter(|d| d.0)
                    .map(|d| d.1)
                    .collect::<Vec<_>>()
                    .join(", ");
                    row(ui, "Case / decoration", format!("{:?} {deco}", t.case));
                }
            });
    }
    effects_section(ui, doc, n);
    css_section(ui, doc, n, st, out);
    annotations_section(ui, n, st, out);
    links_section(ui, n, st, out);
}

/// Top-level frames: the ready mark and whether the frame changed since.
fn ready_row(ui: &mut Ui, doc: &Document, n: &Node, out: &mut Vec<Action>) {
    let Some(status) = handoff_status(doc, n.id) else {
        return;
    };
    ui.horizontal(|ui| {
        let mut ready = status != HandoffStatus::NotReady;
        let r = ui.checkbox(&mut ready, "Ready for handoff").on_hover_text(
            "Marks this frame as ready for developers; edits afterwards show it as changed",
        );
        test_rect(ui, "inspect ready", r.rect);
        if r.changed() {
            out.push(Action::Inspect(InspectCmd::SetReady(n.id, ready)));
        }
    });
    if status == HandoffStatus::Changed {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Changed since marked ready")
                    .color(egui::Color32::from_rgb(255, 160, 60)),
            );
            let r = ui.button("Mark ready again");
            test_rect(ui, "inspect ready again", r.rect);
            if r.clicked() {
                out.push(Action::Inspect(InspectCmd::SetReady(n.id, true)));
            }
        });
    }
}

fn layout_section(ui: &mut Ui, doc: &Document, n: &Node) {
    heading(ui, "Layout");
    let frame = parent_frame(doc, n.id)
        .and_then(|f| doc.get(f))
        .map_or_else(|| "the page".to_string(), |f| format!("“{}”", f.name));
    egui::Grid::new("rf-inspect-layout")
        .num_columns(2)
        .spacing([8.0, 2.0])
        .show(ui, |ui| {
            if let Some(b) = relative_bounds(doc, n.id) {
                row(
                    ui,
                    "Size",
                    format!("{} × {}", n2(b.width()), n2(b.height())),
                );
                row(
                    ui,
                    "Position",
                    format!("{}, {} in {frame}", n2(b.x0), n2(b.y0)),
                );
            }
            let c = rf_scene::world_transform(doc, n.id)
                .unwrap_or_default()
                .as_coeffs();
            let rot = c[1].atan2(c[0]).to_degrees();
            if rot.abs() > 0.005 {
                row(ui, "Rotation", format!("{}°", n2(rot)));
            }
            if let NodeProps::RoundedRect { radii } = n.props {
                if radii.iter().any(|r| *r > 0.0) {
                    row(ui, "Radius", radii.map(n2).join(" "));
                }
            }
            if n.opacity < 1.0 {
                row(
                    ui,
                    "Opacity",
                    format!("{}%", n2(f64::from(n.opacity) * 100.0)),
                );
            }
            if n.blend_mode != rf_model::BlendMode::Normal {
                row(ui, "Blend", n.blend_mode.name());
            }
            if let Some(l) = &n.layout {
                row(
                    ui,
                    "Auto layout",
                    format!("{:?}{}", l.direction, if l.wrap { ", wrap" } else { "" }),
                );
                row(
                    ui,
                    "Gap",
                    if l.main_align == rf_model::MainAlign::SpaceBetween && l.direction != rf_model::LayoutDirection::Grid {
                        "auto (space between)".into()
                    } else {
                        n2(l.gap)
                    },
                );
                if l.wraps() || l.direction == rf_model::LayoutDirection::Grid {
                    row(ui, if l.direction == rf_model::LayoutDirection::Vertical { "Column gap" } else { "Row gap" }, n2(l.cross_gap));
                }
                let [pl, pt, pr, pb] = l.padding;
                row(
                    ui,
                    "Padding",
                    format!(
                        "{} {} {} {} (top right bottom left)",
                        n2(pt),
                        n2(pr),
                        n2(pb),
                        n2(pl)
                    ),
                );
                row(
                    ui,
                    "Align",
                    format!("{:?} / {:?}", l.main_align, l.cross_align),
                );
            }
            if n.parent
                .and_then(|p| doc.get(p))
                .is_some_and(|p| p.layout.is_some())
            {
                let it = n.item;
                let sizing = if it.absolute {
                    "absolute (ignores auto layout)".to_string()
                } else {
                    format!("{:?} × {:?}", it.size_h, it.size_v)
                };
                row(ui, "In auto layout", sizing);
            }
        });
}

/// Fills and strokes: each colour in the chosen format, with its variable or style.
fn colours_section(ui: &mut Ui, doc: &Document, n: &Node, names: &CssNames, st: &mut State) {
    if n.fills.is_empty() && n.strokes.is_empty() {
        return;
    }
    ui.add_space(6.0);
    ui.separator();
    ui.horizontal(|ui| {
        ui.label(RichText::new("Colours").strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let r = egui::ComboBox::from_id_salt("rf-inspect-format")
                .width(56.0)
                .selected_text(st.format.name())
                .show_ui(ui, |ui| {
                    for f in ColorFormat::ALL {
                        ui.selectable_value(&mut st.format, f, f.name());
                    }
                });
            test_rect(ui, "inspect colour format", r.response.rect);
        });
    });
    let fill_style = n
        .style_refs
        .fill
        .and_then(|s| doc.data().style(s))
        .map(|s| s.name.clone());
    let stroke_style = n
        .style_refs
        .stroke
        .and_then(|s| doc.data().style(s))
        .map(|s| s.name.clone());
    let var = |f: BindField| {
        n.bindings
            .get(&f)
            .and_then(|v| names.variable(*v))
            .map(|v| format!("var(--{v})"))
    };
    for (i, p) in n
        .fills
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, p)| p.visible())
    {
        paint_row(
            ui,
            doc,
            "Fill",
            p,
            st.format,
            var(BindField::Fill(i)).or_else(|| fill_style.clone()),
        );
    }
    for (i, s) in n
        .strokes
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, s)| s.paint.visible())
    {
        let label = format!(
            "Stroke {} {:?}",
            n2(s.width),
            rf_model::effective_align(n, s)
        );
        paint_row(
            ui,
            doc,
            &label,
            &s.paint,
            st.format,
            var(BindField::Stroke(i)).or_else(|| stroke_style.clone()),
        );
    }
}

fn paint_row(
    ui: &mut Ui,
    doc: &Document,
    label: &str,
    p: &Paint,
    f: ColorFormat,
    name: Option<String>,
) {
    let o = p.opacity();
    let colour = |c: rf_model::Color| format_color(rf_model::Color { a: c.a * o, ..c }, f);
    ui.horizontal_wrapped(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
        ui.painter()
            .rect_filled(rect, 2.0, super::to_c32(p.first_color()));
        ui.label(weak(label));
        let text = match p.base() {
            Paint::Solid(c) => colour(*c),
            Paint::Image(ip) => {
                let size = doc
                    .image(&ip.image)
                    .map_or_else(String::new, |b| format!(" {}×{}", b.width, b.height));
                format!("Image ({}){size}", ip.mode.name())
            }
            other => {
                let stops: Vec<String> = other
                    .gradient()
                    .map(|g| {
                        g.stops
                            .iter()
                            .map(|s| {
                                format!("{} {}%", colour(s.color), n2(f64::from(s.offset) * 100.0))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                format!("{} {}", other.kind().name(), stops.join(", "))
            }
        };
        ui.add(egui::Label::new(RichText::new(text).monospace()).selectable(true));
        if let Some(name) = name {
            ui.label(RichText::new(name).color(ACCENT));
        }
    });
}

fn effects_section(ui: &mut Ui, doc: &Document, n: &Node) {
    let visible: Vec<&Effect> = n.effects.iter().filter(|e| e.visible()).collect();
    if visible.is_empty() {
        return;
    }
    heading(ui, "Effects");
    if let Some(s) = n.style_refs.effect.and_then(|s| doc.data().style(s)) {
        ui.label(RichText::new(&s.name).color(ACCENT));
    }
    for e in visible {
        let text = match *e {
            Effect::DropShadow {
                color,
                offset,
                blur,
                spread,
                ..
            }
            | Effect::InnerShadow {
                color,
                offset,
                blur,
                spread,
                ..
            } => format!(
                "{}: x {} y {} blur {} spread {} {}",
                e.kind().name(),
                n2(offset.x),
                n2(offset.y),
                n2(blur),
                n2(spread),
                rf_io::css_color(color)
            ),
            Effect::LayerBlur { radius, .. } | Effect::BackgroundBlur { radius, .. } => {
                format!("{}: {}", e.kind().name(), n2(radius))
            }
        };
        ui.add(egui::Label::new(text).selectable(true));
    }
}

fn css_section(ui: &mut Ui, doc: &Document, n: &Node, st: &mut State, out: &mut Vec<Action>) {
    ui.add_space(6.0);
    ui.separator();
    let unit = if st.rem {
        CssUnit::Rem(16.0)
    } else {
        CssUnit::Px
    };
    ui.horizontal(|ui| {
        ui.label(RichText::new("CSS").strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let r = ui.button("Copy");
            test_rect(ui, "inspect copy css", r.rect);
            if r.clicked() {
                out.push(Action::Inspect(InspectCmd::CopyCss(unit)));
            }
            let r = ui
                .selectable_label(st.rem, "rem")
                .on_hover_text("Lengths in rem (16 px root)");
            if r.clicked() {
                st.rem = true;
            }
            if ui.selectable_label(!st.rem, "px").clicked() {
                st.rem = false;
            }
        });
    });
    let text = crate::inspect::css_text(doc, &[n.id], unit);
    egui::Frame::new()
        .fill(*super::theme::PANEL_DARK)
        .inner_margin(4.0)
        .corner_radius(3.0)
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(RichText::new(text).monospace().size(11.0))
                    .selectable(true)
                    .wrap(),
            );
        });
    let r = ui.button("Export code…").on_hover_text(
        "This layer as HTML + CSS: index.html, styles.css and its assets, into a folder",
    );
    test_rect(ui, "inspect export code", r.rect);
    if r.clicked() {
        out.push(Action::Inspect(InspectCmd::ExportCode(unit)));
    }
    let r = ui.button("Export React + Tailwind…").on_hover_text(
        "This layer as a React component with Tailwind classes: <Name>.jsx and its assets, into a folder",
    );
    test_rect(ui, "inspect export react", r.rect);
    if r.clicked() {
        out.push(Action::Inspect(InspectCmd::ExportReact(unit)));
    }
}

/// Annotations: listed, edited in place, removed, added with optional property callouts.
fn annotations_section(ui: &mut Ui, n: &Node, st: &mut State, out: &mut Vec<Action>) {
    heading(ui, "Annotations");
    let set = |h: Handoff| Action::Inspect(InspectCmd::SetHandoff(n.id, h));
    for (i, a) in n.handoff.annotations.iter().enumerate() {
        let editing = st
            .editing
            .as_ref()
            .filter(|(id, j, _)| *id == n.id && *j == i)
            .map(|e| e.2.clone());
        ui.group(|ui| match editing {
            Some(mut text) => {
                let r = ui.add(
                    egui::TextEdit::multiline(&mut text)
                        .desired_rows(2)
                        .desired_width(f32::INFINITY),
                );
                test_rect(ui, &format!("inspect note edit {i}"), r.rect);
                ui.horizontal(|ui| {
                    if ui.button("Save").clicked() {
                        let mut h = n.handoff.clone();
                        h.annotations[i].text = text.trim().to_string();
                        if h.is_valid() {
                            out.push(set(h));
                            st.editing = None;
                        } else {
                            st.error = Some(format!(
                                "A note needs 1 to {} characters",
                                rf_model::MAX_NOTE_CHARS
                            ));
                        }
                    } else if ui.button("Cancel").clicked() {
                        st.editing = None;
                    }
                });
                if let Some(e) = st.editing.as_mut() {
                    e.2 = text;
                }
            }
            None => {
                ui.add(egui::Label::new(&a.text).selectable(true).wrap());
                if !a.properties.is_empty() {
                    ui.label(
                        RichText::new(a.properties.join(" · "))
                            .color(ACCENT)
                            .small(),
                    );
                }
                ui.horizontal(|ui| {
                    let r = ui.small_button("Edit");
                    test_rect(ui, &format!("inspect note edit button {i}"), r.rect);
                    if r.clicked() {
                        st.editing = Some((n.id, i, a.text.clone()));
                    }
                    let r = ui.small_button("Remove");
                    test_rect(ui, &format!("inspect note remove {i}"), r.rect);
                    if r.clicked() {
                        let mut h = n.handoff.clone();
                        h.annotations.remove(i);
                        out.push(set(h));
                    }
                });
            }
        });
    }
    if n.handoff.annotations.len() >= rf_model::MAX_ANNOTATIONS {
        return;
    }
    let r = ui.add(
        egui::TextEdit::multiline(&mut st.note)
            .hint_text("Add a note for developers")
            .desired_rows(2)
            .desired_width(f32::INFINITY),
    );
    test_rect(ui, "inspect note", r.rect);
    ui.horizontal_wrapped(|ui| {
        ui.label(weak("Call out:"));
        for p in CALLOUT_PROPERTIES {
            let mut on = st.note_props.iter().any(|q| q == p);
            if ui.checkbox(&mut on, p).changed() {
                if on {
                    st.note_props.push(p.to_string());
                } else {
                    st.note_props.retain(|q| q != p);
                }
            }
        }
    });
    let r = ui.add_enabled(!st.note.trim().is_empty(), egui::Button::new("Add note"));
    test_rect(ui, "inspect note add", r.rect);
    if r.clicked() {
        let mut h = n.handoff.clone();
        // Callouts in the table's order.
        let props = CALLOUT_PROPERTIES
            .iter()
            .filter(|p| st.note_props.iter().any(|q| q == *p))
            .map(|p| p.to_string())
            .collect();
        h.annotations.push(Annotation {
            text: st.note.trim().to_string(),
            properties: props,
        });
        if h.is_valid() {
            out.push(set(h));
            st.note.clear();
            st.note_props.clear();
            st.error = None;
        } else {
            st.error = Some(format!(
                "A note holds at most {} characters",
                rf_model::MAX_NOTE_CHARS
            ));
        }
    }
    if let Some(e) = &st.error {
        ui.label(RichText::new(e).color(egui::Color32::from_rgb(255, 120, 100)));
    }
}

/// Dev links: listed (click the title to open it in the browser), removed, added.
fn links_section(ui: &mut Ui, n: &Node, st: &mut State, out: &mut Vec<Action>) {
    heading(ui, "Dev links");
    for (i, l) in n.handoff.links.iter().enumerate() {
        ui.horizontal_wrapped(|ui| {
            let r = ui
                .link(RichText::new(l.label()).strong())
                .on_hover_text(format!("Open {}", l.url));
            test_rect(ui, &format!("inspect link open {i}"), r.rect);
            if r.clicked() {
                crate::files::open_url(&l.url);
            }
            if !l.title.is_empty() {
                ui.add(egui::Label::new(weak(&l.url)).selectable(true));
            }
            let r = ui.small_button("Remove");
            test_rect(ui, &format!("inspect link remove {i}"), r.rect);
            if r.clicked() {
                let mut h = n.handoff.clone();
                h.links.remove(i);
                out.push(Action::Inspect(InspectCmd::SetHandoff(n.id, h)));
            }
        });
    }
    if n.handoff.links.len() >= rf_model::MAX_DEV_LINKS {
        return;
    }
    ui.horizontal(|ui| {
        let r = ui.add(
            egui::TextEdit::singleline(&mut st.link_title)
                .hint_text("Title")
                .desired_width(70.0),
        );
        test_rect(ui, "inspect link title", r.rect);
        let r = ui.add(
            egui::TextEdit::singleline(&mut st.link_url)
                .hint_text("https://…")
                .desired_width(f32::INFINITY),
        );
        test_rect(ui, "inspect link url", r.rect);
    });
    let url = st.link_url.trim().to_string();
    let ok = rf_model::valid_url(&url);
    let r = ui
        .add_enabled(ok, egui::Button::new("Add link"))
        .on_disabled_hover_text("An http or https address");
    test_rect(ui, "inspect link add", r.rect);
    if r.clicked() {
        let mut h = n.handoff.clone();
        h.links.push(DevLink {
            title: st.link_title.trim().to_string(),
            url,
        });
        if h.is_valid() {
            out.push(Action::Inspect(InspectCmd::SetHandoff(n.id, h)));
            st.link_title.clear();
            st.link_url.clear();
        }
    }
}

/// One downloadable asset.
struct Asset {
    id: NodeId,
    label: String,
    kind: AssetKind,
}

/// Layers with export settings, icons (small vector shapes, as SVG) and image fills (their
/// files) in `root`'s visible subtree, each once.
fn collect_assets(doc: &Document, root: NodeId) -> Vec<Asset> {
    let mut out: Vec<Asset> = Vec::new();
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        let Some(n) = doc.get(id).filter(|n| n.visible) else {
            continue;
        };
        stack.extend(n.children.iter().rev());
        if n.kind == NodeKind::Page {
            continue;
        }
        if !n.export_settings.is_empty() {
            let formats: Vec<&str> = n.export_settings.iter().map(|s| s.format.ext()).collect();
            out.push(Asset {
                id,
                label: format!("{} ({})", n.name, formats.join(", ")),
                kind: AssetKind::Settings,
            });
        }
        let vector = matches!(
            n.props,
            NodeProps::Vector { .. } | NodeProps::Star { .. } | NodeProps::RegularPolygon { .. }
        );
        if vector && n.size.width <= ICON_MAX && n.size.height <= ICON_MAX {
            out.push(Asset {
                id,
                label: format!("{} (SVG icon)", n.name),
                kind: AssetKind::Svg,
            });
        }
        for ip in n
            .fills
            .iter()
            .filter(|p| p.visible())
            .filter_map(Paint::image)
        {
            if out
                .iter()
                .any(|a| a.kind == AssetKind::Image(ip.image.clone()))
            {
                continue;
            }
            out.push(Asset {
                id,
                label: format!("{} ({})", n.name, rf_io::image_file_name(doc, &ip.image)),
                kind: AssetKind::Image(ip.image.clone()),
            });
        }
    }
    out
}

fn assets(ui: &mut Ui, doc: &Document, root: NodeId, out: &mut Vec<Action>) {
    heading(ui, "Assets");
    let list = collect_assets(doc, root);
    if list.is_empty() {
        ui.label(weak("No layers with export settings, icons or images here"));
    }
    for (i, a) in list.into_iter().enumerate() {
        ui.horizontal(|ui| {
            let r = ui.small_button("Save…").on_hover_text("Save into a folder");
            test_rect(ui, &format!("inspect asset {i}"), r.rect);
            if r.clicked() {
                out.push(Action::Inspect(InspectCmd::ExportAsset(a.id, a.kind)));
            }
            ui.label(&a.label);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::Size;
    use rf_model::NewNode;

    #[test]
    fn assets_list_settings_icons_and_images_once() {
        let mut doc = Document::new(1);
        let page = doc.first_page();
        let f = doc
            .insert(
                page,
                0,
                NewNode::new(NodeKind::Frame, "Screen", Size::new(300.0, 300.0)),
            )
            .unwrap();
        doc.get_mut(f).unwrap().export_settings = vec![rf_model::ExportSetting::new(
            rf_model::ExportFormat::Png,
            2.0,
        )];
        doc.insert(
            f,
            0,
            NewNode::new(NodeKind::Star, "Star", Size::new(24.0, 24.0)),
        )
        .unwrap();
        doc.insert(
            f,
            1,
            NewNode::new(NodeKind::Star, "Big star", Size::new(200.0, 200.0)),
        )
        .unwrap();
        let png = rf_io::encode_png(1, 1, &[0, 0, 0, 255]).unwrap();
        let img = doc
            .add_image(rf_io::image_blob_from_bytes(&png).unwrap())
            .unwrap();
        for i in 0..2 {
            let r = doc
                .insert(
                    f,
                    2 + i,
                    NewNode::new(NodeKind::RoundedRectangle, "Photo", Size::new(50.0, 50.0)),
                )
                .unwrap();
            doc.get_mut(r).unwrap().fills = vec![Paint::Image(rf_model::ImagePaint::new(
                img.clone(),
                rf_model::ImageScaleMode::Fill,
            ))];
        }
        let kinds: Vec<AssetKind> = collect_assets(&doc, page)
            .into_iter()
            .map(|a| a.kind)
            .collect();
        assert_eq!(
            kinds,
            vec![AssetKind::Settings, AssetKind::Svg, AssetKind::Image(img)],
            "small icons only; each image once"
        );
    }

    /// One UI frame of the whole window with `events`; its actions (gesture ends dropped).
    fn frame(ctx: &egui::Context, m: &Model, events: Vec<egui::Event>) -> Vec<Action> {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 900.0),
            )),
            events,
            ..Default::default()
        };
        let mut out = Vec::new();
        let mut full = ctx.run_ui(raw, |ui| out = super::super::panels(ui, m).actions);
        full.textures_delta.clear();
        out.retain(|a| *a != Action::EndGesture);
        out
    }

    fn click(ctx: &egui::Context, m: &Model, key: &str) -> Vec<Action> {
        let at = ctx
            .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique(("rf-test-rect", key))))
            .unwrap_or_else(|| panic!("no {key}"))
            .center();
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let mut a = frame(ctx, m, vec![egui::Event::PointerMoved(at), press(true)]);
        a.extend(frame(ctx, m, vec![press(false)]));
        a
    }

    #[test]
    fn the_panel_toggles_copies_and_marks_ready() {
        let mut doc = Document::new(1);
        let page = doc.first_page();
        let f = doc
            .insert(
                page,
                0,
                NewNode::new(NodeKind::Frame, "Screen", Size::new(300.0, 300.0)),
            )
            .unwrap();
        let mut ed = rf_editor::Editor::new(doc);
        ed.select_ids(&[f], false);
        fn model(ed: &rf_editor::Editor, inspect: bool) -> Model<'_> {
            Model {
                editor: ed,
                tool: crate::input::Tool::Select,
                zoom: 1.0,
                file_name: "Untitled".into(),
                dirty: false,
                focus_text: false,
                status: None,
                entered: None,
                marks: Default::default(),
                assistant: None,
                inspect,
                prototype: false,
                chat: None,
            }
        }
        let ctx = egui::Context::default();
        frame(&ctx, &model(&ed, false), vec![]);
        assert_eq!(
            click(&ctx, &model(&ed, false), "inspect toggle"),
            vec![Action::Inspect(InspectCmd::Toggle)]
        );
        let m = model(&ed, true);
        frame(&ctx, &m, vec![]);
        frame(&ctx, &m, vec![]);
        assert_eq!(
            click(&ctx, &m, "inspect copy css"),
            vec![Action::Inspect(InspectCmd::CopyCss(CssUnit::Px))]
        );
        assert_eq!(
            click(&ctx, &m, "inspect ready"),
            vec![Action::Inspect(InspectCmd::SetReady(f, true))]
        );
        assert_eq!(
            click(&ctx, &m, "inspect export code"),
            vec![Action::Inspect(InspectCmd::ExportCode(CssUnit::Px))]
        );
        assert_eq!(
            click(&ctx, &m, "inspect export react"),
            vec![Action::Inspect(InspectCmd::ExportReact(CssUnit::Px))]
        );
    }
}
