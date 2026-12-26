//! CSS for the HTML import: the style sheets of a page (`<style>`, linked files, `@import`,
//! `@media` evaluated for the import's viewport), a small browser default sheet, the
//! cascade (`simplecss` matches the CSS 2 selectors and sorts by specificity; inline styles
//! and `!important` on top), custom properties with `var()`, inheritance, and the computed
//! values the importer needs: lengths in px (or a share of the containing block), colours,
//! fonts, box, flex and grid properties. Values the builder only needs once (backgrounds,
//! shadows, grid tracks, transforms) stay text and are parsed there.

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use rf_model::{BlendMode, Color, LineHeight, TextAlign, TextCase};
use simplecss::{AttributeOperator, PseudoClass, StyleSheet};

use crate::html_dom::{Content, Dom};

// ---- values ----

/// A length before layout: `px` plus `pct` percent of a reference size (`calc(100% - 2rem)`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct Len {
    pub px: f64,
    pub pct: f64,
}

impl Len {
    pub fn px(px: f64) -> Len {
        Len { px, pct: 0.0 }
    }

    /// In px against `reference` (`None` when it is a share of an unknown size).
    pub fn resolve(self, reference: Option<f64>) -> Option<f64> {
        if self.pct == 0.0 {
            return Some(self.px);
        }
        reference.map(|r| self.px + self.pct / 100.0 * r)
    }

    /// In px, a share of an unknown size counted as 0.
    pub fn or_zero(self, reference: Option<f64>) -> f64 {
        self.resolve(reference).unwrap_or(self.px)
    }

    fn add(self, o: Len) -> Len {
        Len { px: self.px + o.px, pct: self.pct + o.pct }
    }

    fn scale(self, k: f64) -> Len {
        Len { px: self.px * k, pct: self.pct * k }
    }
}

/// What relative units are relative to.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Units {
    pub em: f64,
    pub rem: f64,
    pub vw: f64,
    pub vh: f64,
}

/// Splits `s` at `sep` outside brackets and quotes (empty parts dropped).
pub(crate) fn split_top(s: &str, sep: char) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut depth, mut quote, mut start) = (0i32, None, 0);
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(' | '[') => depth += 1,
            (None, ')' | ']') => depth -= 1,
            (None, _) if depth == 0 && (c == sep || (sep == ' ' && c.is_whitespace())) => {
                out.push(s[start..i].trim());
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    out.push(s[start..].trim());
    out.retain(|p| !p.is_empty());
    out
}

/// Whitespace-separated parts of `s` outside brackets and quotes.
pub(crate) fn words(s: &str) -> Vec<&str> {
    split_top(s, ' ')
}

/// `name(args)` → `args` when `s` is that function.
pub(crate) fn func<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    let s = s.trim();
    let rest = s.get(..name.len()).filter(|h| h.eq_ignore_ascii_case(name)).map(|_| &s[name.len()..])?;
    rest.strip_prefix('(')?.strip_suffix(')')
}

pub(crate) fn number(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

/// A number with its unit ("12.5px" → (12.5, "px")).
fn split_unit(s: &str) -> Option<(f64, &str)> {
    let s = s.trim();
    let end = s.char_indices().find(|&(i, c)| !(c.is_ascii_digit() || c == '.' || ((c == '-' || c == '+') && i == 0) || ((c == 'e' || c == 'E') && i > 0 && s[i + 1..].starts_with(|d: char| d.is_ascii_digit())))).map_or(s.len(), |(i, _)| i);
    let v = number(&s[..end])?;
    Some((v, &s[end..]))
}

/// A length, percentage or `calc()` / `min()` / `max()` / `clamp()` of them. `None` for
/// `auto` and anything else.
pub(crate) fn length(s: &str, u: Units) -> Option<Len> {
    let s = s.trim();
    if let Some(inner) = func(s, "calc") {
        return calc(inner, u);
    }
    for (name, pick) in [("min", 0), ("max", 1), ("clamp", 2)] {
        if let Some(inner) = func(s, name) {
            let args: Vec<Len> = split_top(inner, ',').iter().filter_map(|a| length(a, u)).collect();
            if args.is_empty() {
                return None;
            }
            if args.iter().any(|a| a.pct != 0.0) {
                // A share of an unknown size: the value that is not a fixed limit.
                return args.iter().copied().find(|a| a.pct != 0.0);
            }
            let v: Vec<f64> = args.iter().map(|a| a.px).collect();
            return Some(Len::px(match pick {
                0 => v.iter().copied().fold(f64::INFINITY, f64::min),
                1 => v.iter().copied().fold(f64::NEG_INFINITY, f64::max),
                _ if v.len() == 3 => v[1].clamp(v[0], v[2].max(v[0])),
                _ => v[0],
            }));
        }
    }
    if s == "0" {
        return Some(Len::default());
    }
    let (v, unit) = split_unit(s)?;
    let px = |k: f64| Some(Len::px(v * k));
    match unit.to_ascii_lowercase().as_str() {
        "px" => px(1.0),
        "%" => Some(Len { px: 0.0, pct: v }),
        "em" => px(u.em),
        "rem" => px(u.rem),
        "ch" | "ex" => px(u.em * 0.5),
        "lh" => px(u.em * 1.2),
        "vw" => px(u.vw / 100.0),
        "vh" | "svh" | "lvh" | "dvh" => px(u.vh / 100.0),
        "vmin" => px(u.vw.min(u.vh) / 100.0),
        "vmax" => px(u.vw.max(u.vh) / 100.0),
        "pt" => px(4.0 / 3.0),
        "pc" => px(16.0),
        "in" => px(96.0),
        "cm" => px(96.0 / 2.54),
        "mm" => px(9.6 / 2.54),
        "q" => px(2.4 / 2.54),
        "" if v == 0.0 => px(0.0),
        _ => None,
    }
}

/// `calc()` contents: sums and differences of lengths, products and quotients with numbers.
fn calc(s: &str, u: Units) -> Option<Len> {
    #[derive(Clone, Copy)]
    enum V {
        L(Len),
        N(f64),
    }
    fn term(s: &str, u: Units) -> Option<V> {
        let s = s.trim();
        if let Some(inner) = s.strip_prefix('(').and_then(|r| r.strip_suffix(')')).or_else(|| func(s, "calc")) {
            return sum(inner, u).map(V::L).or_else(|| number(inner).map(V::N));
        }
        if let Some(n) = number(s) {
            return Some(V::N(n));
        }
        length(s, u).map(V::L)
    }
    fn product(s: &str, u: Units) -> Option<Len> {
        let mut parts = Vec::new();
        let (mut depth, mut start) = (0, 0);
        for (i, c) in s.char_indices() {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                '*' | '/' if depth == 0 => {
                    parts.push((s[start..i].trim(), c));
                    start = i + 1;
                }
                _ => {}
            }
        }
        parts.push((s[start..].trim(), ' '));
        let mut acc = term(parts[0].0, u)?;
        for w in 1..parts.len() {
            let op = parts[w - 1].1;
            let rhs = term(parts[w].0, u)?;
            acc = match (acc, rhs, op) {
                (V::L(l), V::N(n), '*') | (V::N(n), V::L(l), '*') => V::L(l.scale(n)),
                (V::L(l), V::N(n), '/') if n != 0.0 => V::L(l.scale(1.0 / n)),
                (V::N(a), V::N(b), '*') => V::N(a * b),
                (V::N(a), V::N(b), '/') if b != 0.0 => V::N(a / b),
                _ => return None,
            };
        }
        match acc {
            V::L(l) => Some(l),
            V::N(n) if n == 0.0 => Some(Len::default()),
            V::N(_) => None,
        }
    }
    fn sum(s: &str, u: Units) -> Option<Len> {
        // `+` and `-` are operators only with whitespace around them.
        let mut acc = Len::default();
        let mut sign = 1.0;
        let (mut depth, mut start) = (0, 0);
        let b = s.as_bytes();
        for (i, c) in s.char_indices() {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                '+' | '-' if depth == 0 && i > 0 && b[i - 1].is_ascii_whitespace() && b.get(i + 1).is_some_and(|n| n.is_ascii_whitespace()) => {
                    acc = acc.add(product(&s[start..i], u)?.scale(sign));
                    sign = if c == '-' { -1.0 } else { 1.0 };
                    start = i + 1;
                }
                _ => {}
            }
        }
        Some(acc.add(product(&s[start..], u)?.scale(sign)))
    }
    sum(s, u)
}

/// A colour; `currentcolor` is `current`. Named, hex, `rgb()`, `hsl()` and `hwb()` colours.
pub(crate) fn color(s: &str, current: Color) -> Option<Color> {
    let s = s.trim();
    if s.eq_ignore_ascii_case("currentcolor") {
        return Some(current);
    }
    // `rgb(0 0 0 / 50%)`: a percentage alpha as a number.
    let fixed;
    let s = match s.rfind('/') {
        Some(k) if s.ends_with("%)") => {
            let a = number(s[k + 1..s.len() - 2].trim())? / 100.0;
            fixed = format!("{} {a})", &s[..=k]);
            fixed.as_str()
        }
        _ => s,
    };
    let c: svgtypes::Color = s.parse().ok()?;
    let a = alpha_of(s).unwrap_or(f32::from(c.alpha) / 255.0);
    Some(Color { r: f32::from(c.red) / 255.0, g: f32::from(c.green) / 255.0, b: f32::from(c.blue) / 255.0, a })
}

/// The alpha of a functional colour (`rgba(…, 0.1)`, `rgb(… / 10%)`) as written: `svgtypes`
/// keeps alpha in 8 bits.
fn alpha_of(s: &str) -> Option<f32> {
    let open = s.find('(')?;
    let inner = s[open + 1..].strip_suffix(')')?;
    let last = match inner.rsplit_once('/') {
        Some((_, a)) => a,
        None => {
            let parts: Vec<&str> = inner.split(',').collect();
            if parts.len() != 4 {
                return None;
            }
            parts[3]
        }
    };
    let last = last.trim();
    let v = match last.strip_suffix('%') {
        Some(p) => number(p)? / 100.0,
        None => number(last)?,
    };
    Some(v.clamp(0.0, 1.0) as f32)
}

