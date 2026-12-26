//! The wire: length-prefixed JSON frames over TCP, the messages, join codes, names and the
//! network address to offer.

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};

use rf_model::NodeId;
use serde::{Deserialize, Serialize};

use crate::patch::{Change, Patch};

/// Protocol version; a host refuses other versions.
pub const VERSION: u32 = 1;
/// The first frame (hello) before the join code is checked.
pub const MAX_HELLO: usize = 8 * 1024;
/// A frame from a person who joined (a change may carry images: up to 32 MB each, as base64).
pub const MAX_FROM_PEER: usize = 96 * 1024 * 1024;
/// A frame from the host (a snapshot of the whole document; files are at most 128 MB).
pub const MAX_FROM_HOST: usize = 256 * 1024 * 1024;
/// Selected layers shown to others, at most.
pub const MAX_PRESENCE_SELECTION: usize = 1000;
/// Characters of a person's name.
pub const MAX_NAME_CHARS: usize = 32;

/// Writes one frame: its length (4 bytes, big-endian), then the bytes.
pub fn write_frame(w: &mut impl Write, bytes: &[u8]) -> std::io::Result<()> {
    let n = u32::try_from(bytes.len()).map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "frame too large"))?;
    w.write_all(&n.to_be_bytes())?;
    w.write_all(bytes)?;
    w.flush()
}

/// Reads one frame of at most `max` bytes (memory grows with what arrives, not with what the
/// length promises).
pub fn read_frame(r: &mut impl Read, max: usize) -> std::io::Result<Vec<u8>> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let n = u32::from_be_bytes(len) as usize;
    if n > max {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, format!("a message of {n} bytes is over the limit of {max}")));
    }
    let mut buf = Vec::with_capacity(n.min(64 * 1024));
    r.take(n as u64).read_to_end(&mut buf)?;
    if buf.len() != n {
        return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "the connection closed in the middle of a message"));
    }
    Ok(buf)
}

/// A person in the session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Person {
    pub peer: u32,
    pub name: String,
    pub colour: [u8; 3],
    pub host: bool,
}

/// Where a person is: page, pointer (world coordinates) and selection.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Presence {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub selection: Vec<NodeId>,
}

impl Presence {
    /// Finite coordinates and a bounded selection.
    pub fn sanitized(mut self) -> Presence {
        if self.cursor.is_some_and(|c| !c.iter().all(|v| v.is_finite())) {
            self.cursor = None;
        }
        self.selection.truncate(MAX_PRESENCE_SELECTION);
        self
    }
}

/// Every message, both ways.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum Msg {
    /// A joining person's first message; `resume`: the key of their connection before, when
    /// they join again after losing it.
    Hello {
        v: u32,
        code: String,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resume: Option<String>,
    },
    /// The host's answer: who you are, the session number your new ids use, and the whole
    /// document (the `.rf` file's text) as of patch `seq`. `key` names this connection for a
    /// later `resume`; `done`: the last change of the resumed connection the host handled
    /// (merged or refused), when it knows.
    Welcome {
        you: u32,
        session: u32,
        seq: u64,
        people: Vec<Person>,
        doc: String,
        key: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        done: Option<u64>,
    },
    Refused { why: String },
    Change { change: Change },
    /// The host merged a change (`from`'s, numbered `ack` by them).
    Patch { seq: u64, from: u32, ack: Option<u64>, patch: Patch },
    /// The host refused change `id`; `patch` holds the host's state of what it touched.
    Reject { id: u64, why: String, patch: Patch },
    Presence { peer: u32, presence: Presence },
    People { people: Vec<Person> },
    Ping,
    Bye { why: String },
}

impl Msg {
    pub fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }

    pub fn parse(bytes: &[u8]) -> Result<Msg, String> {
        serde_json::from_slice(bytes).map_err(|e| format!("unreadable message: {e}"))
    }
}

/// Letters and digits that cannot be mistaken for each other (no 0/O, 1/I/L).
const CODE_ALPHABET: &[u8; 31] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";

/// A new join code: 8 characters (about 40 random bits) as `ABCD-EFGH`.
pub fn new_join_code() -> std::io::Result<String> {
    let mut chars = String::new();
    while chars.len() < 8 {
        let mut b = [0u8; 16];
        getrandom::fill(&mut b).map_err(|e| std::io::Error::other(format!("no OS random numbers: {e}")))?;
        // 248 = 8 * 31: dropping larger bytes keeps every character equally likely.
        for x in b.iter().filter(|x| **x < 248).take(8 - chars.len()) {
            chars.push(CODE_ALPHABET[usize::from(*x) % 31] as char);
        }
    }
    Ok(format!("{}-{}", &chars[..4], &chars[4..]))
}

/// A random key that names a connection (32 hex digits).
pub fn new_key() -> std::io::Result<String> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|e| std::io::Error::other(format!("no OS random numbers: {e}")))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// A join code as typed: case, spaces and dashes do not matter.
pub fn normalize_code(code: &str) -> String {
    code.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_uppercase()).collect()
}

