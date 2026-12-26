//! A small, forgiving HTML (and JSX) parser for the HTML import: elements with their
//! attributes, text, and inline `<svg>` kept as its own markup. Not a complete HTML5 tree
//! builder: it knows void elements, raw-text elements (script, style, textarea, title),
//! comments, character references, the implied end tags of `p`, `li`, `dt`, `dd`, `tr`,
//! `td`, `th` and `option`, and closes elements left open when an ancestor ends. JSX (rf's
//! own React export): `className`, self-closing tags, `{/* comments */}` and string
//! expressions; other expressions are skipped.

use std::collections::BTreeMap;

/// At most this many nodes are parsed; the rest of the page is ignored (and counted).
pub(crate) const MAX_DOM_NODES: usize = 50_000;
/// Elements nest at most this deep; deeper ones are flattened into their ancestor.
const MAX_DEPTH: usize = 256;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Content {
    Document,
    Element { tag: String, attrs: Vec<(String, String)> },
    Text(String),
    /// An inline `<svg>` element: the attributes of its start tag and its markup, as written.
    Svg { attrs: Vec<(String, String)>, markup: String },
}

#[derive(Debug, Clone)]
pub(crate) struct DomNode {
    pub content: Content,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
}

/// The parsed page; node 0 is the document.
#[derive(Debug, Clone)]
pub(crate) struct Dom {
    pub nodes: Vec<DomNode>,
    /// What the parser skipped, by name.
    pub skipped: BTreeMap<String, usize>,
}

const VOID: [&str; 15] = ["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr", "keygen"];
const RAW: [&str; 7] = ["script", "style", "textarea", "title", "xmp", "noscript", "template"];
/// Opening one of these closes an open `<p>`.
const CLOSES_P: [&str; 30] = [
    "address", "article", "aside", "blockquote", "details", "div", "dl", "fieldset", "figcaption", "figure", "footer", "form", "h1", "h2", "h3",
    "h4", "h5", "h6", "header", "hgroup", "hr", "main", "menu", "nav", "ol", "p", "pre", "section", "table", "ul",
];

impl Dom {
    pub fn tag(&self, i: usize) -> Option<&str> {
        match &self.nodes.get(i)?.content {
            Content::Element { tag, .. } => Some(tag),
            Content::Svg { .. } => Some("svg"),
            _ => None,
        }
    }

    pub fn attr(&self, i: usize, name: &str) -> Option<&str> {
        match &self.nodes.get(i)?.content {
            Content::Element { attrs, .. } | Content::Svg { attrs, .. } => attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str()),
            _ => None,
        }
    }

    pub fn is_element(&self, i: usize) -> bool {
        matches!(self.nodes.get(i).map(|n| &n.content), Some(Content::Element { .. } | Content::Svg { .. }))
    }

    /// The first element named `tag` in document order.
    pub fn find(&self, tag: &str) -> Option<usize> {
        (0..self.nodes.len()).find(|i| self.tag(*i) == Some(tag))
    }

    /// The elements named `tag` in document order.
    #[cfg(test)]
    pub fn find_all<'a>(&'a self, tag: &'a str) -> impl Iterator<Item = usize> + 'a {
        (0..self.nodes.len()).filter(move |i| self.tag(*i) == Some(tag))
    }

    /// The text of `i` and everything inside it.
    pub fn text_of(&self, i: usize) -> String {
        let mut out = String::new();
        let mut stack = vec![i];
        while let Some(n) = stack.pop() {
            match &self.nodes[n].content {
                Content::Text(t) => out.push_str(t),
                _ => stack.extend(self.nodes[n].children.iter().rev()),
            }
        }
        out
    }
}

/// Makes sure the page has a `body`: content outside one (a fragment) moves into a new
/// `body` element, under `html` when there is one. Head elements stay where they are.
pub(crate) fn ensure_body(dom: &mut Dom) {
    if dom.find("body").is_some() {
        return;
    }
    let host = dom.find("html").unwrap_or(0);
    let body = dom.nodes.len();
    let kids = std::mem::take(&mut dom.nodes[host].children);
    let head = ["head", "title", "meta", "link", "style", "script", "base"];
    let (keep, moved): (Vec<usize>, Vec<usize>) = kids.into_iter().partition(|k| dom.tag(*k).is_some_and(|t| head.contains(&t)));
    for k in &moved {
        dom.nodes[*k].parent = Some(body);
    }
    dom.nodes.push(DomNode { content: Content::Element { tag: "body".into(), attrs: Vec::new() }, parent: Some(host), children: moved });
    dom.nodes[host].children = keep;
    dom.nodes[host].children.push(body);
}

