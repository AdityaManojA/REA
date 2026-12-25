//! Prototype player tools (wave 6): prototype_play, prototype_input, prototype_state.
//!
//! They play the current page's prototype headless, on a copy of the document (the
//! document, its undo history and the user's view never change), so an assistant or a test
//! can click through a prototype and check where it goes. One player is kept per editor
//! (one per open document) between calls; prototype_play starts it again from the document
//! as it is then.

use kurbo::{Point, Rect, Vec2};
use rf_model::{NodeId, VarValue};
use rf_proto::Player;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::dispatch::{edit, schema, Content, Mode, ToolOutput, ToolSpec, READ};
use crate::{
    check_range, format_color, format_id, parse_id, render, round3, Ctx, ToolError, ToolResult,
};

const PLAY: &str = "Start playing the current page's prototype headless, on a copy of the document (nothing in the document \
changes). start: a top-level frame's id, or flow: a flow's name; default: the first flow, else the first top-level frame. \
Replaces any prototype already playing. Returns the play state (as prototype_state). Then drive it with prototype_input.";
const INPUT: &str = "Send one input to the playing prototype, then move its clock on by advance_ms (0..600000, default 0; \
timers such as after-delay fire on the way; a transition still playing ends at the next input). action: click | hover \
(pointer moves there; leaving a layer reverts its while-hovering change) | press | release | key (key: \"Enter\", \"Shift+K\", \
\"ArrowRight\") | scroll (dx, dy: how far the content moves, positive = down / right) | back | restart | wait (only advance). \
Pointer actions aim at node (the centre of a layer on screen, by id) or at x, y in screen space (the screen's top-left is 0,0). \
render: true adds a PNG of what is on screen. Returns the play state.";
const STATE: &str = "The playing prototype's state: the screen (id, name, size), open overlays (bottom to top, with their \
top-left), history of screens to go back to, variable values and the mode of each collection on the screen, scroll offsets of \
scrolled frames, the clock (ms), whether a transition is playing and links opened. render: true adds a PNG of the screen.";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlayParams {
    /// A top-level frame of the current page.
    pub start: Option<String>,
    /// A flow of the current page, by name.
    pub flow: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InputAction {
    Click,
    Hover,
    Press,
    Release,
    Key,
    Scroll,
    Back,
    Restart,
    Wait,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InputParams {
    pub action: InputAction,
    /// Aim at the centre of this layer as it is on screen.
    pub node: Option<String>,
    /// Or at this point in screen space.
    pub x: Option<f64>,
    pub y: Option<f64>,
    /// For key.
    pub key: Option<String>,
    /// For scroll.
    pub dx: Option<f64>,
    pub dy: Option<f64>,
    /// Milliseconds to move the clock on after the input.
    pub advance_ms: Option<f64>,
    pub render: Option<bool>,
    /// PNG scale 0.1..4 (default 1).
    pub scale: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StateParams {
    pub render: Option<bool>,
    pub scale: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct FrameRef {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct OverlayOut {
    pub id: String,
    pub name: String,
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct VariableOut {
    pub id: String,
    pub collection: String,
    pub name: String,
    /// In the mode the screen uses: number, string, boolean or "#RRGGBB(AA)".
    pub value: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct ModeOut {
    pub collection: String,
    pub mode: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct ScrollOut {
    pub id: String,
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct PlayState {
    pub screen: FrameRef,
    pub w: f64,
    pub h: f64,
    pub overlays: Vec<OverlayOut>,
    /// Oldest first; back returns to the last.
    pub history: Vec<FrameRef>,
    pub variables: Vec<VariableOut>,
    pub modes: Vec<ModeOut>,
    pub scroll: Vec<ScrollOut>,
    pub time_ms: f64,
    pub animating: bool,
    /// Links the prototype opened since the last call (not opened by the tools).
    pub links: Vec<String>,
    /// What the input did not reach, if anything.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

pub(crate) fn tools(_mode: Mode) -> Vec<ToolSpec> {
    let t = |name, description, input_schema, annotations| ToolSpec {
        name,
        description,
        input_schema,
        annotations,
    };
    vec![
        t(
            "prototype_play",
            PLAY,
            schema::<PlayParams>(),
            edit(false, false),
        ),
        t(
            "prototype_input",
            INPUT,
            schema::<InputParams>(),
            edit(false, false),
        ),
        t("prototype_state", STATE, schema::<StateParams>(), READ),
        t("prototype_record", crate::record::RECORD, schema::<crate::record::RecordParams>(), edit(true, true)),
    ]
}

pub(crate) fn call(ctx: &mut Ctx<'_>, name: &str, args: Value) -> Result<ToolOutput, Value> {
    let out =
        match name {
            "prototype_play" => crate::dispatch::parse::<PlayParams>(name, args)
                .and_then(|p| ctx.prototype_play(&p).map(|s| (s, None))),
            "prototype_input" => crate::dispatch::parse::<InputParams>(name, args)
                .and_then(|p| ctx.prototype_input(&p)),
            "prototype_state" => crate::dispatch::parse::<StateParams>(name, args)
                .and_then(|p| ctx.prototype_state(&p)),
            "prototype_record" => {
                return Ok(ToolOutput::json(crate::dispatch::parse::<crate::record::RecordParams>(name, args).and_then(|p| ctx.prototype_record(&p))));
            }
            _ => return Err(args),
        };
    Ok(match out {
        Ok((state, png)) => {
            let mut o = ToolOutput::json(Ok(state));
            if let Some(png) = png {
                o.content.insert(0, Content::Png(png));
            }
            o
        }
        Err(e) => ToolOutput::error(&e),
    })
}

fn not_playing() -> ToolError {
    ToolError::new("no prototype is playing", "call prototype_play first")
}

fn value_json(v: &VarValue) -> Value {
    match v {
        VarValue::Number(n) => serde_json::json!(round3(*n)),
        VarValue::String(s) => Value::String(s.clone()),
        VarValue::Boolean(b) => Value::Bool(*b),
        VarValue::Color(c) => Value::String(format_color(*c)),
    }
}

fn frame_ref(p: &Player, id: NodeId) -> FrameRef {
    FrameRef {
        id: format_id(id),
        name: p.doc().get(id).map(|n| n.name.clone()).unwrap_or_default(),
    }
}

fn state(p: &mut Player, note: Option<String>) -> PlayState {
    let doc = p.doc();
    let size = p.screen_size();
    let mut variables = Vec::new();
    for c in &doc.data().variables {
        for v in &c.variables {
            if let Some(val) = p.variable_value(v.id, None) {
                variables.push(VariableOut {
                    id: format_id(v.id.0),
                    collection: c.name.clone(),
                    name: v.name.clone(),
                    value: value_json(&val),
                });
            }
        }
    }
    let modes = p
        .modes()
        .into_iter()
        .filter_map(|(c, m)| {
            let col = doc.data().collection(c)?;
            Some(ModeOut {
                collection: col.name.clone(),
                mode: col.modes.iter().find(|x| x.id == m)?.name.clone(),
            })
        })
        .collect();
    PlayState {
        screen: frame_ref(p, p.screen()),
        w: round3(size.width),
        h: round3(size.height),
        overlays: p
            .overlays()
            .iter()
            .map(|o| OverlayOut {
                id: format_id(o.frame),
                name: frame_ref(p, o.frame).name,
                x: round3(o.at.x),
                y: round3(o.at.y),
            })
            .collect(),
        history: p.history().iter().map(|v| frame_ref(p, v.screen)).collect(),
        variables,
        modes,
        scroll: p
            .scroll()
            .iter()
            .filter(|(_, v)| **v != Vec2::ZERO)
            .map(|(id, v)| ScrollOut {
                id: format_id(*id),
                x: round3(v.x),
                y: round3(v.y),
            })
            .collect(),
        time_ms: round3(p.now()),
        animating: p.is_animating(),
        links: p.take_links(),
        note,
    }
}

impl Ctx<'_> {
    /// Where the owner (a session or the app) keeps its player between calls.
    fn player_slot(&mut self) -> ToolResult<&mut Option<Player>> {
        self.host.player().ok_or_else(|| {
            ToolError::new(
                "playing a prototype is not available here",
                "use rf-mcp --file or the rf app",
            )
        })
    }

    /// Runs `f` on the owner's player (lent out for the call, then put back).
    fn with_player<R>(
        &mut self,
        f: impl FnOnce(&mut Ctx<'_>, &mut Player) -> ToolResult<R>,
    ) -> ToolResult<R> {
        let mut p = self.player_slot()?.take().ok_or_else(not_playing)?;
        let out = f(self, &mut p);
        *self.player_slot()? = Some(p);
        out
    }

    /// A PNG of what the player shows now.
    fn player_png(&mut self, p: &Player, scale: Option<f64>) -> ToolResult<Vec<u8>> {
        let scale = check_range("scale", scale.unwrap_or(1.0), 0.1, 4.0)?;
        let size = p.screen_size();
        let bounds = Rect::from_origin_size(Point::ZERO, size);
        if bounds.width() < 1.0 || bounds.height() < 1.0 {
            return Err(ToolError::new(
                "the screen is empty",
                "give the frame a size",
            ));
        }
        let d = p.frame(&[]);
        let max = render::RENDER_MAX_SIDE;
        let (rgba, w, h, used) = self.host.render_rgba(&d.doc, d.page, bounds, scale, max)?;
        Ok(render::rendered(rgba, w, h, scale, used, bounds, max)?.png)
    }

    pub fn prototype_play(&mut self, params: &PlayParams) -> ToolResult<PlayState> {
        let mut player = self.new_player(params)?;
        let out = state(&mut player, None);
        *self.player_slot()? = Some(player);
        Ok(out)
    }

    /// A player of the current page's prototype from `params`' start or flow.
    pub(crate) fn new_player(&self, params: &PlayParams) -> ToolResult<Player> {
        let doc = self.ed.doc();
        let page = self.ed.current_page();
        let preferred = match (&params.start, &params.flow) {
            (Some(_), Some(_)) => {
                return Err(ToolError::new(
                    "give start or flow, not both",
                    "a flow names its own start",
                ))
            }
            (Some(s), None) => {
                let id = parse_id(s)?;
                if !rf_editor::is_screen(doc, id)
                    || doc.get(id).and_then(|n| n.parent) != Some(page)
                {
                    return Err(ToolError::new(
                        format!("{s} is not a top-level frame of the current page"),
                        "pass a top-level frame's id (get_tree lists them)",
                    ));
                }
                Some(id)
            }
            (None, Some(name)) => {
                let flows = doc
                    .get(page)
                    .map(|n| n.proto.flows.clone())
                    .unwrap_or_default();
                let f = flows.iter().find(|f| f.name == *name).ok_or_else(|| {
                    let names: Vec<&str> = flows.iter().map(|f| f.name.as_str()).collect();
                    ToolError::new(
                        format!("the page has no flow named {name:?}"),
                        format!(
                            "flows: {}",
                            if names.is_empty() {
                                "none".into()
                            } else {
                                names.join(", ")
                            }
                        ),
                    )
                })?;
                Some(f.start)
            }
            (None, None) => None,
        };
        let start = rf_proto::start_of(doc, page, preferred).ok_or_else(|| {
            ToolError::new(
                "the page has no top-level frame to play",
                "create a frame on the page first",
            )
        })?;
        let measure: rf_editor::TextMeasure = std::sync::Arc::new(|p, wrap| {
            rf_render::measure_text(p, wrap.unwrap_or(f64::INFINITY))
        });
        Player::new(doc, page, start, Some(measure)).map_err(|e| ToolError::new(e, "pass a top-level frame of the current page"))
    }

    pub fn prototype_state(
        &mut self,
        params: &StateParams,
    ) -> ToolResult<(PlayState, Option<Vec<u8>>)> {
        self.with_player(|ctx, p| {
            let png = if params.render == Some(true) {
                Some(ctx.player_png(p, params.scale)?)
            } else {
                None
            };
            Ok((state(p, None), png))
        })
    }

    pub fn prototype_input(
        &mut self,
        params: &InputParams,
    ) -> ToolResult<(PlayState, Option<Vec<u8>>)> {
        let advance = check_range(
            "advance_ms",
            params.advance_ms.unwrap_or(0.0),
            0.0,
            600_000.0,
        )?;
        self.with_player(|ctx, p| {
            let note = apply_input(p, params)?;
            p.advance(advance);
            let png = if params.render == Some(true) { Some(ctx.player_png(p, params.scale)?) } else { None };
            Ok((state(p, note), png))
        })
    }
}

/// Sends `params`' input (not its clock advance) to `p`; returns a note when it reached
/// nothing.
pub(crate) fn apply_input(p: &mut Player, params: &InputParams) -> ToolResult<Option<String>> {
    let mut note = None;
    let at = |p: &mut Player| -> ToolResult<Point> {
        if let Some(n) = &params.node {
            let id = parse_id(n)?;
            let b = p.display().bounds_of(id).ok_or_else(|| ToolError::new(format!("{n} is not on screen"), "prototype_state shows the screen and overlays; aim at a layer of them, or give x, y"))?;
            return Ok(b.center());
        }
        match (params.x, params.y) {
            (Some(x), Some(y)) if x.is_finite() && y.is_finite() => Ok(Point::new(x, y)),
            _ => Err(ToolError::new("this action needs node, or x and y", "aim at a layer by id, or at a point in screen space")),
        }
    };
    match params.action {
        InputAction::Click => {
            let pt = at(p)?;
            let before = (p.screen(), p.overlays().len(), p.now());
            p.click(pt);
            if p.hints_showing() && before == (p.screen(), p.overlays().len(), p.now()) {
                note = Some("the click reached no interaction".into());
            }
        }
        InputAction::Hover => {
            let pt = at(p)?;
            p.pointer_move(pt);
        }
        InputAction::Press => {
            let pt = at(p)?;
            p.pointer_move(pt);
            p.pointer_down(pt);
        }
        InputAction::Release => {
            let pt = at(p)?;
            p.pointer_up(pt);
        }
        InputAction::Key => {
            let key = params.key.as_deref().filter(|k| !k.is_empty() && k.len() <= 64).ok_or_else(|| ToolError::new("key needs key", "e.g. \"Enter\", \"Shift+K\", \"ArrowRight\""))?;
            if !p.key(key) {
                note = Some(format!("no layer on screen reacts to {key}"));
            }
        }
        InputAction::Scroll => {
            let pt = at(p)?;
            let d = Vec2::new(params.dx.unwrap_or(0.0), params.dy.unwrap_or(0.0));
            if !(d.x.is_finite() && d.y.is_finite()) {
                return Err(ToolError::new("dx and dy must be finite", "pixels the content moves"));
            }
            p.pointer_move(pt);
            if !p.wheel(pt, d) {
                note = Some("nothing there scrolls that way".into());
            }
        }
        InputAction::Back => p.back(),
        InputAction::Restart => p.restart(),
        InputAction::Wait => {}
    }
    Ok(note)
}

#[cfg(test)]
mod tests {
    use kurbo::{Affine, Size};
    use rf_editor::Editor;
    use rf_model::{
        Color, Document, Interaction, NewNode, NodeKind, Paint, ProtoAction, Transition, Trigger,
    };
    use serde_json::json;

    use crate::{call_tool, Host, Mode};

    use super::*;

    /// Fake rendering (no GPU in CI).
    #[derive(Default)]
    struct Fake {
        player: Option<Player>,
    }
    impl Host for Fake {
        fn player(&mut self) -> Option<&mut Option<Player>> {
            Some(&mut self.player)
        }

        fn render_rgba(
            &mut self,
            _: &Document,
            _: NodeId,
            b: Rect,
            scale: f64,
            max: u32,
        ) -> ToolResult<(Vec<u8>, u32, u32, f64)> {
            let (w, h, s) = render::image_size(b, scale, max);
            Ok((vec![255; (w * h * 4) as usize], w, h, s))
        }
    }

    /// Home (button "Go" → Next, after 500 ms), Next (a toggle variable on key T).
    fn doc() -> (Document, NodeId, NodeId, NodeId) {
        let mut doc = Document::new(1);
        let page = doc.first_page();
        let mut f = NewNode::new(NodeKind::Frame, "Home", Size::new(300.0, 600.0));
        f.fills = vec![Paint::Solid(Color {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 1.0,
        })];
        let home = doc.insert(page, 0, f.clone()).unwrap();
        f.name = "Next".into();
        f.transform = Affine::translate((500.0, 0.0));
        let next = doc.insert(page, 1, f).unwrap();
        let mut b = NewNode::new(NodeKind::RoundedRectangle, "Go", Size::new(100.0, 40.0));
        b.transform = Affine::translate((100.0, 500.0));
        b.fills = vec![Paint::Solid(Color {
            r: 0.0,
            g: 0.0,
            b: 1.0,
            a: 1.0,
        })];
        let go = doc.insert(home, 0, b).unwrap();
        let to_next = ProtoAction::Navigate {
            to: next,
            transition: Transition::default(),
            preserve_scroll: false,
        };
        doc.get_mut(go)
            .unwrap()
            .proto
            .interactions
            .push(Interaction {
                trigger: Trigger::Click,
                actions: vec![to_next],
            });
        doc.get_mut(page).unwrap().proto.flows.push(rf_model::Flow {
            name: "Main".into(),
            start: home,
            description: String::new(),
        });
        (doc, home, next, go)
    }

    /// One tool call; `host` is kept across calls, as a session or the app keeps theirs.
    fn run(ed: &mut Editor, host: &mut Fake, name: &str, args: Value) -> (Value, bool) {
        let mut ctx = Ctx::new(ed, None, host);
        let out = call_tool(&mut ctx, Mode::Headless, name, args);
        let png = out.content.iter().any(|c| matches!(c, Content::Png(_)));
        assert!(!out.is_error, "{}", out.text());
        (serde_json::from_str(out.text()).unwrap(), png)
    }

    #[test]
    fn a_prototype_plays_headless_and_leaves_the_document_alone() {
        let (d, home, next, go) = doc();
        let mut ed = Editor::new(d);
        let before = ed.doc().clone();
        let mut host = Fake::default();
        let out = call_tool(
            &mut Ctx::new(&mut ed, None, &mut host),
            Mode::Headless,
            "prototype_state",
            json!({}),
        );
        assert!(out.is_error && out.text().contains("prototype_play"));
        let (s, _) = run(
            &mut ed,
            &mut host,
            "prototype_play",
            json!({"flow": "Main"}),
        );
        assert_eq!(s["screen"]["name"], "Home");
        assert_eq!(
            (s["w"].as_f64(), s["h"].as_f64()),
            (Some(300.0), Some(600.0))
        );
        let (s, _) = run(
            &mut ed,
            &mut host,
            "prototype_input",
            json!({"action": "click", "x": 5, "y": 5}),
        );
        assert_eq!(s["screen"]["name"], "Home");
        assert_eq!(s["note"], "the click reached no interaction");
        let (s, png) = run(
            &mut ed,
            &mut host,
            "prototype_input",
            json!({"action": "click", "node": format_id(go), "render": true}),
        );
        assert_eq!(
            (s["screen"]["id"].as_str(), s["history"][0]["id"].as_str()),
            (
                Some(format_id(next).as_str()),
                Some(format_id(home).as_str())
            )
        );
        assert!(png);
        let (s, _) = run(
            &mut ed,
            &mut host,
            "prototype_input",
            json!({"action": "back", "advance_ms": 250}),
        );
        assert_eq!(
            (s["screen"]["name"].as_str(), s["time_ms"].as_f64()),
            (Some("Home"), Some(250.0))
        );
        let (s, png) = run(
            &mut ed,
            &mut host,
            "prototype_state",
            json!({"render": true, "scale": 0.5}),
        );
        assert!(png && s["history"].as_array().unwrap().is_empty());
        assert_eq!(*ed.doc(), before, "the document never changes");
        // Errors carry hints.
        let mut ctx = Ctx::new(&mut ed, None, &mut host);
        for (args, want) in [
            (json!({"action": "click"}), "needs node"),
            (
                json!({"action": "click", "node": format_id(next)}),
                "not on screen",
            ),
            (json!({"action": "key"}), "key needs key"),
            (json!({"action": "wait", "advance_ms": -1}), "out of range"),
        ] {
            let out = call_tool(&mut ctx, Mode::Headless, "prototype_input", args);
            assert!(out.is_error && out.text().contains(want), "{}", out.text());
        }
        let out = call_tool(
            &mut ctx,
            Mode::Headless,
            "prototype_play",
            json!({"start": format_id(go)}),
        );
        assert!(out.is_error && out.text().contains("not a top-level frame"));
        let out = call_tool(
            &mut ctx,
            Mode::Headless,
            "prototype_play",
            json!({"flow": "Nope"}),
        );
        assert!(out.is_error && out.text().contains("flows: Main"));
    }
}
