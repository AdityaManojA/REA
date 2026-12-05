//! Style tools (wave 4, part 2): list_styles, create_style, update_style, delete_style, and the
//! `style` field of `update` (with `styles` in `get_nodes`).
//!
//! A style is a named, shared value kept on the document: paints (used for fills or strokes),
//! text settings, effects or layout grids. Nodes link to styles; applying writes the value into the node, an
//! edit of the style rewrites every node that uses it (on every page) in one undo step, and
//! editing a linked property of a node by hand detaches the link.

use rf_editor::{StyleError, StyleSlot};
use rf_model::{NodeId, Style, StyleId, StyleKind, StyleRefs, StyleValue, TextStyleValue};
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::dispatch::{edit, schema, Mode, ToolOutput, ToolSpec, READ};
use crate::{
    case_from_model, case_to_model, check_name, check_range, effects, err, format_id, format_line_height, parse_id, parse_line_height, paints, round3,
    Case, Ctx, EffectIo, LayoutGridIo, PaintIn, TextIn, ToolError, ToolResult, MAX_FAMILY_CHARS, MAX_FONT_SIZE, MAX_FONT_WEIGHT, MAX_SPACING, MIN_FONT_SIZE,
    MIN_FONT_WEIGHT,
};

const LIST_STYLES: &str = "List the document's shared styles {id, name, kind, paints | text | effects | layout_grids, used_by}. kind: paint (a list \
    of paints, applied as a node's fills or as the paints of its strokes), text (font, spacing and line settings), effect (shadows and \
    blurs) or grid (a frame's layout grids). A '/' in a name groups styles (\"Brand/Primary\"). kind filters the list. Apply one with update {id, style: {fill | stroke | \
    text | effect | grid: styleId}}; get_nodes shows a node's `styles`.";
const CREATE_STYLE: &str = "Create a shared style named name, either from a node's current values: from (node id) + slot (fill | stroke | \
    text | effect | grid), which also links that node to it; or from an explicit value: exactly one of paints (colours or gradients, 1..=16), text \
    {font_size, family, weight, italic, line_height, letter_spacing, paragraph_spacing, case, underline, strikethrough}, effects (as in \
    update), layout_grids (as in update, 1..=8; for frames). Properties a text style leaves out are not changed when it is applied. One undo step; returns the id.";
const UPDATE_STYLE: &str = "Change a style: name and/or its value (paints, text, effects or layout_grids, matching its kind; for text only the fields given \
    change). Every node using it, on every page, is updated in the same single undo step. Nodes that were edited by hand have already \
    left the style.";
const DELETE_STYLE: &str = "Delete a style. The nodes using it keep their current values and lose the link. One undo step.";

/// Which of a style's kinds to list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum StyleKindIo {
    Paint,
    Text,
    Effect,
    Grid,
}

fn kind_io(k: StyleKind) -> StyleKindIo {
    match k {
        StyleKind::Paint => StyleKindIo::Paint,
        StyleKind::Text => StyleKindIo::Text,
        StyleKind::Effect => StyleKindIo::Effect,
        StyleKind::Grid => StyleKindIo::Grid,
    }
}

/// The node property a style is made from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SlotIo {
    Fill,
    Stroke,
    Text,
    Effect,
    Grid,
}

fn slot_model(s: SlotIo) -> StyleSlot {
    match s {
        SlotIo::Fill => StyleSlot::Fill,
        SlotIo::Stroke => StyleSlot::Stroke,
        SlotIo::Text => StyleSlot::Text,
        SlotIo::Effect => StyleSlot::Effect,
        SlotIo::Grid => StyleSlot::Grid,
    }
}

/// `Some(None)` for an explicit `null`, `None` when the field is absent.
fn nullable<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

/// The `style` field of `update`: a style id links that property to the style (writing its
/// value into the node); `null` detaches it (the values stay).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StyleRefsIn {
    /// A paint style, used for the fills.
    #[serde(default, deserialize_with = "nullable")]
    #[schemars(with = "Option<String>")]
    pub fill: Option<Option<String>>,
    /// A paint style, used for the paints of the strokes (widths and options stay).
    #[serde(default, deserialize_with = "nullable")]
    #[schemars(with = "Option<String>")]
    pub stroke: Option<Option<String>>,
    /// A text style (text nodes only).
    #[serde(default, deserialize_with = "nullable")]
    #[schemars(with = "Option<String>")]
    pub text: Option<Option<String>>,
    /// An effect style.
    #[serde(default, deserialize_with = "nullable")]
    #[schemars(with = "Option<String>")]
    pub effect: Option<Option<String>>,
    /// A layout grid style (frames only).
    #[serde(default, deserialize_with = "nullable")]
    #[schemars(with = "Option<String>")]
    pub grid: Option<Option<String>>,
}