/// Parses `src` as HTML, or as JSX when `jsx` (tag and attribute names keep their case,
/// `className` becomes `class`, any element may close itself).
pub(crate) fn parse(src: &str, jsx: bool) -> Dom {
    let mut p = Parser { src, at: 0, jsx, dom: Dom { nodes: vec![DomNode { content: Content::Document, parent: None, children: Vec::new() }], skipped: BTreeMap::new() }, open: vec![0] };
    p.run();
    p.dom
}

struct Parser<'a> {
    src: &'a str,
    at: usize,
    jsx: bool,
    dom: Dom,
    /// Open elements, the document first.
    open: Vec<usize>,
}

impl<'a> Parser<'a> {
    fn rest(&self) -> &'a str {
        &self.src[self.at..]
    }

    fn skip(&mut self, what: &str) {
        *self.dom.skipped.entry(what.to_string()).or_default() += 1;
    }

    fn full(&mut self) -> bool {
        if self.dom.nodes.len() >= MAX_DOM_NODES {
            self.skip("HTML beyond 50,000 nodes");
            self.at = self.src.len();
            return true;
        }
        false
    }

    fn add(&mut self, content: Content) -> usize {
        let parent = *self.open.last().unwrap_or(&0);
        let i = self.dom.nodes.len();
        self.dom.nodes.push(DomNode { content, parent: Some(parent), children: Vec::new() });
        self.dom.nodes[parent].children.push(i);
        i
    }

    fn text(&mut self, t: &str) {
        if t.is_empty() || self.full() {
            return;
        }
        let decoded = decode_entities(t);
        let parent = *self.open.last().unwrap_or(&0);
        // Joins with a text node just before it.
        if let Some(&last) = self.dom.nodes[parent].children.last() {
            if let Content::Text(prev) = &mut self.dom.nodes[last].content {
                prev.push_str(&decoded);
                return;
            }
        }
        self.add(Content::Text(decoded));
    }

    fn run(&mut self) {
        while self.at < self.src.len() {
            let rest = self.rest();
            if rest.starts_with("<!--") {
                self.at += rest.find("-->").map_or(rest.len(), |e| e + 3);
            } else if rest.starts_with("<!") || rest.starts_with("<?") {
                self.at += rest.find('>').map_or(rest.len(), |e| e + 1);
            } else if rest.starts_with("</") {
                self.end_tag();
            } else if rest.starts_with('<') && rest[1..].starts_with(|c: char| c.is_ascii_alphabetic()) {
                self.start_tag();
            } else if self.jsx && rest.starts_with('{') {
                self.expression();
            } else {
                let first = rest.chars().next().map_or(1, char::len_utf8);
                let stop = rest[first..].find(|c| c == '<' || (self.jsx && c == '{')).map_or(rest.len(), |e| e + first);
                let t = &self.src[self.at..self.at + stop];
                self.at += stop;
                self.text(t);
            }
        }
    }

    /// A JSX `{…}`: a comment is dropped, a string literal is text, anything else skipped.
    fn expression(&mut self) {
        let rest = self.rest();
        let Some(end) = matching_brace(rest) else {
            self.at = self.src.len();
            return self.skip("JSX expression");
        };
        let inner = rest[1..end - 1].trim();
        self.at += end;
        if inner.starts_with("/*") {
            return;
        }
        let quoted = inner.len() >= 2 && (inner.starts_with('"') && inner.ends_with('"') || inner.starts_with('\'') && inner.ends_with('\'') || inner.starts_with('`') && inner.ends_with('`'));
        if quoted {
            let s = inner[1..inner.len() - 1].to_string();
            self.text(&s);
        } else if !inner.is_empty() {
            self.skip("JSX expression");
        }
    }

    fn end_tag(&mut self) {
        let rest = self.rest();
        let close = rest.find('>').map_or(rest.len(), |e| e + 1);
        let name: String = rest[2..close].trim_end_matches('>').trim().chars().take_while(|c| !c.is_whitespace()).collect();
        let name = if self.jsx { name } else { name.to_ascii_lowercase() };
        self.at += close;
        if name == "br" {
            if !self.full() {
                self.add(Content::Element { tag: "br".into(), attrs: Vec::new() });
            }
            return;
        }
        if let Some(k) = self.open.iter().rposition(|i| self.dom.tag(*i) == Some(name.as_str())) {
            if k > 0 {
                self.open.truncate(k);
            }
        }
    }

    fn start_tag(&mut self) {
        let rest = self.rest();
        let name_len = rest[1..].find(|c: char| c.is_whitespace() || c == '>' || c == '/').map_or(rest.len() - 1, |e| e);
        let raw_name = &rest[1..1 + name_len];
        let tag = if self.jsx { raw_name.to_string() } else { raw_name.to_ascii_lowercase() };
        if tag.eq_ignore_ascii_case("svg") {
            return self.svg();
        }
        let (attrs, len, self_closing) = attributes(&rest[1 + name_len..], self.jsx);
        self.at += 1 + name_len + len;
        if self.full() {
            return;
        }
        self.implied_ends(&tag);
        let void = VOID.contains(&tag.as_str());
        let raw = !self.jsx && RAW.contains(&tag.as_str());
        let depth_ok = self.open.len() < MAX_DEPTH;
        if !depth_ok {
            self.skip("HTML nested deeper than 256 elements");
        }
        let id = if depth_ok { Some(self.add(Content::Element { tag: tag.clone(), attrs })) } else { None };
        if raw && !self_closing {
            let rest = self.rest();
            let end = find_ci(rest, &format!("</{tag}")).unwrap_or(rest.len());
            let body = &rest[..end];
            if let Some(id) = id {
                let t = if matches!(tag.as_str(), "textarea" | "title") { decode_entities(body) } else { body.to_string() };
                if !t.is_empty() {
                    let i = self.dom.nodes.len();
                    self.dom.nodes.push(DomNode { content: Content::Text(t), parent: Some(id), children: Vec::new() });
                    self.dom.nodes[id].children.push(i);
                }
            }
            self.at += end;
            let rest = self.rest();
            self.at += rest.find('>').map_or(rest.len(), |e| e + 1);
            return;
        }
        if let Some(id) = id {
            if !void && !(self_closing && self.jsx) {
                self.open.push(id);
            }
        }
    }

    /// Closes what opening `tag` implies: an open `p`, list item, definition, row, cell or
    /// option.
    fn implied_ends(&mut self, tag: &str) {
        if self.jsx {
            return;
        }
        let close_up_to = |p: &Self, names: &[&str], stop: &[&str]| -> Option<usize> {
            for k in (1..p.open.len()).rev() {
                let t = p.dom.tag(p.open[k]).unwrap_or("");
                if names.contains(&t) {
                    return Some(k);
                }
                if stop.contains(&t) {
                    return None;
                }
            }
            None
        };
        let scope = ["button", "table", "td", "th", "html", "body", "template", "caption", "marquee", "object", "applet"];
        let k = if CLOSES_P.contains(&tag) {
            close_up_to(self, &["p"], &scope)
        } else {
            match tag {
                "li" => close_up_to(self, &["li"], &["ul", "ol", "menu", "table"]),
                "dt" | "dd" => close_up_to(self, &["dt", "dd"], &["dl", "table"]),
                "tr" => close_up_to(self, &["tr"], &["table", "tbody", "thead", "tfoot"]),
                "td" | "th" => close_up_to(self, &["td", "th"], &["tr", "table"]),
                "tbody" | "thead" | "tfoot" => close_up_to(self, &["tbody", "thead", "tfoot"], &["table"]),
                "option" => close_up_to(self, &["option"], &["select", "datalist"]),
                _ => None,
            }
        };
        if let Some(k) = k {
            self.open.truncate(k);
        }
    }

    /// An inline `<svg>`: its markup up to the matching end tag, kept as written.
    fn svg(&mut self) {
        let rest = self.rest();
        let mut depth = 0usize;
        let mut i = 0;
        let mut end = rest.len();
        while i < rest.len() {
            let r = &rest[i..];
            let Some(lt) = r.find('<') else { break };
            i += lt;
            let r = &rest[i..];
            if r.starts_with("<!--") {
                i += r.find("-->").map_or(r.len(), |e| e + 3);
                continue;
            }
            let gt = r.find('>').map_or(r.len(), |e| e + 1);
            let tag = &r[..gt];
            let lower = tag.get(..5).unwrap_or("").to_ascii_lowercase();
            if lower.starts_with("</svg") {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    end = i + gt;
                    break;
                }
            } else if lower.starts_with("<svg") && lower.len() == 5 && !lower[4..].starts_with(|c: char| c.is_ascii_alphanumeric()) {
                if !tag.ends_with("/>") {
                    depth += 1;
                } else if depth == 0 {
                    end = i + gt;
                    break;
                }
            }
            i += gt;
        }
        let markup = rest[..end].to_string();
        let (attrs, _, _) = attributes(rest.get(4..end).unwrap_or(""), self.jsx);
        self.at += end;
        if !self.full() {
            self.add(Content::Svg { attrs, markup });
        }
    }
}

