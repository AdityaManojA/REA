//! The `repeat` tool: N shifted copies of some nodes, with per-copy overrides, as one undo
//! step. Cheaper than N `duplicate` + `update` calls when a screen has repeated rows.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::*;

/// Most copies one repeat makes.
pub const MAX_REPEAT: u32 = 200;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RepeatOverride {
    /// Which copy, 1-based (1 = the first copy).
    pub copy: u32,
    /// Which source, 0-based index into `sources` (default 0).
    pub node: Option<u32>,
    /// Fields to change on that copy: the same as `update` takes (x, y, w, h, name, fill,
    /// text {content, ...}, ...) without `id`. x, y are absolute world values.
    pub set: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RepeatParams {
    /// 1..=50 node ids (in a batch: "$N" ids made earlier). Each copy copies all of them.
    pub sources: Vec<String>,
    /// Number of further copies, 1..=200.
    pub count: u32,
    /// Shift of each copy from the previous one (world units, default 0).
    pub dx: Option<f64>,
    pub dy: Option<f64>,
    /// Per-copy changes.
    pub overrides: Option<Vec<RepeatOverride>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Repeated {
    /// Ids of the copies: one list per copy, in the order of `sources`.
    pub copies: Vec<Vec<String>>,
    /// Union of the copies' bounds.
    pub bounds: Bounds,
}

impl Ctx<'_> {
    /// Union of the world bounds of the existing nodes among `ids`.
    pub(crate) fn union_bounds(&self, ids: &[NodeId]) -> Option<Bounds> {
        ids.iter().filter_map(|id| world_bounds(self.doc(), *id)).reduce(|a, b| a.union(b)).map(to_bounds)
    }

    pub fn repeat(&mut self, p: &RepeatParams) -> ToolResult<Repeated> {
        check_count("sources", p.sources.len(), MAX_IDS)?;
        if !(1..=MAX_REPEAT).contains(&p.count) {
            return err(format!("count is {}", p.count), format!("count must be 1..={MAX_REPEAT}; call repeat again for more"));
        }
        let dx = coord("dx", p.dx.unwrap_or(0.0))?;
        let dy = coord("dy", p.dy.unwrap_or(0.0))?;
        let mut sources = Vec::new();
        for s in &p.sources {
            let id = self.node(s, false)?;
            if sources.contains(&id) {
                return err(format!("source {s} is listed twice"), "list each source once");
            }
            sources.push(id);
        }
        for id in &sources {
            let mut cur = self.doc().get(*id).and_then(|n| n.parent);
            while let Some(a) = cur {
                if sources.contains(&a) {
                    return err(
                        format!("source {} is inside source {}", format_id(*id), format_id(a)),
                        "list the outer node only; its children are copied with it",
                    );
                }
                cur = self.doc().get(a).and_then(|n| n.parent);
            }
        }
        // Overrides are checked up front: (copy, source index, update params).
        let mut overrides: Vec<(u32, usize, Map<String, Value>)> = Vec::new();
        for (i, o) in p.overrides.iter().flatten().enumerate() {
            let at = |m: String| ToolError::new(format!("overrides[{i}]: {m}"), "see the repeat tool's schema");
            if !(1..=p.count).contains(&o.copy) {
                return Err(at(format!("copy {} is outside 1..={}", o.copy, p.count)));
            }
            let node = o.node.unwrap_or(0) as usize;
            if node >= sources.len() {
                return Err(at(format!("node {node} is outside 0..{}", sources.len())));
            }
            if o.set.contains_key("id") {
                return Err(at("set must not contain id".into()));
            }
            let mut m = o.set.clone();
            m.insert("id".into(), Value::String("0:0".into()));
            serde_json::from_value::<UpdateParams>(Value::Object(m)).map_err(|e| at(format!("set is not valid for update: {e}")))?;
            overrides.push((o.copy, node, o.set.clone()));
        }
        let mut subtree = 0;
        for id in &sources {
            let mut stack = vec![*id];
            while let Some(c) = stack.pop() {
                subtree += 1;
                stack.extend(self.doc().children(c));
            }
        }
        self.room_for(subtree * p.count as usize)?;
        let d = Vec2::new(dx - EDITOR_DUPLICATE_OFFSET, dy - EDITOR_DUPLICATE_OFFSET);
        let copies = self.edit("Repeat", |s| {
            let mut prev = sources.clone();
            let mut copies: Vec<Vec<NodeId>> = Vec::new();
            for k in 1..=p.count {
                s.select(&prev);
                s.ed.duplicate_selection();
                let made = s.ed.selection().to_vec();
                if made.len() != prev.len() || made.iter().any(|m| prev.contains(m)) {
                    return err(format!("copy {k} was not made"), "the editor is busy; retry");
                }
                if d != Vec2::ZERO {
                    s.ed.nudge(d);
                }
                for (_, node, set) in overrides.iter().filter(|(c, _, _)| *c == k) {
                    let mut m = set.clone();
                    m.insert("id".into(), Value::String(format_id(made[*node])));
                    let up: UpdateParams = serde_json::from_value(Value::Object(m))
                        .map_err(|e| ToolError::new(format!("override for copy {k}: {e}"), "see the repeat tool's schema"))?;
                    s.update(&up).map_err(|e| ToolError::new(format!("override for copy {k} failed: {}", e.message), e.hint))?;
                }
                prev.clone_from(&made);
                copies.push(made);
            }
            Ok(copies)
        })?;
        let all: Vec<NodeId> = copies.iter().flatten().copied().collect();
        let bounds = self.union_bounds(&all).unwrap_or(Bounds { x: 0.0, y: 0.0, w: 0.0, h: 0.0 });
        Ok(Repeated { copies: copies.into_iter().map(|c| c.into_iter().map(format_id).collect()).collect(), bounds })
    }
}
