//! Prototype recording (wave 11): plays the current page's prototype headless from a flow's
//! start for a fixed time at a fixed frame rate, sending scripted inputs on the way, and
//! saves what is on screen as a looping GIF. (GIF only: no free pure-Rust video encoder is
//! in the dependency tree, so MP4 is not offered.)

use kurbo::{Point, Rect};
use rf_model::{Color, Document, NodeId};
use rf_proto::Player;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::present::{apply_input, InputParams, PlayParams};
use crate::{check_range, round3, Ctx, ToolError, ToolResult};

pub(crate) const RECORD: &str = "Record the current page's prototype as a looping GIF (headless, on a copy; nothing in the \
document changes). start: a top-level frame's id, or flow: a flow's name (default: the first flow, else the first top-level \
frame). seconds 0.1..60 (default 3), fps 1..30 (default 15), scale 0.1..2 (default 1; long side at most 1024 px). inputs: \
prototype_input objects sent in order, the first at 0 ms; each one's advance_ms is the wait before the next (render and scale \
ignored); timers such as after-delay and transitions play by themselves. path: relative to the document's folder, ending in \
.gif. The frame is the start screen's size. Returns the file, frame count and size, and the screen at the end.";

/// Longest side of a recorded frame.
pub const RECORD_MAX_SIDE: u32 = 1024;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RecordParams {
    /// Output file, relative to the document's folder, ending in .gif.
    pub path: String,
    pub start: Option<String>,
    pub flow: Option<String>,
    pub seconds: Option<f64>,
    pub fps: Option<f64>,
    pub scale: Option<f64>,
    pub inputs: Option<Vec<InputParams>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct RecordOut {
    pub path: String,
    pub frames: usize,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub bytes: usize,
    /// The screen shown when the recording ended.
    pub end_screen: String,
    /// Inputs that reached nothing.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

/// How long and how finely to record.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RecordOptions {
    pub seconds: f64,
    pub fps: f64,
    pub scale: f64,
}

impl Default for RecordOptions {
    fn default() -> Self {
        RecordOptions { seconds: 3.0, fps: 15.0, scale: 1.0 }
    }
}

/// A finished recording.
#[derive(Debug, Clone, PartialEq)]
pub struct Recording {
    pub gif: Vec<u8>,
    pub frames: usize,
    pub width: u32,
    pub height: u32,
    pub notes: Vec<String>,
}

/// The renderer a recording draws its frames with (`Host::render_rgba`'s shape).
pub type RenderFn<'a> = dyn FnMut(&Document, NodeId, Rect, f64, u32) -> ToolResult<(Vec<u8>, u32, u32, f64)> + 'a;

/// Records `player` from where it is: one frame every 1/fps s for `seconds`, sending each of
/// `inputs` when the clock reaches it (the first at once; each input's advance_ms is the
/// wait before the next). Frames are the current screen's size, over the presenter's
/// background (white when none is set).
pub fn record_gif(player: &mut Player, opts: RecordOptions, inputs: &[InputParams], render: &mut RenderFn<'_>) -> ToolResult<Recording> {
    let seconds = check_range("seconds", opts.seconds, 0.1, 60.0)?;
    let fps = check_range("fps", opts.fps, 1.0, 30.0)?;
    let scale = check_range("scale", opts.scale, 0.1, 2.0)?;
    let frames = ((seconds * fps).round() as usize).clamp(1, rf_io::MAX_GIF_FRAMES);
    let step = 1000.0 / fps;
    let size = player.screen_size();
    let bounds = Rect::from_origin_size(Point::ZERO, size);
    if bounds.width() < 1.0 || bounds.height() < 1.0 {
        return Err(ToolError::new("the start screen is empty", "give the frame a size"));
    }
    let bg = player.settings().background.unwrap_or(Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 });
    let mut times = Vec::with_capacity(inputs.len());
    let mut t = player.now();
    for (i, input) in inputs.iter().enumerate() {
        times.push(t);
        t += check_range(&format!("inputs[{i}].advance_ms"), input.advance_ms.unwrap_or(0.0), 0.0, 600_000.0)?;
    }
    let t0 = player.now();
    let (mut next, mut notes, mut gif, mut px) = (0, Vec::new(), None, (0, 0));
    for k in 0..frames {
        let at = t0 + k as f64 * step;
        while next < inputs.len() && times[next] <= at {
            player.advance((times[next] - player.now()).max(0.0));
            if let Some(n) = apply_input(player, &inputs[next]).map_err(|e| ToolError::new(format!("inputs[{next}]: {}", e.message), e.hint))? {
                notes.push(format!("inputs[{next}]: {n}"));
            }
            next += 1;
        }
        player.advance((at - player.now()).max(0.0));
        let d = player.frame(&[(bounds, 0.0, bg)]);
        let (rgba, w, h, _) = render(&d.doc, d.page, bounds, scale, RECORD_MAX_SIDE)?;
        let writer = match &mut gif {
            Some(g) => g,
            None => {
                px = (w, h);
                gif.insert(rf_io::GifWriter::new(w, h, step.round() as u32).map_err(|e| ToolError::new(e.to_string(), "use a smaller scale"))?)
            }
        };
        writer.push(rgba).map_err(|e| ToolError::new(e.to_string(), "use fewer seconds or a lower fps"))?;
    }
    let gif = gif.ok_or_else(|| ToolError::new("nothing was recorded", "record at least one frame"))?;
    let frames = gif.frames();
    let gif = gif.finish().map_err(|e| ToolError::new(e.to_string(), "record at least one frame"))?;
    Ok(Recording { gif, frames, width: px.0, height: px.1, notes })
}

