//! Effects in SVG export: drop and inner shadows and layer blur as one `<filter>` per node,
//! where SVG filters can say the same thing. A shadow with a spread, an inner shadow under
//! strokes, and background blur have no clean equivalent and are left out.

use std::fmt::Write as _;

use kurbo::{Affine, Rect};
use rf_model::{Color, Document, Effect, Node, NodeKind};

/// A `<filter id="{id}">` for `n`'s visible effects, in the node's local space (the space of
/// the `<g>` it is set on); `None` when none of them can be written.
pub(crate) fn filter(doc: &Document, n: &Node, id: &str) -> Option<String> {
    let exportable: Vec<&Effect> = n.effects.iter().filter(|e| e.visible() && exportable(n, e)).collect();
    if exportable.is_empty() {
        return None;
    }
    let region = region(doc, n)?;
    let mut f = String::new();
    // Below the node: drop shadows; then the node (blurred by its layer blurs); then inner shadows.
    let mut below = Vec::new();
    for (i, e) in exportable.iter().enumerate() {
        if let Effect::DropShadow { color, offset, blur, show_behind, .. } = **e {
            let r = format!("d{i}");
            let _ = write!(
                f,
                r#"<feGaussianBlur in="SourceAlpha" stdDeviation="{}"/><feOffset dx="{}" dy="{}" result="{r}o"/>{}<feComposite in="{r}c" in2="{r}o" operator="in" result="{r}"/>"#,
                num(blur / 2.0),
                num(offset.x),
                num(offset.y),
                flood(color, &format!("{r}c"))
            );
            if !show_behind {
                let _ = write!(f, r#"<feComposite in="{r}" in2="SourceAlpha" operator="out" result="{r}k"/>"#);
                below.push(format!("{r}k"));
            } else {
                below.push(r);
            }
        }
    }
    let blur = exportable.iter().filter(|e| matches!(e, Effect::LayerBlur { .. })).map(|e| e.blur().powi(2)).sum::<f64>().sqrt();
    let source = if blur > 0.0 {
        let _ = write!(f, r#"<feGaussianBlur in="SourceGraphic" stdDeviation="{}" result="lb"/>"#, num(blur / 2.0));
        "lb"
    } else {
        "SourceGraphic"
    };
    let mut above = Vec::new();
    for (i, e) in exportable.iter().enumerate() {
        if let Effect::InnerShadow { color, offset, blur, .. } = **e {
            let r = format!("i{i}");
            let _ = write!(
                f,
                r#"<feGaussianBlur in="SourceAlpha" stdDeviation="{}"/><feOffset dx="{}" dy="{}" result="{r}o"/>{}<feComposite in="{r}c" in2="{r}o" operator="out"/><feComposite in2="SourceAlpha" operator="in" result="{r}"/>"#,
                num(blur / 2.0),
                num(offset.x),
                num(offset.y),
                flood(color, &format!("{r}c"))
            );
            above.push(r);
        }
    }
    let nodes: String = below.iter().map(String::as_str).chain([source]).chain(above.iter().map(String::as_str)).map(|r| format!(r#"<feMergeNode in="{r}"/>"#)).collect();
    Some(format!(
        r#"    <filter id="{id}" filterUnits="userSpaceOnUse" x="{}" y="{}" width="{}" height="{}" color-interpolation-filters="sRGB">{f}<feMerge>{nodes}</feMerge></filter>"#,
        num(region.x0),
        num(region.y0),
        num(region.width()),
        num(region.height())
    ))
}

/// Effects SVG filters express the same way the renderer draws them.
fn exportable(n: &Node, e: &Effect) -> bool {
    match e {
        Effect::DropShadow { spread, .. } => *spread == 0.0,
        // The renderer draws inner shadows under strokes and (except for groups) under children.
        Effect::InnerShadow { spread, .. } => {
            *spread == 0.0
                && !n.strokes.iter().any(|s| s.paint.visible() && s.width > 0.0)
                && (n.kind == NodeKind::Group || n.children.is_empty())
        }
        Effect::LayerBlur { .. } => true,
        Effect::BackgroundBlur { .. } => false,
    }
}

/// What the node and its children draw, with their effects, in its local space.
fn region(doc: &Document, n: &Node) -> Option<Rect> {
    let world = rf_scene::world_transform(doc, n.id)?;
    let d = world.determinant();
    if !(d.is_finite() && d.abs() > 1e-12) {
        return None;
    }
    let b = rf_scene::subtree_visual_bounds(doc, n.id)?;
    Some(Affine::inverse(world).transform_rect_bbox(b).inflate(1.0, 1.0))
}

fn flood(c: Color, result: &str) -> String {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!(
        r##"<feFlood flood-color="#{:02x}{:02x}{:02x}" flood-opacity="{}" result="{result}"/>"##,
        b(c.r),
        b(c.g),
        b(c.b),
        num(f64::from(c.a))
    )
}

fn num(v: f64) -> String {
    super::svg_out::num(v)
}
