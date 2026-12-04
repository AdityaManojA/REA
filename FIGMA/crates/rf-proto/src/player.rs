//! The play state machine: one page's prototype played on a working copy of the document.
//!
//! The copy is an [`Editor`] of its own, so variant changes, variable values and modes go
//! through the editor's commands and its settle pass (instances, styles, variables, auto
//! layout) exactly as on the canvas; the user's document is never touched.
//!
//! Time is explicit: [`Player::advance`] moves it on (the presenter by the clock, tests and
//! the MCP tools by steps). Coordinates are screen space: the current screen's top-left at
//! (0, 0), one unit per pixel at 100%.
//!
//! Rules:
//! - Pointer and key input go to the top-most layer with a matching trigger; layers without
//!   it let the input through to those under them. Hidden layers are not hotspots and
//!   clipping frames cut theirs. An open overlay hides the screen under it from the pointer.
//! - An instance plays the interactions of the variant it shows; an interaction set on the
//!   instance (or a layer of it) for the same trigger wins.
//! - Destinations that no longer exist are skipped silently, as are expressions that fail.
//! - Pointer input and keys first finish a transition that is still playing.

use std::collections::BTreeMap;

use kurbo::{Point, Rect, Size, Vec2};
use rf_editor::{is_screen, mode_of, variant_set, Editor, TextMeasure};
use rf_model::{
    source_of, CollectionId, Color, Document, Interaction, ModeId, NodeId, NodeKind, Overflow,
    OverlayPosition, OverlaySettings, PresentSettings, ProtoAction as Action, Transition,
    TransitionKind, Trigger, VarValue, VariableId, KEY_MODIFIERS,
};

use crate::compose::{Display, Layer, Part, Scroll, Shot};
use crate::easing::{duration_ms, progress};
use crate::expr::{self, Value};
use crate::transition::sample;

/// A press that moves this far (screen units) is a drag, not a click.
const DRAG_SLOP: f64 = 4.0;
/// How long hotspot hints show after a click that does nothing, ms.
pub const HINT_MS: f64 = 700.0;
/// Interactions nest (conditionals); deeper chains are cut off.
const MAX_DEPTH: usize = 16;

/// A screen left by navigating, to go back to.
#[derive(Debug, Clone, PartialEq)]
pub struct Visit {
    pub screen: NodeId,
    pub scroll: Scroll,
    /// How it was left (played in reverse on the way back).
    pub transition: Transition,
}

/// An open overlay.
#[derive(Debug, Clone, PartialEq)]
pub struct Overlay {
    pub frame: NodeId,
    /// Top-left in screen space.
    pub at: Vec2,
    pub settings: OverlaySettings,
    pub transition: Transition,
    serial: u64,
}

/// What a timer belongs to: it is dropped when that goes away.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Scope {
    Screen(u64),
    Overlay(u64),
}

#[derive(Debug, Clone)]
struct Timer {
    at: f64,
    scope: Scope,
    source: NodeId,
    actions: Vec<Action>,
}

/// How to undo what a hover or press did when it ends.
#[derive(Debug, Clone)]
enum Revert {
    Swap {
        instance: NodeId,
        main: NodeId,
        transition: Transition,
    },
    CloseOverlay(u64),
    Back,
}

#[derive(Debug)]
struct Press {
    start: Point,
    last: Point,
    hits: Vec<NodeId>,
    moved: bool,
    /// Something reacted to the press (no hotspot hints then).
    reacted: bool,
    reverts: Vec<Revert>,
    scroll_frame: Option<NodeId>,
}

/// The visible state before a transition, drawn as its outgoing side.
struct Snap {
    doc: Document,
    screen: NodeId,
    overlays: Vec<Overlay>,
    scroll: Scroll,
}

enum AnimKind {
    /// A new screen (navigate, back).
    Screen,
    OverlayIn(u64),
    OverlayOut(Overlay),
    /// A variant change in the screen (`None`) or in an overlay.
    Change(Option<u64>),
    /// Scroll offsets moving from the snapshot's.
    Scroll,
}

struct Anim {
    from: Snap,
    kind: AnimKind,
    transition: Transition,
    start: f64,
    duration: f64,
    /// Played backwards (back, closing an overlay, a hover or press ending).
    reverse: bool,
}

/// One page's prototype, playing.
pub struct Player {
    original: Document,
    start: NodeId,
    ed: Editor,
    page: NodeId,
    settings: PresentSettings,
    screen: NodeId,
    history: Vec<Visit>,
    overlays: Vec<Overlay>,
    scroll: Scroll,
    now: f64,
    epoch: u64,
    serial: u64,
    timers: Vec<Timer>,
    anim: Option<Anim>,
    entered: Vec<NodeId>,
    hover: Option<(NodeId, Vec<Revert>)>,
    press: Option<Press>,
    links: Vec<String>,
    hint_at: Option<f64>,
    display: Option<Display>,
}

/// Where a page's prototype starts: `preferred` when it is a top-level frame of the page,
/// else the first flow's start, else the first top-level frame.
pub fn start_of(doc: &Document, page: NodeId, preferred: Option<NodeId>) -> Option<NodeId> {
    let on_page =
        |id: NodeId| is_screen(doc, id) && doc.get(id).and_then(|n| n.parent) == Some(page);
    if let Some(p) = preferred.filter(|p| on_page(*p)) {
        return Some(p);
    }
    let flows = doc
        .get(page)
        .map(|n| n.proto.flows.as_slice())
        .unwrap_or_default();
    if let Some(f) = flows.iter().find(|f| on_page(f.start)) {
        return Some(f.start);
    }
    doc.children(page).iter().copied().find(|c| on_page(*c))
}

