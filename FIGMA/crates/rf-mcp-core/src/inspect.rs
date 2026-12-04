//! Developer handoff tools (wave 5): `inspect` (measurements, CSS, colours and typography of
//! a node, optionally its distances to another), `export_code` (a frame as HTML + CSS), and
//! the `handoff` field of `get_nodes` and `update` (annotations, dev links, ready for handoff).

use std::path::Path;

use rf_io::{format_color, ColorFormat, CssNames, CssUnit};
use rf_model::{
    handoff_status, Annotation, BindField, DevLink, Effect, Handoff, HandoffStatus, LineHeight,
    Node, NodeId, NodeProps, Paint, TextCase, CALLOUT_PROPERTIES,
};
use rf_scene::measure::{distances, layout_spacing, parent_frame, relative_bounds};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::dispatch::{edit, schema, Mode, ToolOutput, ToolSpec, READ};
use crate::{check_range, format_id, round3, Ctx, ToolError, ToolResult};

const INSPECT: &str = "Developer view of one node (id): size and position relative to the frame around it (groups are not frames; \
    top-level layers: world), rotation, auto layout (padding left/top/right/bottom, gap), colours of fills and strokes (color_format \
    hex | rgb | hsl) with the variable or style each comes from, typography, effects, its CSS (unit px | rem, root_font_size default \
    16; bound variables and styles as var(--name, value) with a :root block) and what the CSS leaves out (css_notes), and its \
    handoff data. other: another node's id to measure the distances between the two boxes (gaps on each side of id, or insets when \
    one contains the other).";
const EXPORT_CODE: &str = "Export a frame (id) as a small web page: index.html (a nested <div> tree, text as text, images as <img>, \
    vector shapes as SVG images, auto layout as flexbox, other children absolutely positioned) and styles.css (unit px | rem). \
    Returns the HTML, the CSS, the asset file names and notes on what was not exported as designed (masks, mixed text styles, ...). \
    folder: optional, an existing folder relative to the document's folder (\".\" for the folder itself) to write index.html, \
    styles.css and assets/ into. format: html (default) | react (a <Name>.jsx function component with Tailwind classes; \
    html holds the JSX, css only the :root variables, empty when none).";

/// What `export_code` writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CodeFormatIo {
    #[default]
    Html,
    React,
}

/// Lengths in CSS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CssUnitIo {
    #[default]
    Px,
    Rem,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ColorFormatIo {
    #[default]
    Hex,
    Rgb,
    Hsl,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InspectParams {
    pub id: String,
    /// Another node: the distances between the two boxes.
    pub other: Option<String>,
    pub unit: Option<CssUnitIo>,
    /// For rem (default 16, 1..=100).
    pub root_font_size: Option<f64>,
    pub color_format: Option<ColorFormatIo>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportCodeParams {
    pub id: String,
    pub unit: Option<CssUnitIo>,
    pub root_font_size: Option<f64>,
    pub format: Option<CodeFormatIo>,
    /// Existing folder relative to the document's folder to write the files into.
    pub folder: Option<String>,
}

/// An annotation: a note (1..=2000 chars) and the properties it calls out (any of width,
/// height, position, fill, stroke, radius, opacity, effects, typography, layout, gap, padding).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AnnotationIo {
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub properties: Vec<String>,
}

/// A link for developers: an http(s) URL and an optional title.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DevLinkIo {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    pub url: String,
}

/// Where a top-level frame stands in the handoff.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReadyIo {
    NotReady,
    Ready,
    /// Marked ready, and changed since.
    Changed,
}

/// `get_nodes`' `handoff` field (absent when the node has none and cannot be marked ready).
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct HandoffOut {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub annotations: Vec<AnnotationIo>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<DevLinkIo>,
    /// Top-level frames only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ready: Option<ReadyIo>,
}

/// `update`'s `handoff` field: each list given replaces the node's (at most 50 annotations
/// and 20 links); ready (top-level frames only) marks the frame ready as it is now, or clears it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HandoffIn {
    pub annotations: Option<Vec<AnnotationIo>>,
    pub links: Option<Vec<DevLinkIo>>,
    pub ready: Option<bool>,
}

pub(crate) fn handoff_out(doc: &rf_model::Document, n: &Node) -> Option<HandoffOut> {
    let ready = handoff_status(doc, n.id).map(|s| match s {
        HandoffStatus::NotReady => ReadyIo::NotReady,
        HandoffStatus::Ready => ReadyIo::Ready,
        HandoffStatus::Changed => ReadyIo::Changed,
    });
    let h = &n.handoff;
    if h.annotations.is_empty() && h.links.is_empty() && ready.is_none() {
        return None;
    }
    Some(HandoffOut {
        annotations: h
            .annotations
            .iter()
            .map(|a| AnnotationIo {
                text: a.text.clone(),
                properties: a.properties.clone(),
            })
            .collect(),
        links: h
            .links
            .iter()
            .map(|l| DevLinkIo {
                title: l.title.clone(),
                url: l.url.clone(),
            })
            .collect(),
        ready,
    })
}