/// An angle in degrees (`deg`, `rad`, `grad`, `turn`).
pub(crate) fn angle(s: &str) -> Option<f64> {
    let (v, unit) = split_unit(s)?;
    Some(match unit.to_ascii_lowercase().as_str() {
        "deg" => v,
        "rad" => v.to_degrees(),
        "grad" => v * 0.9,
        "turn" => v * 360.0,
        "" if v == 0.0 => 0.0,
        _ => return None,
    })
}

fn is_color(s: &str) -> bool {
    color(s, Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }).is_some()
}

// ---- shorthands ----

const SIDES: [&str; 4] = ["top", "right", "bottom", "left"];
const CORNERS: [&str; 4] = ["top-left", "top-right", "bottom-right", "bottom-left"];
const BORDER_STYLES: [&str; 10] = ["none", "hidden", "solid", "dashed", "dotted", "double", "groove", "ridge", "inset", "outset"];

/// 1 to 4 values as top, right, bottom, left.
fn four(v: &str) -> Option<[String; 4]> {
    let w = words(v);
    let p = |i: usize| w[i].to_string();
    Some(match w.len() {
        1 => [p(0), p(0), p(0), p(0)],
        2 => [p(0), p(1), p(0), p(1)],
        3 => [p(0), p(1), p(2), p(1)],
        4 => [p(0), p(1), p(2), p(3)],
        _ => return None,
    })
}

/// `name: value` as longhand declarations (a longhand is returned as it is).
pub(crate) fn expand(name: &str, value: &str) -> Vec<(String, String)> {
    let v = value.trim();
    if name.starts_with("--") {
        return vec![(name.to_string(), v.to_string())];
    }
    let mut out: Vec<(String, String)> = Vec::new();
    let mut put = |k: String, val: &str| out.push((k, val.to_string()));
    let global = matches!(v, "inherit" | "initial" | "unset" | "revert");
    match name {
        "margin" | "padding" | "inset" | "border-width" | "border-style" | "border-color" => {
            let (pre, post) = match name {
                "border-width" => ("border-", "-width"),
                "border-style" => ("border-", "-style"),
                "border-color" => ("border-", "-color"),
                "inset" => ("", ""),
                _ => (name, ""),
            };
            let sep = if name == "margin" || name == "padding" { "-" } else { "" };
            if let Some(vals) = four(v) {
                for (side, val) in SIDES.iter().zip(vals) {
                    put(format!("{pre}{sep}{side}{post}"), &val);
                }
            }
        }
        "border-radius" => {
            let first = v.split('/').next().unwrap_or(v);
            if let Some(vals) = four(first) {
                for (c, val) in CORNERS.iter().zip(vals) {
                    put(format!("border-{c}-radius"), &val);
                }
            }
        }
        "border" | "border-top" | "border-right" | "border-bottom" | "border-left" | "outline" => {
            let (mut w, mut s, mut c) = ("medium".to_string(), "none".to_string(), "currentcolor".to_string());
            if global {
                (w, s, c) = (v.into(), v.into(), v.into());
            } else {
                for t in words(v) {
                    if BORDER_STYLES.contains(&t) {
                        s = t.into();
                    } else if matches!(t, "thin" | "medium" | "thick") || split_unit(t).is_some_and(|(_, u)| !u.is_empty() || t == "0") {
                        w = t.into();
                    } else {
                        c = t.into();
                    }
                }
            }
            let sides: Vec<&str> = match name {
                "border" => SIDES.to_vec(),
                "outline" => vec![],
                _ => vec![&name[7..]],
            };
            if name == "outline" {
                put("outline-width".into(), &w);
                put("outline-style".into(), &s);
                put("outline-color".into(), &c);
            }
            for side in sides {
                put(format!("border-{side}-width"), &w);
                put(format!("border-{side}-style"), &s);
                put(format!("border-{side}-color"), &c);
            }
        }
        "background" => {
            if global || v == "none" {
                put("background-color".into(), if global { v } else { "transparent" });
                put("background-image".into(), if global { v } else { "none" });
                return out;
            }
            let layers = split_top(v, ',');
            let (mut images, mut sizes, mut repeats, mut positions) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
            let mut bg = "transparent".to_string();
            for (i, layer) in layers.iter().enumerate() {
                let (mut image, mut size, mut repeat, mut pos) = ("none".to_string(), "auto".to_string(), "repeat".to_string(), Vec::new());
                let mut after_slash = false;
                for t in words(layer) {
                    if t == "/" {
                        after_slash = true;
                        continue;
                    }
                    let (t, slash) = match t.split_once('/') {
                        Some((a, b)) if !t.contains('(') => {
                            if !a.is_empty() {
                                pos.push(a.to_string());
                            }
                            after_slash = true;
                            (b, true)
                        }
                        _ => (t, false),
                    };
                    if t.is_empty() {
                        continue;
                    }
                    if t.starts_with("url(") || t.contains("gradient(") || t == "none" {
                        image = t.into();
                    } else if matches!(t, "repeat" | "no-repeat" | "repeat-x" | "repeat-y" | "space" | "round") {
                        repeat = t.into();
                    } else if matches!(t, "scroll" | "fixed" | "local" | "border-box" | "padding-box" | "content-box" | "text") {
                    } else if after_slash || slash {
                        if size == "auto" { size = t.into() } else { size = format!("{size} {t}") }
                    } else if i + 1 == layers.len() && is_color(t) && !matches!(t, "center" | "left" | "right" | "top" | "bottom") {
                        bg = t.into();
                    } else {
                        pos.push(t.to_string());
                    }
                }
                images.push(image);
                sizes.push(size);
                repeats.push(repeat);
                positions.push(if pos.is_empty() { "0% 0%".to_string() } else { pos.join(" ") });
            }
            put("background-color".into(), &bg);
            put("background-image".into(), &images.join(", "));
            put("background-size".into(), &sizes.join(", "));
            put("background-repeat".into(), &repeats.join(", "));
            put("background-position".into(), &positions.join(", "));
        }
        "font" => {
            let w = words(v);
            let mut style = "normal".to_string();
            let mut weight = "normal".to_string();
            let mut k = 0;
            while k < w.len() {
                let t = w[k];
                if matches!(t, "italic" | "oblique") {
                    style = t.into();
                } else if matches!(t, "bold" | "bolder" | "lighter") || (number(t).is_some() && w.len() > k + 1 && !t.contains('/')) {
                    weight = t.into();
                } else if matches!(t, "normal" | "small-caps") || t.ends_with("condensed") || t.ends_with("expanded") {
                } else {
                    break;
                }
                k += 1;
            }
            let Some(size) = w.get(k) else { return out };
            let (size, lh) = match size.split_once('/') {
                Some((s, l)) if !l.is_empty() => (s.to_string(), Some(l.to_string())),
                Some((s, _)) => {
                    k += 1;
                    (s.to_string(), w.get(k).map(|l| l.to_string()))
                }
                None if w.get(k + 1) == Some(&"/") => {
                    k += 2;
                    (size.to_string(), w.get(k).map(|l| l.to_string()))
                }
                None => (size.to_string(), None),
            };
            let family = w.get(k + 1..).map(|f| f.join(" ")).unwrap_or_default();
            put("font-style".into(), &style);
            put("font-weight".into(), &weight);
            put("font-size".into(), &size);
            put("line-height".into(), lh.as_deref().unwrap_or("normal"));
            if !family.is_empty() {
                put("font-family".into(), &family);
            }
        }
        "flex" => {
            let w = words(v);
            let (g, s, b) = match w.as_slice() {
                ["none"] => ("0", "0", "auto"),
                ["auto"] => ("1", "1", "auto"),
                [x] if number(x).is_some() => (*x, "1", "0%"),
                [x] => ("1", "1", *x),
                [x, y] if number(y).is_some() => (*x, *y, "0%"),
                [x, y] => (*x, "1", *y),
                [x, y, z, ..] => (*x, *y, *z),
                [] => return out,
            };
            put("flex-grow".into(), g);
            put("flex-shrink".into(), s);
            put("flex-basis".into(), b);
        }
        "flex-flow" => {
            for t in words(v) {
                let k = if t.contains("wrap") { "flex-wrap" } else { "flex-direction" };
                put(k.into(), t);
            }
        }
        "gap" | "grid-gap" => {
            let w = words(v);
            if let Some(r) = w.first() {
                put("row-gap".into(), r);
                put("column-gap".into(), w.get(1).unwrap_or(r));
            }
        }
        "grid-row-gap" => put("row-gap".into(), v),
        "grid-column-gap" => put("column-gap".into(), v),
        "place-items" | "place-content" | "place-self" => {
            let what = &name[6..];
            let w = words(v);
            if let Some(a) = w.first() {
                put(format!("align-{what}"), a);
                put(format!("justify-{what}"), w.get(1).unwrap_or(a));
            }
        }
        "grid-column" | "grid-row" => {
            let mut parts = v.split('/');
            let start = parts.next().unwrap_or("auto").trim().to_string();
            let end = parts.next().map(|e| e.trim().to_string()).unwrap_or_else(|| if start.starts_with("span") { "auto".into() } else { "auto".into() });
            put(format!("{name}-start"), &start);
            put(format!("{name}-end"), &end);
        }
        "grid-area" => {
            let p: Vec<&str> = v.split('/').map(str::trim).collect();
            let get = |i: usize| p.get(i).copied().unwrap_or("auto");
            put("grid-row-start".into(), get(0));
            put("grid-column-start".into(), get(1));
            put("grid-row-end".into(), get(2));
            put("grid-column-end".into(), get(3));
        }
        "overflow" => {
            let w = words(v);
            if let Some(x) = w.first() {
                put("overflow-x".into(), x);
                put("overflow-y".into(), w.get(1).unwrap_or(x));
            }
        }
        "text-decoration" => {
            let lines: Vec<&str> = words(v).into_iter().filter(|t| matches!(*t, "underline" | "line-through" | "overline" | "none")).collect();
            put("text-decoration-line".into(), &if lines.is_empty() { if global { v.to_string() } else { "none".to_string() } } else { lines.join(" ") });
        }
        "list-style" => {
            let t = words(v).into_iter().find(|t| !matches!(*t, "inside" | "outside") && !t.starts_with("url(")).unwrap_or("disc");
            put("list-style-type".into(), t);
        }
        "margin-inline" | "padding-inline" | "margin-block" | "padding-block" | "inset-inline" | "inset-block" | "border-inline" | "border-block" | "border-inline-width"
        | "border-block-width" | "border-inline-color" | "border-block-color" | "border-inline-style" | "border-block-style" => {
            let inline = name.contains("inline");
            let base = name.replace("-inline", "").replace("-block", "");
            let w = words(v);
            let (a, b) = match w.as_slice() {
                [a] => (a.to_string(), a.to_string()),
                [a, b, ..] => (a.to_string(), b.to_string()),
                _ => return out,
            };
            let (s1, s2) = if inline { ("left", "right") } else { ("top", "bottom") };
            let key = |side: &str| match base.as_str() {
                "inset" => side.to_string(),
                "border" => format!("border-{side}"),
                b if b.starts_with("border-") => format!("border-{side}-{}", &b[7..]),
                b => format!("{b}-{side}"),
            };
            if base == "border" {
                out.extend(expand(&key(s1), v));
                out.extend(expand(&key(s2), v));
            } else {
                out.push((key(s1), a));
                out.push((key(s2), b));
            }
        }
        _ => {
            // Logical longhands (left-to-right, horizontal writing).
            let logical = [("-inline-start", "-left"), ("-inline-end", "-right"), ("-block-start", "-top"), ("-block-end", "-bottom")];
            for (from, to) in logical {
                if name.contains(from) {
                    let n = name.replace(from, to);
                    let n = n.strip_prefix("inset-").map_or(n.clone(), str::to_string);
                    return expand(&n, v);
                }
            }
            match name {
                "inline-size" => put("width".into(), v),
                "block-size" => put("height".into(), v),
                "min-inline-size" => put("min-width".into(), v),
                "max-inline-size" => put("max-width".into(), v),
                "min-block-size" => put("min-height".into(), v),
                "max-block-size" => put("max-height".into(), v),
                "word-wrap" => put("overflow-wrap".into(), v),
                _ => put(name.to_string(), v),
            }
        }
    }
    out
}

