//! React + Tailwind import (wave 13): the JSX of a component as rf's React export writes it
//! (`react_out.rs`): its markup is read like HTML and each element's Tailwind classes become
//! CSS declarations again: the utilities that export writes (`flex`, `flex-col`,
//! `w-[120px]`, `[background:…]` …), arbitrary values of the common spacing, sizing and
//! colour utilities, and a few layout and typography keywords. Other React components need
//! rendering to HTML first (no JavaScript is run).

use std::collections::BTreeMap;

/// The JSX markup of a component file: from the first tag after `return (` (or the first tag
/// at all, outside `//` comments and imports) to the last `>`.
pub(crate) fn jsx_markup(text: &str) -> &str {
    let tag_start = |s: &str| s.char_indices().find(|&(i, c)| c == '<' && s[i + 1..].starts_with(|n: char| n.is_ascii_alphabetic())).map(|(i, _)| i);
    let from = text
        .find("return (")
        .or_else(|| text.find("return("))
        .and_then(|r| tag_start(&text[r..]).map(|i| r + i))
        .or_else(|| {
            // Skip comment and import lines.
            let mut at = 0;
            for line in text.split_inclusive('\n') {
                let t = line.trim_start();
                if !(t.starts_with("//") || t.starts_with("import ") || t.starts_with("export ") || t.is_empty()) {
                    if let Some(i) = tag_start(line) {
                        return Some(at + i);
                    }
                }
                at += line.len();
            }
            None
        });
    let Some(from) = from else { return "" };
    let to = text.rfind('>').map_or(text.len(), |e| e + 1).max(from);
    &text[from..to]
}

/// The style sheets a component file imports (`import "./styles.css";`).
pub(crate) fn css_imports(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| {
            let l = l.trim();
            let rest = l.strip_prefix("import ")?;
            let q = rest.trim().trim_end_matches(';').trim();
            let path = q.trim_matches(|c| c == '"' || c == '\'');
            (path.ends_with(".css") && path.len() + 2 == q.len()).then(|| path.to_string())
        })
        .collect()
}

/// An arbitrary value: `_` is a space, `\_` an underscore.
fn arg(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    let mut chars = v.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'_') => {
                chars.next();
                out.push('_');
            }
            '_' => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// Tailwind's spacing scale: `4` → 1rem.
fn scale(v: &str) -> Option<String> {
    match v {
        "px" => Some("1px".into()),
        "full" => Some("100%".into()),
        "auto" => Some("auto".into()),
        "screen" => Some("100vw".into()),
        _ => v.parse::<f64>().ok().filter(|n| *n >= 0.0).map(|n| if n == 0.0 { "0".into() } else { format!("{}rem", n / 4.0) }),
    }
}