/// The length of a `{…}` block at the start of `s` (strings and nested braces respected).
fn matching_brace(s: &str) -> Option<usize> {
    let mut depth = 0;
    let mut quote: Option<char> = None;
    let mut prev = ' ';
    for (i, c) in s.char_indices() {
        match quote {
            Some(q) if c == q && prev != '\\' => quote = None,
            Some(_) => {}
            None => match c {
                '"' | '\'' | '`' => quote = Some(c),
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(i + 1);
                    }
                }
                _ => {}
            },
        }
        prev = c;
    }
    None
}

/// The attributes of a start tag (`s` follows the tag name): name/value pairs, the length up
/// to and including `>`, and whether the tag closes itself.
fn attributes(s: &str, jsx: bool) -> (Vec<(String, String)>, usize, bool) {
    let b = s.as_bytes();
    let mut i = 0;
    let mut attrs: Vec<(String, String)> = Vec::new();
    let mut self_closing = false;
    while i < b.len() {
        match b[i] {
            b'>' => return (attrs, i + 1, self_closing),
            b'/' => {
                self_closing = true;
                i += 1;
                continue;
            }
            c if c.is_ascii_whitespace() => {
                i += 1;
                continue;
            }
            _ => {}
        }
        self_closing = false;
        let start = i;
        while i < b.len() && !b[i].is_ascii_whitespace() && !matches!(b[i], b'=' | b'>') && !(b[i] == b'/' && b.get(i + 1) == Some(&b'>')) {
            i += 1;
        }
        let raw = &s[start..i];
        let mut name = if jsx { raw.to_string() } else { raw.to_ascii_lowercase() };
        if jsx {
            name = match name.as_str() {
                "className" => "class".into(),
                "htmlFor" => "for".into(),
                _ => name,
            };
        }
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut value = String::new();
        if i < b.len() && b[i] == b'=' {
            i += 1;
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < b.len() && (b[i] == b'"' || b[i] == b'\'') {
                let q = b[i];
                let end = s[i + 1..].find(q as char).map_or(s.len(), |e| i + 1 + e);
                value = decode_entities(&s[i + 1..end]);
                i = (end + 1).min(s.len());
            } else if jsx && i < b.len() && b[i] == b'{' {
                let Some(end) = matching_brace(&s[i..]).map(|e| i + e) else { return (attrs, b.len(), false) };
                let inner = s[i + 1..end - 1].trim();
                let quoted = inner.len() >= 2 && ((inner.starts_with('"') && inner.ends_with('"')) || (inner.starts_with('\'') && inner.ends_with('\'')) || (inner.starts_with('`') && inner.ends_with('`')));
                value = if quoted { inner[1..inner.len() - 1].to_string() } else { inner.to_string() };
                i = end;
            } else {
                let start = i;
                while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'>' {
                    i += 1;
                }
                value = decode_entities(&s[start..i]);
            }
        }
        if !name.is_empty() && !attrs.iter().any(|(k, _)| *k == name) {
            attrs.push((name, value));
        }
    }
    (attrs, b.len(), self_closing)
}

