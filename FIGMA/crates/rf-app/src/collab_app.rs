//! Collaboration over a local network (wave 13): host the open file, or join someone's with
//! their address and join code; everyone's pointer and selection show on the canvas in their
//! colour. The session itself is `rf-collab`; this is its window, its commands and the glue
//! to the editor.
//!
//! Hosting listens on this computer's local network address. Windows asks once whether rf
//! may use the network: allow it on private networks. Joining replaces the open document with
//! the host's (after offering to save it).

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::{vec2, Color32, FontId, Pos2, RichText, Shape, Stroke, StrokeKind};
use rf_collab::wire::{self, Person, Presence};
use rf_collab::{Host, HostConfig, Joined, Participant, Wake};
use rf_model::Document;

use crate::palette::PanelAction;
use crate::ui::{record_rect, Action, Model};
use crate::App;

/// Edits go out at most this often while someone works; for large files, where working out
/// what changed takes longer, at most a fifth of the time goes to it.
const FLUSH_EVERY: Duration = Duration::from_millis(80);
const WEAK: Color32 = Color32::from_rgb(150, 150, 156);

/// Commands of the Collaboration window.
#[derive(Debug, Clone, PartialEq)]
pub enum CollabCmd {
    /// Show or hide the window.
    Toggle,
    Host { name: String },
    Join { name: String, address: String, code: String },
    /// After the connection was lost or got out of step: take part again.
    JoinAgain,
    Leave,
}

/// What a join running in the background hands back.
type JoinResult = Result<(Joined, Document), String>;

/// The session, kept on the app.
#[derive(Default)]
pub struct Collab {
    /// While hosting.
    host: Option<Host>,
    me: Option<Participant>,
    /// A join on a background thread; `true`: joining again (merge, keep the document).
    joining: Option<(Receiver<JoinResult>, bool)>,
    /// Where this person joined, for joining again: address, code, name.
    target: Option<(SocketAddr, String, String)>,
    status: String,
    /// Something may have changed the document since the last flush.
    touched: bool,
    last_flush: Option<Instant>,
    /// Time between flushes (see `FLUSH_EVERY`).
    gap: Duration,
}

impl Collab {
    /// Notes activity that may have changed the document (input, an assistant's edit).
    pub fn touch(&mut self) {
        self.touched |= self.me.is_some();
    }
}

/// What the window and the canvas show, published to egui's memory by the app each tick.
#[derive(Debug, Clone, Default)]
struct View {
    hosting: bool,
    joined: bool,
    joining: bool,
    /// The session ended for this person (why is in `status`); joining again may work.
    ended: bool,
    invite: Option<(String, String)>,
    me: u32,
    people: Vec<Person>,
    others: Vec<(Person, Presence)>,
    status: String,
}

/// The window's form, in egui's memory while the window is open.
#[derive(Debug, Clone)]
struct Form {
    name: String,
    address: String,
    code: String,
}

fn form_id() -> egui::Id {
    egui::Id::unique("rf-collab-window")
}

fn view_id() -> egui::Id {
    egui::Id::unique("rf-collab-view")
}

pub fn toggle(ctx: &egui::Context) {
    ctx.data_mut(|d| {
        if d.get_temp::<Form>(form_id()).is_some() {
            d.remove::<Form>(form_id());
        } else {
            d.insert_temp(form_id(), Form { name: wire::default_name(), address: String::new(), code: String::new() });
        }
    });
}

#[cfg(test)]
pub fn is_open(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<Form>(form_id()).is_some())
}

fn act(c: CollabCmd) -> Action {
    Action::Panel(PanelAction::Collab(c))
}

fn colour(p: &Person) -> Color32 {
    Color32::from_rgb(p.colour[0], p.colour[1], p.colour[2])
}

