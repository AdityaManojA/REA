//! The host: keeps the shared document and is the authority on it.
//!
//! Threads (std only): one accepts connections (refusing addresses outside the local network)
//! and checks each newcomer's hello on a short-lived thread of its own (join code, version,
//! too many wrong codes from one address); one, the authority, owns the document and handles
//! every event in order; each person who joined has a reader and a writer thread. The host's
//! own editor takes part like everyone else, through an in-process [`Link`] instead of TCP.
//!
//! A change is merged into a copy of the document (`patch::apply_change`), the copy is checked
//! with rf-io's whole-document validation, and only then kept, numbered and sent to everyone
//! as a patch (to its sender as the acknowledgement). A change that fails is refused, and its
//! sender gets the host's state of everything it touched.

use std::collections::{HashMap, HashSet, VecDeque};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, sync_channel, Receiver, Sender, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rf_model::{Document, ImageId, Node, NodeId};
use serde_json::Value;

use crate::patch::{apply_change, max_session, tree, Change, DataChange, Patch};
use crate::wire::{self, Msg, Person, Presence, COLOURS};
use crate::client::Joined;
use crate::{write_loop, Incoming, Link, Wake};

/// The host's own peer number.
pub const HOST_PEER: u32 = 1;
/// People in a session at most, the host included.
pub const MAX_PEOPLE: usize = 16;
/// Wrong join codes from one address within `LOCKOUT` before it is refused outright.
const MAX_WRONG_CODES: u32 = 5;
const LOCKOUT: Duration = Duration::from_secs(60);
/// How long a newcomer has to say hello.
const HELLO_TIMEOUT: Duration = Duration::from_secs(10);
/// Pings keep idle connections alive; silence for `SILENCE` closes one.
pub const PING_EVERY: Duration = Duration::from_secs(5);
pub const SILENCE: Duration = Duration::from_secs(20);
/// Frames waiting for a slow peer before it is let go.
const QUEUE: usize = 1024;

/// Where and how to host.
#[derive(Debug, Clone)]
pub struct HostConfig {
    /// The address to listen on: this computer's local network address (`wire::lan_ip`), or
    /// loopback for tests.
    pub bind: IpAddr,
    /// 0: any free port.
    pub port: u16,
    pub name: String,
}

enum Event {
    /// A newcomer passed the hello (`resume`: the key of their connection before).
    Joined { stream: TcpStream, name: String, resume: Option<String> },
    Frame { peer: u32, bytes: Vec<u8> },
    Gone { peer: u32 },
    /// A copy of the shared document and its patch number (tests, diagnostics).
    Document(Sender<(Document, u64)>),
    /// A new in-process link for the host's own side (see [`Host::reattach`]).
    Reattach(Wake, Sender<Result<Reattached, String>>),
    Stop,
}

/// What the authority hands back for [`Host::reattach`].
struct Reattached {
    from_host: Receiver<Incoming>,
    doc: String,
    session: u32,
    seq: u64,
    people: Vec<Person>,
    done: Option<u64>,
}

enum Out {
    Tcp { queue: SyncSender<Arc<Vec<u8>>>, stream: TcpStream },
    Local { queue: Sender<Incoming>, wake: Wake },
}

struct Peer {
    person: Person,
    /// Names this connection for a later resume.
    key: String,
    /// The last of its changes handled (merged or refused).
    done: Option<u64>,
    out: Out,
    /// Images this peer has (sent in its snapshot or a patch, or sent by it).
    images: HashSet<ImageId>,
    presence: Presence,
}

impl Peer {
    /// False when the peer is gone or too far behind.
    fn send(&self, m: &Msg) -> bool {
        self.send_bytes(Arc::new(m.to_bytes()))
    }

    fn send_bytes(&self, bytes: Arc<Vec<u8>>) -> bool {
        match &self.out {
            Out::Tcp { queue, .. } => match queue.try_send(bytes) {
                Ok(()) => true,
                Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => false,
            },
            Out::Local { queue, wake } => {
                let ok = queue.send(Incoming::Frame(bytes.to_vec())).is_ok();
                wake();
                ok
            }
        }
    }

    /// Cuts the connection at once (dropping the peer instead lets its writer send what is
    /// queued, a goodbye included, then close).
    fn cut(&self) {
        if let Out::Tcp { stream, .. } = &self.out {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }
}

/// A running host. Dropping it ends the session for everyone.
pub struct Host {
    addr: SocketAddr,
    code: String,
    events: Sender<Event>,
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
}

impl std::fmt::Debug for Host {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Host").field("addr", &self.addr).field("code", &"<hidden>").finish()
    }
}