/// CSS declarations (`prop: value; …`) for Tailwind `classes`; classes it cannot read are
/// counted in `skipped`.
pub(crate) fn tailwind_css(classes: &str, skipped: &mut BTreeMap<String, usize>) -> String {
    let mut out = String::new();
    let mut decl = |p: &str, v: &str| {
        out.push_str(p);
        out.push_str(": ");
        out.push_str(v);
        out.push_str("; ");
    };
    for class in classes.split_ascii_whitespace() {
        // Variants (`hover:`, `md:`) are states and breakpoints the static design leaves out.
        if class.contains(':') && !class.starts_with('[') {
            continue;
        }
        if let Some(inner) = class.strip_prefix('[').and_then(|c| c.strip_suffix(']')) {
            if let Some((p, v)) = inner.split_once(':') {
                decl(p, &arg(v));
                continue;
            }
        }
        if let Some((name, rest)) = class.split_once("-[") {
            if let Some(v) = rest.strip_suffix(']') {
                let v = arg(v);
                let colorish = v.starts_with('#') || v.starts_with("rgb") || v.starts_with("hsl") || v.starts_with("var(");
                let props: &[&str] = match name {
                    "w" => &["width"],
                    "h" => &["height"],
                    "min-w" => &["min-width"],
                    "max-w" => &["max-width"],
                    "min-h" => &["min-height"],
                    "max-h" => &["max-height"],
                    "left" | "top" | "right" | "bottom" | "gap" | "opacity" | "inset" => &[name],
                    "gap-x" => &["column-gap"],
                    "gap-y" => &["row-gap"],
                    "p" => &["padding"],
                    "px" => &["padding-left", "padding-right"],
                    "py" => &["padding-top", "padding-bottom"],
                    "pt" => &["padding-top"],
                    "pr" => &["padding-right"],
                    "pb" => &["padding-bottom"],
                    "pl" => &["padding-left"],
                    "m" => &["margin"],
                    "mx" => &["margin-left", "margin-right"],
                    "my" => &["margin-top", "margin-bottom"],
                    "mt" => &["margin-top"],
                    "mr" => &["margin-right"],
                    "mb" => &["margin-bottom"],
                    "ml" => &["margin-left"],
                    "rounded" => &["border-radius"],
                    "grid-cols" => &["grid-template-columns"],
                    "grid-rows" => &["grid-template-rows"],
                    "bg" if colorish => &["background-color"],
                    "bg" => &["background"],
                    "text" if colorish => &["color"],
                    "text" => &["font-size"],
                    "border" if colorish => &["border-color"],
                    "border" => &["border-width"],
                    "leading" => &["line-height"],
                    "tracking" => &["letter-spacing"],
                    "font" => &["font-weight"],
                    "basis" => &["flex-basis"],
                    "z" => &["z-index"],
                    "shadow" => &["box-shadow"],
                    _ => &[],
                };
                if props.is_empty() {
                    *skipped.entry(format!("Tailwind class {name}-[…]")).or_default() += 1;
                }
                for p in props {
                    decl(p, &v);
                }
                continue;
            }
        }
        let kw: Option<(&str, &str)> = match class {
            "absolute" | "relative" | "fixed" | "static" | "sticky" => Some(("position", class)),
            "flex" | "grid" | "block" | "inline-block" | "inline" | "inline-flex" | "inline-grid" | "contents" => Some(("display", class)),
            "hidden" => Some(("display", "none")),
            "flex-row" => Some(("flex-direction", "row")),
            "flex-col" => Some(("flex-direction", "column")),
            "flex-row-reverse" => Some(("flex-direction", "row-reverse")),
            "flex-col-reverse" => Some(("flex-direction", "column-reverse")),
            "flex-wrap" => Some(("flex-wrap", "wrap")),
            "flex-nowrap" => Some(("flex-wrap", "nowrap")),
            "shrink-0" | "flex-shrink-0" => Some(("flex-shrink", "0")),
            "grow" | "flex-grow" => Some(("flex-grow", "1")),
            "flex-1" => Some(("flex", "1 1 0%")),
            "flex-auto" => Some(("flex", "1 1 auto")),
            "flex-none" => Some(("flex", "none")),
            "items-start" => Some(("align-items", "flex-start")),
            "items-center" => Some(("align-items", "center")),
            "items-end" => Some(("align-items", "flex-end")),
            "items-stretch" => Some(("align-items", "stretch")),
            "items-baseline" => Some(("align-items", "baseline")),
            "justify-start" => Some(("justify-content", "flex-start")),
            "justify-center" => Some(("justify-content", "center")),
            "justify-end" => Some(("justify-content", "flex-end")),
            "justify-between" => Some(("justify-content", "space-between")),
            "justify-around" => Some(("justify-content", "space-around")),
            "justify-evenly" => Some(("justify-content", "space-evenly")),
            "self-stretch" => Some(("align-self", "stretch")),
            "self-center" => Some(("align-self", "center")),
            "self-start" => Some(("align-self", "flex-start")),
            "self-end" => Some(("align-self", "flex-end")),
            "text-left" => Some(("text-align", "left")),
            "text-center" => Some(("text-align", "center")),
            "text-right" => Some(("text-align", "right")),
            "text-justify" => Some(("text-align", "justify")),
            "italic" => Some(("font-style", "italic")),
            "underline" => Some(("text-decoration-line", "underline")),
            "line-through" => Some(("text-decoration-line", "line-through")),
            "uppercase" | "lowercase" | "capitalize" => Some(("text-transform", class)),
            "font-thin" => Some(("font-weight", "100")),
            "font-light" => Some(("font-weight", "300")),
            "font-normal" => Some(("font-weight", "400")),
            "font-medium" => Some(("font-weight", "500")),
            "font-semibold" => Some(("font-weight", "600")),
            "font-bold" => Some(("font-weight", "700")),
            "font-extrabold" => Some(("font-weight", "800")),
            "font-black" => Some(("font-weight", "900")),
            "whitespace-nowrap" => Some(("white-space", "nowrap")),
            "whitespace-pre" => Some(("white-space", "pre")),
            "whitespace-pre-wrap" => Some(("white-space", "pre-wrap")),
            "overflow-hidden" => Some(("overflow", "hidden")),
            "rounded-full" => Some(("border-radius", "9999px")),
            "rounded" => Some(("border-radius", "0.25rem")),
            "rounded-md" => Some(("border-radius", "0.375rem")),
            "rounded-lg" => Some(("border-radius", "0.5rem")),
            "rounded-xl" => Some(("border-radius", "0.75rem")),
            "border" => Some(("border", "1px solid #e5e7eb")),
            "bg-white" => Some(("background-color", "#fff")),
            "bg-black" => Some(("background-color", "#000")),
            "text-white" => Some(("color", "#fff")),
            "text-black" => Some(("color", "#000")),
            "mx-auto" => Some(("margin-inline", "auto")),
            _ => None,
        };
        if let Some((p, v)) = kw {
            decl(p, v);
            continue;
        }
        // Spacing and sizing on Tailwind's scale: `p-4`, `gap-2`, `w-full` …
        let scaled = class.split_once('-').and_then(|(name, v)| {
            let v = scale(v)?;
            let props: &[&str] = match name {
                "p" => &["padding"],
                "px" => &["padding-left", "padding-right"],
                "py" => &["padding-top", "padding-bottom"],
                "pt" => &["padding-top"],
                "pr" => &["padding-right"],
                "pb" => &["padding-bottom"],
                "pl" => &["padding-left"],
                "m" => &["margin"],
                "mx" => &["margin-left", "margin-right"],
                "my" => &["margin-top", "margin-bottom"],
                "mt" => &["margin-top"],
                "mr" => &["margin-right"],
                "mb" => &["margin-bottom"],
                "ml" => &["margin-left"],
                "gap" => &["gap"],
                "w" => &["width"],
                "h" => &["height"],
                "size" => &["width", "height"],
                _ => return None,
            };
            Some((props, v))
        });
        if let Some((props, v)) = scaled {
            for p in props {
                decl(p, &v);
            }
            continue;
        }
        if let Some(px) = text_size(class) {
            decl("font-size", px);
            continue;
        }
        *skipped.entry("Tailwind class without an arbitrary value".into()).or_default() += 1;
    }
    out
}

