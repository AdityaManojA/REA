//! Developer handoff (wave 5): notes and links for developers on any node, and a "ready for
//! handoff" mark on top-level frames that remembers what the frame looked like when marked.
//!
//! Handoff data is not design: it is skipped by the ready fingerprint, never synced from a
//! main component into its instances, and never exported. Files without it load with none.

use serde::{Deserialize, Serialize};

use crate::{Document, Node, NodeId, NodeKind};

/// Per node: at most this many annotations and this many dev links.
pub const MAX_ANNOTATIONS: usize = 50;
pub const MAX_DEV_LINKS: usize = 20;
/// An annotation's text is 1..=this many chars.
pub const MAX_NOTE_CHARS: usize = 2000;
/// A dev link's title is at most this many chars (empty: the URL is shown).
pub const MAX_LINK_TITLE_CHARS: usize = 200;
/// A dev link's URL is at most this many chars.
pub const MAX_URL_CHARS: usize = 2048;

/// The properties an annotation can call out, by the names files and tools use.
pub const CALLOUT_PROPERTIES: [&str; 12] = [
    "width",
    "height",
    "position",
    "fill",
    "stroke",
    "radius",
    "opacity",
    "effects",
    "typography",
    "layout",
    "gap",
    "padding",
];

/// A note for developers, optionally calling out some of the node's properties (names from
/// `CALLOUT_PROPERTIES`, no duplicates).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Annotation {
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub properties: Vec<String>,
}

/// A link for developers (ticket, docs, code). Only http and https URLs; never fetched.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct DevLink {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    pub url: String,
}

/// A node's handoff data. The default (nothing) is not written to files.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Handoff {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub annotations: Vec<Annotation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<DevLink>,
    /// Top-level frames: marked ready for handoff, holding `fingerprint` of the frame as it
    /// was then. Ignored (not shown) on other nodes, e.g. a frame moved into another one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ready: Option<u64>,
}

impl Handoff {
    pub fn is_empty(&self) -> bool {
        *self == Handoff::default()
    }

    /// Within the limits above, every URL valid, every callout known and listed once.
    pub fn is_valid(&self) -> bool {
        self.annotations.len() <= MAX_ANNOTATIONS
            && self.links.len() <= MAX_DEV_LINKS
            && self.annotations.iter().all(Annotation::is_valid)
            && self.links.iter().all(DevLink::is_valid)
    }
}

impl Annotation {
    pub fn is_valid(&self) -> bool {
        let n = self.text.chars().count();
        let known = self
            .properties
            .iter()
            .all(|p| CALLOUT_PROPERTIES.contains(&p.as_str()));
        let unique = self
            .properties
            .iter()
            .enumerate()
            .all(|(i, p)| !self.properties[..i].contains(p));
        (1..=MAX_NOTE_CHARS).contains(&n) && !self.text.trim().is_empty() && known && unique
    }
}

impl DevLink {
    pub fn is_valid(&self) -> bool {
        self.title.chars().count() <= MAX_LINK_TITLE_CHARS
            && !self.title.chars().any(char::is_control)
            && valid_url(&self.url)
    }

    /// The title, or the URL when there is none.
    pub fn label(&self) -> &str {
        if self.title.is_empty() {
            &self.url
        } else {
            &self.title
        }
    }
}

/// An http or https URL with a host, at most `MAX_URL_CHARS` chars, no spaces or control
/// characters.
pub fn valid_url(url: &str) -> bool {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"));
    let host = rest.map(|r| r.split(['/', '?', '#']).next().unwrap_or(""));
    url.chars().count() <= MAX_URL_CHARS
        && host.is_some_and(|h| !h.is_empty())
        && !url.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// Where a top-level frame stands in the handoff.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandoffStatus {
    NotReady,
    Ready,
    /// Marked ready, and the frame changed since.
    Changed,
}

/// True for the nodes that can be marked ready: frames directly on a page.
pub fn can_mark_ready(doc: &Document, id: NodeId) -> bool {
    doc.get(id)
        .is_some_and(|n| n.kind == NodeKind::Frame && n.parent.is_some_and(|p| doc.is_page(p)))
}