impl Host {
    /// Starts hosting `doc` (a copy of the host's open document). Returns the host and the
    /// host's own side of the session, for a [`crate::Participant`] on the host's editor.
    pub fn start(mut doc: Document, cfg: HostConfig, wake: Wake) -> std::io::Result<(Host, Joined)> {
        let code = wire::new_join_code()?;
        let listener = TcpListener::bind((cfg.bind, cfg.port))?;
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;
        let (events, rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (to_host, from_host) = channel();
        // The session the host's own new ids use (the authority itself never makes ids).
        let session = doc.alloc_id().session;
        let me = Person { peer: HOST_PEER, name: wire::clean_name(&cfg.name), colour: COLOURS[0], host: true };
        let host_peer = Peer {
            person: me.clone(),
            key: String::new(),
            done: None,
            out: Out::Local { queue: to_host, wake },
            images: doc.images().keys().cloned().collect(),
            presence: Presence::default(),
        };
        let mut threads = Vec::new();
        let accept = {
            let (events, stop, code) = (events.clone(), stop.clone(), code.clone());
            std::thread::Builder::new().name("rf-collab-accept".into()).spawn(move || accept_loop(listener, &events, &stop, &code))?
        };
        threads.push(accept);
        let authority = {
            let events = events.clone();
            std::thread::Builder::new().name("rf-collab-host".into()).spawn(move || Authority::new(doc, host_peer, session, events).run(&rx))?
        };
        threads.push(authority);
        let link_events = events.clone();
        let link = Link::new(Box::new(move |m: &Msg| link_events.send(Event::Frame { peer: HOST_PEER, bytes: m.to_bytes() }).is_ok()), from_host, None);
        let joined = Joined { link, me: HOST_PEER, session, seq: 0, people: vec![me], key: String::new(), done: None };
        Ok((Host { addr, code, events, stop, threads }, joined))
    }

    /// The address others join at.
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// The join code, as `ABCD-EFGH`.
    pub fn code(&self) -> &str {
        &self.code
    }

    /// A copy of the shared document and the number of the last patch.
    pub fn document(&self) -> Option<(Document, u64)> {
        let (tx, rx) = channel();
        self.events.send(Event::Document(tx)).ok()?;
        rx.recv_timeout(Duration::from_secs(10)).ok()
    }

    /// The host's own side again, through a new in-process link, after it got out of step:
    /// for [`crate::Participant::rejoin`] with a fresh copy of the shared document. `wake` as
    /// for [`Host::start`].
    pub fn reattach(&self, wake: Wake) -> Result<(Joined, Document), String> {
        let (tx, rx) = channel();
        let gone = || "The session has ended.".to_string();
        self.events.send(Event::Reattach(wake, tx)).map_err(|_| gone())?;
        let r = rx.recv_timeout(Duration::from_secs(60)).map_err(|_| gone())??;
        let doc = rf_io::document_from_str(&r.doc).map_err(|e| e.to_string())?;
        let events = self.events.clone();
        let link = Link::new(Box::new(move |m: &Msg| events.send(Event::Frame { peer: HOST_PEER, bytes: m.to_bytes() }).is_ok()), r.from_host, None);
        Ok((Joined { link, me: HOST_PEER, session: r.session, seq: r.seq, people: r.people, key: String::new(), done: r.done }, doc))
    }

    /// Ends the session: everyone is told and disconnected.
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.events.send(Event::Stop);
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.stop();
    }
}

fn accept_loop(listener: TcpListener, events: &Sender<Event>, stop: &AtomicBool, code: &str) {
    let wrong: Arc<Mutex<HashMap<IpAddr, (u32, Instant)>>> = Arc::default();
    while !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, peer)) if wire::local_network(peer.ip()) => {
                let (events, code, wrong) = (events.clone(), code.to_string(), wrong.clone());
                let _ = std::thread::Builder::new().name("rf-collab-hello".into()).spawn(move || hello(stream, peer.ip(), &events, &code, &wrong));
            }
            // Outside the local network: closed at once.
            Ok(_) => {}
            Err(_) => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

fn refuse(mut stream: TcpStream, why: &str) {
    let _ = wire::write_frame(&mut stream, &Msg::Refused { why: why.into() }.to_bytes());
    let _ = stream.shutdown(Shutdown::Write);
}

