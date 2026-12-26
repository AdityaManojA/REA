//! Collaboration over a local network: two or more people edit one file, with no server,
//! account or internet.
//!
//! One person hosts their open document ([`Host`]): rf listens on this computer's local
//! network address at a free port, and others join with that address and an 8-character
//! join code ([`connect`]). Everything is plain `std::net` and threads; messages are JSON in
//! length-prefixed frames ([`wire`]).
//!
//! Consistency: the host is the authority. Each person's editor stays the one they edit; a
//! [`Participant`] compares it with the state last sent or received and sends what changed
//! as a [`patch::Change`] (at most every few dozen milliseconds, and whenever a change from
//! someone else arrives). The host merges changes in the order they arrive, checks every
//! result with rf-io's document validation, numbers it and sends it to everyone as a
//! [`patch::Patch`]. Everyone shows their own edits at once; a change from someone else does
//! not overwrite what they changed and the host has not acknowledged yet (the host will
//! apply theirs after it), and when the host refuses a change its sender goes back to the
//! host's state of what it touched.
//!
//! Joining sends the whole document first (the `.rf` text); images then travel once each,
//! by content hash. New ids never collide: each person gets their own id session.
//!
//! Undo is per person: the editor drops undo steps that refer to what someone else changed
//! since (see `rf_editor::Touched`).

pub mod client;
pub mod host;
pub mod patch;
pub mod wire;

use std::net::{Shutdown, TcpStream};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::Duration;

pub use client::{connect, Joined, Participant, Update};
pub use host::{Host, HostConfig};
pub use wire::{Person, Presence};

/// Wakes the UI thread when something arrived (the app's event loop proxy).
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// What reaches a participant from its connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Incoming {
    Frame(Vec<u8>),
    /// The connection ended, and why.
    Closed(String),
}

/// One participant's connection to the host: a TCP socket with a reader and a writer thread,
/// or the host's own in-process channel.
pub struct Link {
    send: Box<dyn Fn(&wire::Msg) -> bool + Send>,
    recv: Receiver<Incoming>,
    close: Option<Box<dyn FnOnce() + Send>>,
}

impl std::fmt::Debug for Link {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Link")
    }
}

impl Link {
    pub(crate) fn new(send: Box<dyn Fn(&wire::Msg) -> bool + Send>, recv: Receiver<Incoming>, close: Option<Box<dyn FnOnce() + Send>>) -> Self {
        Link { send, recv, close }
    }

    /// A link over `stream` (connected and past the hello). Frames from it wake `wake`.
    pub(crate) fn tcp(stream: TcpStream, wake: Wake) -> std::io::Result<Link> {
        let (reader, writer, closer) = (stream.try_clone()?, stream.try_clone()?, stream);
        let (out, frames) = channel::<Arc<Vec<u8>>>();
        std::thread::Builder::new().name("rf-collab-send".into()).spawn(move || write_loop(writer, &frames))?;
        let (tx, recv) = channel();
        std::thread::Builder::new().name("rf-collab-recv".into()).spawn(move || {
            let mut reader = reader;
            let _ = reader.set_read_timeout(Some(host::SILENCE));
            loop {
                let (msg, end) = match wire::read_frame(&mut reader, wire::MAX_FROM_HOST) {
                    Ok(bytes) => (Incoming::Frame(bytes), false),
                    Err(e) => (Incoming::Closed(closed_why(&e)), true),
                };
                let gone = tx.send(msg).is_err();
                wake();
                if end || gone {
                    return;
                }
            }
        })?;
        Ok(Link::new(
            Box::new(move |m: &wire::Msg| out.send(Arc::new(m.to_bytes())).is_ok()),
            recv,
            Some(Box::new(move || _ = closer.shutdown(Shutdown::Both))),
        ))
    }

    pub fn send(&self, m: &wire::Msg) -> bool {
        (self.send)(m)
    }

    pub fn try_recv(&self) -> Option<Incoming> {
        self.recv.try_recv().ok()
    }

    /// Waits up to `timeout` for the next message (tests).
    pub fn recv_timeout(&self, timeout: Duration) -> Option<Incoming> {
        self.recv.recv_timeout(timeout).ok()
    }

    /// Closes the connection (the threads end).
    pub fn close(&mut self) {
        if let Some(c) = self.close.take() {
            c();
        }
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.close();
    }
}

/// A short reason for a connection that ended.
fn closed_why(e: &std::io::Error) -> String {
    use std::io::ErrorKind as K;
    match e.kind() {
        K::UnexpectedEof | K::ConnectionReset | K::ConnectionAborted | K::BrokenPipe => "The connection to the host was lost.".into(),
        K::WouldBlock | K::TimedOut => "The host stopped answering.".into(),
        _ => format!("The connection ended: {e}"),
    }
}

/// Writes queued frames to `stream`; a ping after `PING_EVERY` of quiet keeps the
/// connection alive (the other side closes it after `SILENCE`).
pub(crate) fn write_loop(mut stream: TcpStream, frames: &Receiver<Arc<Vec<u8>>>) {
    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
    let ping = Arc::new(wire::Msg::Ping.to_bytes());
    loop {
        let f = match frames.recv_timeout(host::PING_EVERY) {
            Ok(f) => f,
            Err(RecvTimeoutError::Timeout) => ping.clone(),
            Err(RecvTimeoutError::Disconnected) => break,
        };
        if wire::write_frame(&mut stream, &f).is_err() {
            break;
        }
    }
    let _ = stream.shutdown(Shutdown::Both);
}
