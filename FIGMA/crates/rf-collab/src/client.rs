//! Joining a host, and the [`Participant`]: one person's side of a session, run on the UI
//! thread against their editor (the host's own editor included).

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use rf_editor::Editor;
use rf_model::{Document, ImageId, Node};

use crate::patch::{apply_change, apply_patch, diff, tree, Change, Patch, PendingView};
use crate::wire::{self, Msg, Person, Presence};
use crate::{Incoming, Link, Wake};

/// Presence (pointer, selection) is sent at most this often.
pub const PRESENCE_EVERY: Duration = Duration::from_millis(50);

/// A person's side of a session that has just started: their link to the host, who they
/// are, and everyone there.
#[derive(Debug)]
pub struct Joined {
    pub link: Link,
    pub me: u32,
    /// The id session this person's new nodes use.
    pub session: u32,
    /// The host's last patch number when the copy was made.
    pub seq: u64,
    pub people: Vec<Person>,
    /// Names this connection for joining again after losing it.
    pub key: String,
    /// When joining again: the last change of the connection before that the host handled.
    pub done: Option<u64>,
}

/// Connects to the host at `addr` with join code `code` and waits for the copy of the
/// document (checked like a file being opened). `resume`: [`Participant::key`] when joining
/// again after the connection was lost. Blocks: run it off the UI thread. Errors are
/// sentences for the user.
pub fn connect(addr: SocketAddr, code: &str, name: &str, resume: Option<&str>, wake: Wake) -> Result<(Joined, Document), String> {
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(5)).map_err(|e| format!("Could not reach {addr}: {e}"))?;
    let _ = s.set_nodelay(true);
    let io = |e: std::io::Error| format!("The connection to {addr} failed: {e}");
    s.set_read_timeout(Some(Duration::from_secs(60))).map_err(io)?;
    s.set_write_timeout(Some(Duration::from_secs(30))).map_err(io)?;
    let hello = Msg::Hello { v: wire::VERSION, code: code.to_string(), name: wire::clean_name(name), resume: resume.map(str::to_string) };
    wire::write_frame(&mut s, &hello.to_bytes()).map_err(io)?;
    let bytes = wire::read_frame(&mut s, wire::MAX_FROM_HOST).map_err(io)?;
    match Msg::parse(&bytes)? {
        Msg::Welcome { you, session, seq, people, doc, key, done } => {
            let doc = rf_io::document_from_str(&doc).map_err(|e| format!("The host's document could not be opened: {e}"))?;
            let link = Link::tcp(s, wake).map_err(io)?;
            Ok((Joined { link, me: you, session, seq, people, key, done }, doc))
        }
        Msg::Refused { why } => Err(why),
        _ => Err("The host answered something unexpected.".into()),
    }
}

/// What [`Participant::receive`] changed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Update {
    /// The document changed (redraw, refresh panels).
    pub doc: bool,
    pub people: bool,
    pub presence: bool,
    /// The connection ended (see [`Participant::closed`]).
    pub closed: bool,
    /// Something to tell the user (a refused change).
    pub notice: Option<String>,
}

/// True when the editors' documents hold the same nodes and data (the session and id counter
/// each person's new ids use aside).
pub fn same_document(a: &Document, b: &Document) -> bool {
    let ids = tree(a);
    ids.len() == b.len() && a.len() == b.len() && ids.iter().all(|id| a.get(*id) == b.get(*id)) && a.data() == b.data()
}

/// One person's side of a session.
pub struct Participant {
    link: Link,
    me: u32,
    key: String,
    seq: u64,
    people: Vec<Person>,
    others: BTreeMap<u32, Presence>,
    /// The document as the host has it plus this person's changes sent so far: what the next
    /// change is worked out against.
    base: Document,
    /// Changes sent and not acknowledged yet, oldest first.
    pending: VecDeque<Change>,
    next_id: u64,
    /// Images the host has.
    known: HashSet<ImageId>,
    /// Patches waiting until the user lets go of the canvas.
    held: VecDeque<Msg>,
    closed: Option<String>,
    sent_presence: Presence,
    due_presence: Option<Presence>,
    last_presence: Option<Instant>,
}

impl std::fmt::Debug for Participant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Participant").field("me", &self.me).field("seq", &self.seq).field("pending", &self.pending.len()).finish()
    }
}

impl Participant {
    /// Starts taking part with `doc`: the copy the host sent, or the host's own document.
    pub fn new(joined: Joined, doc: &Document) -> Participant {
        Participant {
            link: joined.link,
            me: joined.me,
            key: joined.key,
            seq: joined.seq,
            people: joined.people,
            others: BTreeMap::new(),
            base: doc.clone(),
            pending: VecDeque::new(),
            next_id: 1,
            known: doc.images().keys().cloned().collect(),
            held: VecDeque::new(),
            closed: None,
            sent_presence: Presence::default(),
            due_presence: None,
            last_presence: None,
        }
    }