fn text_size(class: &str) -> Option<&'static str> {
    Some(match class {
        "text-xs" => "0.75rem",
        "text-sm" => "0.875rem",
        "text-base" => "1rem",
        "text-lg" => "1.125rem",
        "text-xl" => "1.25rem",
        "text-2xl" => "1.5rem",
        "text-3xl" => "1.875rem",
        "text-4xl" => "2.25rem",
        "text-5xl" => "3rem",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tailwind_classes_back_to_css() {
        let mut skipped = BTreeMap::new();
        let css = tailwind_css("relative flex flex-col w-[320px] gap-[8px] p-[12px_4px] [background:linear-gradient(#FFF,_#000)] [font-family:'Open\\_Sans',_sans-serif] grid-cols-[1fr_120px] hover:bg-red-500 p-4 text-[#FF0000] text-[14px] mystery", &mut skipped);
        for want in [
            "position: relative;",
            "display: flex;",
            "flex-direction: column;",
            "width: 320px;",
            "gap: 8px;",
            "padding: 12px 4px;",
            "background: linear-gradient(#FFF, #000);",
            "font-family: 'Open_Sans', sans-serif;",
            "grid-template-columns: 1fr 120px;",
            "padding: 1rem;",
            "color: #FF0000;",
            "font-size: 14px;",
        ] {
            assert!(css.contains(want), "{want} in {css}");
        }
        assert_eq!(skipped.values().sum::<usize>(), 1, "{skipped:?}");
    }

    #[test]
    fn finds_the_markup_and_imports_of_a_component() {
        let src = "// Exported by rf. Not exported as designed:\n// - Home <screen>: a note\n\nimport \"./styles.css\";\n\nexport default function Home() {\n  return (\n    <div className=\"flex\">\n      <p>Hi</p>\n    </div>\n  );\n}\n";
        assert_eq!(jsx_markup(src), "<div className=\"flex\">\n      <p>Hi</p>\n    </div>");
        assert_eq!(css_imports(src), ["./styles.css"]);
        assert_eq!(jsx_markup("<div/>"), "<div/>");
    }
}