/// Byte offset of `needle` (ASCII) in `hay`, ignoring ASCII case.
fn find_ci(hay: &str, needle: &str) -> Option<usize> {
    let (h, n) = (hay.as_bytes(), needle.as_bytes());
    if n.is_empty() || h.len() < n.len() {
        return None;
    }
    (0..=h.len() - n.len()).find(|&i| h[i..i + n.len()].eq_ignore_ascii_case(n))
}

/// Character references: `&#123;`, `&#x1F600;` and the common named ones.
pub(crate) fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(k) = rest.find('&') {
        out.push_str(&rest[..k]);
        rest = &rest[k..];
        let end = rest[1..].find(|c: char| !(c.is_ascii_alphanumeric() || c == '#')).map(|e| e + 1).unwrap_or(rest.len());
        let name = &rest[1..end];
        let semi = rest[end..].starts_with(';');
        let ch = if let Some(num) = name.strip_prefix('#') {
            let v = match num.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok(),
                None => num.parse::<u32>().ok(),
            };
            v.map(|v| char::from_u32(v).unwrap_or('\u{FFFD}'))
        } else {
            named_entity(name)
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[end + usize::from(semi)..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn named_entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "hellip" => '…',
        "mdash" => '—',
        "ndash" => '–',
        "lsquo" => '‘',
        "rsquo" => '’',
        "sbquo" => '‚',
        "ldquo" => '“',
        "rdquo" => '”',
        "bdquo" => '„',
        "bull" => '•',
        "middot" => '·',
        "times" => '×',
        "divide" => '÷',
        "minus" => '−',
        "plusmn" => '±',
        "laquo" => '«',
        "raquo" => '»',
        "lsaquo" => '‹',
        "rsaquo" => '›',
        "euro" => '€',
        "pound" => '£',
        "yen" => '¥',
        "cent" => '¢',
        "deg" => '°',
        "para" => '¶',
        "sect" => '§',
        "larr" => '←',
        "rarr" => '→',
        "uarr" => '↑',
        "darr" => '↓',
        "harr" => '↔',
        "hearts" => '♥',
        "star" => '☆',
        "check" => '✓',
        "zwj" => '\u{200d}',
        "zwnj" => '\u{200c}',
        "ensp" => '\u{2002}',
        "emsp" => '\u{2003}',
        "thinsp" => '\u{2009}',
        "shy" => '\u{ad}',
        "iexcl" => '¡',
        "iquest" => '¿',
        "frac12" => '½',
        "frac14" => '¼',
        "frac34" => '¾',
        "sup2" => '²',
        "sup3" => '³',
        "micro" => 'µ',
        "aacute" => 'á',
        "eacute" => 'é',
        "iacute" => 'í',
        "oacute" => 'ó',
        "uacute" => 'ú',
        "agrave" => 'à',
        "egrave" => 'è',
        "auml" => 'ä',
        "ouml" => 'ö',
        "uuml" => 'ü',
        "Auml" => 'Ä',
        "Ouml" => 'Ö',
        "Uuml" => 'Ü',
        "szlig" => 'ß',
        "ntilde" => 'ñ',
        "ccedil" => 'ç',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(d: &Dom) -> Vec<String> {
        (0..d.nodes.len()).filter_map(|i| d.tag(i).map(|t| format!("{t}<{}", d.nodes[i].parent.and_then(|p| d.tag(p)).unwrap_or("#")))).collect()
    }

    #[test]
    fn parses_void_raw_and_implied_end_tags() {
        let d = parse("<!DOCTYPE html><html><head><style>p > b { color: red }</style></head><body><p>One<p>Two &amp; <b>three</b><br>four<ul><li>a<li>b</ul><img src=x.png alt='A &lt; B'><!-- c --></body></html>", false);
        assert_eq!(
            tags(&d),
            ["html<#", "head<html", "style<head", "body<html", "p<body", "p<body", "b<p", "br<p", "ul<body", "li<ul", "li<ul", "img<body"]
        );
        let style = d.find("style").unwrap();
        assert_eq!(d.text_of(style), "p > b { color: red }");
        let p2 = d.find_all("p").nth(1).unwrap();
        assert_eq!(d.text_of(p2), "Two & threefour");
        assert_eq!(d.attr(d.find("img").unwrap(), "alt"), Some("A < B"));
        assert_eq!(d.attr(d.find("img").unwrap(), "src"), Some("x.png"));
    }

    #[test]
    fn keeps_inline_svg_as_markup_and_reads_jsx() {
        let d = parse("<div><svg viewBox=\"0 0 10 10\"><svg x=\"1\"/><rect width=\"5\" height=\"5\"/></svg><span>after</span></div>", false);
        let svg = d.nodes.iter().find_map(|n| if let Content::Svg { markup, .. } = &n.content { Some(markup.clone()) } else { None }).unwrap();
        assert!(svg.starts_with("<svg viewBox") && svg.ends_with("</svg>") && svg.contains("<rect"), "{svg}");
        assert!(d.find("span").is_some_and(|s| d.nodes[s].parent == d.find("div")));
        let j = parse("<div className=\"flex w-[10px]\">{/* note */}<img className=\"a\" src=\"x.png\" />{\"text\"}<p>a &#123;b&#125;</p></div>", true);
        let div = j.find("div").unwrap();
        assert_eq!(j.attr(div, "class"), Some("flex w-[10px]"));
        assert_eq!(j.text_of(div), "texta {b}");
        assert_eq!(j.nodes[j.find("p").unwrap()].parent, Some(div), "a self-closed img does not swallow what follows");
    }

    #[test]
    fn entities_and_unclosed_tags() {
        assert_eq!(decode_entities("&lt;&#65;&#x42;&nbsp;&unknown; & x"), "<AB\u{a0}&unknown; & x");
        let d = parse("<div><span>a<div>b</span>c</div>d", false);
        assert_eq!(d.text_of(0), "abcd");
        let t = parse("<table><tr><td>1<td>2<tr><td>3</table>", false);
        assert_eq!(t.find_all("tr").count(), 2);
        assert!(t.find_all("td").all(|c| t.tag(t.nodes[c].parent.unwrap()) == Some("tr")));
    }
}