impl Ctx<'_> {
    pub fn prototype_record(&mut self, p: &RecordParams) -> ToolResult<RecordOut> {
        let target = crate::render::resolve_output_path(&self.dir()?, &p.path, "gif")?;
        let mut player = self.new_player(&PlayParams { start: p.start.clone(), flow: p.flow.clone() })?;
        let def = RecordOptions::default();
        let opts = RecordOptions { seconds: p.seconds.unwrap_or(def.seconds), fps: p.fps.unwrap_or(def.fps), scale: p.scale.unwrap_or(def.scale) };
        let inputs = p.inputs.as_deref().unwrap_or_default();
        if inputs.len() > 1000 {
            return Err(ToolError::new(format!("inputs has {} entries", inputs.len()), "pass at most 1000"));
        }
        let host = &mut *self.host;
        let mut render = |doc: &Document, page: NodeId, b: Rect, s: f64, m: u32| host.render_rgba(doc, page, b, s, m);
        let rec = record_gif(&mut player, opts, inputs, &mut render)?;
        std::fs::write(&target, &rec.gif).map_err(|e| ToolError::new(format!("could not write the file: {e}"), "check the folder exists and is writable"))?;
        let end = player.screen();
        Ok(RecordOut {
            path: target.display().to_string(),
            frames: rec.frames,
            width: rec.width,
            height: rec.height,
            fps: round3(opts.fps),
            bytes: rec.gif.len(),
            end_screen: player.doc().get(end).map(|n| n.name.clone()).unwrap_or_default(),
            notes: rec.notes,
        })
    }
}

#[cfg(test)]
mod tests {
    use kurbo::{Affine, Size};
    use rf_editor::Editor;
    use rf_model::{Interaction, NewNode, NodeKind, Paint, ProtoAction, Transition, Trigger};
    use serde_json::{json, Value};

    use super::*;
    use crate::{call_tool, Host, Mode};

    /// Renders red while a layer named "Next" is drawn, else blue (no GPU in CI).
    #[derive(Default)]
    struct Fake {
        player: Option<Player>,
    }

    fn shows(doc: &Document, id: NodeId, name: &str) -> bool {
        doc.get(id).is_some_and(|n| n.name == name) || doc.children(id).iter().any(|c| shows(doc, *c, name))
    }

    impl Host for Fake {
        fn player(&mut self) -> Option<&mut Option<Player>> {
            Some(&mut self.player)
        }

        fn render_rgba(&mut self, doc: &Document, page: NodeId, b: Rect, scale: f64, max: u32) -> ToolResult<(Vec<u8>, u32, u32, f64)> {
            let (w, h, s) = crate::render::image_size(b, scale, max);
            let px = if shows(doc, page, "Next") { [255, 0, 0, 255] } else { [0, 0, 255, 255] };
            Ok((px.repeat((w * h) as usize), w, h, s))
        }
    }