/// Draws the window when it is open.
pub fn show(ctx: &egui::Context, out: &mut Vec<Action>) {
    let Some(mut f) = ctx.data(|d| d.get_temp::<Form>(form_id())) else { return };
    let v = ctx.data(|d| d.get_temp::<View>(view_id())).unwrap_or_default();
    let mut open = true;
    egui::Window::new("Collaboration").open(&mut open).collapsible(false).resizable(false).default_width(340.0).show(ctx, |ui| {
        record_rect(ui, "collab window", ui.max_rect());
        if v.hosting || v.joined {
            if let Some((addr, code)) = &v.invite {
                ui.label("Others on this network join with:");
                egui::Grid::new("rf-collab-invite").num_columns(2).show(ui, |ui| {
                    ui.label(RichText::new("Address").color(WEAK));
                    ui.label(RichText::new(addr).monospace().strong());
                    ui.end_row();
                    ui.label(RichText::new("Join code").color(WEAK));
                    ui.label(RichText::new(code).monospace().strong());
                    ui.end_row();
                });
                if ui.button("Copy invitation").clicked() {
                    ui.ctx().copy_text(format!("Join my rf file: address {addr}, join code {code}"));
                }
                ui.label(RichText::new("Windows may ask whether rf can use the network: allow it on private networks.").color(WEAK).small());
                ui.separator();
            }
            ui.label(RichText::new("People").strong());
            for p in &v.people {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), egui::Sense::hover());
                    ui.painter().circle_filled(r.center(), 5.0, colour(p));
                    let mut t = p.name.clone();
                    if p.peer == v.me {
                        t.push_str(" (you)");
                    }
                    if p.host {
                        t.push_str(" — host");
                    }
                    ui.label(t);
                });
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if v.ended && !v.joining && ui.button("Join again").on_hover_text("Take part again; your changes since are kept").clicked() {
                    out.push(act(CollabCmd::JoinAgain));
                }
                let leave = if v.hosting { "Stop hosting" } else { "Leave" };
                let r = ui.button(leave);
                record_rect(ui, "collab leave", r.rect);
                if r.clicked() {
                    out.push(act(CollabCmd::Leave));
                }
            });
        } else {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Your name").color(WEAK));
                let r = ui.add(egui::TextEdit::singleline(&mut f.name).desired_width(180.0).char_limit(wire::MAX_NAME_CHARS));
                record_rect(ui, "collab name", r.rect);
            });
            ui.add_space(4.0);
            let r = ui.button("Host this file").on_hover_text("Others on this local network can join and edit it with you");
            record_rect(ui, "collab host", r.rect);
            if r.clicked() {
                out.push(act(CollabCmd::Host { name: f.name.clone() }));
            }
            ui.separator();
            ui.label(RichText::new("Join someone's file").strong());
            egui::Grid::new("rf-collab-join").num_columns(2).show(ui, |ui| {
                ui.label(RichText::new("Address").color(WEAK));
                let r = ui.add(egui::TextEdit::singleline(&mut f.address).hint_text("192.168.1.20:50123").desired_width(180.0));
                record_rect(ui, "collab address", r.rect);
                ui.end_row();
                ui.label(RichText::new("Join code").color(WEAK));
                let r = ui.add(egui::TextEdit::singleline(&mut f.code).hint_text("ABCD-EFGH").desired_width(180.0));
                record_rect(ui, "collab code", r.rect);
                ui.end_row();
            });
            let r = ui.add_enabled(!v.joining, egui::Button::new(if v.joining { "Joining…" } else { "Join" }));
            record_rect(ui, "collab join", r.rect);
            if r.clicked() {
                out.push(act(CollabCmd::Join { name: f.name.clone(), address: f.address.clone(), code: f.code.clone() }));
            }
            ui.label(RichText::new("Joining opens the host's file in place of this one.").color(WEAK).small());
        }
        if !v.status.is_empty() {
            ui.add_space(4.0);
            ui.label(RichText::new(&v.status).small());
        }
    });
    ctx.data_mut(|d| {
        if open {
            d.insert_temp(form_id(), f);
        } else {
            d.remove::<Form>(form_id());
        }
    });
}

/// Draws the other people's selections and pointers on the canvas (`r`, logical pixels).
pub fn paint(painter: &egui::Painter, m: &Model) {
    let Some(v) = painter.ctx().data(|d| d.get_temp::<View>(view_id())) else { return };
    let (page, to_screen) = (m.editor.current_page(), m.marks.view.to_affine());
    for (person, pr) in v.others.iter().filter(|(_, pr)| pr.page == Some(page)) {
        let c = colour(person);
        for id in &pr.selection {
            if let Some(b) = rf_scene::node_bounds(m.editor.doc(), *id) {
                let s = to_screen.transform_rect_bbox(b);
                let r = egui::Rect::from_min_max(Pos2::new(s.x0 as f32, s.y0 as f32), Pos2::new(s.x1 as f32, s.y1 as f32));
                painter.rect_stroke(r, 0.0, Stroke::new(1.5, c), StrokeKind::Outside);
            }
        }
        if let Some([x, y]) = pr.cursor {
            let s = to_screen * kurbo::Point::new(x, y);
            let p = Pos2::new(s.x as f32, s.y as f32);
            let arrow = vec![p, p + vec2(0.0, 15.0), p + vec2(4.0, 11.5), p + vec2(10.5, 10.5)];
            painter.add(Shape::convex_polygon(arrow, c, Stroke::new(1.0, Color32::WHITE)));
            let galley = painter.layout_no_wrap(person.name.clone(), FontId::proportional(11.0), Color32::WHITE);
            let tag = egui::Rect::from_min_size(p + vec2(9.0, 14.0), galley.size() + vec2(8.0, 4.0));
            painter.rect_filled(tag, 3.0, c);
            painter.galley(tag.min + vec2(4.0, 2.0), galley, Color32::WHITE);
        }
    }
}