/// Applies `h` to node `id` inside an open edit (an error rolls the call back).
pub(crate) fn apply_handoff(
    ed: &mut rf_editor::Editor,
    id: NodeId,
    h: &HandoffIn,
) -> ToolResult<()> {
    let Some(n) = ed.doc().get(id) else {
        return Err(ToolError::new("the node is gone", "check the id"));
    };
    let mut new = n.handoff.clone();
    if let Some(a) = &h.annotations {
        new.annotations = a
            .iter()
            .map(|a| Annotation {
                text: a.text.trim().to_string(),
                properties: a.properties.clone(),
            })
            .collect();
    }
    if let Some(l) = &h.links {
        new.links = l
            .iter()
            .map(|l| DevLink {
                title: l.title.trim().to_string(),
                url: l.url.trim().to_string(),
            })
            .collect();
    }
    check_handoff(&new)?;
    if new != n.handoff {
        ed.set_handoff(id, new);
    }
    if let Some(ready) = h.ready {
        if !rf_model::can_mark_ready(ed.doc(), id) {
            return Err(ToolError::new(
                "ready applies to frames directly on a page only",
                "remove ready, or pass a top-level frame",
            ));
        }
        let marked = ed.doc().get(id).is_some_and(|n| n.handoff.ready.is_some());
        if ready || marked {
            ed.set_ready(id, ready);
        }
    }
    Ok(())
}