    /// Home goes to Next after 500 ms (instantly); Next has a button "Back" going home on click.
    fn doc() -> Document {
        let mut doc = Document::new(1);
        let page = doc.first_page();
        let home = doc.insert(page, 0, NewNode::new(NodeKind::Frame, "Home", Size::new(200.0, 100.0))).unwrap();
        let mut f = NewNode::new(NodeKind::Frame, "Next", Size::new(200.0, 100.0));
        f.transform = Affine::translate((400.0, 0.0));
        let next = doc.insert(page, 1, f).unwrap();
        let mut b = NewNode::new(NodeKind::RoundedRectangle, "Back", Size::new(50.0, 50.0));
        b.fills = vec![Paint::Solid(rf_model::Color { r: 0.0, g: 1.0, b: 0.0, a: 1.0 })];
        let back = doc.insert(next, 0, b).unwrap();
        let go = |to| ProtoAction::Navigate { to, transition: Transition::default(), preserve_scroll: false };
        doc.get_mut(home).unwrap().proto.interactions.push(Interaction { trigger: Trigger::AfterDelay { delay_ms: 500 }, actions: vec![go(next)] });
        doc.get_mut(back).unwrap().proto.interactions.push(Interaction { trigger: Trigger::Click, actions: vec![go(home)] });
        doc.get_mut(page).unwrap().proto.flows.push(rf_model::Flow { name: "Main".into(), start: home, description: String::new() });
        doc
    }

    fn run(dir: &std::path::Path, args: Value) -> (Value, bool) {
        let mut ed = Editor::new(doc());
        let before = ed.doc().clone();
        let mut host = Fake::default();
        let path = dir.join("doc.rf");
        let mut ctx = Ctx::new(&mut ed, Some(&path), &mut host);
        let out = call_tool(&mut ctx, Mode::Headless, "prototype_record", args);
        assert_eq!(ed.doc(), &before, "the document never changes");
        assert!(host.player.is_none(), "the assistant's player is left alone");
        (serde_json::from_str(out.text()).unwrap_or(Value::String(out.text().to_string())), out.is_error)
    }

    fn frame_colours(gif: &[u8]) -> Vec<[u8; 4]> {
        use image::AnimationDecoder;
        let dec = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(gif)).unwrap();
        dec.into_frames().collect_frames().unwrap().iter().map(|f| f.buffer().get_pixel(100, 50).0).collect()
    }

    #[test]
    fn records_timers_and_scripted_inputs_into_a_gif() {
        let dir = std::env::temp_dir().join(format!("rf-record-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // 1 s at 10 fps: Home for 500 ms, then Next; at 800 ms a click on Back returns Home.
        let inputs = json!([{"action":"wait","advance_ms":800},{"action":"click","x":25,"y":25}]);
        let (out, err) = run(&dir, json!({"path":"rec.gif","flow":"Main","seconds":1,"fps":10,"inputs":inputs}));
        assert!(!err, "{out}");
        assert_eq!((out["frames"].as_u64(), out["width"].as_u64(), out["height"].as_u64()), (Some(10), Some(200), Some(100)));
        assert_eq!(out["end_screen"], "Home");
        let gif = std::fs::read(dir.join("rec.gif")).unwrap();
        let red = |c: &[u8; 4]| c[0] > 200 && c[2] < 50;
        let seen: Vec<bool> = frame_colours(&gif).iter().map(red).collect();
        assert_eq!(seen, [false, false, false, false, false, true, true, true, false, false]);
        // Bad input changes nothing and writes nothing.
        for (args, needle) in [
            (json!({"path":"x.png"}), ".gif"),
            (json!({"path":"x.gif","fps":100}), "fps"),
            (json!({"path":"x.gif","flow":"Nope"}), "no flow"),
            (json!({"path":"x.gif","inputs":[{"action":"click"}]}), "inputs[0]"),
        ] {
            let (out, err) = run(&dir, args);
            assert!(err && out.to_string().contains(needle), "{needle}: {out}");
            assert!(!dir.join("x.gif").exists());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
