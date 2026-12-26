//! A host and people joining it over localhost TCP, each with their own editor: edits made at
//! the same time end in the same document everywhere, a lost connection joins again with its
//! changes, and changes that would break the document are refused.

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kurbo::{Rect, Vec2};
use rf_collab::client::same_document;
use rf_collab::patch::{Change, FieldSet, Move};
use rf_collab::wire::{self, Msg, Presence};
use rf_collab::{connect, Host, HostConfig, Participant, Wake};
use rf_editor::{Editor, ShapeKind};
use rf_model::{Color, Document, ImageBlob, ImageFormat, ImagePaint, ImageScaleMode, NodeId, Paint};

fn wake() -> Wake {
    Arc::new(|| {})
}

fn red() -> Color {
    Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }
}

fn blue() -> Color {
    Color { r: 0.0, g: 0.0, b: 1.0, a: 1.0 }
}

/// Someone in the session: their editor and their side of it.
struct Seat {
    ed: Editor,
    p: Participant,
}

impl Seat {
    fn shape(&mut self, x: f64) -> NodeId {
        self.ed.add_shape(ShapeKind::Rectangle, Rect::new(x, 0.0, x + 10.0, 10.0)).expect("a shape")
    }

    fn fill(&mut self, id: NodeId, c: Color) {
        self.ed.select_ids(&[id], false);
        self.ed.set_fill(c);
    }

    fn sync(&mut self) {
        self.p.flush(self.ed.doc());
        self.p.receive(&mut self.ed, false);
    }
}

/// A page with two rectangles and two frames.
struct Start {
    doc: Document,
    page: NodeId,
    a: NodeId,
    b: NodeId,
    f: NodeId,
    g: NodeId,
}

fn start() -> Start {
    let mut ed = Editor::new(Document::new(1));
    let a = ed.add_shape(ShapeKind::Rectangle, Rect::new(0.0, 0.0, 50.0, 50.0)).unwrap();
    let b = ed.add_shape(ShapeKind::Ellipse, Rect::new(100.0, 0.0, 150.0, 50.0)).unwrap();
    let f = ed.add_frame(Rect::new(0.0, 200.0, 100.0, 300.0)).unwrap();
    let g = ed.add_frame(Rect::new(200.0, 200.0, 300.0, 300.0)).unwrap();
    Start { page: ed.current_page(), doc: ed.doc().clone(), a, b, f, g }
}

fn host(doc: &Document) -> (Host, Seat) {
    let cfg = HostConfig { bind: IpAddr::V4(Ipv4Addr::LOCALHOST), port: 0, name: "Hana".into() };
    let (h, joined) = Host::start(doc.clone(), cfg, wake()).expect("hosting");
    let ed = Editor::new(doc.clone());
    let p = Participant::new(joined, ed.doc());
    (h, Seat { ed, p })
}

fn join_at(addr: SocketAddr, h: &Host, name: &str) -> Seat {
    let (joined, doc) = connect(addr, h.code(), name, None, wake()).expect("joining");
    let ed = Editor::new(doc);
    let p = Participant::new(joined, ed.doc());
    Seat { ed, p }
}

fn join(h: &Host, name: &str) -> Seat {
    join_at(h.addr(), h, name)
}