    pub fn me(&self) -> u32 {
        self.me
    }

    /// Names this connection: pass it to [`connect`] to join again after losing it.
    pub fn key(&self) -> &str {
        &self.key
    }

    /// The host's last patch number applied here.
    pub fn seq(&self) -> u64 {
        self.seq
    }

    pub fn people(&self) -> &[Person] {
        &self.people
    }

    /// The other people with where they are.
    pub fn others(&self) -> impl Iterator<Item = (&Person, &Presence)> {
        self.people.iter().filter(|p| p.peer != self.me).filter_map(|p| Some((p, self.others.get(&p.peer)?)))
    }

    /// Changes sent that the host has not acknowledged yet.
    pub fn pending(&self) -> usize {
        self.pending.len()
    }

    /// Why the connection ended, once it has.
    pub fn closed(&self) -> Option<&str> {
        self.closed.as_deref()
    }

    fn close(&mut self, why: String) {
        if self.closed.is_none() {
            self.closed = Some(why);
        }
        self.link.close();
    }

    /// Sends what `doc` changed since the last call. True when a change was sent.
    pub fn flush(&mut self, doc: &Document) -> bool {
        if self.closed.is_some() {
            return false;
        }
        let mut c = diff(&self.base, doc, &self.known);
        if c.is_empty() {
            return false;
        }
        c.id = self.next_id;
        self.next_id += 1;
        if apply_change(&mut self.base, &c).is_err() {
            self.base = doc.clone();
        }
        // Images the changed nodes use, in `base` too (its checks look for them).
        for n in c.field_nodes().filter_map(|id| doc.get(id)) {
            for i in n.image_refs() {
                if let (None, Some(b)) = (self.base.image(i), doc.image(i)) {
                    let _ = self.base.add_image(b.clone());
                }
            }
        }
        debug_assert!(same_document(&self.base, doc), "the base follows the editor");
        self.known.extend(c.images.keys().cloned());
        let sent = self.link.send(&Msg::Change { change: c.clone() });
        self.pending.push_back(c);
        if !sent {
            self.close("The connection to the host was lost.".into());
        }
        sent
    }

    /// Handles what arrived. While `busy` (the user is dragging on the canvas) changes from
    /// others wait; so does one that would remove the text being edited.
    pub fn receive(&mut self, ed: &mut Editor, busy: bool) -> Update {
        let mut u = Update::default();
        while let Some(inc) = self.link.try_recv() {
            match inc {
                Incoming::Frame(bytes) => match Msg::parse(&bytes) {
                    Ok(m @ (Msg::Patch { .. } | Msg::Reject { .. })) => self.held.push_back(m),
                    Ok(Msg::People { people }) => {
                        self.others.retain(|p, _| people.iter().any(|x| x.peer == *p));
                        self.people = people;
                        u.people = true;
                    }
                    Ok(Msg::Presence { peer, presence }) if peer != self.me => {
                        self.others.insert(peer, presence.sanitized());
                        u.presence = true;
                    }
                    Ok(Msg::Bye { why }) => self.close(why),
                    Ok(_) => {}
                    Err(e) => self.close(format!("The host sent something unreadable ({e}).")),
                },
                Incoming::Closed(why) => self.close(why),
            }
        }
        if !busy && !self.held.is_empty() {
            // Local edits go first: the patches below must not overwrite them unsent.
            self.flush(ed.doc());
        }
        if self.closed.is_some() {
            // A fresh copy comes with joining again.
            self.held.clear();
            u.closed = true;
        }
        if busy {
            return u;
        }
        while let Some(m) = self.held.front() {
            if removes_text_edit(ed, m) {
                break;
            }
            let Some(m) = self.held.pop_front() else { break };
            match self.apply(ed, m) {
                Ok((changed, notice)) => {
                    u.doc |= changed;
                    u.notice = notice.or(u.notice.take());
                }
                Err(e) => {
                    // The editor's document is untouched: start the next change from it.
                    self.base = ed.doc().clone();
                    self.held.clear();
                    self.close(format!("The shared document got out of step ({e}). Join again to continue."));
                    u.closed = true;
                    break;
                }
            }
        }
        u
    }