/// Checks a newcomer's hello and passes them on to the authority.
fn hello(mut stream: TcpStream, ip: IpAddr, events: &Sender<Event>, code: &str, wrong: &Mutex<HashMap<IpAddr, (u32, Instant)>>) {
    let locked = |w: &mut HashMap<IpAddr, (u32, Instant)>| {
        w.retain(|_, (_, at)| at.elapsed() < LOCKOUT);
        w.get(&ip).is_some_and(|(n, _)| *n >= MAX_WRONG_CODES)
    };
    if locked(&mut wrong.lock().unwrap_or_else(|e| e.into_inner())) {
        return refuse(stream, "Too many wrong join codes from this computer. Wait a minute and try again.");
    }
    if stream.set_nonblocking(false).is_err() || stream.set_read_timeout(Some(HELLO_TIMEOUT)).is_err() {
        return;
    }
    let Ok(bytes) = wire::read_frame(&mut stream, wire::MAX_HELLO) else { return };
    match Msg::parse(&bytes) {
        Ok(Msg::Hello { v, code: given, name, resume }) if v == wire::VERSION => {
            if !wire::same_code(&given, code) {
                let mut w = wrong.lock().unwrap_or_else(|e| e.into_inner());
                let e = w.entry(ip).or_insert((0, Instant::now()));
                e.0 += 1;
                return refuse(stream, "Wrong join code.");
            }
            let _ = stream.set_nodelay(true);
            let _ = events.send(Event::Joined { stream, name: wire::clean_name(&name), resume });
        }
        Ok(Msg::Hello { .. }) => refuse(stream, "This rf is a different version from the host's. Use the same version of rf."),
        _ => refuse(stream, "Not an rf collaboration hello."),
    }
}

struct Authority {
    doc: Document,
    seq: u64,
    peers: Vec<Peer>,
    next_peer: u32,
    /// The next session number to hand out (above every id in the document).
    next_session: u32,
    /// Connections that ended, by key, with their last change handled (for a resume).
    left: VecDeque<(String, Option<u64>)>,
    events: Sender<Event>,
}

/// Ended connections remembered for a resume.
const REMEMBER_LEFT: usize = 64;

impl Authority {
    fn new(doc: Document, host: Peer, host_session: u32, events: Sender<Event>) -> Self {
        let next_session = host_session.saturating_add(1);
        Authority { doc, seq: 0, peers: vec![host], next_peer: HOST_PEER + 1, next_session, left: VecDeque::new(), events }
    }

    fn run(mut self, rx: &Receiver<Event>) {
        while let Ok(e) = rx.recv() {
            match e {
                Event::Joined { stream, name, resume } => self.join(stream, name, resume),
                Event::Frame { peer, bytes } => self.frame(peer, &bytes),
                Event::Gone { peer } => self.drop_peer(peer, None),
                Event::Document(reply) => _ = reply.send((self.doc.clone(), self.seq)),
                Event::Reattach(wake, reply) => _ = reply.send(self.reattach(wake)),
                Event::Stop => break,
            }
        }
        let bye = Msg::Bye { why: "The host ended the session.".into() };
        for p in &self.peers {
            p.send(&bye);
        }
    }

    fn people(&self) -> Vec<Person> {
        self.peers.iter().map(|p| p.person.clone()).collect()
    }

    fn broadcast(&mut self, m: &Msg) {
        let bytes = Arc::new(m.to_bytes());
        let gone: Vec<u32> = self.peers.iter().filter(|p| !p.send_bytes(bytes.clone())).map(|p| p.person.peer).collect();
        gone.into_iter().for_each(|p| self.drop_peer(p, None));
    }

    /// `peer` leaves the session: told `bye`, or cut off without one.
    fn drop_peer(&mut self, peer: u32, bye: Option<String>) {
        if peer == HOST_PEER {
            return;
        }
        let Some(i) = self.peers.iter().position(|p| p.person.peer == peer) else { return };
        let p = self.peers.remove(i);
        match bye {
            Some(why) => _ = p.send(&Msg::Bye { why }),
            None => p.cut(),
        }
        if self.left.len() >= REMEMBER_LEFT {
            self.left.pop_front();
        }
        self.left.push_back((p.key, p.done));
        let people = self.people();
        self.broadcast(&Msg::People { people });
    }

    /// The whole document as `.rf` text, with `session` for the newcomer's new ids. Also
    /// raises `next_session` above every id in the document.
    fn snapshot(&mut self) -> Result<(String, u32, HashSet<ImageId>), String> {
        let text = rf_io::document_to_string(&self.doc).map_err(|e| e.to_string())?;
        let mut v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        self.next_session = self.next_session.max(max_session(&v).saturating_add(1));
        let session = self.next_session;
        self.next_session = self.next_session.saturating_add(1);
        if let Some(d) = v.get_mut("document").and_then(Value::as_object_mut) {
            d.insert("session".into(), session.into());
        }
        let images = tree(&self.doc).into_iter().filter_map(|id| self.doc.get(id)).flat_map(|n| n.image_refs().cloned().collect::<Vec<_>>()).collect();
        Ok((v.to_string(), session, images))
    }