/// Lets everyone send and take changes until they all hold the host's document.
fn settle(h: &Host, seats: &mut [&mut Seat]) -> Document {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        for s in seats.iter_mut() {
            s.sync();
            assert_eq!(s.p.closed(), None, "nobody drops out");
        }
        let (doc, seq) = h.document().expect("the host answers");
        if seats.iter().all(|s| s.p.pending() == 0 && s.p.seq() == seq && same_document(s.ed.doc(), &doc)) {
            rf_io::validate_document(&doc).expect("the shared document stays valid");
            return doc;
        }
        assert!(Instant::now() < deadline, "the session did not settle");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Waits until `f` holds, syncing `s`.
fn until(s: &mut Seat, what: &str, f: impl Fn(&Seat) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !f(s) {
        s.p.receive(&mut s.ed, false);
        assert!(Instant::now() < deadline, "waited too long for: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn names(s: &Seat) -> Vec<String> {
    s.p.people().iter().map(|p| p.name.clone()).collect()
}

#[test]
fn three_people_editing_at_once_end_with_the_same_document() {
    let st = start();
    let (h, mut hana) = host(&st.doc);
    let mut ana = join(&h, "Ana");
    let mut ben = join(&h, "Ben");
    // All at once, before anyone hears of the others' edits:
    let (na, nb, nh) = (ana.shape(400.0), ben.shape(500.0), hana.shape(600.0)); // a layer each
    assert!(ana.ed.rename(st.a, "Ana's".into())); // different fields of one layer
    ben.fill(st.a, red());
    ana.fill(st.b, blue()); // an edit inside what someone else removes
    hana.ed.select_ids(&[st.b], false);
    hana.ed.delete_selection();
    ana.ed.select_ids(&[st.f], false); // the same field of one layer
    ana.ed.nudge(Vec2::new(5.0, 0.0));
    ben.ed.select_ids(&[st.f], false);
    ben.ed.nudge(Vec2::new(0.0, 7.0));
    for s in [&mut ana, &mut ben, &mut hana] {
        assert!(s.p.flush(s.ed.doc()));
    }
    let doc = settle(&h, &mut [&mut hana, &mut ana, &mut ben]);
    let kids = doc.children(st.page);
    assert!([na, nb, nh].iter().all(|n| kids.contains(n)), "every new layer is there");
    let a = doc.get(st.a).unwrap();
    assert_eq!((a.name.as_str(), &a.fills), ("Ana's", &vec![Paint::Solid(red())]), "both edits to one layer stay");
    assert!(doc.get(st.b).is_none(), "a removal wins over an edit inside it");
    let moved = doc.get(st.f).unwrap().transform.translation();
    assert!(moved == Vec2::new(5.0, 200.0) || moved == Vec2::new(0.0, 207.0), "one of the two moves wins: {moved:?}");
    assert_eq!(names(&hana), ["Hana", "Ana", "Ben"]);
    assert_ne!(hana.p.people()[1].colour, hana.p.people()[2].colour);
}

#[test]
fn layers_added_on_top_at_once_stay_on_top_in_the_order_they_arrive() {
    let st = start();
    let (h, mut hana) = host(&st.doc);
    let mut ana = join(&h, "Ana");
    let mut ben = join(&h, "Ben");
    let mut made = Vec::new();
    for round in 0..5 {
        let x = f64::from(round) * 20.0;
        made.extend([ana.shape(x), ben.shape(x + 1000.0)]);
        ana.p.flush(ana.ed.doc());
        ben.p.flush(ben.ed.doc());
        // Some rounds hear of each other half way.
        if round % 2 == 0 {
            ana.p.receive(&mut ana.ed, false);
        }
    }
    let doc = settle(&h, &mut [&mut hana, &mut ana, &mut ben]);
    let kids = doc.children(st.page);
    assert_eq!(&kids[..4], &[st.a, st.b, st.f, st.g], "what was there stays below");
    assert_eq!(kids.len(), 4 + made.len());
    let mine = |who: &[NodeId]| kids.iter().filter(|k| who.contains(k)).copied().collect::<Vec<_>>();
    let ana_made: Vec<NodeId> = made.iter().copied().step_by(2).collect();
    assert_eq!(mine(&ana_made), ana_made, "each person's layers keep their order");
}

#[test]
fn undo_takes_back_only_my_own_edits() {
    let st = start();
    let (h, mut hana) = host(&st.doc);
    let mut ana = join(&h, "Ana");
    let na = ana.shape(400.0);
    ana.fill(st.a, red());
    settle(&h, &mut [&mut hana, &mut ana]);
    let nh = hana.shape(500.0);
    hana.fill(st.b, blue());
    settle(&h, &mut [&mut hana, &mut ana]);
    assert!(ana.ed.undo(), "Ana's fill"); // her steps survive Hana's unrelated edits
    assert!(ana.ed.undo(), "Ana's layer");
    let doc = settle(&h, &mut [&mut hana, &mut ana]);
    assert!(doc.get(na).is_none() && doc.get(nh).is_some());
    assert_ne!(doc.get(st.a).unwrap().fills, vec![Paint::Solid(red())]);
    assert_eq!(doc.get(st.b).unwrap().fills, vec![Paint::Solid(blue())], "Hana's edit stays");
    // Someone else changed what my step changed: that step (and older ones) go.
    ana.fill(st.a, red());
    settle(&h, &mut [&mut hana, &mut ana]);
    hana.fill(st.a, blue());
    settle(&h, &mut [&mut hana, &mut ana]);
    assert!(!ana.ed.undo(), "nothing of Ana's to undo over Hana's change");
}

/// A TCP connection that can be cut: forwards one connection to `to`.
struct Cable {
    addr: SocketAddr,
    ends: Arc<Mutex<Vec<TcpStream>>>,
}

impl Cable {
    fn to(to: SocketAddr) -> Cable {
        let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let addr = l.local_addr().unwrap();
        let ends = Arc::new(Mutex::new(Vec::new()));
        let e = ends.clone();
        std::thread::spawn(move || {
            let (a, _) = l.accept().unwrap();
            let b = TcpStream::connect(to).unwrap();
            e.lock().unwrap().extend([a.try_clone().unwrap(), b.try_clone().unwrap()]);
            let (a2, b2) = (a.try_clone().unwrap(), b.try_clone().unwrap());
            std::thread::spawn(move || pipe(a, b));
            pipe(b2, a2);
        });
        Cable { addr, ends }
    }

    fn cut(&self) {
        for s in self.ends.lock().unwrap().iter() {
            let _ = s.shutdown(Shutdown::Both);
        }
    }
}

fn pipe(mut from: TcpStream, mut to: TcpStream) {
    let _ = std::io::copy(&mut from, &mut to);
    let _ = to.shutdown(Shutdown::Both);
}

#[test]
fn someone_cut_off_joins_again_and_keeps_their_changes() {
    let st = start();
    let (h, mut hana) = host(&st.doc);
    let cable = Cable::to(h.addr());
    let mut ana = join_at(cable.addr, &h, "Ana");
    settle(&h, &mut [&mut hana, &mut ana]);
    // A change that may or may not reach the host before the cable is cut.
    let early = ana.shape(400.0);
    assert!(ana.p.flush(ana.ed.doc()));
    cable.cut();
    until(&mut ana, "Ana notices", |s| s.p.closed().is_some());
    until(&mut hana, "Hana sees Ana go", |s| s.p.people().len() == 1);
    // Both go on meanwhile.
    let offline = ana.shape(500.0);
    assert!(ana.ed.rename(st.a, "Ana's".into()));
    hana.fill(st.a, red());
    hana.sync();
    let (joined, fresh) = connect(h.addr(), h.code(), "Ana", Some(ana.p.key()), wake()).expect("joining again");
    assert_eq!(ana.p.rejoin(&mut ana.ed, joined, fresh), None);
    let doc = settle(&h, &mut [&mut hana, &mut ana]);
    assert!(doc.get(early).is_some() && doc.get(offline).is_some(), "nothing Ana made is lost");
    assert_eq!(doc.children(st.page).iter().filter(|k| **k == early).count(), 1);
    let a = doc.get(st.a).unwrap();
    assert_eq!((a.name.as_str(), &a.fills), ("Ana's", &vec![Paint::Solid(red())]));
    assert_eq!(names(&hana), ["Hana", "Ana"]);
    assert!(ana.ed.is_dirty());
}

#[test]
fn joining_again_before_the_host_noticed_replaces_the_old_connection() {
    let st = start();
    let (h, mut hana) = host(&st.doc);
    let mut ana = join(&h, "Ana");
    settle(&h, &mut [&mut hana, &mut ana]);
    // As if Ana's computer lost the network: the host still sees her old connection.
    let key = ana.p.key().to_string();
    let (joined, fresh) = connect(h.addr(), h.code(), "Ana", Some(&key), wake()).unwrap();
    ana.p.rejoin(&mut ana.ed, joined, fresh);
    until(&mut hana, "one Ana", |s| s.p.people().len() == 2);
    ana.shape(400.0);
    settle(&h, &mut [&mut hana, &mut ana]);
    assert_eq!(names(&hana), ["Hana", "Ana"]);
}

#[test]
fn two_people_putting_two_frames_inside_each_other_keeps_the_first() {
    let st = start();
    let (h, mut hana) = host(&st.doc);
    let mut ana = join(&h, "Ana");
    settle(&h, &mut [&mut hana, &mut ana]);
    // Hana puts f into g and the host merges it before Ana's g-into-f arrives.
    assert!(hana.ed.move_node(st.f, st.g, 0));
    assert!(hana.p.flush(hana.ed.doc()));
    let deadline = Instant::now() + Duration::from_secs(30);
    while h.document().unwrap().1 == 0 {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(ana.ed.move_node(st.g, st.f, 0));
    assert!(ana.p.flush(ana.ed.doc()));
    // Ana's copy cannot follow; she joins again and gets the host's.
    until(&mut ana, "Ana is out of step", |s| s.p.closed().is_some());
    let (joined, fresh) = connect(h.addr(), h.code(), "Ana", Some(ana.p.key()), wake()).unwrap();
    ana.p.rejoin(&mut ana.ed, joined, fresh);
    let doc = settle(&h, &mut [&mut hana, &mut ana]);
    assert_eq!(doc.get(st.f).unwrap().parent, Some(st.g));
    assert_eq!(doc.get(st.g).unwrap().parent, Some(st.page));
}

#[test]
fn the_hosts_own_side_reattaches_after_getting_out_of_step() {
    let st = start();
    let (h, mut hana) = host(&st.doc);
    let mut ana = join(&h, "Ana");
    settle(&h, &mut [&mut hana, &mut ana]);
    assert!(ana.ed.move_node(st.f, st.g, 0));
    assert!(ana.p.flush(ana.ed.doc()));
    let deadline = Instant::now() + Duration::from_secs(30);
    while h.document().unwrap().1 == 0 {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(hana.ed.move_node(st.g, st.f, 0));
    assert!(hana.p.flush(hana.ed.doc()));
    until(&mut hana, "Hana's side is out of step", |s| s.p.closed().is_some());
    let made = hana.shape(700.0); // made while out of step
    let (joined, fresh) = h.reattach(wake()).unwrap();
    hana.p.rejoin(&mut hana.ed, joined, fresh);
    let doc = settle(&h, &mut [&mut hana, &mut ana]);
    assert_eq!(doc.get(st.f).unwrap().parent, Some(st.g));
    assert!(doc.get(made).is_some());
}

/// A client that speaks the protocol by hand.
struct Raw(TcpStream);

impl Raw {
    fn join(h: &Host) -> (Raw, Document) {
        let mut r = Raw(TcpStream::connect(h.addr()).unwrap());
        r.0.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
        r.send(&Msg::Hello { v: wire::VERSION, code: h.code().into(), name: "Eve".into(), resume: None });
        let Msg::Welcome { doc, .. } = r.recv() else { panic!("no welcome") };
        (r, rf_io::document_from_str(&doc).unwrap())
    }

    fn send(&mut self, m: &Msg) {
        wire::write_frame(&mut self.0, &m.to_bytes()).unwrap();
    }

    fn recv(&mut self) -> Msg {
        Msg::parse(&wire::read_frame(&mut self.0, wire::MAX_FROM_HOST).unwrap()).unwrap()
    }

    /// The next patch or refusal (people and presence aside).
    fn answer(&mut self) -> Msg {
        loop {
            match self.recv() {
                m @ (Msg::Patch { .. } | Msg::Reject { .. }) => return m,
                _ => {}
            }
        }
    }
}

fn set(id: NodeId, field: &str, v: serde_json::Value) -> FieldSet {
    let mut set = serde_json::Map::new();
    set.insert(field.into(), v);
    FieldSet { id, set, unset: Vec::new() }
}

#[test]
fn changes_that_would_break_the_document_are_refused() {
    let st = start();
    let (h, mut hana) = host(&st.doc);
    let (mut eve, _) = Raw::join(&h);
    let page = st.page;
    let bad = [
        Change { updated: vec![set(st.a, "opacity", 7.0.into())], ..Change::default() },
        Change { updated: vec![set(st.a, "transform", "sideways".into())], ..Change::default() },
        Change { moves: vec![Move { node: page, parent: st.a, before: None }], ..Change::default() },
        Change { moves: vec![Move { node: st.a, parent: doc_root(&st.doc), before: None }], ..Change::default() },
    ];
    for (i, mut c) in bad.into_iter().enumerate() {
        c.id = i as u64 + 1;
        eve.send(&Msg::Change { change: c });
        match eve.answer() {
            Msg::Reject { id, patch, .. } => {
                assert_eq!(id, i as u64 + 1);
                assert!(patch.nodes.iter().all(|n| st.doc.get(n.id) == Some(n)), "the host's state of what it touched");
            }
            m => panic!("change {i} was not refused: {m:?}"),
        }
    }
    let (doc, seq) = h.document().unwrap();
    assert_eq!(seq, 0);
    assert!(same_document(&doc, &st.doc), "the shared document is untouched");
    // The connection stays, and a good change goes through to everyone.
    eve.send(&Msg::Change { change: Change { id: 9, updated: vec![set(st.a, "name", "Eve's".into())], ..Change::default() } });
    assert!(matches!(eve.answer(), Msg::Patch { ack: Some(9), .. }));
    until(&mut hana, "Hana gets Eve's change", |s| s.ed.doc().get(st.a).unwrap().name == "Eve's");
}

fn doc_root(d: &Document) -> NodeId {
    d.root()
}

#[test]
fn wrong_join_codes_and_oversized_hellos_are_turned_away() {
    let st = start();
    let (h, _hana) = host(&st.doc);
    for _ in 0..5 {
        let e = connect(h.addr(), "2222-2222", "Eve", None, wake()).unwrap_err();
        assert!(e.contains("Wrong join code"), "{e}");
    }
    let e = connect(h.addr(), h.code(), "Eve", None, wake()).unwrap_err();
    assert!(e.contains("Too many wrong join codes"), "{e}");
    // A length beyond the hello's limit: closed without reading on.
    let (h, _hana) = host(&st.doc);
    let mut s = TcpStream::connect(h.addr()).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    s.write_all(&(1u32 << 30).to_be_bytes()).unwrap();
    let mut buf = [0u8; 16];
    assert_eq!(s.read(&mut buf).unwrap_or(0), 0);
    // The code is forgiving about case and dashes.
    let typed = h.code().to_lowercase().replace('-', " ");
    assert!(connect(h.addr(), &typed, "Ana", None, wake()).is_ok());
}

#[test]
fn people_see_where_the_others_are_and_who_left() {
    let st = start();
    let (h, mut hana) = host(&st.doc);
    let mut ana = join(&h, "Ana");
    let here = Presence { page: Some(st.page), cursor: Some([10.0, 20.0]), selection: vec![st.a] };
    ana.p.set_presence(here.clone());
    until(&mut hana, "Hana sees Ana's pointer", |s| s.p.others().any(|(p, pr)| p.name == "Ana" && *pr == here));
    let mut ben = join(&h, "Ben");
    until(&mut ben, "a newcomer sees Ana's pointer at once", |s| s.p.others().any(|(p, pr)| p.name == "Ana" && *pr == here));
    ana.p.leave();
    until(&mut hana, "Ana is gone", |s| s.p.people().len() == 2);
    until(&mut ben, "Ana's pointer is gone", |s| s.p.others().all(|(p, _)| p.name != "Ana"));
    drop(h);
    until(&mut ben, "the host ended the session", |s| s.p.closed().is_some());
    assert_eq!(ben.p.closed(), Some("The host ended the session."));
}

#[test]
fn an_image_travels_once_with_the_layers_that_use_it() {
    let st = start();
    let (h, mut hana) = host(&st.doc);
    let mut ana = join(&h, "Ana");
    let (mut eve, _) = Raw::join(&h);
    let png = rf_io::encode_png(2, 2, &[200; 16]).unwrap();
    let img = ana.ed.add_image(ImageBlob { format: ImageFormat::Png, width: 2, height: 2, bytes: png.into() }).unwrap();
    let paint = vec![Paint::Image(ImagePaint::new(img.clone(), ImageScaleMode::Fill))];
    ana.ed.select_ids(&[st.a], false);
    ana.ed.set_fills(paint.clone());
    settle(&h, &mut [&mut hana, &mut ana]);
    let Msg::Patch { patch, .. } = eve.answer() else { panic!() };
    assert_eq!(patch.images.keys().collect::<Vec<_>>(), [&img], "the image comes with the first layer that uses it");
    ana.ed.select_ids(&[st.b], false);
    ana.ed.set_fills(paint);
    let doc = settle(&h, &mut [&mut hana, &mut ana]);
    let Msg::Patch { patch, .. } = eve.answer() else { panic!() };
    assert!(patch.images.is_empty() && !patch.nodes.is_empty(), "and not again");
    assert!(doc.image(&img).is_some() && hana.ed.doc().image(&img).is_some());
    // A newcomer gets it with the document.
    let ben = join(&h, "Ben");
    assert!(ben.ed.doc().image(&img).is_some());
}