/// Equal-length byte strings compared without an early exit.
pub fn same_code(a: &str, b: &str) -> bool {
    let (a, b) = (normalize_code(a), normalize_code(b));
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// A name as shown to others: no control characters, at most `MAX_NAME_CHARS`, "Guest"
/// when empty.
pub fn clean_name(name: &str) -> String {
    let s: String = name.chars().filter(|c| !c.is_control()).take(MAX_NAME_CHARS).collect();
    let s = s.trim();
    if s.is_empty() { "Guest".to_string() } else { s.to_string() }
}

/// The user's account name, as a default for their name in a session.
pub fn default_name() -> String {
    let n = std::env::var("USERNAME").or_else(|_| std::env::var("USER")).unwrap_or_default();
    clean_name(&n)
}

/// Colours of people's cursors and selections, by join order (the host's first).
pub const COLOURS: [[u8; 3]; 8] =
    [[230, 76, 60], [39, 174, 96], [142, 68, 173], [243, 156, 18], [22, 160, 133], [211, 84, 0], [41, 128, 185], [192, 57, 43]];

/// This computer's address on the local network: the one the system would use to reach
/// other computers (no packet is sent). `None` when there is no network.
pub fn lan_ip() -> Option<Ipv4Addr> {
    let probe = |target: &str| -> Option<Ipv4Addr> {
        let s = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
        s.connect(target).ok()?;
        match s.local_addr().ok()?.ip() {
            IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_unspecified() => Some(ip),
            _ => None,
        }
    };
    // Documentation and private addresses: routed like any other, never contacted.
    ["192.0.2.1:9", "10.255.255.254:9", "172.31.255.254:9", "192.168.255.254:9"].into_iter().find_map(probe)
}

/// Addresses allowed to join: this computer and private networks (home and office ranges,
/// link-local).
pub fn local_network(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_loopback() || v.is_private() || v.is_link_local(),
        IpAddr::V6(v) => v.is_loopback() || v.is_unique_local() || v.is_unicast_link_local() || v.to_ipv4_mapped().is_some_and(|m| local_network(IpAddr::V4(m))),
    }
}

/// Parses "host:port" as typed (an address, not a name: nothing is looked up).
pub fn parse_address(text: &str) -> Result<SocketAddr, String> {
    text.trim().parse::<SocketAddr>().map_err(|_| "Type the host's address as shown in its Collaboration window, like 192.168.1.20:52000".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip_and_respect_their_limit() {
        let mut buf = Vec::new();
        write_frame(&mut buf, b"hello").unwrap();
        write_frame(&mut buf, b"").unwrap();
        let mut r = &buf[..];
        assert_eq!(read_frame(&mut r, 5).unwrap(), b"hello");
        assert_eq!(read_frame(&mut r, 5).unwrap(), b"");
        let mut r = &buf[..];
        assert_eq!(read_frame(&mut r, 4).unwrap_err().kind(), std::io::ErrorKind::InvalidData);
        // A length that promises more than arrives.
        let mut r = &[0u8, 0, 0, 9, b'a'][..];
        assert_eq!(read_frame(&mut r, 100).unwrap_err().kind(), std::io::ErrorKind::UnexpectedEof);
    }

    #[test]
    fn join_codes_are_random_readable_and_forgiving() {
        let (a, b) = (new_join_code().unwrap(), new_join_code().unwrap());
        assert_ne!(a, b);
        assert_eq!(a.len(), 9);
        assert_eq!(a.as_bytes()[4], b'-');
        assert!(normalize_code(&a).bytes().all(|c| CODE_ALPHABET.contains(&c)));
        assert!(same_code(&a, &a.to_lowercase().replace('-', " ")));
        assert!(!same_code(&a, &b));
        assert!(!same_code("ABCD", "ABCDE"));
    }

    #[test]
    fn names_and_addresses() {
        assert_eq!(clean_name("  Ann\u{7}e  "), "Anne");
        assert_eq!(clean_name(""), "Guest");
        assert_eq!(clean_name(&"x".repeat(100)).chars().count(), MAX_NAME_CHARS);
        for ok in ["127.0.0.1", "10.1.2.3", "172.20.0.1", "192.168.1.5", "169.254.3.4", "::1", "fd00::1", "fe80::1"] {
            assert!(local_network(ok.parse().unwrap()), "{ok}");
        }
        for bad in ["8.8.8.8", "172.32.0.1", "100.64.0.1", "2001:db8::1"] {
            assert!(!local_network(bad.parse().unwrap()), "{bad}");
        }
        assert_eq!(parse_address(" 192.168.1.20:52000 ").unwrap(), "192.168.1.20:52000".parse().unwrap());
        assert!(parse_address("myhost:52000").is_err());
    }

    #[test]
    fn messages_round_trip() {
        let m = Msg::Presence { peer: 3, presence: Presence { page: None, cursor: Some([1.5, -2.0]), selection: vec![] } };
        assert_eq!(Msg::parse(&m.to_bytes()).unwrap(), m);
        assert!(Msg::parse(b"{\"t\":\"nope\"}").is_err());
        let p = Presence { cursor: Some([f64::NAN, 0.0]), selection: vec![NodeId { session: 1, seq: 1 }; 2000], ..Presence::default() }.sanitized();
        assert_eq!((p.cursor, p.selection.len()), (None, MAX_PRESENCE_SELECTION));
    }
}