    /// The host's own side gets a new in-process link and a fresh copy.
    fn reattach(&mut self, wake: Wake) -> Result<Reattached, String> {
        let (doc, session, images) = self.snapshot()?;
        let (to_host, from_host) = channel();
        let (seq, people) = (self.seq, self.people());
        let p = self.peers.iter_mut().find(|p| p.person.peer == HOST_PEER).ok_or("no host")?;
        (p.out, p.images) = (Out::Local { queue: to_host, wake }, images);
        Ok(Reattached { from_host, doc, session, seq, people, done: p.done })
    }

    fn join(&mut self, stream: TcpStream, name: String, resume: Option<String>) {
        // Someone joining again: their old connection (if the host has not noticed it
        // ended yet) goes, and they learn which of its changes the host handled.
        let mut done = None;
        if let Some(k) = resume.filter(|k| !k.is_empty()) {
            if let Some(old) = self.peers.iter().find(|p| p.key == k).map(|p| p.person.peer) {
                self.drop_peer(old, Some("You joined again from another connection.".into()));
            }
            if let Some(i) = self.left.iter().position(|(key, _)| *key == k) {
                done = self.left.remove(i).and_then(|(_, d)| d);
            }
        }
        if self.peers.len() >= MAX_PEOPLE || self.next_session == u32::MAX {
            return refuse(stream, "The session is full.");
        }
        let Ok(key) = wire::new_key() else { return refuse(stream, "The host could not make a key.") };
        let (doc, session, images) = match self.snapshot() {
            Ok(s) => s,
            Err(e) => return refuse(stream, &format!("The host could not share its document: {e}")),
        };
        let peer = self.next_peer;
        self.next_peer += 1;
        let colour = COLOURS[(peer - HOST_PEER) as usize % COLOURS.len()];
        let person = Person { peer, name, colour, host: false };
        let (Ok(reader), Ok(writer)) = (stream.try_clone(), stream.try_clone()) else { return };
        let (queue, frames) = sync_channel::<Arc<Vec<u8>>>(QUEUE);
        let _ = std::thread::Builder::new().name("rf-collab-send".into()).spawn(move || write_loop(writer, &frames));
        let events = self.events.clone();
        let _ = std::thread::Builder::new().name("rf-collab-recv".into()).spawn(move || read_loop(reader, peer, &events));
        let p = Peer { person: person.clone(), key: key.clone(), done: None, out: Out::Tcp { queue, stream }, images, presence: Presence::default() };
        self.peers.push(p);
        let people = self.people();
        let welcome = Msg::Welcome { you: peer, session, seq: self.seq, people: people.clone(), doc, key, done };
        if let Some(p) = self.peers.last() {
            p.send(&welcome);
            for other in self.peers.iter().filter(|o| o.person.peer != peer && o.presence != Presence::default()) {
                p.send(&Msg::Presence { peer: other.person.peer, presence: other.presence.clone() });
            }
        }
        self.broadcast(&Msg::People { people });
    }

    fn frame(&mut self, peer: u32, bytes: &[u8]) {
        let Some(i) = self.peers.iter().position(|p| p.person.peer == peer) else { return };
        match Msg::parse(bytes) {
            Ok(Msg::Change { change }) => self.change(peer, &change),
            Ok(Msg::Presence { presence, .. }) => {
                let presence = presence.sanitized();
                self.peers[i].presence = presence.clone();
                let bytes = Arc::new(Msg::Presence { peer, presence }.to_bytes());
                for p in self.peers.iter().filter(|p| p.person.peer != peer) {
                    p.send_bytes(bytes.clone());
                }
            }
            Ok(Msg::Bye { .. }) => self.drop_peer(peer, None),
            Ok(_) => {}
            // Something the host cannot read: that person is out of step, and leaves (they can
            // join again, which brings them a fresh copy).
            Err(why) => self.drop_peer(peer, Some(format!("The host could not read a message: {why}"))),
        }
    }