impl App {
    fn collab_wake(&self) -> Wake {
        match &self.proxy {
            Some(p) => {
                let p = Mutex::new(p.clone());
                Arc::new(move || _ = p.lock().unwrap_or_else(|e| e.into_inner()).send_event(crate::mcp_server::UserEvent::Collab))
            }
            None => Arc::new(|| {}),
        }
    }

    /// Runs a Collaboration window command; true when something visible changed.
    pub(crate) fn collab_cmd(&mut self, cmd: CollabCmd) -> bool {
        let ctx = self.gui.as_ref().map(|g| g.ctx().clone());
        match cmd {
            CollabCmd::Toggle => ctx.iter().for_each(toggle),
            CollabCmd::Host { name } => self.host(name),
            CollabCmd::Join { name, address, code } => match wire::parse_address(&address) {
                Ok(addr) if self.collab.me.is_none() && self.confirm_discard() => self.start_join(addr, code, name, None),
                Ok(_) => {}
                Err(e) => self.collab.status = e,
            },
            CollabCmd::JoinAgain => self.join_again(),
            CollabCmd::Leave => {
                self.collab_end();
                self.collab.status = "You left the session.".into();
            }
        }
        self.collab_tick();
        true
    }

    fn host(&mut self, name: String) {
        if self.collab.me.is_some() {
            return;
        }
        self.props.end(&mut self.input.editor);
        self.input.end_text_edit();
        self.input.cancel();
        // Never a public address: only people on this network may join.
        let lan = wire::lan_ip().filter(|ip| wire::local_network(IpAddr::V4(*ip)));
        let bind = lan.map_or(IpAddr::V4(Ipv4Addr::LOCALHOST), IpAddr::V4);
        let cfg = HostConfig { bind, port: 0, name };
        match Host::start(self.input.editor.doc().clone(), cfg, self.collab_wake()) {
            Ok((host, joined)) => {
                self.collab.me = Some(Participant::new(joined, self.input.editor.doc()));
                self.collab.host = Some(host);
                self.collab.status = match lan {
                    Some(_) => "Hosting: share the address and join code.".into(),
                    None => "No local network found: only this computer can join.".into(),
                };
            }
            Err(e) => self.collab.status = format!("Could not host: {e}"),
        }
    }

    fn start_join(&mut self, addr: SocketAddr, code: String, name: String, resume: Option<String>) {
        let (tx, rx) = channel();
        let wake = self.collab_wake();
        let again = resume.is_some();
        self.collab.target = Some((addr, code.clone(), name.clone()));
        let spawned = std::thread::Builder::new().name("rf-collab-join".into()).spawn(move || {
            let r = rf_collab::connect(addr, &code, &name, resume.as_deref(), wake.clone());
            let _ = tx.send(r);
            wake();
        });
        match spawned {
            Ok(_) => {
                self.collab.joining = Some((rx, again));
                self.collab.status = format!("Joining {addr}…");
            }
            Err(e) => self.collab.status = format!("Could not join: {e}"),
        }
    }

    fn join_again(&mut self) {
        let wake = self.collab_wake();
        let Some(p) = self.collab.me.as_mut().filter(|p| p.closed().is_some()) else { return };
        if let Some(h) = &self.collab.host {
            match h.reattach(wake) {
                Ok((joined, doc)) => {
                    self.input.notice = p.rejoin(&mut self.input.editor, joined, doc);
                    self.collab.status = "Back in the session.".into();
                }
                Err(e) => self.collab.status = e,
            }
        } else if let Some((addr, code, name)) = self.collab.target.clone() {
            let key = p.key().to_string();
            self.start_join(addr, code, name, Some(key));
        }
    }