impl StyleRefsIn {
    fn slots(&self) -> [(StyleSlot, &Option<Option<String>>); 5] {
        [(StyleSlot::Fill, &self.fill), (StyleSlot::Stroke, &self.stroke), (StyleSlot::Text, &self.text), (StyleSlot::Effect, &self.effect), (StyleSlot::Grid, &self.grid)]
    }
}

/// The styles a node is linked to, as `get_nodes` reports them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, JsonSchema)]
pub struct StyleRefsOut {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stroke: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effect: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grid: Option<String>,
}

/// `None` when the node is linked to no style.
pub(crate) fn refs_out(r: &StyleRefs) -> Option<StyleRefsOut> {
    let id = |s: Option<StyleId>| s.map(|s| format_id(s.0));
    (!r.is_empty()).then(|| StyleRefsOut { fill: id(r.fill), stroke: id(r.stroke), text: id(r.text), effect: id(r.effect), grid: id(r.grid) })
}

/// Character and paragraph settings of a text style; absent fields are not part of the style.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TextStyleIo {
    /// 1..=2000.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f64>,
    /// Font family name; "" = the default family.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub family: Option<String>,
    /// CSS weight 100..=900.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weight: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    /// "auto", "120%" or "28px".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_height: Option<String>,
    /// -1000..=1000 world units after each character.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub letter_spacing: Option<f64>,
    /// 0..=1000 world units between paragraphs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paragraph_spacing: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub case: Option<Case>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub underline: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strikethrough: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListStylesParams {
    pub kind: Option<StyleKindIo>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateStyleParams {
    /// 1..=200 characters; '/' groups ("Brand/Primary").
    pub name: String,
    /// A node to take the values from (with slot); it is linked to the new style.
    pub from: Option<String>,
    pub slot: Option<SlotIo>,
    /// An explicit paint style (not with from).
    pub paints: Option<Vec<PaintIn>>,
    pub text: Option<TextStyleIo>,
    pub effects: Option<Vec<EffectIo>>,
    /// An explicit layout grid style, 1..=8 grids (not with from).
    pub layout_grids: Option<Vec<LayoutGridIo>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateStyleParams {
    pub id: String,
    pub name: Option<String>,
    /// Replaces the paints of a paint style.
    pub paints: Option<Vec<PaintIn>>,
    /// Changes the given fields of a text style.
    pub text: Option<TextStyleIo>,
    /// Replaces the effects of an effect style.
    pub effects: Option<Vec<EffectIo>>,
    /// Replaces the grids of a layout grid style.
    pub layout_grids: Option<Vec<LayoutGridIo>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteStyleParams {
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct StyleOut {
    pub id: String,
    pub name: String,
    pub kind: StyleKindIo,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paints: Option<Vec<PaintIn>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<TextStyleIo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effects: Option<Vec<EffectIo>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout_grids: Option<Vec<LayoutGridIo>>,
    /// Nodes linked to it, on every page.
    pub used_by: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct StylesOut {
    pub styles: Vec<StyleOut>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct StyleCreated {
    pub id: String,
    pub name: String,
    pub kind: StyleKindIo,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct StyleUpdated {
    pub id: String,
    /// False when every value already matched.
    pub changed: bool,
    /// Nodes that use the style (rewritten when the value changed).
    pub used_by: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct StyleDeleted {
    pub id: String,
    /// Nodes that lost their link.
    pub detached: usize,
}

/// This module's tools in `mode`.
pub(crate) fn tools(_mode: Mode) -> Vec<ToolSpec> {
    let t = |name, description, input_schema, annotations| ToolSpec { name, description, input_schema, annotations };
    vec![
        t("list_styles", LIST_STYLES, schema::<ListStylesParams>(), READ),
        t("create_style", CREATE_STYLE, schema::<CreateStyleParams>(), edit(false, false)),
        t("update_style", UPDATE_STYLE, schema::<UpdateStyleParams>(), edit(false, true)),
        t("delete_style", DELETE_STYLE, schema::<DeleteStyleParams>(), edit(true, true)),
    ]
}

/// Runs tool `name` when it is one of `tools`; otherwise hands `args` back.
pub(crate) fn call(ctx: &mut Ctx<'_>, name: &str, args: Value) -> Result<ToolOutput, Value> {
    fn run<P: serde::de::DeserializeOwned, R: Serialize>(name: &str, args: Value, f: impl FnOnce(P) -> ToolResult<R>) -> ToolOutput {
        match crate::dispatch::parse::<P>(name, args) {
            Ok(p) => ToolOutput::json(f(p)),
            Err(e) => ToolOutput::error(&e),
        }
    }
    Ok(match name {
        "list_styles" => run(name, args, |p: ListStylesParams| Ok(ctx.list_styles(&p))),
        "create_style" => run(name, args, |p: CreateStyleParams| ctx.create_style(&p)),
        "update_style" => run(name, args, |p: UpdateStyleParams| ctx.update_style(&p)),
        "delete_style" => run(name, args, |p: DeleteStyleParams| ctx.delete_style(&p)),
        _ => return Err(args),
    })
}

fn style_err(e: StyleError) -> ToolError {
    let hint = match e {
        StyleError::Busy => "retry the call",
        StyleError::UnknownStyle => "list_styles gives the style ids",
        StyleError::WrongKind { .. } => "list_styles shows each style's kind; fills and strokes take paint styles",
        StyleError::BadName => "names have 1..=200 characters",
        StyleError::TooMany => "delete a style first",
        StyleError::NothingToStyle(_) => "give the node a fill, stroke, effect or layout grid first, or pass a value",
        StyleError::NotApplicable(_) => "text styles apply to text nodes only and layout grid styles to frames",
    };
    ToolError::new(e.to_string(), hint)
}

fn style_id(s: &str) -> ToolResult<StyleId> {
    parse_id(s).map(StyleId).map_err(|_| ToolError::new(format!("malformed style id {:?}", crate::truncate(s, 40)), "style ids look like \"1:23\"; list_styles gives them"))
}

/// The settings `t` gives, as a model text style (checked like text properties).
fn text_value(t: &TextStyleIo, base: Option<&TextStyleValue>) -> ToolResult<TextStyleValue> {
    let mut v = base.cloned().unwrap_or_default();
    let spacing = f64::from(MAX_SPACING);
    if let Some(s) = t.font_size {
        v.chars.font_size = Some(check_range("text.font_size", s, MIN_FONT_SIZE, MAX_FONT_SIZE)?);
    }
    if let Some(f) = &t.family {
        if f.chars().count() > MAX_FAMILY_CHARS || f.chars().any(char::is_control) {
            return err("text.family is too long or has control characters", "at most 100 characters; \"\" = default family");
        }
        v.chars.family = Some(f.trim().to_string());
    }
    if let Some(w) = t.weight {
        if !(MIN_FONT_WEIGHT..=MAX_FONT_WEIGHT).contains(&w) {
            return err(format!("text.weight = {w} is out of range"), "use 100..=900 (400 regular, 700 bold)");
        }
        v.chars.weight = Some(w);
    }
    v.chars.italic = t.italic.or(v.chars.italic);
    v.chars.underline = t.underline.or(v.chars.underline);
    v.chars.strikethrough = t.strikethrough.or(v.chars.strikethrough);
    if let Some(l) = &t.line_height {
        v.line_height = Some(parse_line_height(l)?);
    }
    if let Some(s) = t.letter_spacing {
        v.chars.letter_spacing = Some(check_range("text.letter_spacing", s, -spacing, spacing)? as f32);
    }
    if let Some(s) = t.paragraph_spacing {
        v.paragraph_spacing = Some(check_range("text.paragraph_spacing", s, 0.0, spacing)? as f32);
    }
    if let Some(c) = t.case {
        v.case = Some(case_to_model(c));
    }
    Ok(v)
}

fn text_out(v: &TextStyleValue) -> TextStyleIo {
    TextStyleIo {
        font_size: v.chars.font_size,
        family: v.chars.family.clone(),
        weight: v.chars.weight,
        italic: v.chars.italic,
        line_height: v.line_height.map(format_line_height),
        letter_spacing: v.chars.letter_spacing.map(|s| round3(f64::from(s))),
        paragraph_spacing: v.paragraph_spacing.map(|s| round3(f64::from(s))),
        case: v.case.map(case_from_model),
        underline: v.chars.underline,
        strikethrough: v.chars.strikethrough,
    }
}

/// Nodes (every page) linked to `id` through any slot.
fn users(ctx: &Ctx<'_>, id: StyleId) -> usize {
    let doc = ctx.doc();
    let mut stack = vec![doc.root()];
    let mut n = 0;
    while let Some(cur) = stack.pop() {
        stack.extend(doc.children(cur));
        n += doc.get(cur).map_or(0, |node| usize::from(node.style_refs.iter().any(|(s, _)| s == id)));
    }
    n
}

fn style_out(ctx: &Ctx<'_>, s: &Style) -> StyleOut {
    let mut out = StyleOut {
        id: format_id(s.id.0),
        name: s.name.clone(),
        kind: kind_io(s.value.kind()),
        paints: None,
        text: None,
        effects: None,
        layout_grids: None,
        used_by: users(ctx, s.id),
    };
    match &s.value {
        StyleValue::Paint(p) => out.paints = Some(p.iter().map(|p| paints::paint_out_in(ctx.doc(), p)).collect()),
        StyleValue::Text(t) => out.text = Some(text_out(t)),
        StyleValue::Effect(e) => out.effects = Some(effects::effects_out(e)),
        StyleValue::Grid(g) => out.layout_grids = Some(crate::grids::grids_out(g)),
    }
    out
}

impl Ctx<'_> {
    pub fn list_styles(&self, p: &ListStylesParams) -> StylesOut {
        let styles = self.doc().data().styles.values();
        StylesOut { styles: styles.filter(|s| p.kind.is_none_or(|k| k == kind_io(s.value.kind()))).map(|s| style_out(self, s)).collect() }
    }

    /// The one value given by `paints`, `text`, `effects` as a model value (`base`: the style's
    /// current value, which a text change builds on); `None` when none is given.
    fn style_value(
        &mut self,
        paints: &Option<Vec<PaintIn>>,
        text: &Option<TextStyleIo>,
        effects: &Option<Vec<EffectIo>>,
        grids: &Option<Vec<LayoutGridIo>>,
        base: Option<&StyleValue>,
    ) -> ToolResult<Option<StyleValue>> {
        let given = usize::from(paints.is_some()) + usize::from(text.is_some()) + usize::from(effects.is_some()) + usize::from(grids.is_some());
        if given > 1 {
            return err("more than one of paints, text, effects and layout_grids", "a style holds one kind of value");
        }
        if grids.is_some() {
            return Ok(crate::grids::grids_param(grids)?.map(StyleValue::Grid));
        }
        if let Some(p) = paints {
            return Ok(self.fills_with_images(&None, &Some(p.clone()))?.map(StyleValue::Paint));
        }
        if let Some(t) = text {
            let base = match base {
                Some(StyleValue::Text(b)) => Some(b),
                _ => None,
            };
            return text_value(t, base).map(|v| Some(StyleValue::Text(v)));
        }
        Ok(effects::effects_param(effects)?.map(StyleValue::Effect))
    }

    pub fn create_style(&mut self, p: &CreateStyleParams) -> ToolResult<StyleCreated> {
        let name = check_name(&p.name)?;
        let value = self.style_value(&p.paints, &p.text, &p.effects, &p.layout_grids, None)?;
        let from = match (&p.from, p.slot, &value) {
            (Some(n), Some(slot), None) => Some((self.node(n, false)?, slot_model(slot))),
            (None, None, Some(_)) => None,
            (Some(_), None, _) | (None, Some(_), _) => return err("from and slot go together", "e.g. {\"from\":\"1:5\",\"slot\":\"fill\"}"),
            (Some(_), Some(_), Some(_)) => return err("from cannot be combined with a value", "pass from + slot, or one of paints, text, effects, layout_grids"),
            (None, None, None) => return err("nothing to make a style from", "pass from + slot, or one of paints, text, effects, layout_grids"),
        };
        let id = self.edit("Create style", |s| match (from, value) {
            (Some((node, slot)), _) => s.ed.create_style(node, slot, &name).map_err(style_err),
            (None, Some(v)) => s.ed.add_style(&name, v).map_err(style_err),
            (None, None) => unreachable!("checked above"),
        })?;
        let style = self.doc().data().style(id).ok_or_else(|| ToolError::new("the style was not created", "retry"))?;
        Ok(StyleCreated { id: format_id(id.0), name: style.name.clone(), kind: kind_io(style.value.kind()) })
    }

    pub fn update_style(&mut self, p: &UpdateStyleParams) -> ToolResult<StyleUpdated> {
        let id = style_id(&p.id)?;
        let old = self.doc().data().style(id).cloned().ok_or_else(|| style_err(StyleError::UnknownStyle))?;
        let name = p.name.as_deref().map(check_name).transpose()?;
        let value = self.style_value(&p.paints, &p.text, &p.effects, &p.layout_grids, Some(&old.value))?;
        if name.is_none() && value.is_none() {
            return err("nothing to update", "pass name, or one of paints, text, effects, layout_grids");
        }
        if let Some(v) = &value {
            if v.kind() != old.value.kind() {
                return Err(style_err(StyleError::WrongKind { expected: old.value.kind(), found: v.kind() }));
            }
        }
        self.edit("Update style", |s| {
            if let Some(n) = &name {
                s.ed.rename_style(id, n).map_err(style_err)?;
            }
            if let Some(v) = value {
                s.ed.update_style(id, v).map_err(style_err)?;
            }
            Ok(())
        })?;
        let now = self.doc().data().style(id).expect("exists");
        Ok(StyleUpdated { id: p.id.clone(), changed: *now != old, used_by: users(self, id) })
    }

    pub fn delete_style(&mut self, p: &DeleteStyleParams) -> ToolResult<StyleDeleted> {
        let id = style_id(&p.id)?;
        if self.doc().data().style(id).is_none() {
            return Err(style_err(StyleError::UnknownStyle));
        }
        let detached = users(self, id);
        self.edit("Delete style", |s| s.ed.delete_style(id).map_err(style_err))?;
        Ok(StyleDeleted { id: p.id.clone(), detached })
    }

    /// Refuses `update` fields that set the same property as a style being linked.
    pub(crate) fn check_style_conflicts(&self, style: &StyleRefsIn, fills: bool, strokes: bool, effects: bool, grids: bool, text: Option<&TextIn>) -> ToolResult<()> {
        for (slot, given) in style.slots() {
            if !matches!(given, Some(Some(_))) {
                continue;
            }
            let clash = match slot {
                StyleSlot::Fill => fills,
                StyleSlot::Stroke => strokes,
                StyleSlot::Effect => effects,
                StyleSlot::Grid => grids,
                StyleSlot::Text => text.is_some_and(|t| {
                    t.font_size.is_some()
                        || t.family.is_some()
                        || t.weight.is_some()
                        || t.italic.is_some()
                        || t.line_height.is_some()
                        || t.letter_spacing.is_some()
                        || t.paragraph_spacing.is_some()
                        || t.case.is_some()
                        || t.underline.is_some()
                        || t.strikethrough.is_some()
                }),
            };
            if clash {
                return err(
                    format!("style.{} and the {} values it sets are both given", slot.name(), slot.name()),
                    "link the style, or set the values (which leaves the style): not both in one call",
                );
            }
        }
        Ok(())
    }

    /// Links (id) or detaches (`null`) the node's styles; inside `update`'s undo step.
    pub(crate) fn apply_style_refs(&mut self, node: NodeId, style: &StyleRefsIn) -> ToolResult<()> {
        let mut plan = Vec::new();
        for (slot, given) in style.slots() {
            match given {
                None => {}
                Some(None) => plan.push((slot, None)),
                Some(Some(s)) => {
                    let id = style_id(s)?;
                    if self.doc().data().style(id).is_none() {
                        return Err(style_err(StyleError::UnknownStyle));
                    }
                    plan.push((slot, Some(id)));
                }
            }
        }
        for (slot, id) in plan {
            match id {
                Some(id) => _ = self.ed.apply_style(&[node], slot, id).map_err(style_err)?,
                None => _ = self.ed.detach_style(&[node], slot),
            }
        }
        Ok(())
    }
}