/// Canonical form of a key or combination: modifiers in `KEY_MODIFIERS` order, a single
/// letter upper case, common aliases spelled out (`Esc` → `Escape`, `Left` → `ArrowLeft`).
pub fn normalize_key(key: &str) -> String {
    let mut parts: Vec<&str> = key.split('+').map(str::trim).collect();
    let name = match parts.pop() {
        Some("") if key.ends_with('+') => "+",
        Some(n) => n,
        None => "",
    };
    let mut mods: Vec<&str> = Vec::new();
    for m in KEY_MODIFIERS {
        let alias = |p: &&str| {
            p.eq_ignore_ascii_case(m)
                || (m == "Ctrl" && p.eq_ignore_ascii_case("Control"))
                || (m == "Meta"
                    && (p.eq_ignore_ascii_case("Cmd") || p.eq_ignore_ascii_case("Super")))
        };
        if parts.iter().any(alias) {
            mods.push(m);
        }
    }
    let lower = name.to_ascii_lowercase();
    let name = match lower.as_str() {
        "esc" => "Escape".to_string(),
        "left" | "arrowleft" => "ArrowLeft".into(),
        "right" | "arrowright" => "ArrowRight".into(),
        "up" | "arrowup" => "ArrowUp".into(),
        "down" | "arrowdown" => "ArrowDown".into(),
        "return" | "enter" => "Enter".into(),
        " " | "space" | "spacebar" => "Space".into(),
        _ if name.chars().count() == 1 => name.to_uppercase(),
        _ => {
            let mut c = name.chars();
            c.next().map_or(String::new(), |f| {
                f.to_uppercase()
                    .chain(c.flat_map(char::to_lowercase))
                    .collect()
            })
        }
    };
    mods.push(&name);
    mods.join("+")
}

fn same_trigger(a: &Trigger, b: &Trigger) -> bool {
    match (a, b) {
        (Trigger::Key { key: x }, Trigger::Key { key: y }) => normalize_key(x) == normalize_key(y),
        _ => std::mem::discriminant(a) == std::mem::discriminant(b),
    }
}

/// The interactions node `id` plays: its own, then (for triggers it has none for) those of
/// the main component layer it mirrors, and so on outward.
pub fn interactions(doc: &Document, id: NodeId) -> Vec<Interaction> {
    let mut out: Vec<Interaction> = Vec::new();
    let mut cur = Some(id);
    for _ in 0..MAX_DEPTH {
        let Some(n) = cur.and_then(|c| doc.get(c)) else {
            break;
        };
        for i in &n.proto.interactions {
            if !out.iter().any(|o| same_trigger(&o.trigger, &i.trigger)) {
                out.push(i.clone());
            }
        }
        cur = source_of(doc, n.id);
    }
    out
}

/// The scroll limits of frame `id`: how far its content reaches past its size, per axis it
/// scrolls on.
fn max_scroll(doc: &Document, id: NodeId) -> Vec2 {
    let Some(n) = doc.get(id).filter(|n| n.kind == NodeKind::Frame) else {
        return Vec2::ZERO;
    };
    let content = n
        .children
        .iter()
        .filter_map(|c| doc.get(*c).filter(|c| c.visible))
        .map(|c| {
            c.transform
                .transform_rect_bbox(Rect::from_origin_size(Point::ZERO, c.size))
        })
        .fold(Rect::ZERO, |a, b| a.union(b));
    let (x, y) = (
        (content.x1 - n.size.width).max(0.0),
        (content.y1 - n.size.height).max(0.0),
    );
    match n.proto.overflow {
        Overflow::None => Vec2::ZERO,
        Overflow::Horizontal => Vec2::new(x, 0.0),
        Overflow::Vertical => Vec2::new(0.0, y),
        Overflow::Both => Vec2::new(x, y),
    }
}

fn clamp_scroll(v: Vec2, max: Vec2) -> Vec2 {
    Vec2::new(v.x.clamp(0.0, max.x), v.y.clamp(0.0, max.y))
}

impl Player {
    /// Plays page `page` of `doc` from top-level frame `start`. `measure` lays out text after
    /// variant changes and variable changes (as the app's editor does).
    pub fn new(
        doc: &Document,
        page: NodeId,
        start: NodeId,
        measure: Option<TextMeasure>,
    ) -> Result<Player, String> {
        if !doc.is_page(page) {
            return Err("no such page".into());
        }
        if !is_screen(doc, start) || doc.get(start).and_then(|n| n.parent) != Some(page) {
            return Err("the prototype starts from a top-level frame of the page".into());
        }
        let mut ed = Editor::new(doc.clone());
        if let Some(m) = measure {
            ed.set_text_measure(m);
        }
        let settings = doc
            .get(page)
            .and_then(|n| n.proto.settings.clone())
            .unwrap_or(PresentSettings {
                device: None,
                background: None,
                hotspot_hints: true,
            });
        let mut p = Player {
            original: doc.clone(),
            start,
            ed,
            page,
            settings,
            screen: start,
            history: Vec::new(),
            overlays: Vec::new(),
            scroll: Scroll::new(),
            now: 0.0,
            epoch: 0,
            serial: 0,
            timers: Vec::new(),
            anim: None,
            entered: Vec::new(),
            hover: None,
            press: None,
            links: Vec::new(),
            hint_at: None,
            display: None,
        };
        p.arm(start, Scope::Screen(0), 0.0);
        Ok(p)
    }

    /// Starts again from the same frame with the document as it was: empty history, no
    /// overlays, variables back to the document's. The clock keeps running.
    pub fn restart(&mut self) {
        self.restart_from(self.start);
    }

    /// [`Player::restart`] from another top-level frame of the page (ignored if it is not one).
    pub fn restart_from(&mut self, start: NodeId) {
        let doc = self.original.clone();
        let start =
            if is_screen(&doc, start) && doc.get(start).and_then(|n| n.parent) == Some(self.page) {
                start
            } else {
                self.start
            };
        self.ed.replace_document(doc);
        self.start = start;
        self.screen = start;
        self.history.clear();
        self.overlays.clear();
        self.scroll.clear();
        self.epoch += 1;
        self.timers.clear();
        self.anim = None;
        self.entered.clear();
        self.hover = None;
        self.press = None;
        self.hint_at = None;
        self.dirty();
        self.arm(start, Scope::Screen(self.epoch), 0.0);
    }

