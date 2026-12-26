//! React + Tailwind export (wave 8): the HTML export's tree with each element's CSS
//! declarations (`css.rs`, the single source of truth) written as Tailwind classes. Where a
//! utility maps exactly it is used (`flex`, `flex-col`, `w-[120px]`, `grid-cols-[1fr_2fr]`);
//! every other declaration becomes an arbitrary property (`[background:linear-gradient(...)]`),
//! so nothing is rounded or dropped.

use crate::css::{css_ident, Decl};

/// `className` text for `decls`: one Tailwind class per declaration (comments are skipped).
pub(crate) fn tailwind(decls: &[Decl]) -> String {
    let classes: Vec<String> = decls
        .iter()
        .filter(|d| !d.prop.is_empty())
        .map(|d| class_of(&d.prop, &d.value))
        .collect();
    classes.join(" ")
}

fn class_of(prop: &str, value: &str) -> String {
    let arbitrary = |name: &str| format!("{name}-[{}]", arg(value));
    match (prop, value) {
        ("position", "absolute" | "relative") => value.to_string(),
        ("display", "flex" | "grid") => value.to_string(),
        ("flex-direction", "row") => "flex-row".into(),
        ("flex-direction", "column") => "flex-col".into(),
        ("flex-wrap", "wrap") => "flex-wrap".into(),
        ("flex-shrink", "0") => "shrink-0".into(),
        ("grid-template-columns", _) => arbitrary("grid-cols"),
        ("grid-template-rows", _) => arbitrary("grid-rows"),
        ("width", _) => arbitrary("w"),
        ("height", _) => arbitrary("h"),
        ("left" | "top" | "right" | "bottom" | "gap" | "opacity", _) => arbitrary(prop),
        ("padding", _) => arbitrary("p"),
        ("border-radius", _) => arbitrary("rounded"),
        _ => format!("[{prop}:{}]", arg(value)),
    }
}

/// A value as a Tailwind arbitrary-value argument: spaces become `_` (a real `_` is escaped)
/// and double quotes become single quotes so the class list fits a JSX string.
fn arg(value: &str) -> String {
    value
        .replace('_', "\\_")
        .replace(char::is_whitespace, "_")
        .replace('"', "'")
}

/// A component name (PascalCase identifier) from a layer name.
pub(crate) fn component_name(name: &str) -> String {
    let pascal: String = css_ident(name)
        .split('-')
        .filter(|s| !s.is_empty())
        .map(|s| {
            let mut c = s.chars();
            c.next()
                .map(|f| f.to_ascii_uppercase().to_string() + c.as_str())
                .unwrap_or_default()
        })
        .collect();
    if pascal.is_empty() {
        "Component".into()
    } else {
        pascal
    }
}