    /// Merges `c` from `peer`, or refuses it.
    fn change(&mut self, peer: u32, c: &Change) {
        if let Some(p) = self.peers.iter_mut().find(|p| p.person.peer == peer) {
            p.done = Some(c.id);
        }
        let mut work = self.doc.clone();
        let merged = apply_change(&mut work, c)
            .and_then(|a| rf_io::validate_document(&work).map(|()| a).map_err(|e| e.to_string()));
        match merged {
            Ok(a) => {
                self.doc = work;
                self.seq += 1;
                let patch = a.patch(&self.doc);
                if let Some(p) = self.peers.iter_mut().find(|p| p.person.peer == peer) {
                    p.images.extend(c.images.keys().cloned());
                }
                let seq = self.seq;
                let mut gone = Vec::new();
                for p in &mut self.peers {
                    let ack = (p.person.peer == peer).then_some(c.id);
                    let patch = with_images(&self.doc, patch.clone(), &mut p.images);
                    if !p.send(&Msg::Patch { seq, from: peer, ack, patch }) {
                        gone.push(p.person.peer);
                    }
                }
                gone.into_iter().for_each(|p| self.drop_peer(p, None));
            }
            Err(why) => {
                let doc = &self.doc;
                if let Some(p) = self.peers.iter_mut().find(|p| p.person.peer == peer) {
                    let patch = with_images(doc, state_of(doc, c), &mut p.images);
                    p.send(&Msg::Reject { id: c.id, why, patch });
                }
            }
        }
    }
}

/// `patch` with the blobs of the images its nodes use that `has` lacks (then noted there).
fn with_images(doc: &Document, mut patch: Patch, has: &mut HashSet<ImageId>) -> Patch {
    let missing: Vec<ImageId> = patch.image_refs().filter(|i| !has.contains(*i)).cloned().collect();
    for i in missing {
        if let Some(b) = doc.image(&i) {
            patch.images.insert(i.clone(), b.clone());
        }
        has.insert(i);
    }
    patch
}

/// The host's state of everything change `c` touched: what its sender goes back to when the
/// host refuses it.
fn state_of(doc: &Document, c: &Change) -> Patch {
    let mut ids: HashSet<NodeId> = c.created.iter().map(|n| n.id).chain(c.updated.iter().map(|f| f.id)).chain(c.removed.iter().copied()).collect();
    let mut parents: HashSet<NodeId> = HashSet::new();
    for m in &c.moves {
        ids.insert(m.node);
        // Its children too: a move refused for putting a layer inside itself leaves the
        // sender's copy wrong about both.
        parents.extend([m.parent, m.node]);
    }
    for id in &ids {
        if let Some(p) = doc.get(*id).and_then(|n| n.parent) {
            parents.insert(p);
        }
    }
    let mut nodes: Vec<Node> = ids.iter().filter_map(|id| doc.get(*id).cloned()).collect();
    nodes.sort_by_key(|n| n.id);
    let mut removed: Vec<NodeId> = ids.iter().copied().filter(|id| doc.get(*id).is_none()).collect();
    removed.sort();
    let mut children: Vec<(NodeId, Vec<NodeId>)> = parents.into_iter().filter_map(|p| Some((p, doc.get(p)?.children.clone()))).collect();
    children.sort_by_key(|c| c.0);
    let d = doc.data();
    let styles = c.data.styles.iter().map(|s| s.id).chain(c.data.styles_removed.iter().copied());
    let (styles, styles_removed): (Vec<_>, Vec<_>) = styles.partition(|id| d.style(*id).is_some());
    let collections = c.data.collections.iter().map(|x| x.id).chain(c.data.collections_removed.iter().copied());
    let (collections, collections_removed): (Vec<_>, Vec<_>) = collections.partition(|id| d.collection(*id).is_some());
    let data = DataChange {
        styles: styles.into_iter().filter_map(|id| d.style(id).cloned()).collect(),
        styles_removed,
        collections: collections.into_iter().filter_map(|id| d.collection(id).cloned()).collect(),
        collections_removed,
        library: c.data.library.as_ref().map(|_| d.library.clone()),
        scripts: c.data.scripts.as_ref().map(|_| d.scripts.clone()),
    };
    Patch { nodes, children, removed, data, images: Default::default() }
}

fn read_loop(mut stream: TcpStream, peer: u32, events: &Sender<Event>) {
    let _ = stream.set_read_timeout(Some(SILENCE));
    loop {
        match wire::read_frame(&mut stream, wire::MAX_FROM_PEER) {
            Ok(bytes) => {
                if events.send(Event::Frame { peer, bytes }).is_err() {
                    return;
                }
            }
            Err(_) => {
                let _ = events.send(Event::Gone { peer });
                return;
            }
        }
    }
}