    // ---- reading ----

    /// The working copy, with the play state's variants, variables and modes.
    pub fn doc(&self) -> &Document {
        self.ed.doc()
    }

    pub fn page(&self) -> NodeId {
        self.page
    }

    pub fn settings(&self) -> &PresentSettings {
        &self.settings
    }

    pub fn screen(&self) -> NodeId {
        self.screen
    }

    /// The size of the current screen.
    pub fn screen_size(&self) -> Size {
        self.doc().get(self.screen).map_or(Size::ZERO, |n| n.size)
    }

    pub fn history(&self) -> &[Visit] {
        &self.history
    }

    /// Bottom to top.
    pub fn overlays(&self) -> &[Overlay] {
        &self.overlays
    }

    pub fn scroll(&self) -> &Scroll {
        &self.scroll
    }

    /// Milliseconds since the prototype started.
    pub fn now(&self) -> f64 {
        self.now
    }

    pub fn is_animating(&self) -> bool {
        self.anim.is_some()
    }

    /// When something next happens without input (a transition is playing: now; a timer;
    /// the end of the hotspot hints), in the player's clock.
    pub fn next_wake(&self) -> Option<f64> {
        if self.anim.is_some() {
            return Some(self.now);
        }
        let timer = self.timers.iter().map(|t| t.at).reduce(f64::min);
        let hint = self.hint_at.map(|t| t + HINT_MS).filter(|t| *t > self.now);
        [timer, hint].into_iter().flatten().reduce(f64::min)
    }

    /// Links opened since the last call (the host decides what to do with them).
    pub fn take_links(&mut self) -> Vec<String> {
        std::mem::take(&mut self.links)
    }

    /// Hotspot hints are showing (a click just hit nothing).
    pub fn hints_showing(&self) -> bool {
        self.hint_at.is_some_and(|t| self.now - t < HINT_MS)
    }

    /// Screen-space bounds of every visible layer on screen that has an interaction.
    pub fn hotspots(&mut self) -> Vec<Rect> {
        let ids = self.visible_ids();
        let doc = self.ed.doc().clone();
        let d = self.display();
        ids.into_iter()
            .filter(|id| !interactions(&doc, *id).is_empty())
            .filter_map(|id| d.bounds_of(id))
            .collect()
    }

    /// The play ids of the visible layers of the screen and overlays.
    fn visible_ids(&self) -> Vec<NodeId> {
        let mut out = Vec::new();
        let roots = std::iter::once(self.screen).chain(self.overlays.iter().map(|o| o.frame));
        for r in roots {
            self.walk_visible(r, &mut out);
        }
        out
    }