    /// Leaves the session (stops it when hosting), sending what is not sent yet; a join in
    /// progress is dropped.
    pub(crate) fn collab_end(&mut self) {
        if let Some(p) = self.collab.me.as_mut() {
            p.flush(self.input.editor.doc());
            p.leave();
        }
        let c = &mut self.collab;
        (c.me, c.host, c.joining, c.touched, c.last_flush) = (None, None, None, false, None);
    }

    /// Sends and takes changes, presence and joins; true when something visible changed.
    /// Returns when to come back (a flush or a presence waiting for its turn).
    pub(crate) fn collab_tick(&mut self) -> (bool, Option<Instant>) {
        let mut changed = self.poll_join();
        let mut next = None;
        let busy = self.input.editor.is_dragging() || self.input.gesture_active();
        if let Some(p) = self.collab.me.as_mut() {
            // A drag goes out when it ends (others see the pointer meanwhile).
            if self.collab.touched && !busy && p.closed().is_none() {
                let due = self.collab.last_flush.map_or_else(Instant::now, |t| t + self.collab.gap.max(FLUSH_EVERY));
                let now = Instant::now();
                if now >= due {
                    self.collab.touched = false;
                    p.flush(self.input.editor.doc());
                    self.collab.last_flush = Some(Instant::now());
                    self.collab.gap = (Instant::now() - now) * 4;
                } else {
                    next = Some(due);
                }
            }
            let u = p.receive(&mut self.input.editor, busy);
            if let Some(n) = u.notice {
                self.input.notice = Some(n);
            }
            if u.closed {
                self.collab.status = p.closed().unwrap_or_default().to_string();
            }
            changed |= u.doc || u.people || u.presence || u.closed;
            let ed = &self.input.editor;
            let cursor = self.input.cursor();
            let on_canvas = !self.pointer_on_ui && self.canvas.contains(cursor);
            let at = on_canvas.then(|| self.input.view.screen_to_world(cursor));
            p.set_presence(Presence { page: Some(ed.current_page()), cursor: at.map(|w| [w.x, w.y]), selection: ed.selection().to_vec() });
            if let Some(t) = p.tick() {
                next = Some(next.map_or(t, |n: Instant| n.min(t)));
            }
        }
        self.publish();
        (changed, next)
    }

    /// Takes the result of a join running in the background.
    fn poll_join(&mut self) -> bool {
        let Some((rx, again)) = &self.collab.joining else { return false };
        let again = *again;
        let r = match rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Err("Joining failed.".into()),
        };
        self.collab.joining = None;
        match r {
            Ok((joined, doc)) if again => {
                if let Some(p) = self.collab.me.as_mut() {
                    self.input.notice = p.rejoin(&mut self.input.editor, joined, doc);
                }
                self.collab.status = "Back in the session.".into();
            }
            Ok((joined, doc)) => {
                let host = joined.people.iter().find(|p| p.host).map_or_else(|| "someone".to_string(), |p| p.name.clone());
                self.install(doc, None);
                self.untitled = Some(format!("Shared by {host}"));
                // Not in any file yet: closing asks to save a copy.
                self.input.editor.mark_unsaved();
                self.collab.me = Some(Participant::new(joined, self.input.editor.doc()));
                self.collab.status = format!("Joined {host}'s file.");
            }
            Err(e) => self.collab.status = e,
        }
        true
    }

    /// Publishes what the window and the canvas show.
    fn publish(&self) {
        let Some(ctx) = self.gui.as_ref().map(|g| g.ctx().clone()) else { return };
        let c = &self.collab;
        let v = match &c.me {
            Some(p) => View {
                hosting: c.host.is_some(),
                joined: true,
                joining: c.joining.is_some(),
                ended: p.closed().is_some(),
                invite: c.host.as_ref().map(|h| (h.addr().to_string(), h.code().to_string())),
                me: p.me(),
                people: p.people().to_vec(),
                others: if p.closed().is_some() { Vec::new() } else { p.others().map(|(a, b)| (a.clone(), b.clone())).collect() },
                status: c.status.clone(),
            },
            None => View { joining: c.joining.is_some(), status: c.status.clone(), ..View::default() },
        };
        ctx.data_mut(|d| d.insert_temp(view_id(), v));
    }
}

#[cfg(test)]
#[path = "collab_tests.rs"]
mod tests;