// ---- style sheets ----

/// The browser's default styles that matter for layout and text.
const UA_CSS: &str = "
html, body, address, blockquote, center, dd, details, dialog, dir, div, dl, dt, fieldset, figcaption, figure, footer, form, h1, h2, h3, h4, h5, h6, header, hgroup, hr, legend, main, menu, nav, ol, p, pre, section, article, aside, summary, ul, optgroup { display: block }
li { display: list-item }
head, script, style, link, meta, title, template, noscript, base, datalist, param, area, map, dialog, source, track, audio { display: none }
[hidden] { display: none }
table { display: table; border-spacing: 2px }
tr { display: table-row }
thead { display: table-header-group }
tbody { display: table-row-group }
tfoot { display: table-footer-group }
td, th { display: table-cell; padding: 1px }
caption { display: table-caption; text-align: center }
col, colgroup { display: none }
body { margin: 8px }
h1 { font-size: 2em; margin: 0.67em 0; font-weight: bold }
h2 { font-size: 1.5em; margin: 0.83em 0; font-weight: bold }
h3 { font-size: 1.17em; margin: 1em 0; font-weight: bold }
h4 { margin: 1.33em 0; font-weight: bold }
h5 { font-size: 0.83em; margin: 1.67em 0; font-weight: bold }
h6 { font-size: 0.67em; margin: 2.33em 0; font-weight: bold }
p, dl, ul, ol, pre, menu { margin: 1em 0 }
blockquote, figure { margin: 1em 40px }
ul, ol, menu { padding-left: 40px }
ul, menu { list-style-type: disc }
ol { list-style-type: decimal }
ul ul, ol ul { list-style-type: circle }
li ul, li ol, li menu, ul ul, ol ol, ul ol, ol ul { margin-top: 0; margin-bottom: 0 }
dd { margin-left: 40px }
b, strong, th { font-weight: bold }
th { text-align: center }
i, em, cite, var, dfn, address { font-style: italic }
u, ins { text-decoration: underline }
s, strike, del { text-decoration: line-through }
a { color: #0000EE; text-decoration: underline }
code, kbd, samp, pre, tt { font-family: monospace; font-size: 0.8125em }
pre { white-space: pre }
small, sub, sup { font-size: smaller }
big { font-size: larger }
center { text-align: center }
mark { background-color: yellow; color: black }
hr { border-top: 1px solid #c0c0c0; margin: 0.5em 0 }
fieldset { margin: 0 2px; padding: 0.35em 0.75em 0.625em; border: 2px solid #c0c0c0 }
img, svg, video, canvas, iframe, embed, object, input, select, textarea, button, progress, meter { display: inline-block }
button, input, select, textarea { font-size: 13.333px; font-family: sans-serif; border: 1px solid #767676; padding: 1px 2px; background-color: #ffffff }
button { padding: 1px 6px; background-color: #efefef; border-radius: 2px; text-align: center }
input[type=submit], input[type=button], input[type=reset] { padding: 1px 6px; background-color: #efefef; border-radius: 2px }
input[type=checkbox], input[type=radio] { width: 13px; height: 13px; padding: 0; margin: 3px 3px 3px 4px }
input[type=radio] { border-radius: 50% }
input[type=hidden] { display: none }
textarea { white-space: pre-wrap }
";

/// The custom properties an element sees.
type Customs = Rc<BTreeMap<String, String>>;

/// The page's rules: the default sheet, then the author's (sorted by specificity, in order).
pub(crate) struct Sheets<'a> {
    ua: StyleSheet<'static>,
    author: StyleSheet<'a>,
    /// The author's declared values (`AuthorCss::values`).
    values: &'a [String],
    /// Selectors `simplecss` could not read (pseudo-elements, `:nth-child` …), skipped.
    pub skipped_selectors: usize,
}

/// A style sheet's text with `@media` blocks that match a `width` × `height` screen
/// unwrapped and the others dropped; `@supports` and `@layer` unwrapped; `@import`ed files
/// (read through `load`) inserted; other at-rules dropped and counted.
pub(crate) fn flatten(css: &str, width: f64, height: f64, load: &dyn Fn(&str) -> Option<String>, depth: usize, skipped: &mut BTreeMap<String, usize>) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    loop {
        let Some(at) = find_at_rule(rest) else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let name_end = rest[1..].find(|c: char| !(c.is_ascii_alphanumeric() || c == '-')).map_or(rest.len(), |e| e + 1);
        let name = rest[1..name_end].to_ascii_lowercase();
        let brace = rest.find('{');
        let semi = rest.find(';');
        if semi.is_some_and(|s| brace.is_none_or(|b| s < b)) {
            // A statement: `@import`, `@charset`, `@layer a, b;` …
            let end = semi.unwrap_or(rest.len());
            let prelude = rest[name_end..end].trim();
            if name == "import" && depth < 4 {
                let target = func(prelude.split_whitespace().next().unwrap_or(""), "url").unwrap_or(prelude.split_whitespace().next().unwrap_or("")).trim_matches(|c| c == '"' || c == '\'');
                match load(target) {
                    Some(text) => out.push_str(&flatten(&text, width, height, load, depth + 1, skipped)),
                    None => *skipped.entry("CSS @import not found".into()).or_default() += 1,
                }
            }
            rest = &rest[(end + 1).min(rest.len())..];
            continue;
        }
        let Some(open) = brace else { break };
        let prelude = &rest[name_end..open];
        // An unclosed block runs to the end of the sheet.
        let (body, close) = match block_end(&rest[open..]) {
            Some(e) => (&rest[open + 1..open + e - 1], open + e),
            None => (&rest[open + 1..], rest.len()),
        };
        match name.as_str() {
            "media" if media_matches(prelude, width, height) => out.push_str(&flatten(body, width, height, load, depth, skipped)),
            "media" | "keyframes" | "-webkit-keyframes" | "page" | "counter-style" | "property" => {}
            "supports" | "layer" | "container" | "scope" | "document" | "-moz-document" => out.push_str(&flatten(body, width, height, load, depth, skipped)),
            "font-face" => *skipped.entry("web fonts (@font-face; the family name is kept)".into()).or_default() += 1,
            _ => *skipped.entry(format!("CSS @{name}")).or_default() += 1,
        }
        rest = &rest[close..];
    }
    out
}

/// The next `@` that starts an at-rule (not inside a string or a comment).
fn find_at_rule(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let mut i = 0;
    let mut quote = 0u8;
    while i < b.len() {
        let c = b[i];
        if quote != 0 {
            if c == quote {
                quote = 0;
            }
        } else if c == b'"' || c == b'\'' {
            quote = c;
        } else if c == b'/' && b.get(i + 1) == Some(&b'*') {
            i = s[i + 2..].find("*/").map_or(b.len(), |e| i + 2 + e + 2);
            continue;
        } else if c == b'@' && b.get(i + 1).is_some_and(|n| n.is_ascii_alphabetic() || *n == b'-') {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// The length of a `{…}` block at the start of `s`, braces balanced.
fn block_end(s: &str) -> Option<usize> {
    let mut depth = 0;
    let mut quote = None;
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '{') => depth += 1,
            (None, '}') => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
    }
    None
}

/// A media query list against a `width` × `height` colour screen in light mode.
pub(crate) fn media_matches(query: &str, width: f64, height: f64) -> bool {
    let u = Units { em: 16.0, rem: 16.0, vw: width, vh: height };
    split_top(query, ',').iter().any(|q| {
        let q = q.trim().to_ascii_lowercase();
        let (negate, q) = match q.strip_prefix("not ") {
            Some(r) => (true, r.trim().to_string()),
            None => (false, q.strip_prefix("only ").unwrap_or(&q).trim().to_string()),
        };
        let ok = q.split(" and ").map(str::trim).filter(|p| !p.is_empty()).all(|part| match part {
            "all" | "screen" => true,
            "print" | "speech" | "tv" | "handheld" => false,
            f if f.starts_with('(') => feature(f.trim_start_matches('(').trim_end_matches(')'), width, height, u),
            _ => false,
        });
        ok != negate
    })
}

fn feature(f: &str, width: f64, height: f64, u: Units) -> bool {
    let px = |v: &str| length(v.trim(), u).map(|l| l.px);
    if let Some((name, value)) = f.split_once(':') {
        let (name, value) = (name.trim(), value.trim());
        return match name {
            "min-width" => px(value).is_some_and(|v| width >= v),
            "max-width" => px(value).is_some_and(|v| width <= v),
            "min-height" => px(value).is_some_and(|v| height >= v),
            "max-height" => px(value).is_some_and(|v| height <= v),
            "orientation" => (value == "landscape") == (width >= height),
            "prefers-color-scheme" => value == "light",
            "prefers-reduced-motion" => value == "no-preference",
            "hover" | "any-hover" => value == "hover",
            "pointer" | "any-pointer" => value == "fine",
            "prefers-contrast" => value == "no-preference",
            "min-resolution" | "max-resolution" | "-webkit-min-device-pixel-ratio" | "min-device-pixel-ratio" => name.starts_with("max") || value.trim_end_matches("dppx").trim_end_matches('x').parse::<f64>().is_ok_and(|v| v <= 1.0),
            "display-mode" => value == "browser",
            "color" | "min-color" => true,
            _ => false,
        };
    }
    // Range syntax: `width >= 600px`, `400px < width <= 900px`.
    let ops = ["<=", ">=", "<", ">", "="];
    let mut parts: Vec<&str> = Vec::new();
    let mut opers: Vec<&str> = Vec::new();
    let mut rest = f;
    while let Some((i, op)) = ops.iter().filter_map(|op| rest.find(op).map(|i| (i, *op))).min_by_key(|(i, op)| (*i, usize::MAX - op.len())) {
        parts.push(rest[..i].trim());
        opers.push(op);
        rest = &rest[i + op.len()..];
    }
    parts.push(rest.trim());
    if opers.is_empty() {
        return matches!(f.trim(), "color" | "hover" | "pointer");
    }
    let value_of = |s: &str| match s {
        "width" => Some(width),
        "height" => Some(height),
        s => px(s),
    };
    opers.iter().enumerate().all(|(i, op)| match (value_of(parts[i]), value_of(parts[i + 1])) {
        (Some(a), Some(b)) => match *op {
            "<=" => a <= b,
            ">=" => a >= b,
            "<" => a < b,
            ">" => a > b,
            _ => (a - b).abs() < 0.01,
        },
        _ => false,
    })
}

/// Selectors in `css` (rule preludes split at commas), to count those `simplecss` skips.
fn count_selectors(css: &str) -> usize {
    let mut n = 0;
    let mut depth = 0;
    let mut start = 0;
    let mut quote = None;
    let b = css.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i] as char;
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '/') if b.get(i + 1) == Some(&b'*') => {
                i = css[i + 2..].find("*/").map_or(b.len(), |e| i + 2 + e + 2);
                if depth == 0 {
                    start = i;
                }
                continue;
            }
            (None, '{') => {
                if depth == 0 {
                    let prelude = css[start..i].trim();
                    let body_has_decl = css[i..].find('}').is_some_and(|e| css[i..i + e].contains(':'));
                    if !prelude.is_empty() && !prelude.starts_with('@') && body_has_decl {
                        n += split_top(prelude, ',').len();
                    }
                }
                depth += 1;
            }
            (None, '}') => {
                depth -= 1;
                if depth == 0 {
                    start = i + 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    n
}

/// The author's CSS as `Sheets::new` takes it: `:root` written as `html` (simplecss has no
/// `:root`), comments removed, and every declaration's value kept aside in `values` with a
/// placeholder in the text: `simplecss` reads a value as simple terms, so it cuts `20px/1.5`,
/// `1 / span 2` and nested functions such as `linear-gradient(red, rgba(0,0,0,0))` short,
/// and it reads no `--name` property (custom properties get `CUSTOM` names).
pub(crate) struct AuthorCss {
    text: String,
    values: Vec<String>,
}

pub(crate) fn author_css(flat: &str) -> AuthorCss {
    let css = strip_comments(&flat.replace(":root", "html"));
    let mut text = String::with_capacity(css.len());
    let mut values = Vec::new();
    let mut rest = css.as_str();
    while let Some(open) = rest.find('{') {
        text.push_str(&rest[..=open]);
        rest = &rest[open + 1..];
        let close = block_close(rest);
        for (name, value, important) in declarations(&rest[..close]) {
            let name = match name.strip_prefix("--") {
                Some(custom) => format!("{CUSTOM}{custom}"),
                None => name,
            };
            text.push_str(&format!("{name}:{VALUE}{}{};", values.len(), if important { " !important" } else { "" }));
            values.push(value);
        }
        text.push('}');
        rest = rest.get(close + 1..).unwrap_or("");
    }
    text.push_str(rest);
    AuthorCss { text, values }
}

/// Placeholder values in `AuthorCss::text`: this prefix and an index into `values`.
const VALUE: &str = "rfval-";

/// `simplecss` reads no `--name` property: custom properties are renamed to this prefix
/// before parsing, and back after.
const CUSTOM: &str = "-rfvar-";

/// `css` without `/* … */` comments (quoted text kept).
fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut quote = None;
    let mut chars = css.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '/' && css[i + 1..].starts_with('*') => {
                let end = css[i + 2..].find("*/").map_or(css.len(), |e| i + 2 + e + 2);
                while chars.peek().is_some_and(|(j, _)| *j < end) {
                    chars.next();
                }
                out.push(' ');
                continue;
            }
            None => {}
        }
        out.push(c);
    }
    out
}

/// Where the declaration block that `s` starts inside ends: its `}` (quotes and brackets
/// skipped), or the end.
fn block_close(s: &str) -> usize {
    let (mut depth, mut quote) = (0i32, None);
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(' | '[') => depth += 1,
            (None, ')' | ']') => depth = (depth - 1).max(0),
            (None, '}') if depth == 0 => return i,
            _ => {}
        }
    }
    s.len()
}

/// The declarations of a block or a `style` attribute (`name: value; …`) as (name, value,
/// important); names in lower case except custom properties. Declarations with no name or
/// value are dropped.
pub(crate) fn declarations(block: &str) -> Vec<(String, String, bool)> {
    let mut out = Vec::new();
    for d in split_top(block, ';') {
        let Some((name, value)) = d.split_once(':') else { continue };
        let name = name.trim();
        let mut value = value.trim();
        let mut important = false;
        if let Some(bang) = value.rfind('!') {
            if value[bang + 1..].trim().eq_ignore_ascii_case("important") {
                important = true;
                value = value[..bang].trim_end();
            }
        }
        let ok = !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_');
        if !ok || value.is_empty() {
            continue;
        }
        let name = if name.starts_with("--") { name.to_string() } else { name.to_ascii_lowercase() };
        out.push((name, value.to_string(), important));
    }
    out
}

impl<'a> Sheets<'a> {
    /// Parses the default sheet and the author's CSS (flattened, see `author_css`).
    pub fn new(author: &'a AuthorCss) -> Sheets<'a> {
        let total = count_selectors(&author.text);
        let parsed = StyleSheet::parse(&author.text);
        let ua = StyleSheet::parse(UA_CSS);
        let skipped_selectors = total.saturating_sub(parsed.rules.len());
        Sheets { ua, author: parsed, values: &author.values, skipped_selectors }
    }

    /// A declared value as written (placeholders looked up).
    fn value<'v>(&'v self, v: &'v str) -> &'v str {
        v.strip_prefix(VALUE).and_then(|k| k.parse::<usize>().ok()).and_then(|k| self.values.get(k)).map_or(v, String::as_str)
    }
}

// ---- the cascade ----

/// An element as `simplecss` sees it.
#[derive(Clone, Copy)]
struct El<'a> {
    dom: &'a Dom,
    i: usize,
}

impl simplecss::Element for El<'_> {
    fn parent_element(&self) -> Option<Self> {
        let p = self.dom.nodes[self.i].parent?;
        self.dom.tag(p).map(|_| El { dom: self.dom, i: p })
    }

    fn prev_sibling_element(&self) -> Option<Self> {
        let p = self.dom.nodes[self.i].parent?;
        let sibs = &self.dom.nodes[p].children;
        let k = sibs.iter().position(|c| *c == self.i)?;
        sibs[..k].iter().rev().find(|c| self.dom.tag(**c).is_some()).map(|c| El { dom: self.dom, i: *c })
    }

    fn has_local_name(&self, name: &str) -> bool {
        self.dom.tag(self.i).is_some_and(|t| t.eq_ignore_ascii_case(name))
    }

    fn attribute_matches(&self, local_name: &str, operator: AttributeOperator<'_>) -> bool {
        match self.dom.attr(self.i, local_name) {
            Some(v) if local_name == "class" => match operator {
                AttributeOperator::Contains(c) => v.split_ascii_whitespace().any(|x| x == c),
                op => op.matches(v),
            },
            Some(v) => operator.matches(v),
            None => false,
        }
    }

    fn pseudo_class_matches(&self, class: PseudoClass<'_>) -> bool {
        match class {
            PseudoClass::FirstChild => self.prev_sibling_element().is_none(),
            PseudoClass::Link => self.dom.attr(self.i, "href").is_some(),
            _ => false,
        }
    }
}

/// Declared values of one element, longhands only, by property.
pub(crate) type Declared = HashMap<String, String>;

/// The declarations that apply to element `i`, in cascade order (later ones win): defaults,
/// author rules, its `style` attribute, then the `!important` ones in the same order.
/// Property names in lower case (custom properties as written); shorthands not expanded yet.
pub(crate) fn cascade(sheets: &Sheets<'_>, dom: &Dom, i: usize, inline: Option<&str>) -> Vec<(String, String)> {
    let el = El { dom, i };
    let mut out: Vec<(String, String)> = Vec::new();
    let mut set = |name: &str, value: &str| {
        let name = match name.strip_prefix(CUSTOM) {
            Some(rest) => format!("--{rest}"),
            None if name.starts_with("--") => name.to_string(),
            None => name.to_ascii_lowercase(),
        };
        out.push((name, value.to_string()));
    };
    for r in sheets.ua.rules.iter().filter(|r| r.selector.matches(&el)) {
        for d in &r.declarations {
            set(d.name, d.value);
        }
    }
    let author: Vec<&simplecss::Rule> = sheets.author.rules.iter().filter(|r| r.selector.matches(&el)).collect();
    let inline = inline.map(declarations).unwrap_or_default();
    for important in [false, true] {
        for r in &author {
            for d in r.declarations.iter().filter(|d| d.important == important) {
                set(d.name, sheets.value(d.value));
            }
        }
        for (name, value, _) in inline.iter().filter(|d| d.2 == important) {
            set(name, value);
        }
    }
    out
}

/// Cascade-ordered declarations as longhands: custom properties first (inherited from
/// `parent` and the element's own), then every other value with its `var()`s replaced and
/// shorthands expanded. A value whose variables are all missing is dropped.
pub(crate) fn declared(list: Vec<(String, String)>, parent: &BTreeMap<String, String>) -> Declared {
    let own: Vec<&(String, String)> = list.iter().filter(|(k, _)| k.starts_with("--")).collect();
    let mut customs;
    let customs_ref = if own.is_empty() {
        parent
    } else {
        customs = parent.clone();
        for (k, v) in own {
            customs.insert(k.clone(), v.clone());
        }
        &customs
    };
    let mut out = Declared::new();
    for (k, v) in &list {
        if k.starts_with("--") {
            out.insert(k.clone(), v.clone());
            continue;
        }
        let Some(v) = substitute(v, customs_ref, 0) else { continue };
        for (lk, lv) in expand(k, &v) {
            out.insert(lk, lv);
        }
    }
    out
}

/// `var(--x, fallback)` replaced from `customs` (fallbacks and nesting followed, 16 deep).
/// `None` when a variable is missing and has no fallback.
pub(crate) fn substitute(v: &str, customs: &BTreeMap<String, String>, depth: usize) -> Option<String> {
    if !v.contains("var(") {
        return Some(v.to_string());
    }
    if depth > 16 {
        return None;
    }
    let k = v.find("var(")?;
    let inner_start = k + 4;
    let mut d = 1;
    let mut end = None;
    for (i, c) in v[inner_start..].char_indices() {
        match c {
            '(' => d += 1,
            ')' => {
                d -= 1;
                if d == 0 {
                    end = Some(inner_start + i);
                    break;
                }
            }
            _ => {}
        }
    }
    let end = end?;
    let inner = &v[inner_start..end];
    let (name, fallback) = match inner.split_once(',') {
        Some((n, f)) => (n.trim(), Some(f.trim())),
        None => (inner.trim(), None),
    };
    let value = match customs.get(name).filter(|s| !s.trim().is_empty()) {
        Some(s) => substitute(s, customs, depth + 1)?,
        None => substitute(fallback?, customs, depth + 1)?,
    };
    let rest = substitute(&v[end + 1..], customs, depth + 1)?;
    Some(format!("{}{value}{rest}", &v[..k]))
}

// ---- computed values ----

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Display {
    None,
    Block,
    Inline,
    InlineBlock,
    Flex,
    InlineFlex,
    Grid,
    InlineGrid,
    ListItem,
    Table,
    TableRow,
    TableCell,
    TableGroup,
    Contents,
}

impl Display {
    /// Takes part in an inline line rather than stacking as a block.
    pub fn inline_level(self) -> bool {
        matches!(self, Display::Inline | Display::InlineBlock | Display::InlineFlex | Display::InlineGrid)
    }

    pub fn flex(self) -> bool {
        matches!(self, Display::Flex | Display::InlineFlex)
    }

    pub fn grid(self) -> bool {
        matches!(self, Display::Grid | Display::InlineGrid)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Position {
    Static,
    Relative,
    Absolute,
    Fixed,
    Sticky,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WhiteSpace {
    Normal,
    NoWrap,
    Pre,
    PreWrap,
    PreLine,
}

impl WhiteSpace {
    pub fn wraps(self) -> bool {
        matches!(self, WhiteSpace::Normal | WhiteSpace::PreWrap | WhiteSpace::PreLine)
    }
}

/// One side of a border.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Edge {
    pub width: f64,
    pub color: Color,
    pub style: &'static str,
}

/// The computed style of an element (what the importer reads).
#[derive(Debug, Clone)]
pub(crate) struct Style {
    // Inherited.
    pub color: Color,
    pub family: String,
    pub font_size: f64,
    pub weight: u16,
    pub italic: bool,
    pub line_height: LineHeight,
    pub letter_spacing: f32,
    pub text_align: TextAlign,
    pub case: TextCase,
    pub white_space: WhiteSpace,
    pub hidden: bool,
    pub underline: bool,
    pub strike: bool,
    pub list_style: String,
    pub text_shadow: String,
    pub customs: Customs,
    // Not inherited.
    pub display: Display,
    pub position: Position,
    pub float: bool,
    /// Top, right, bottom, left; `None` is `auto`.
    pub inset: [Option<Len>; 4],
    pub width: Option<Len>,
    pub height: Option<Len>,
    pub min_w: Option<Len>,
    pub max_w: Option<Len>,
    pub min_h: Option<Len>,
    pub max_h: Option<Len>,
    /// Top, right, bottom, left; `None` is `auto`.
    pub margin: [Option<Len>; 4],
    pub padding: [Len; 4],
    pub border: [Edge; 4],
    /// Width, colour, offset, dashed.
    pub outline: Option<(f64, Color, f64, bool)>,
    /// Top-left, top-right, bottom-right, bottom-left.
    pub radius: [Len; 4],
    pub border_box: bool,
    pub bg_color: Option<Color>,
    /// Image layers (gradients, `url()`s), the top one first.
    pub bg_images: Vec<String>,
    pub bg_size: Vec<String>,
    pub bg_repeat: Vec<String>,
    pub opacity: f32,
    pub blend: BlendMode,
    pub box_shadow: String,
    pub filter: String,
    pub backdrop: String,
    pub clip: bool,
    pub row: bool,
    pub reverse: bool,
    pub wrap: bool,
    pub justify: String,
    pub align_items: String,
    pub align_self: String,
    pub justify_items: String,
    pub justify_self: String,
    pub grow: f64,
    pub basis: Option<Len>,
    pub order: i32,
    pub row_gap: Len,
    pub column_gap: Len,
    pub grid_columns: String,
    pub grid_rows: String,
    pub grid_auto_rows: String,
    pub grid_column: (String, String),
    pub grid_row: (String, String),
    pub transform: String,
    pub object_fit: String,
    pub aspect_ratio: Option<f64>,
    pub border_spacing: f64,
    /// Table borders collapse (inherited).
    pub border_collapse: bool,
    /// `width` / `height` is `fit-content`, `max-content` or `min-content`: the box hugs.
    pub fit_w: bool,
    pub fit_h: bool,
    pub vertical_align: String,
    /// Declared properties the importer does not turn into anything, by name.
    pub unsupported: Vec<String>,
}

const BLACK: Color = Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };

impl Style {
    /// The style of the root's parent: browser defaults.
    pub fn initial(width: f64, height: f64) -> Style {
        let _ = (width, height);
        Style {
            color: BLACK,
            // Browsers draw unstyled pages in their serif face.
            family: "Source Serif 4".into(),
            font_size: 16.0,
            weight: 400,
            italic: false,
            line_height: LineHeight::Auto,
            letter_spacing: 0.0,
            text_align: TextAlign::Left,
            case: TextCase::Original,
            white_space: WhiteSpace::Normal,
            hidden: false,
            underline: false,
            strike: false,
            list_style: "disc".into(),
            text_shadow: String::new(),
            customs: Rc::new(BTreeMap::new()),
            display: Display::Inline,
            position: Position::Static,
            float: false,
            inset: [None; 4],
            width: None,
            height: None,
            min_w: None,
            max_w: None,
            min_h: None,
            max_h: None,
            margin: [Some(Len::default()); 4],
            padding: [Len::default(); 4],
            border: [Edge { width: 0.0, color: BLACK, style: "none" }; 4],
            outline: None,
            radius: [Len::default(); 4],
            border_box: false,
            bg_color: None,
            bg_images: Vec::new(),
            bg_size: Vec::new(),
            bg_repeat: Vec::new(),
            opacity: 1.0,
            blend: BlendMode::Normal,
            box_shadow: String::new(),
            filter: String::new(),
            backdrop: String::new(),
            clip: false,
            row: true,
            reverse: false,
            wrap: false,
            justify: "normal".into(),
            align_items: "normal".into(),
            align_self: "auto".into(),
            justify_items: "normal".into(),
            justify_self: "auto".into(),
            grow: 0.0,
            basis: None,
            order: 0,
            row_gap: Len::default(),
            column_gap: Len::default(),
            grid_columns: String::new(),
            grid_rows: String::new(),
            grid_auto_rows: String::new(),
            grid_column: ("auto".into(), "auto".into()),
            grid_row: ("auto".into(), "auto".into()),
            transform: String::new(),
            object_fit: "fill".into(),
            aspect_ratio: None,
            border_spacing: 0.0,
            border_collapse: false,
            fit_w: false,
            fit_h: false,
            vertical_align: "baseline".into(),
            unsupported: Vec::new(),
        }
    }

    /// Something is drawn for the box itself (not just its content).
    pub fn paints_box(&self) -> bool {
        self.bg_color.is_some_and(|c| c.a > 0.0)
            || !self.bg_images.is_empty()
            || self.border.iter().any(|e| e.width > 0.0)
            || self.outline.is_some()
            || !self.box_shadow.is_empty()
            || !self.backdrop.is_empty()
    }
}

/// Properties the importer reads (directly or through `Style`).
const KNOWN: &[&str] = &[
    "color", "font-family", "font-size", "font-weight", "font-style", "line-height", "letter-spacing", "text-align", "text-transform", "white-space",
    "visibility", "text-decoration-line", "list-style-type", "text-shadow", "display", "position", "float", "top", "right", "bottom", "left", "width",
    "height", "min-width", "max-width", "min-height", "max-height", "margin-top", "margin-right", "margin-bottom", "margin-left", "padding-top",
    "padding-right", "padding-bottom", "padding-left", "border-top-width", "border-right-width", "border-bottom-width", "border-left-width",
    "border-top-style", "border-right-style", "border-bottom-style", "border-left-style", "border-top-color", "border-right-color",
    "border-bottom-color", "border-left-color", "outline-width", "outline-style", "outline-color", "outline-offset", "border-top-left-radius",
    "border-top-right-radius", "border-bottom-right-radius", "border-bottom-left-radius", "box-sizing", "background-color", "background-image",
    "background-size", "background-repeat", "background-position", "opacity", "mix-blend-mode", "box-shadow", "filter", "backdrop-filter",
    "-webkit-backdrop-filter", "overflow-x", "overflow-y", "flex-direction", "flex-wrap", "justify-content", "align-items", "align-self",
    "justify-items", "justify-self", "flex-grow", "flex-shrink", "flex-basis", "order", "row-gap", "column-gap", "grid-template-columns",
    "grid-template-rows", "grid-auto-rows", "grid-column-start", "grid-column-end", "grid-row-start", "grid-row-end", "transform", "object-fit",
    "aspect-ratio", "border-spacing", "vertical-align", "align-content", "grid-auto-flow", "border-collapse", "z-index", "text-decoration-color",
    "text-decoration-style", "text-decoration-thickness", "text-underline-offset", "overflow-wrap", "word-break", "content", "list-style-position",
    "list-style-image", "font-variant", "font-feature-settings", "font-stretch", "font-kerning", "font-optical-sizing", "font-variation-settings",
    "text-rendering", "-webkit-font-smoothing", "-moz-osx-font-smoothing", "cursor", "pointer-events", "user-select", "-webkit-user-select",
    "transition", "transition-property", "transition-duration", "transition-timing-function", "transition-delay", "animation", "animation-name",
    "animation-duration", "animation-timing-function", "animation-delay", "animation-iteration-count", "animation-direction",
    "animation-fill-mode", "will-change", "appearance", "-webkit-appearance", "-moz-appearance", "touch-action", "resize", "scroll-behavior",
    "caret-color", "accent-color", "-webkit-tap-highlight-color", "text-size-adjust", "-webkit-text-size-adjust", "-ms-text-size-adjust",
    "tab-size", "-moz-tab-size", "quotes", "counter-reset", "counter-increment", "isolation", "contain", "backface-visibility", "speak",
    "hyphens", "-webkit-hyphens", "outline-offset", "table-layout", "caption-side", "empty-cells", "background-clip", "background-origin",
    "-webkit-background-clip", "text-underline-position", "image-rendering", "color-scheme", "forced-color-adjust", "print-color-adjust",
    "-webkit-print-color-adjust", "scrollbar-width", "scrollbar-color", "scroll-snap-type", "scroll-snap-align", "overscroll-behavior",
    "font-synthesis", "unicode-bidi", "direction", "fill", "stroke", "stroke-width", "transform-origin", "-webkit-text-fill-color",
    "text-wrap", "text-wrap-mode", "text-wrap-style", "orphans", "widows", "page-break-inside", "break-inside", "object-position", "inset",
    "overflow-anchor", "content-visibility", "background-attachment", "mask", "-webkit-mask", "clip-path", "columns", "column-count",
    "column-width", "text-overflow", "text-indent", "word-spacing", "-webkit-line-clamp", "-webkit-box-orient", "line-clamp", "writing-mode",
    "grid-template-areas", "grid-area", "perspective", "border-image", "filter",
];

/// Declared properties that change how the page looks but that the importer leaves out.
const VISUAL_UNSUPPORTED: &[&str] = &[
    "clip-path", "mask", "-webkit-mask", "columns", "column-count", "column-width", "text-overflow", "text-indent", "word-spacing",
    "-webkit-line-clamp", "line-clamp", "writing-mode", "grid-template-areas", "perspective", "border-image", "background-attachment",
    "object-position",
];

fn keyword(v: &str) -> String {
    v.trim().to_ascii_lowercase()
}

/// The computed style of an element from its declared values and its parent's style.
pub(crate) fn compute(decl: &Declared, parent: &Style, root_font: f64, vw: f64, vh: f64) -> Style {
    // Custom properties first: inherited, then the element's own.
    let mut customs = parent.customs.clone();
    let own: Vec<(&String, &String)> = decl.iter().filter(|(k, _)| k.starts_with("--")).collect();
    if !own.is_empty() {
        let mut map = (*customs).clone();
        for (k, v) in own {
            map.insert(k.clone(), v.clone());
        }
        customs = Rc::new(map);
    }
    let get = |name: &str| -> Option<String> {
        let v = decl.get(name)?;
        let v = substitute(v, &customs, 0)?;
        let k = keyword(&v);
        match k.as_str() {
            "inherit" | "initial" | "unset" | "revert" | "revert-layer" => Some(k),
            _ => Some(v.trim().to_string()),
        }
    };
    let mut s = Style::initial(vw, vh);
    // Inherited properties start from the parent.
    s.color = parent.color;
    s.family = parent.family.clone();
    s.font_size = parent.font_size;
    s.weight = parent.weight;
    s.italic = parent.italic;
    s.line_height = parent.line_height;
    s.letter_spacing = parent.letter_spacing;
    s.text_align = parent.text_align;
    s.case = parent.case;
    s.white_space = parent.white_space;
    s.hidden = parent.hidden;
    s.underline = parent.underline;
    s.strike = parent.strike;
    s.list_style = parent.list_style.clone();
    s.text_shadow = parent.text_shadow.clone();
    s.customs = customs.clone();
    s.border_spacing = parent.border_spacing;
    s.border_collapse = parent.border_collapse;

    // Font size first: `em` everywhere else is relative to it.
    let pu = Units { em: parent.font_size, rem: root_font, vw, vh };
    if let Some(v) = get("font-size") {
        let k = keyword(&v);
        let fs = match k.as_str() {
            "xx-small" => Some(9.0),
            "x-small" => Some(10.0),
            "small" => Some(13.0),
            "medium" => Some(16.0),
            "large" => Some(18.0),
            "x-large" => Some(24.0),
            "xx-large" => Some(32.0),
            "xxx-large" => Some(48.0),
            "smaller" => Some(parent.font_size / 1.2),
            "larger" => Some(parent.font_size * 1.2),
            "inherit" | "unset" => Some(parent.font_size),
            "initial" => Some(16.0),
            _ => length(&v, pu).map(|l| l.px + l.pct / 100.0 * parent.font_size),
        };
        if let Some(fs) = fs.filter(|f| f.is_finite() && *f > 0.0) {
            s.font_size = fs.clamp(rf_model::MIN_FONT_SIZE, rf_model::MAX_FONT_SIZE);
        }
    }
    let u = Units { em: s.font_size, rem: root_font, vw, vh };
    let len = |v: &str| length(v, u);
    let px = |v: &str| length(v, u).map(|l| l.px);

    if let Some(v) = get("color") {
        if let Some(c) = color(&v, parent.color) {
            s.color = c;
        }
    }
    if let Some(v) = get("font-family") {
        if !matches!(v.as_str(), "inherit" | "unset") {
            s.family = font_family(&v);
        }
    }
    if let Some(v) = get("font-weight") {
        s.weight = match keyword(&v).as_str() {
            "normal" | "initial" => 400,
            "bold" => 700,
            "bolder" => (parent.weight + 300).min(900),
            "lighter" => parent.weight.saturating_sub(300).max(100),
            "inherit" | "unset" => parent.weight,
            k => number(k).map_or(s.weight, |n| (n.round() as u16).clamp(100, 900)),
        };
    }
    if let Some(v) = get("font-style") {
        s.italic = matches!(keyword(&v).as_str(), "italic" | "oblique") || keyword(&v).starts_with("oblique");
    }
    if let Some(v) = get("line-height") {
        let k = keyword(&v);
        s.line_height = match k.as_str() {
            "normal" | "initial" => LineHeight::Auto,
            "inherit" | "unset" => parent.line_height,
            _ => match number(&k) {
                Some(n) if n > 0.0 => LineHeight::Percent((n * 100.0) as f32),
                _ => match len(&v) {
                    Some(l) if l.pct != 0.0 && l.px == 0.0 => LineHeight::Percent(l.pct as f32),
                    Some(l) if l.px > 0.0 => LineHeight::Px(l.px as f32),
                    _ => s.line_height,
                },
            },
        };
        if !s.line_height.is_valid() {
            s.line_height = LineHeight::Auto;
        }
    }
    if let Some(v) = get("letter-spacing") {
        s.letter_spacing = match keyword(&v).as_str() {
            "normal" | "initial" => 0.0,
            "inherit" | "unset" => parent.letter_spacing,
            _ => len(&v).map_or(s.letter_spacing, |l| (l.px + l.pct / 100.0 * s.font_size) as f32),
        };
    }
    if let Some(v) = get("text-align") {
        s.text_align = match keyword(&v).as_str() {
            "center" | "-webkit-center" | "-moz-center" => TextAlign::Center,
            "right" | "end" | "-webkit-right" => TextAlign::Right,
            "justify" => TextAlign::Justify,
            "inherit" | "unset" => parent.text_align,
            _ => TextAlign::Left,
        };
    }
    if let Some(v) = get("text-transform") {
        s.case = match keyword(&v).as_str() {
            "uppercase" => TextCase::Upper,
            "lowercase" => TextCase::Lower,
            "capitalize" => TextCase::Title,
            "inherit" | "unset" => parent.case,
            _ => TextCase::Original,
        };
    }
    if let Some(v) = get("white-space") {
        s.white_space = match keyword(&v).as_str() {
            "nowrap" => WhiteSpace::NoWrap,
            "pre" => WhiteSpace::Pre,
            "pre-wrap" | "break-spaces" => WhiteSpace::PreWrap,
            "pre-line" => WhiteSpace::PreLine,
            "inherit" | "unset" => parent.white_space,
            _ => WhiteSpace::Normal,
        };
    }
    if let Some(v) = get("visibility") {
        s.hidden = matches!(keyword(&v).as_str(), "hidden" | "collapse");
    }
    if let Some(v) = get("text-decoration-line") {
        let k = keyword(&v);
        if !matches!(k.as_str(), "inherit" | "unset") {
            // Decorations of an ancestor stay drawn under its descendants'.
            s.underline = parent.underline || k.contains("underline");
            s.strike = parent.strike || k.contains("line-through");
        }
    }
    if let Some(v) = get("list-style-type") {
        s.list_style = keyword(&v);
    }
    if let Some(v) = get("text-shadow") {
        s.text_shadow = if keyword(&v) == "none" { String::new() } else { v };
    }
    if let Some(v) = get("border-collapse") {
        s.border_collapse = keyword(&v) == "collapse";
    }
    if let Some(v) = get("border-spacing") {
        s.border_spacing = px(words(&v).first().copied().unwrap_or("0")).unwrap_or(0.0);
    }

    // Own properties.
    s.display = match get("display").map(|v| keyword(&v)).as_deref() {
        Some("none") => Display::None,
        Some("block" | "flow-root" | "block flow" | "block flow-root") => Display::Block,
        Some("inline-block" | "inline flow-root") => Display::InlineBlock,
        Some("flex" | "-webkit-box" | "-webkit-flex" | "block flex") => Display::Flex,
        Some("inline-flex" | "-webkit-inline-flex" | "inline flex") => Display::InlineFlex,
        Some("grid" | "block grid") => Display::Grid,
        Some("inline-grid" | "inline grid") => Display::InlineGrid,
        Some("list-item" | "block list-item") => Display::ListItem,
        Some("table" | "inline-table") => Display::Table,
        Some("table-row") => Display::TableRow,
        Some("table-cell") => Display::TableCell,
        Some("table-row-group" | "table-header-group" | "table-footer-group") => Display::TableGroup,
        Some("contents") => Display::Contents,
        Some("table-caption" | "table-column" | "table-column-group") => Display::Block,
        _ => Display::Inline,
    };
    s.position = match get("position").map(|v| keyword(&v)).as_deref() {
        Some("relative") => Position::Relative,
        Some("absolute") => Position::Absolute,
        Some("fixed") => Position::Fixed,
        Some("sticky" | "-webkit-sticky") => Position::Sticky,
        _ => Position::Static,
    };
    s.float = get("float").is_some_and(|v| matches!(keyword(&v).as_str(), "left" | "right" | "inline-start" | "inline-end"));
    for (i, side) in SIDES.iter().enumerate() {
        s.inset[i] = get(side).and_then(|v| len(&v));
        s.margin[i] = match get(&format!("margin-{side}")) {
            Some(v) if keyword(&v) == "auto" => None,
            Some(v) => Some(len(&v).unwrap_or_default()),
            None => Some(Len::default()),
        };
        s.padding[i] = get(&format!("padding-{side}")).and_then(|v| len(&v)).map_or(Len::default(), |l| Len { px: l.px.max(0.0), pct: l.pct.max(0.0) });
        let style = get(&format!("border-{side}-style")).map(|v| keyword(&v)).unwrap_or_else(|| "none".into());
        let style: &'static str = BORDER_STYLES.iter().find(|b| **b == style).copied().unwrap_or("none");
        let width = match get(&format!("border-{side}-width")).map(|v| keyword(&v)).as_deref() {
            Some("thin") => 1.0,
            Some("medium") | None => 3.0,
            Some("thick") => 5.0,
            Some(v) => px(v).unwrap_or(3.0).max(0.0),
        };
        let bc = get(&format!("border-{side}-color")).and_then(|v| color(&v, s.color)).unwrap_or(s.color);
        s.border[i] = Edge { width: if matches!(style, "none" | "hidden") { 0.0 } else { width }, color: bc, style };
    }
    for (i, c) in CORNERS.iter().enumerate() {
        s.radius[i] = get(&format!("border-{c}-radius")).and_then(|v| words(&v).first().and_then(|w| len(w))).unwrap_or_default();
    }
    let size = |name: &str| get(name).filter(|v| !matches!(keyword(v).as_str(), "auto" | "none" | "initial" | "inherit" | "unset" | "fit-content" | "max-content" | "min-content")).and_then(|v| len(&v));
    s.width = size("width");
    s.height = size("height");
    let fit = |name: &str| get(name).is_some_and(|v| matches!(keyword(&v).as_str(), "fit-content" | "max-content" | "min-content") || keyword(&v).starts_with("fit-content("));
    s.fit_w = fit("width");
    s.fit_h = fit("height");
    s.min_w = size("min-width");
    s.max_w = size("max-width");
    s.min_h = size("min-height");
    s.max_h = size("max-height");
    s.border_box = get("box-sizing").is_some_and(|v| keyword(&v) == "border-box");
    if matches!(get("outline-style").map(|v| keyword(&v)).as_deref(), Some(st) if !matches!(st, "none" | "hidden")) {
        let w = match get("outline-width").map(|v| keyword(&v)).as_deref() {
            Some("thin") => 1.0,
            Some("thick") => 5.0,
            Some("medium") | None => 3.0,
            Some(v) => px(v).unwrap_or(3.0),
        };
        let c = get("outline-color").and_then(|v| color(&v, s.color)).unwrap_or(s.color);
        let off = get("outline-offset").and_then(|v| px(&v)).unwrap_or(0.0);
        let dashed = get("outline-style").is_some_and(|v| matches!(keyword(&v).as_str(), "dashed" | "dotted"));
        if w > 0.0 {
            s.outline = Some((w, c, off, dashed));
        }
    }
    s.bg_color = get("background-color").and_then(|v| color(&v, s.color)).filter(|c| c.a > 0.0);
    if let Some(v) = get("background-image") {
        s.bg_images = split_top(&v, ',').into_iter().map(str::to_string).collect();
        if s.bg_images.iter().all(|i| keyword(i) == "none") {
            s.bg_images.clear();
        }
        s.bg_size = get("background-size").map(|v| split_top(&v, ',').into_iter().map(str::to_string).collect()).unwrap_or_default();
        s.bg_repeat = get("background-repeat").map(|v| split_top(&v, ',').into_iter().map(str::to_string).collect()).unwrap_or_default();
    }
    s.opacity = get("opacity").and_then(|v| number(&v).or_else(|| length(&v, u).filter(|l| l.px == 0.0).map(|l| l.pct / 100.0))).map_or(1.0, |o| o.clamp(0.0, 1.0) as f32);
    s.blend = get("mix-blend-mode").map_or(BlendMode::Normal, |v| blend(&keyword(&v)));
    s.box_shadow = get("box-shadow").filter(|v| keyword(v) != "none").unwrap_or_default();
    s.filter = get("filter").filter(|v| keyword(v) != "none").unwrap_or_default();
    s.backdrop = get("backdrop-filter").or_else(|| get("-webkit-backdrop-filter")).filter(|v| keyword(v) != "none").unwrap_or_default();
    s.clip = ["overflow-x", "overflow-y"].iter().any(|k| get(k).is_some_and(|v| matches!(keyword(&v).as_str(), "hidden" | "clip" | "auto" | "scroll")));
    if let Some(v) = get("flex-direction") {
        let k = keyword(&v);
        s.row = k.starts_with("row");
        s.reverse = k.ends_with("reverse");
    }
    s.wrap = get("flex-wrap").is_some_and(|v| keyword(&v).starts_with("wrap"));
    let kw = |name: &str, d: &str| get(name).map_or_else(|| d.to_string(), |v| keyword(&v));
    s.justify = kw("justify-content", "normal");
    s.align_items = kw("align-items", "normal");
    s.align_self = kw("align-self", "auto");
    s.justify_items = kw("justify-items", "normal");
    s.justify_self = kw("justify-self", "auto");
    s.grow = get("flex-grow").and_then(|v| number(&v)).unwrap_or(0.0).max(0.0);
    s.basis = get("flex-basis").filter(|v| !matches!(keyword(v).as_str(), "auto" | "content")).and_then(|v| len(&v));
    s.order = get("order").and_then(|v| number(&v)).map_or(0, |o| o as i32);
    let gap = |name: &str| get(name).filter(|v| keyword(v) != "normal").and_then(|v| len(&v)).unwrap_or_default();
    s.row_gap = gap("row-gap");
    s.column_gap = gap("column-gap");
    s.grid_columns = get("grid-template-columns").filter(|v| keyword(v) != "none").unwrap_or_default();
    s.grid_rows = get("grid-template-rows").filter(|v| keyword(v) != "none").unwrap_or_default();
    s.grid_auto_rows = get("grid-auto-rows").unwrap_or_default();
    s.grid_column = (kw("grid-column-start", "auto"), kw("grid-column-end", "auto"));
    s.grid_row = (kw("grid-row-start", "auto"), kw("grid-row-end", "auto"));
    s.transform = get("transform").filter(|v| keyword(v) != "none").unwrap_or_default();
    s.object_fit = kw("object-fit", "fill");
    s.aspect_ratio = get("aspect-ratio").and_then(|v| {
        let v = v.replace("auto", "");
        match v.split_once('/') {
            Some((a, b)) => Some(number(a)? / number(b).filter(|b| *b > 0.0)?),
            None => number(&v),
        }
    }).filter(|r| r.is_finite() && *r > 0.0);
    s.vertical_align = kw("vertical-align", "baseline");
    for name in decl.keys() {
        if name.starts_with("--") {
            continue;
        }
        if VISUAL_UNSUPPORTED.contains(&name.as_str()) || !KNOWN.contains(&name.as_str()) && !name.starts_with("-webkit-") && !name.starts_with("-moz-") && !name.starts_with("-ms-") {
            s.unsupported.push(name.clone());
        }
    }
    if s.float {
        s.unsupported.push("float".into());
    }
    if s.position == Position::Sticky {
        s.unsupported.push("position: sticky".into());
    }
    s
}

/// The first family of a `font-family` list; generic families become bundled ones.
fn font_family(v: &str) -> String {
    for f in split_top(v, ',') {
        let name = f.trim().trim_matches(|c| c == '"' || c == '\'').trim();
        let generic = match name.to_ascii_lowercase().as_str() {
            "sans-serif" | "system-ui" | "-apple-system" | "blinkmacsystemfont" | "ui-sans-serif" | "arial" | "helvetica" | "helvetica neue" | "segoe ui" => Some(""),
            "serif" | "ui-serif" | "times" | "times new roman" | "georgia" => Some("Source Serif 4"),
            "monospace" | "ui-monospace" | "sfmono-regular" | "menlo" | "monaco" | "consolas" | "courier" | "courier new" => Some("JetBrains Mono"),
            "cursive" | "fantasy" | "emoji" | "math" | "fangsong" | "inherit" | "initial" | "unset" => Some(""),
            _ => None,
        };
        return match generic {
            Some(g) => g.to_string(),
            None => name.chars().take(rf_model::MAX_FAMILY_CHARS).collect(),
        };
    }
    String::new()
}

fn blend(k: &str) -> BlendMode {
    match k {
        "multiply" => BlendMode::Multiply,
        "screen" => BlendMode::Screen,
        "overlay" => BlendMode::Overlay,
        "darken" => BlendMode::Darken,
        "lighten" => BlendMode::Lighten,
        "color-dodge" => BlendMode::ColorDodge,
        "color-burn" => BlendMode::ColorBurn,
        "hard-light" => BlendMode::HardLight,
        "soft-light" => BlendMode::SoftLight,
        "difference" => BlendMode::Difference,
        "exclusion" => BlendMode::Exclusion,
        "hue" => BlendMode::Hue,
        "saturation" => BlendMode::Saturation,
        "color" => BlendMode::Color,
        "luminosity" => BlendMode::Luminosity,
        _ => BlendMode::Normal,
    }
}

/// The computed styles of every element of `dom` (`None` for other nodes), in node order.
pub(crate) fn compute_all(dom: &Dom, sheets: &Sheets<'_>, width: f64, height: f64) -> Vec<Option<Style>> {
    let mut out: Vec<Option<Style>> = vec![None; dom.nodes.len()];
    let initial = Style::initial(width, height);
    // The root's font size sets `rem`.
    let mut root_font = 16.0;
    // Tree order: parents before children (a moved node may sit after its children).
    let mut stack = vec![0];
    while let Some(i) = stack.pop() {
        stack.extend(dom.nodes[i].children.iter().rev());
        if !dom.is_element(i) {
            continue;
        }
        let parent = dom.nodes[i].parent.and_then(|p| out[p].as_ref()).unwrap_or(&initial);
        let decl = declared(cascade(sheets, dom, i, dom.attr(i, "style")), &parent.customs);
        let mut st = compute(&decl, parent, root_font, width, height);
        if matches!(dom.nodes[i].content, Content::Svg { .. }) && st.display == Display::Inline {
            st.display = Display::InlineBlock;
        }
        if dom.tag(i) == Some("html") {
            root_font = st.font_size;
        }
        out[i] = Some(st);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const U: Units = Units { em: 16.0, rem: 16.0, vw: 1440.0, vh: 900.0 };

    #[test]
    fn lengths_calc_and_colours() {
        assert_eq!(length("12px", U), Some(Len::px(12.0)));
        assert_eq!(length("1.5rem", U), Some(Len::px(24.0)));
        assert_eq!(length("50%", U), Some(Len { px: 0.0, pct: 50.0 }));
        assert_eq!(length("10vw", U), Some(Len::px(144.0)));
        assert_eq!(length("calc(100% - 2rem)", U), Some(Len { px: -32.0, pct: 100.0 }));
        assert_eq!(length("calc((100% - 20px) / 2)", U), Some(Len { px: -10.0, pct: 50.0 }));
        assert_eq!(length("clamp(1rem, 2vw, 40px)", U), Some(Len::px(28.8)));
        assert_eq!(length("min(100%, 1200px)", U), Some(Len { px: 0.0, pct: 100.0 }));
        assert_eq!(length("auto", U), None);
        let c = color("rgb(255 0 0 / 50%)", BLACK).unwrap();
        assert_eq!((c.r, c.a), (1.0, 0.5));
        assert_eq!(color("rgba(0, 0, 0, 0.1)", BLACK).map(|c| c.a), Some(0.1));
        assert_eq!(color("#0f08", BLACK).map(|c| c.g), Some(1.0));
        assert_eq!(color("currentColor", Color { r: 0.5, ..BLACK }).map(|c| c.r), Some(0.5));
        assert_eq!(color("transparent", BLACK).map(|c| c.a), Some(0.0));
        assert!(color("nonsense", BLACK).is_none());
        assert_eq!(angle("0.25turn"), Some(90.0));
    }

    #[test]
    fn shorthands_expand_to_longhands() {
        let m = |n: &str, v: &str| expand(n, v).into_iter().collect::<HashMap<_, _>>();
        let p = m("padding", "1px 2px 3px");
        assert_eq!((p["padding-top"].as_str(), p["padding-right"].as_str(), p["padding-bottom"].as_str(), p["padding-left"].as_str()), ("1px", "2px", "3px", "2px"));
        let b = m("border", "2px dashed #f00");
        assert_eq!((b["border-left-width"].as_str(), b["border-left-style"].as_str(), b["border-top-color"].as_str()), ("2px", "dashed", "#f00"));
        let bg = m("background", "url(\"a.png\") center / cover no-repeat, #fff");
        assert_eq!(bg["background-color"], "#fff");
        assert_eq!(bg["background-image"], "url(\"a.png\"), none");
        assert_eq!(bg["background-size"], "cover, auto");
        let f = m("font", "italic bold 12px/1.5 \"Open Sans\", sans-serif");
        assert_eq!((f["font-style"].as_str(), f["font-weight"].as_str(), f["font-size"].as_str(), f["line-height"].as_str()), ("italic", "bold", "12px", "1.5"));
        assert_eq!(f["font-family"], "\"Open Sans\", sans-serif");
        let d = declarations("A: b; grid-column: 1 / span 2; background: linear-gradient(red, rgba(0,0,0,0)) ! important; --My-X: 1; bad; : x; y:");
        let d: Vec<(&str, &str, bool)> = d.iter().map(|(n, v, i)| (n.as_str(), v.as_str(), *i)).collect();
        assert_eq!(d, [("a", "b", false), ("grid-column", "1 / span 2", false), ("background", "linear-gradient(red, rgba(0,0,0,0))", true), ("--My-X", "1", false)]);
        let a = author_css("a { font: 12px/1.5 x } /* } */ b{c:d(e(f));}");
        assert_eq!(a.values, ["12px/1.5 x", "d(e(f))"]);
        assert_eq!(a.text, "a {font:rfval-0;}   b{c:rfval-1;}");
        let fl = m("flex", "1");
        assert_eq!((fl["flex-grow"].as_str(), fl["flex-basis"].as_str()), ("1", "0%"));
        let g = m("grid-column", "1 / span 2");
        assert_eq!((g["grid-column-start"].as_str(), g["grid-column-end"].as_str()), ("1", "span 2"));
        let mi = m("margin-inline", "auto");
        assert_eq!((mi["margin-left"].as_str(), mi["margin-right"].as_str()), ("auto", "auto"));
        assert_eq!(m("padding-inline-start", "4px")["padding-left"], "4px");
        assert_eq!(m("inset-inline-start", "4px")["left"], "4px");
    }

    #[test]
    fn media_queries_follow_the_viewport() {
        assert!(media_matches("screen and (min-width: 768px)", 1440.0, 900.0));
        assert!(!media_matches("(max-width: 600px)", 1440.0, 900.0));
        assert!(media_matches("(width >= 1024px)", 1440.0, 900.0));
        assert!(!media_matches("print", 1440.0, 900.0));
        assert!(media_matches("not print", 1440.0, 900.0));
        assert!(!media_matches("(prefers-color-scheme: dark)", 1440.0, 900.0));
        assert!(media_matches("(400px < width <= 1500px)", 1440.0, 900.0));
        let mut skipped = BTreeMap::new();
        let css = "a{color:red} @media (max-width: 600px) { a { color: blue } } @media (min-width: 600px) { b { color: green } } @font-face { font-family: X } @keyframes k { from { opacity: 0 } }";
        let flat = flatten(css, 1440.0, 900.0, &|_| None, 0, &mut skipped);
        assert!(flat.contains("b { color: green }") && !flat.contains("blue") && !flat.contains("opacity"), "{flat}");
        assert_eq!(skipped.len(), 1, "{skipped:?}");
    }

    #[test]
    fn var_substitution() {
        let mut c = BTreeMap::new();
        c.insert("--a".to_string(), "4px".to_string());
        c.insert("--b".to_string(), "var(--a) solid".to_string());
        assert_eq!(substitute("var(--b) red", &c, 0).as_deref(), Some("4px solid red"));
        assert_eq!(substitute("var(--missing, #fff)", &c, 0).as_deref(), Some("#fff"));
        assert_eq!(substitute("var(--missing)", &c, 0), None);
    }
}