    /// Applies one patch (or refusal) from the host to `base`, checks it, then to the editor.
    fn apply(&mut self, ed: &mut Editor, m: Msg) -> Result<(bool, Option<String>), String> {
        let (patch, notice): (Patch, Option<String>) = match m {
            Msg::Patch { seq, from, ack, patch } => {
                if let Some(id) = ack.filter(|_| from == self.me) {
                    self.acknowledged(id)?;
                }
                self.seq = seq;
                (patch, None)
            }
            Msg::Reject { id, why, patch } => {
                self.acknowledged(id)?;
                (patch, Some(format!("The host refused a change: {why}")))
            }
            _ => return Ok((false, None)),
        };
        let view = PendingView::of(&self.pending);
        let t = apply_patch(&mut self.base, &patch, &view)?;
        rf_io::validate_document(&self.base).map_err(|e| e.to_string())?;
        self.known.extend(patch.images.keys().cloned());
        let t2 = ed.apply_remote(|doc| apply_patch(doc, &patch, &view))?;
        debug_assert_eq!(t, t2, "the editor and the base take patches alike");
        debug_assert!(same_document(&self.base, ed.doc()), "the base follows the editor");
        Ok((!t.is_empty(), notice))
    }

    fn acknowledged(&mut self, id: u64) -> Result<(), String> {
        match self.pending.front() {
            Some(c) if c.id == id => {
                self.pending.pop_front();
                Ok(())
            }
            _ => Err(format!("the host answered change {id}, which is not the next one waiting")),
        }
    }

    /// Where this person is now; sent when it changed, at most every `PRESENCE_EVERY`.
    pub fn set_presence(&mut self, p: Presence) {
        let p = p.sanitized();
        self.due_presence = (p != self.sent_presence).then_some(p);
        self.tick();
    }

    /// Sends a presence that waited for its turn. Returns when to call again, if anything waits.
    pub fn tick(&mut self) -> Option<Instant> {
        if self.closed.is_some() {
            return None;
        }
        let due = self.due_presence.take()?;
        let at = self.last_presence.map_or_else(Instant::now, |t| t + PRESENCE_EVERY);
        if Instant::now() < at {
            self.due_presence = Some(due);
            return Some(at);
        }
        self.link.send(&Msg::Presence { peer: self.me, presence: due.clone() });
        self.sent_presence = due;
        self.last_presence = Some(Instant::now());
        None
    }

    /// Leaves the session (the editor keeps the document as it is).
    pub fn leave(&mut self) {
        if self.closed.is_none() {
            self.link.send(&Msg::Bye { why: "left".into() });
        }
        self.close("You left the session.".into());
    }

    /// After the connection ended: takes part again through a new connection to the host
    /// (`joined` and `doc` from [`connect`] with [`Participant::key`], or from
    /// `Host::reattach`). The editor gets the host's document with this person's changes the
    /// host does not have (sent but not handled, or made while away) merged in again; they go
    /// to the host with the next flush. Undo history starts over. Returns a notice when some
    /// of those changes could not be merged (the host's state is kept for them).
    pub fn rejoin(&mut self, ed: &mut Editor, joined: Joined, fresh: Document) -> Option<String> {
        // Changes the host handled are in its copy already (or were refused).
        let done = joined.done;
        let mut changes: Vec<Change> = self.pending.drain(..).filter(|c| done.is_none_or(|d| c.id > d)).collect();
        changes.push(diff(&self.base, ed.doc(), &HashSet::new()));
        let mut doc = fresh.clone();
        let mut lost = false;
        for c in &changes {
            let mut work = doc.clone();
            if apply_change(&mut work, c).is_ok() {
                // Images known to the host when the change was made may not be in its copy.
                for i in tree(&work).into_iter().filter_map(|id| work.get(id)).flat_map(Node::image_refs).cloned().collect::<Vec<_>>() {
                    if let (None, Some(b)) = (work.image(&i), ed.doc().image(&i)) {
                        let _ = work.add_image(b.clone());
                    }
                }
                if rf_io::validate_document(&work).is_ok() {
                    doc = work;
                    continue;
                }
            }
            lost = true;
        }
        ed.replace_document(doc);
        ed.mark_unsaved();
        *self = Participant::new(joined, &fresh);
        lost.then(|| "Some of your changes made while disconnected clashed with the host's document and were dropped.".to_string())
    }
}

/// True when applying `m` would remove the text being edited (or what holds it).
fn removes_text_edit(ed: &Editor, m: &Msg) -> bool {
    let Some(t) = ed.text_editing() else { return false };
    let (Msg::Patch { patch, .. } | Msg::Reject { patch, .. }) = m else { return false };
    if patch.removed.is_empty() {
        return false;
    }
    let removed: HashSet<_> = patch.removed.iter().collect();
    let mut cur = Some(t);
    while let Some(id) = cur {
        if removed.contains(&id) {
            return true;
        }
        cur = ed.doc().get(id).and_then(|n| n.parent);
    }
    false
}