/// Explains what makes `h` invalid.
fn check_handoff(h: &Handoff) -> ToolResult<()> {
    if h.annotations.len() > rf_model::MAX_ANNOTATIONS || h.links.len() > rf_model::MAX_DEV_LINKS {
        return Err(ToolError::new(
            "too many annotations or links",
            "at most 50 annotations and 20 links per node",
        ));
    }
    if let Some(a) = h.annotations.iter().find(|a| !a.is_valid()) {
        let hint = format!(
            "a note has 1..=2000 characters; properties are any of {} (each once)",
            CALLOUT_PROPERTIES.join(", ")
        );
        return Err(ToolError::new(
            format!("invalid annotation {:?}", crate::truncate(&a.text, 40)),
            hint,
        ));
    }
    if let Some(l) = h.links.iter().find(|l| !l.is_valid()) {
        return Err(ToolError::new(
            format!("invalid dev link {:?}", crate::truncate(&l.url, 60)),
            "use an http or https URL without spaces; titles up to 200 characters",
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct PositionOut {
    pub x: f64,
    pub y: f64,
    /// The frame the position is measured from (absent: world, at the top level).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct SpacingOut {
    /// left, top, right, bottom.
    pub padding: [f64; 4],
    pub gap: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cross_gap: Option<f64>,
    /// The gaps between neighbouring children as placed.
    pub measured_gaps: Vec<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct ColourOut {
    /// fill or stroke.
    pub role: &'static str,
    /// The colour (a gradient's stops, an image's file).
    pub value: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variable: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct TypographyOut {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    pub family: String,
    pub weight: u16,
    pub italic: bool,
    pub size: f64,
    pub line_height: String,
    pub letter_spacing: f64,
    pub align: String,
    pub case: String,
    pub underline: bool,
    pub strikethrough: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct DistancesOut {
    pub other: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub right: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bottom: Option<f64>,
    /// One box contains the other: the values are insets.
    pub inside: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct InspectOut {
    pub id: String,
    pub name: String,
    pub w: f64,
    pub h: f64,
    pub position: PositionOut,
    pub rotation: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_layout: Option<SpacingOut>,
    pub colours: Vec<ColourOut>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub typography: Option<TypographyOut>,
    pub effects: Vec<String>,
    pub css: String,
    pub css_notes: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub distances: Option<DistancesOut>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub handoff: Option<HandoffOut>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct CodeOut {
    pub html: String,
    pub css: String,
    /// Asset files (under assets/) the page refers to.
    pub assets: Vec<String>,
    pub notes: Vec<String>,
    /// The files written, when a folder was given.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub written: Vec<String>,
}

fn unit_of(u: Option<CssUnitIo>, root: Option<f64>) -> ToolResult<CssUnit> {
    let root = check_range("root_font_size", root.unwrap_or(16.0), 1.0, 100.0)?;
    Ok(match u.unwrap_or_default() {
        CssUnitIo::Px => CssUnit::Px,
        CssUnitIo::Rem => CssUnit::Rem(root),
    })
}

impl Ctx<'_> {
    pub fn inspect(&self, p: &InspectParams) -> ToolResult<InspectOut> {
        let id = self.node(&p.id, false)?;
        let unit = unit_of(p.unit, p.root_font_size)?;
        let format = match p.color_format.unwrap_or_default() {
            ColorFormatIo::Hex => ColorFormat::Hex,
            ColorFormatIo::Rgb => ColorFormat::Rgb,
            ColorFormatIo::Hsl => ColorFormat::Hsl,
        };
        let doc = self.doc();
        let n = doc.get(id).expect("checked");
        let b = relative_bounds(doc, id).unwrap_or_default();
        let c = rf_scene::world_transform(doc, id)
            .unwrap_or_default()
            .as_coeffs();
        let names = CssNames::new(doc);
        let css = rf_io::node_css(doc, id, unit);
        let distances = match &p.other {
            Some(o) => {
                let other = self.node(o, false)?;
                let (a, bb) = (
                    rf_scene::node_bounds(doc, id).unwrap_or_default(),
                    rf_scene::node_bounds(doc, other).unwrap_or_default(),
                );
                let d = distances(a, bb);
                let r = |v: Option<f64>| v.map(round3);
                Some(DistancesOut {
                    other: format_id(other),
                    left: r(d.left),
                    top: r(d.top),
                    right: r(d.right),
                    bottom: r(d.bottom),
                    inside: d.inside,
                })
            }
            None => None,
        };
        Ok(InspectOut {
            id: format_id(id),
            name: n.name.clone(),
            w: round3(b.width()),
            h: round3(b.height()),
            position: PositionOut {
                x: round3(b.x0),
                y: round3(b.y0),
                frame: parent_frame(doc, id).map(format_id),
            },
            rotation: round3(c[1].atan2(c[0]).to_degrees()),
            auto_layout: layout_spacing(doc, id).map(|s| SpacingOut {
                padding: s.padding.map(round3),
                gap: round3(s.gap),
                cross_gap: s.cross_gap.map(round3),
                measured_gaps: s.gaps.iter().map(|g| round3(g.1)).collect(),
            }),
            colours: colours(doc, n, &names, format),
            typography: typography(doc, n),
            effects: n
                .effects
                .iter()
                .filter(|e| e.visible())
                .map(effect_text)
                .collect(),
            css: css.text(".layer"),
            css_notes: css.notes,
            distances,
            handoff: handoff_out(doc, n),
        })
    }

    pub fn export_code(&self, p: &ExportCodeParams) -> ToolResult<CodeOut> {
        let id = self.node(&p.id, false)?;
        let unit = unit_of(p.unit, p.root_font_size)?;
        let export = match p.format.unwrap_or_default() {
            CodeFormatIo::Html => rf_io::export_code,
            CodeFormatIo::React => rf_io::export_react,
        };
        let e = export(self.doc(), id, unit)
            .map_err(|e| ToolError::new(e.to_string(), "pass a visible frame or layer"))?;
        let mut written = Vec::new();
        if let Some(folder) = &p.folder {
            let dir = self.dir()?;
            let index = crate::render::resolve_output_path(
                &dir,
                &format!("{}/index.html", folder.trim_end_matches('/')),
                "html",
            )?;
            let target = index.parent().unwrap_or(&dir).to_path_buf();
            for rel in [e.main_file.as_str(), "styles.css", "assets"]
                .into_iter()
                .map(str::to_string)
                .chain(e.assets.iter().map(|a| a.0.clone()))
            {
                no_link(&target.join(&rel), &rel)?;
            }
            let files = rf_io::write_code_export(&e, &target).map_err(|e| {
                ToolError::new(
                    format!("could not write the files: {e}"),
                    "check the folder is writable",
                )
            })?;
            written = files.into_iter().map(|f| f.display().to_string()).collect();
        }
        Ok(CodeOut {
            html: e.html,
            css: e.css,
            assets: e.assets.into_iter().map(|a| a.0).collect(),
            notes: e.notes,
            written,
        })
    }
}

/// Refuses to write through an existing link (it could lead outside the document's folder).
fn no_link(path: &Path, rel: &str) -> ToolResult<()> {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => Err(ToolError::new(
            format!("{rel} exists and is a link"),
            "choose another folder",
        )),
        _ => Ok(()),
    }
}

fn colours(doc: &rf_model::Document, n: &Node, names: &CssNames, f: ColorFormat) -> Vec<ColourOut> {
    let style =
        |s: Option<rf_model::StyleId>| s.and_then(|s| doc.data().style(s)).map(|s| s.name.clone());
    let var = |field: BindField| {
        n.bindings
            .get(&field)
            .and_then(|v| names.variable(*v))
            .map(|v| format!("--{v}"))
    };
    let value = |p: &Paint| {
        let o = p.opacity();
        let col = |c: rf_model::Color| format_color(rf_model::Color { a: c.a * o, ..c }, f);
        match p.base() {
            Paint::Solid(c) => col(*c),
            Paint::Image(ip) => format!("image {}", rf_io::image_file_name(doc, &ip.image)),
            other => {
                let stops = other.gradient().map(|g| {
                    g.stops
                        .iter()
                        .map(|s| {
                            format!("{} {}%", col(s.color), round3(f64::from(s.offset) * 100.0))
                        })
                        .collect::<Vec<_>>()
                });
                format!(
                    "{} {}",
                    other.kind().name().to_lowercase(),
                    stops.unwrap_or_default().join(", ")
                )
            }
        }
    };
    let mut out = Vec::new();
    for (i, p) in n
        .fills
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, p)| p.visible())
    {
        out.push(ColourOut {
            role: "fill",
            value: value(p),
            variable: var(BindField::Fill(i)),
            style: style(n.style_refs.fill),
        });
    }
    for (i, s) in n
        .strokes
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, s)| s.paint.visible())
    {
        out.push(ColourOut {
            role: "stroke",
            value: value(&s.paint),
            variable: var(BindField::Stroke(i)),
            style: style(n.style_refs.stroke),
        });
    }
    out
}

fn typography(doc: &rf_model::Document, n: &Node) -> Option<TypographyOut> {
    let NodeProps::Text(t) = &n.props else {
        return None;
    };
    Some(TypographyOut {
        style: n
            .style_refs
            .text
            .and_then(|s| doc.data().style(s))
            .map(|s| s.name.clone()),
        family: if t.family.is_empty() {
            rf_render::DEFAULT_FAMILY.into()
        } else {
            t.family.clone()
        },
        weight: t.weight,
        italic: t.italic,
        size: round3(t.font_size),
        line_height: match t.line_height {
            LineHeight::Auto => "auto".into(),
            LineHeight::Percent(p) => format!("{}%", round3(f64::from(p))),
            LineHeight::Px(v) => format!("{}px", round3(f64::from(v))),
        },
        letter_spacing: round3(f64::from(t.letter_spacing)),
        align: format!("{:?}", t.align).to_lowercase(),
        case: match t.case {
            TextCase::Original => "original",
            TextCase::Upper => "upper",
            TextCase::Lower => "lower",
            TextCase::Title => "title",
        }
        .into(),
        underline: t.underline,
        strikethrough: t.strikethrough,
    })
}

fn effect_text(e: &Effect) -> String {
    match *e {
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
            e.kind().name().to_lowercase(),
            round3(offset.x),
            round3(offset.y),
            round3(blur),
            round3(spread),
            rf_io::css_color(color)
        ),
        Effect::LayerBlur { radius, .. } | Effect::BackgroundBlur { radius, .. } => {
            format!("{}: {}", e.kind().name().to_lowercase(), round3(radius))
        }
    }
}

/// This module's tools.
pub(crate) fn tools(_mode: Mode) -> Vec<ToolSpec> {
    let t = |name, description, input_schema, annotations| ToolSpec {
        name,
        description,
        input_schema,
        annotations,
    };
    vec![
        t("inspect", INSPECT, schema::<InspectParams>(), READ),
        // Writes files only when a folder is given.
        t(
            "export_code",
            EXPORT_CODE,
            schema::<ExportCodeParams>(),
            edit(false, true),
        ),
    ]
}

/// Runs tool `name` when it is one of `tools`; otherwise hands `args` back.
pub(crate) fn call(ctx: &mut Ctx<'_>, name: &str, args: Value) -> Result<ToolOutput, Value> {
    fn run<P: serde::de::DeserializeOwned, R: Serialize>(
        name: &str,
        args: Value,
        f: impl FnOnce(P) -> ToolResult<R>,
    ) -> ToolOutput {
        match crate::dispatch::parse::<P>(name, args) {
            Ok(p) => ToolOutput::json(f(p)),
            Err(e) => ToolOutput::error(&e),
        }
    }
    Ok(match name {
        "inspect" => run(name, args, |p: InspectParams| ctx.inspect(&p)),
        "export_code" => run(name, args, |p: ExportCodeParams| ctx.export_code(&p)),
        _ => return Err(args),
    })
}