    fn walk_visible(&self, root: NodeId, out: &mut Vec<NodeId>) {
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            let Some(n) = self.doc().get(id).filter(|n| n.visible) else {
                continue;
            };
            out.push(id);
            stack.extend(n.children.iter().rev());
        }
    }

    /// The value of variable `id` in play, in `mode` (`None`: the mode the current screen uses).
    pub fn variable_value(&self, id: VariableId, mode: Option<ModeId>) -> Option<VarValue> {
        let (c, v) = self.doc().data().variable(id)?;
        let m = mode.or_else(|| mode_of(self.doc(), self.screen, c))?;
        v.values.get(&m).cloned()
    }

    /// The mode collection `id` uses on the current screen.
    pub fn mode(&self, id: CollectionId) -> Option<ModeId> {
        mode_of(self.doc(), self.screen, self.doc().data().collection(id)?)
    }

    /// What is on screen when no transition plays: input meets this.
    pub fn display(&mut self) -> &Display {
        if self.display.is_none() {
            let mut parts = Vec::new();
            self.settled_parts(&mut parts);
            let d = Display::new(&parts);
            self.display = Some(d);
        }
        self.display.as_ref().expect("just built")
    }

    /// What is drawn now (mid-transition included), above `under` (device bodies and the like).
    pub fn frame(&self, under: &[(Rect, f64, Color)]) -> Display {
        let mut parts: Vec<Part<'_>> = under
            .iter()
            .map(|(rect, radius, color)| Part::Rect {
                rect: *rect,
                radius: *radius,
                color: *color,
            })
            .collect();
        let Some(a) = &self.anim else {
            self.settled_parts(&mut parts);
            return Display::new(&parts);
        };
        let size = self.screen_size();
        let p = progress(a.transition.easing, self.now - a.start, a.duration);
        let pe = if a.reverse { 1.0 - p } else { p };
        let s = sample(a.transition.kind, a.transition.direction, pe, size);
        let doc = self.doc();
        let shot = |doc, root, at: Vec2, opacity: f64, scroll| Shot {
            doc,
            root,
            at,
            opacity,
            scroll,
        };
        let lerped: Scroll;
        match &a.kind {
            AnimKind::Screen => {
                // Forward: snapshot → current. Back: current is where it returns to.
                let (fd, fr, fs, td, tr, ts) = if a.reverse {
                    (
                        doc,
                        self.screen,
                        &self.scroll,
                        &a.from.doc,
                        a.from.screen,
                        &a.from.scroll,
                    )
                } else {
                    (
                        &a.from.doc,
                        a.from.screen,
                        &a.from.scroll,
                        doc,
                        self.screen,
                        &self.scroll,
                    )
                };
                if a.transition.kind == TransitionKind::SmartAnimate {
                    parts.push(Part::Smart {
                        from: shot(fd, fr, Vec2::ZERO, 1.0, fs),
                        to: shot(td, tr, Vec2::ZERO, 1.0, ts),
                        p: pe,
                        layer: Layer::Screen,
                    });
                } else {
                    let from = Part::Ghost(shot(fd, fr, s.from.offset, s.from.opacity, fs));
                    let to = Part::Ghost(shot(td, tr, s.to.offset, s.to.opacity, ts));
                    if s.to_on_top {
                        parts.extend([from, to]);
                    } else {
                        parts.extend([to, from]);
                    }
                }
                // Overlays still open (back from a screen whose overlays were kept: none today).
                self.overlay_parts(&mut parts, &self.scroll, None, None);
            }
            AnimKind::OverlayIn(serial) => {
                parts.push(Part::Frame(
                    shot(doc, self.screen, Vec2::ZERO, 1.0, &self.scroll),
                    Layer::Screen,
                ));
                let fade = if a.transition.kind == TransitionKind::SmartAnimate {
                    pe.clamp(0.0, 1.0)
                } else {
                    s.to.opacity
                };
                let offset = if a.transition.kind == TransitionKind::SmartAnimate {
                    Vec2::ZERO
                } else {
                    s.to.offset
                };
                self.overlay_parts(
                    &mut parts,
                    &self.scroll,
                    Some((*serial, offset, fade)),
                    None,
                );
            }
            AnimKind::OverlayOut(o) => {
                parts.push(Part::Frame(
                    shot(doc, self.screen, Vec2::ZERO, 1.0, &self.scroll),
                    Layer::Screen,
                ));
                self.overlay_parts(&mut parts, &self.scroll, None, None);
                let (offset, fade) = if a.transition.kind == TransitionKind::SmartAnimate {
                    (Vec2::ZERO, pe.clamp(0.0, 1.0))
                } else {
                    (s.to.offset, s.to.opacity)
                };
                if let Some(bg) = o.settings.background {
                    parts.push(Part::Rect {
                        rect: Rect::from_origin_size(Point::ZERO, size),
                        radius: 0.0,
                        color: Color {
                            a: bg.a * fade as f32,
                            ..bg
                        },
                    });
                }
                parts.push(Part::Ghost(shot(
                    &a.from.doc,
                    o.frame,
                    o.at + offset,
                    fade,
                    &a.from.scroll,
                )));
            }
            AnimKind::Change(target) => {
                let from_overlay = |serial| a.from.overlays.iter().find(|o| o.serial == serial);
                match target {
                    None => {
                        change_parts(
                            &mut parts,
                            &a.transition,
                            shot(&a.from.doc, a.from.screen, Vec2::ZERO, 1.0, &a.from.scroll),
                            shot(doc, self.screen, Vec2::ZERO, 1.0, &self.scroll),
                            pe,
                            Layer::Screen,
                        );
                        self.overlay_parts(&mut parts, &self.scroll, None, None);
                    }
                    Some(serial) => {
                        parts.push(Part::Frame(
                            shot(doc, self.screen, Vec2::ZERO, 1.0, &self.scroll),
                            Layer::Screen,
                        ));
                        let replace = from_overlay(*serial)
                            .map(|o| (*serial, &a.from.doc, o, &a.from.scroll, &a.transition, pe));
                        self.overlay_parts(&mut parts, &self.scroll, None, replace);
                    }
                }
            }
            AnimKind::Scroll => {
                let keys: Vec<NodeId> = a
                    .from
                    .scroll
                    .keys()
                    .chain(self.scroll.keys())
                    .copied()
                    .collect();
                lerped = keys
                    .into_iter()
                    .map(|k| {
                        let (f, t) = (
                            a.from.scroll.get(&k).copied().unwrap_or_default(),
                            self.scroll.get(&k).copied().unwrap_or_default(),
                        );
                        (k, f + (t - f) * pe)
                    })
                    .collect();
                parts.push(Part::Frame(
                    shot(doc, self.screen, Vec2::ZERO, 1.0, &lerped),
                    Layer::Screen,
                ));
                self.overlay_parts(&mut parts, &lerped, None, None);
            }
        }
        Display::new(&parts)
    }

    fn settled_parts<'a>(&'a self, parts: &mut Vec<Part<'a>>) {
        parts.push(Part::Frame(
            Shot {
                doc: self.doc(),
                root: self.screen,
                at: Vec2::ZERO,
                opacity: 1.0,
                scroll: &self.scroll,
            },
            Layer::Screen,
        ));
        self.overlay_parts(parts, &self.scroll, None, None);
    }

    /// The overlays with their backgrounds; `entering`: (serial, offset, opacity) of one
    /// on its way in; `changing`: one whose variant change plays from another document.
    #[allow(clippy::type_complexity)]
    fn overlay_parts<'a>(
        &'a self,
        parts: &mut Vec<Part<'a>>,
        scroll: &'a Scroll,
        entering: Option<(u64, Vec2, f64)>,
        changing: Option<(
            u64,
            &'a Document,
            &'a Overlay,
            &'a Scroll,
            &'a Transition,
            f64,
        )>,
    ) {
        let size = self.screen_size();
        for (i, o) in self.overlays.iter().enumerate() {
            let (offset, fade) = match entering {
                Some((s, off, f)) if s == o.serial => (off, f),
                _ => (Vec2::ZERO, 1.0),
            };
            if let Some(bg) = o.settings.background {
                parts.push(Part::Rect {
                    rect: Rect::from_origin_size(Point::ZERO, size),
                    radius: 0.0,
                    color: Color {
                        a: bg.a * fade as f32,
                        ..bg
                    },
                });
            }
            let shot = Shot {
                doc: self.doc(),
                root: o.frame,
                at: o.at + offset,
                opacity: fade,
                scroll,
            };
            match changing {
                Some((s, fd, fo, fs, t, p)) if s == o.serial => {
                    change_parts(
                        parts,
                        t,
                        Shot {
                            doc: fd,
                            root: fo.frame,
                            at: fo.at,
                            opacity: 1.0,
                            scroll: fs,
                        },
                        shot,
                        p,
                        Layer::Overlay(i),
                    );
                }
                _ => parts.push(Part::Frame(shot, Layer::Overlay(i))),
            }
        }
    }

    // ---- input ----

    /// Moves the clock on by `ms`, firing the timers that come due on the way and ending a
    /// transition that has played out.
    pub fn advance(&mut self, ms: f64) {
        let end = self.now + ms.max(0.0);
        loop {
            let next = self
                .timers
                .iter()
                .enumerate()
                .filter(|(_, t)| t.at <= end)
                .min_by(|a, b| a.1.at.total_cmp(&b.1.at))
                .map(|(i, _)| i);
            let Some(i) = next else { break };
            let t = self.timers.remove(i);
            self.now = self.now.max(t.at);
            self.end_anim_if_done();
            if self.scope_alive(t.scope) {
                self.run(t.source, &t.actions, &mut Vec::new(), 0);
                self.compact();
            }
        }
        self.now = end;
        self.end_anim_if_done();
        if self.hint_at.is_some_and(|t| self.now - t >= HINT_MS) {
            self.hint_at = None;
        }
    }

    fn end_anim_if_done(&mut self) {
        if self
            .anim
            .as_ref()
            .is_some_and(|a| self.now >= a.start + a.duration)
        {
            self.anim = None;
        }
    }

    /// Ends a transition that is playing (input arrived).
    fn finish(&mut self) {
        self.anim = None;
    }

    pub fn pointer_move(&mut self, p: Point) {
        if self.anim.is_some() {
            return;
        }
        if let Some(press) = &mut self.press {
            let delta = press.last - p;
            press.last = p;
            if !press.moved && (p - press.start).hypot() > DRAG_SLOP {
                press.moved = true;
                let hits = press.hits.clone();
                if let Some((id, i)) = self.find(&hits, |t| matches!(t, Trigger::Drag)) {
                    let mut rv = Vec::new();
                    self.run(id, &i.actions, &mut rv, 0);
                    self.compact();
                    if let Some(press) = &mut self.press {
                        press.reacted = true;
                        press.scroll_frame = None;
                    }
                    return;
                }
                if let Some(press) = &mut self.press {
                    let total = press.start - p;
                    if let Some(f) = press.scroll_frame {
                        self.scroll_by(f, total);
                    }
                }
                return;
            }
            if press.moved {
                if let Some(f) = press.scroll_frame {
                    self.scroll_by(f, delta);
                }
            }
            return;
        }
        self.hover_at(p);
    }

    fn hover_at(&mut self, p: Point) {
        let hits = self.display().hits(p);
        let left: Vec<NodeId> = self
            .entered
            .iter()
            .copied()
            .filter(|h| !hits.contains(h))
            .collect();
        let came: Vec<NodeId> = hits
            .iter()
            .copied()
            .filter(|h| !self.entered.contains(h))
            .collect();
        self.entered = hits.clone();
        if let Some((id, i)) = self.find(&left, |t| matches!(t, Trigger::MouseLeave { .. })) {
            self.fire(id, &i);
        }
        if let Some((id, i)) = self.find(&came, |t| matches!(t, Trigger::MouseEnter { .. })) {
            self.fire(id, &i);
        }
        if self
            .hover
            .as_ref()
            .is_some_and(|(id, _)| !hits.contains(id))
        {
            if let Some((_, rv)) = self.hover.take() {
                self.revert(rv);
            }
        }
        if self.hover.is_none() {
            let hits = self.display().hits(p);
            if let Some((id, i)) = self.find(&hits, |t| matches!(t, Trigger::Hover)) {
                let mut rv = Vec::new();
                self.run(id, &i.actions, &mut rv, 0);
                self.compact();
                self.hover = Some((id, rv));
            }
        }
    }

    pub fn pointer_down(&mut self, p: Point) {
        self.finish();
        self.press = None;
        if let Some(close) = self.overlays.last().map(|o| o.settings.close_on_outside) {
            let inside =
                self.display().layer_at(p) == Some(Layer::Overlay(self.overlays.len() - 1));
            if !inside && close {
                let i = self.overlays.len() - 1;
                self.close_overlay(i);
                self.compact();
                return;
            }
        }
        let hits = self.display().hits(p);
        let mut reacted = false;
        if let Some((id, i)) = self.find(&hits, |t| matches!(t, Trigger::MouseDown { .. })) {
            reacted = true;
            self.fire(id, &i);
        }
        let mut reverts = Vec::new();
        if let Some((id, i)) = self.find(&hits, |t| matches!(t, Trigger::Press)) {
            reacted = true;
            self.run(id, &i.actions, &mut reverts, 0);
            self.compact();
        }
        let doc = self.doc();
        let scroll_frame = hits
            .iter()
            .copied()
            .find(|h| max_scroll(doc, *h) != Vec2::ZERO);
        self.press = Some(Press {
            start: p,
            last: p,
            hits,
            moved: false,
            reacted,
            reverts,
            scroll_frame,
        });
    }

    pub fn pointer_up(&mut self, p: Point) {
        self.finish();
        let Some(press) = self.press.take() else {
            return;
        };
        let mut reacted = press.reacted;
        if !press.reverts.is_empty() {
            self.revert(press.reverts);
            reacted = true;
        }
        let hits = self.display().hits(p);
        if let Some((id, i)) = self.find(&hits, |t| matches!(t, Trigger::MouseUp { .. })) {
            reacted = true;
            self.fire(id, &i);
        }
        if !press.moved {
            if let Some((id, i)) = self.find(&press.hits, |t| matches!(t, Trigger::Click)) {
                reacted = true;
                self.run(id, &i.actions, &mut Vec::new(), 0);
                self.compact();
            }
            if !reacted && self.settings.hotspot_hints {
                self.hint_at = Some(self.now);
            }
        }
        self.hover_at(p);
    }

    /// A click (press and release without moving) at `p`.
    pub fn click(&mut self, p: Point) {
        self.pointer_move(p);
        self.pointer_down(p);
        self.pointer_up(p);
    }

    /// The wheel at `p`: content moves by `delta` (positive: further down / right). The
    /// top-most scrolling frame under the pointer that can move that way takes it.
    pub fn wheel(&mut self, p: Point, delta: Vec2) -> bool {
        self.finish();
        let hits = self.display().hits(p);
        let doc = self.doc();
        let can = |id: NodeId| {
            let max = max_scroll(doc, id);
            let off = self.scroll.get(&id).copied().unwrap_or_default();
            (delta.x > 0.0 && off.x < max.x)
                || (delta.x < 0.0 && off.x > 0.0)
                || (delta.y > 0.0 && off.y < max.y)
                || (delta.y < 0.0 && off.y > 0.0)
        };
        match hits.iter().copied().find(|h| can(*h)) {
            Some(f) => {
                self.scroll_by(f, delta);
                true
            }
            None => false,
        }
    }

    /// A key or combination (`"Shift+K"`, `"ArrowRight"`): the top-most layer with a matching
    /// key trigger in the top overlay, else lower overlays, else the screen. True when one ran.
    pub fn key(&mut self, key: &str) -> bool {
        self.finish();
        let want = normalize_key(key);
        let roots: Vec<NodeId> = std::iter::once(self.screen)
            .chain(self.overlays.iter().map(|o| o.frame))
            .collect();
        for root in roots.into_iter().rev() {
            let mut ids = Vec::new();
            self.walk_visible(root, &mut ids);
            ids.reverse();
            if let Some((id, i)) = self.find(
                &ids,
                |t| matches!(t, Trigger::Key { key } if normalize_key(key) == want),
            ) {
                self.run(id, &i.actions, &mut Vec::new(), 0);
                self.compact();
                return true;
            }
        }
        false
    }

    // ---- running actions ----

    /// The first of `ids` (front to back) with an interaction whose trigger matches.
    fn find(
        &self,
        ids: &[NodeId],
        want: impl Fn(&Trigger) -> bool,
    ) -> Option<(NodeId, Interaction)> {
        ids.iter().find_map(|id| {
            interactions(self.doc(), *id)
                .into_iter()
                .find(|i| want(&i.trigger))
                .map(|i| (*id, i))
        })
    }

    /// Runs a mouse trigger's actions now or after its delay.
    fn fire(&mut self, id: NodeId, i: &Interaction) {
        let delay = match i.trigger {
            Trigger::MouseEnter { delay_ms }
            | Trigger::MouseLeave { delay_ms }
            | Trigger::MouseDown { delay_ms }
            | Trigger::MouseUp { delay_ms } => delay_ms,
            _ => 0,
        };
        if delay == 0 {
            self.run(id, &i.actions, &mut Vec::new(), 0);
            self.compact();
        } else {
            let scope = self.scope_of(id);
            self.timers.push(Timer {
                at: self.now + f64::from(delay),
                scope,
                source: id,
                actions: i.actions.clone(),
            });
        }
    }

    /// The overlay (or screen) layer `id` is in.
    fn scope_of(&self, id: NodeId) -> Scope {
        let doc = self.doc();
        let mut cur = Some(id);
        while let Some(c) = cur {
            if let Some(o) = self.overlays.iter().find(|o| o.frame == c) {
                return Scope::Overlay(o.serial);
            }
            cur = doc.get(c).and_then(|n| n.parent);
        }
        Scope::Screen(self.epoch)
    }

    fn scope_alive(&self, s: Scope) -> bool {
        match s {
            Scope::Screen(e) => e == self.epoch,
            Scope::Overlay(serial) => self.overlays.iter().any(|o| o.serial == serial),
        }
    }

    /// Starts the after-delay timers of `root`'s visible layers, counted from `from_ms` after now.
    fn arm(&mut self, root: NodeId, scope: Scope, from_ms: f64) {
        let mut ids = Vec::new();
        self.walk_visible(root, &mut ids);
        for id in ids {
            for i in interactions(self.doc(), id) {
                if let Trigger::AfterDelay { delay_ms } = i.trigger {
                    self.timers.push(Timer {
                        at: self.now + from_ms + f64::from(delay_ms),
                        scope,
                        source: id,
                        actions: i.actions,
                    });
                }
            }
        }
    }

    /// Something changed: what is on screen must be composed again.
    fn dirty(&mut self) {
        self.display = None;
    }

    /// Drops the working copy's undo history (it only grows during play).
    fn compact(&mut self) {
        if self.ed.can_undo() {
            let doc = self.ed.doc().clone();
            self.ed.replace_document(doc);
        }
        self.timers.retain(|t| match t.scope {
            Scope::Screen(e) => e == self.epoch,
            Scope::Overlay(s) => self.overlays.iter().any(|o| o.serial == s),
        });
    }

    fn snap(&self) -> Snap {
        Snap {
            doc: self.doc().clone(),
            screen: self.screen,
            overlays: self.overlays.clone(),
            scroll: self.scroll.clone(),
        }
    }

    fn animate(&mut self, from: Snap, kind: AnimKind, transition: Transition, reverse: bool) {
        let duration = duration_ms(&transition);
        self.anim = (duration > 0.0).then_some(Anim {
            from,
            kind,
            transition,
            start: self.now,
            duration,
            reverse,
        });
        self.dirty();
    }

    /// Runs `actions` as layer `source`'s; what a hover or press must undo goes to `reverts`.
    fn run(&mut self, source: NodeId, actions: &[Action], reverts: &mut Vec<Revert>, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        for a in actions {
            match a {
                Action::Navigate {
                    to,
                    transition,
                    preserve_scroll,
                } => {
                    if self.navigate(*to, *transition, *preserve_scroll) {
                        reverts.push(Revert::Back);
                    }
                }
                Action::Back => self.back(),
                Action::ScrollTo {
                    to,
                    transition,
                    offset,
                } => self.scroll_to(*to, *transition, Vec2::new(offset[0], offset[1])),
                Action::OpenLink { url } => self.links.push(url.clone()),
                Action::OpenOverlay {
                    to,
                    transition,
                    overlay,
                } => {
                    if let Some(serial) =
                        self.open_overlay(source, *to, *transition, *overlay, None)
                    {
                        reverts.push(Revert::CloseOverlay(serial));
                    }
                }
                Action::SwapOverlay { to, transition } => {
                    let top = self.overlays.last().cloned();
                    let settings = top
                        .as_ref()
                        .map_or_else(OverlaySettings::default, |o| o.settings);
                    if is_screen(self.doc(), *to) {
                        if let Some(top) = top {
                            self.overlays.pop();
                            self.dirty();
                            self.open_overlay(source, *to, *transition, settings, Some(top.at));
                        } else {
                            self.open_overlay(source, *to, *transition, settings, None);
                        }
                    }
                }
                Action::CloseOverlay => {
                    let mine = match self.scope_of(source) {
                        Scope::Overlay(s) => self.overlays.iter().position(|o| o.serial == s),
                        Scope::Screen(_) => None,
                    };
                    if let Some(i) = mine.or(self.overlays.len().checked_sub(1)) {
                        self.close_overlay(i);
                    }
                }
                Action::ChangeTo { to, transition } => {
                    if let Some(r) = self.change_to(source, *to, *transition) {
                        reverts.push(r);
                    }
                }
                Action::SetVariable { variable, value } => {
                    self.set_variable(source, *variable, &value.0)
                }
                Action::SetVariableMode { collection, mode } => self.set_mode(*collection, *mode),
                Action::Conditional { branches } => {
                    let branch = branches.iter().find(|b| match &b.condition {
                        None => true,
                        Some(c) => matches!(self.eval(source, &c.0), Ok(Value::Bool(true))),
                    });
                    if let Some(b) = branch {
                        let acts = b.actions.clone();
                        self.run(source, &acts, reverts, depth + 1);
                    }
                }
            }
        }
    }

    fn revert(&mut self, reverts: Vec<Revert>) {
        for r in reverts.into_iter().rev() {
            match r {
                Revert::Swap {
                    instance,
                    main,
                    transition,
                } => {
                    if self.doc().get(instance).is_some() {
                        self.swap(instance, main, transition);
                    }
                }
                Revert::CloseOverlay(serial) => {
                    if let Some(i) = self.overlays.iter().position(|o| o.serial == serial) {
                        self.close_overlay(i);
                    }
                }
                Revert::Back => self.back(),
            }
        }
        self.compact();
    }

    /// Evaluates `expr` where layer `source` is: variables read the modes it uses.
    pub fn eval(&self, source: NodeId, expr: &str) -> Result<Value, String> {
        let doc = self.doc();
        let at = if doc.get(source).is_some() {
            source
        } else {
            self.screen
        };
        expr::evaluate(expr, doc, &|c| mode_of(doc, at, c))
    }

    fn navigate(&mut self, to: NodeId, transition: Transition, preserve_scroll: bool) -> bool {
        if !is_screen(self.doc(), to)
            || self.doc().get(to).and_then(|n| n.parent) != Some(self.page)
        {
            return false;
        }
        let from = self.snap();
        let kept = self.scroll.get(&self.screen).copied();
        self.history.push(Visit {
            screen: self.screen,
            scroll: std::mem::take(&mut self.scroll),
            transition,
        });
        self.overlays.clear();
        self.screen = to;
        if let Some(off) = kept.filter(|_| preserve_scroll) {
            let max = max_scroll(self.doc(), to);
            self.scroll.insert(to, clamp_scroll(off, max));
        }
        self.new_screen();
        self.animate(from, AnimKind::Screen, transition, false);
        let d = duration_ms(&transition);
        self.arm(to, Scope::Screen(self.epoch), d);
        true
    }

    fn new_screen(&mut self) {
        self.epoch += 1;
        self.timers
            .retain(|t| matches!(t.scope, Scope::Screen(e) if e == self.epoch));
        self.entered.clear();
        self.hover = None;
    }

    /// Closes the top overlay, else returns to the previous screen (its transition reversed).
    pub fn back(&mut self) {
        if !self.overlays.is_empty() {
            self.close_overlay(self.overlays.len() - 1);
            return;
        }
        let Some(v) = self.history.pop() else { return };
        if self.doc().get(v.screen).is_none() {
            return;
        }
        let from = self.snap();
        self.screen = v.screen;
        self.scroll = v.scroll;
        self.new_screen();
        self.animate(from, AnimKind::Screen, v.transition, true);
        let d = duration_ms(&v.transition);
        self.arm(self.screen, Scope::Screen(self.epoch), d);
    }

    fn overlay_at(&mut self, source: NodeId, size: Size, pos: OverlayPosition) -> Vec2 {
        let s = self.screen_size();
        let (cx, right) = ((s.width - size.width) / 2.0, s.width - size.width);
        let (cy, bottom) = ((s.height - size.height) / 2.0, s.height - size.height);
        match pos {
            OverlayPosition::Center => Vec2::new(cx, cy),
            OverlayPosition::TopLeft => Vec2::ZERO,
            OverlayPosition::TopCenter => Vec2::new(cx, 0.0),
            OverlayPosition::TopRight => Vec2::new(right, 0.0),
            OverlayPosition::BottomLeft => Vec2::new(0.0, bottom),
            OverlayPosition::BottomCenter => Vec2::new(cx, bottom),
            OverlayPosition::BottomRight => Vec2::new(right, bottom),
            OverlayPosition::Manual { offset } => {
                let origin = self
                    .display()
                    .bounds_of(source)
                    .map_or(Vec2::ZERO, |b| b.origin().to_vec2());
                origin + Vec2::new(offset[0], offset[1])
            }
        }
    }

    fn open_overlay(
        &mut self,
        source: NodeId,
        to: NodeId,
        transition: Transition,
        settings: OverlaySettings,
        at: Option<Vec2>,
    ) -> Option<u64> {
        let size = self
            .doc()
            .get(to)
            .filter(|_| is_screen(self.doc(), to))?
            .size;
        // A swapped-in overlay keeps a manual place; presets are worked out for its size.
        let at = match at {
            Some(a) if matches!(settings.position, OverlayPosition::Manual { .. }) => a,
            _ => self.overlay_at(source, size, settings.position),
        };
        self.serial += 1;
        let serial = self.serial;
        let from = self.snap();
        self.overlays.push(Overlay {
            frame: to,
            at,
            settings,
            transition,
            serial,
        });
        self.animate(from, AnimKind::OverlayIn(serial), transition, false);
        self.arm(to, Scope::Overlay(serial), duration_ms(&transition));
        Some(serial)
    }

    fn close_overlay(&mut self, i: usize) {
        if i >= self.overlays.len() {
            return;
        }
        let from = self.snap();
        let o = self.overlays.remove(i);
        let t = o.transition;
        self.timers.retain(|x| x.scope != Scope::Overlay(o.serial));
        self.animate(from, AnimKind::OverlayOut(o), t, true);
    }

    fn scroll_by(&mut self, frame: NodeId, delta: Vec2) {
        let max = max_scroll(self.doc(), frame);
        let off = self.scroll.get(&frame).copied().unwrap_or_default();
        let new = clamp_scroll(off + delta, max);
        if new != off {
            self.scroll.insert(frame, new);
            self.dirty();
        }
    }

    /// Scrolls every scrolling frame around `to` so it shows, `offset` from the innermost
    /// one's top-left.
    fn scroll_to(&mut self, to: NodeId, transition: Transition, offset: Vec2) {
        let doc = self.doc();
        let Some(target) = rf_scene::world_bounds(doc, to) else {
            return;
        };
        let mut changes = Vec::new();
        let mut inner = Vec2::ZERO;
        let mut first = true;
        let mut cur = doc.get(to).and_then(|n| n.parent);
        while let Some(f) = cur.and_then(|c| doc.get(c)) {
            if doc.is_page(f.id) {
                break;
            }
            if f.kind == NodeKind::Frame && f.proto.overflow != Overflow::None {
                let origin =
                    rf_scene::world_transform(doc, f.id).map_or(Vec2::ZERO, |t| t.translation());
                let pos = target.origin().to_vec2()
                    - origin
                    - inner
                    - if first { offset } else { Vec2::ZERO };
                let new = clamp_scroll(pos, max_scroll(doc, f.id));
                changes.push((f.id, new));
                inner += new;
                first = false;
            }
            cur = f.parent;
        }
        if changes.is_empty() {
            return;
        }
        let from = self.snap();
        for (f, v) in changes {
            self.scroll.insert(f, v);
        }
        self.animate(from, AnimKind::Scroll, transition, false);
    }

    /// The instance around `source` whose variant set holds `to`, shown as `to`.
    fn change_to(&mut self, source: NodeId, to: NodeId, transition: Transition) -> Option<Revert> {
        let doc = self.doc();
        let set = variant_set(doc, to);
        if set.is_empty() {
            return None;
        }
        let mut cur = doc.get(source);
        let inst = loop {
            let n = cur?;
            if let Some(main) = n.link.and_then(|l| l.main()).filter(|m| set.contains(m)) {
                break (n.id, main);
            }
            cur = n.parent.and_then(|p| doc.get(p));
        };
        let (instance, old) = inst;
        if old == to {
            return None;
        }
        self.swap(instance, to, transition).then_some(Revert::Swap {
            instance,
            main: old,
            transition,
        })
    }

    fn swap(&mut self, instance: NodeId, main: NodeId, transition: Transition) -> bool {
        let from = self.snap();
        if self.ed.swap(instance, main).is_err() {
            return false;
        }
        let target = match self.scope_of(instance) {
            Scope::Overlay(s) => Some(s),
            Scope::Screen(_) => None,
        };
        let scope = self.scope_of(instance);
        self.animate(from, AnimKind::Change(target), transition, false);
        self.arm(instance, scope, duration_ms(&transition));
        true
    }

    fn set_variable(&mut self, source: NodeId, variable: VariableId, expr: &str) {
        let Ok(value) = self.eval(source, expr) else {
            return;
        };
        let Some((c, v)) = self.doc().data().variable(variable) else {
            return;
        };
        if v.kind != value.kind() {
            return;
        }
        let modes: Vec<ModeId> = c.modes.iter().map(|m| m.id).collect();
        let value = value.to_var();
        if !value.is_valid() {
            return;
        }
        for m in modes {
            _ = self.ed.set_variable_value(variable, m, value.clone());
        }
        self.dirty();
    }

    /// Switches the mode `collection` uses on every top-level frame of the page.
    fn set_mode(&mut self, collection: CollectionId, mode: ModeId) {
        if !self
            .doc()
            .data()
            .collection(collection)
            .is_some_and(|c| c.has_mode(mode))
        {
            return;
        }
        let frames: Vec<NodeId> = self
            .doc()
            .children(self.page)
            .iter()
            .copied()
            .filter(|c| {
                self.doc()
                    .get(*c)
                    .is_some_and(|n| n.kind == NodeKind::Frame)
            })
            .collect();
        _ = self.ed.set_frame_mode(&frames, collection, Some(mode));
        self.dirty();
    }

    /// The working copy's variable collections with the mode each uses on the screen.
    pub fn modes(&self) -> BTreeMap<CollectionId, ModeId> {
        self.doc()
            .data()
            .variables
            .iter()
            .filter_map(|c| Some((c.id, mode_of(self.doc(), self.screen, c)?)))
            .collect()
    }
}

/// A variant change played between two frames: smart animate tweens, anything else
/// dissolves (the new frame fading in over the old one).
fn change_parts<'a>(
    parts: &mut Vec<Part<'a>>,
    t: &Transition,
    from: Shot<'a>,
    to: Shot<'a>,
    p: f64,
    layer: Layer,
) {
    if t.kind == TransitionKind::SmartAnimate {
        parts.push(Part::Smart { from, to, p, layer });
    } else {
        parts.push(Part::Ghost(from));
        parts.push(Part::Frame(
            Shot {
                opacity: to.opacity * p.clamp(0.0, 1.0),
                ..to
            },
            layer,
        ));
    }
}

#[cfg(test)]
#[path = "player_tests.rs"]
mod tests;