/// The handoff status of `id`; `None` when it cannot be marked ready.
pub fn handoff_status(doc: &Document, id: NodeId) -> Option<HandoffStatus> {
    if !can_mark_ready(doc, id) {
        return None;
    }
    Some(match doc.get(id)?.handoff.ready {
        None => HandoffStatus::NotReady,
        Some(f) if Some(f) == fingerprint(doc, id) => HandoffStatus::Ready,
        Some(_) => HandoffStatus::Changed,
    })
}

/// A hash of `id`'s subtree as designed: every field of every node except handoff data,
/// locks and the frame's own place on the canvas (moving the frame is not a change). FNV-1a
/// over the nodes' debug text, so it is stable across runs; a later version of rf that adds
/// node fields may report a frame marked with an earlier one as changed.
pub fn fingerprint(doc: &Document, id: NodeId) -> Option<u64> {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut stack = vec![id];
    while let Some(cur) = stack.pop() {
        let n = doc.get(cur)?;
        let mut n: Node = n.clone();
        n.handoff = Handoff::default();
        n.locked = false;
        if cur == id {
            n.transform = n.transform.with_translation(kurbo::Vec2::ZERO);
        }
        for b in format!("{n:?}").bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        stack.extend(n.children.iter().rev());
    }
    Some(h)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{NewNode, Paint};
    use kurbo::{Affine, Size};

    #[test]
    fn validity() {
        let note = |t: &str, p: &[&str]| Annotation {
            text: t.into(),
            properties: p.iter().map(|s| s.to_string()).collect(),
        };
        assert!(note("Use the brand colour", &["fill"]).is_valid());
        assert!(!note("  ", &[]).is_valid(), "blank");
        assert!(!note("x", &["colour"]).is_valid(), "unknown property");
        assert!(!note("x", &["fill", "fill"]).is_valid(), "listed twice");
        let link = |u: &str| DevLink {
            title: String::new(),
            url: u.into(),
        };
        assert!(
            link("https://example.com/ticket/1").is_valid()
                && link("http://localhost:8080").is_valid()
        );
        for bad in [
            "ftp://x",
            "https://",
            "https:// x",
            "example.com",
            "javascript:alert(1)",
        ] {
            assert!(!link(bad).is_valid(), "{bad}");
        }
        assert_eq!(link("https://a.b").label(), "https://a.b");
    }

    #[test]
    fn ready_frames_notice_changes_but_not_moves_or_notes() {
        let mut doc = Document::new(1);
        let page = doc.first_page();
        let f = doc
            .insert(
                page,
                0,
                NewNode::new(NodeKind::Frame, "Screen", Size::new(100.0, 80.0)),
            )
            .unwrap();
        let r = doc
            .insert(
                f,
                0,
                NewNode::new(NodeKind::RoundedRectangle, "Card", Size::new(10.0, 10.0)),
            )
            .unwrap();
        assert_eq!(handoff_status(&doc, r), None, "only top-level frames");
        assert_eq!(handoff_status(&doc, f), Some(HandoffStatus::NotReady));
        doc.get_mut(f).unwrap().handoff.ready = fingerprint(&doc, f);
        assert_eq!(handoff_status(&doc, f), Some(HandoffStatus::Ready));
        doc.get_mut(f).unwrap().transform = Affine::translate((500.0, 20.0));
        doc.get_mut(r)
            .unwrap()
            .handoff
            .annotations
            .push(Annotation {
                text: "note".into(),
                properties: Vec::new(),
            });
        doc.get_mut(r).unwrap().locked = true;
        assert_eq!(
            handoff_status(&doc, f),
            Some(HandoffStatus::Ready),
            "moves, notes and locks are not changes"
        );
        doc.get_mut(r).unwrap().fills = vec![Paint::Solid(crate::Color {
            r: 1.0,
            g: 0.0,
            b: 0.0,
            a: 1.0,
        })];
        assert_eq!(handoff_status(&doc, f), Some(HandoffStatus::Changed));
    }
}
