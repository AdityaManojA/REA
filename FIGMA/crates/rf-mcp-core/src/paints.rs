//! Paint input (hex strings and paint objects) and output, layer opacity and blend modes.

use kurbo::Point;
use rf_model::{
    BlendMode, Gradient, GradientStop, Paint, PaintKind, Stroke, MAX_GRADIENT_STOPS, MAX_PAINTS, MIN_GRADIENT_STOPS,
};

use crate::{check_range, err, format_color, parse_color, round3, ToolResult};
use crate::{BlendModeIn, PaintIn, PaintSpec, PaintType, StopIn, StrokeIn, StrokeOut, MAX_STROKE_WIDTH};

/// Gradient points may lie this far outside the unit box (in box sizes).
const MAX_UNIT: f64 = 100.0;

fn unit_point(name: &str, p: [f64; 2]) -> ToolResult<Point> {
    Ok(Point::new(
        check_range(&format!("{name}[0]"), p[0], -MAX_UNIT, MAX_UNIT)?,
        check_range(&format!("{name}[1]"), p[1], -MAX_UNIT, MAX_UNIT)?,
    ))
}

fn stops_from(what: &str, stops: &Option<Vec<StopIn>>) -> ToolResult<Vec<GradientStop>> {
    let Some(stops) = stops else {
        return err(
            format!("{what}: a gradient needs stops"),
            "e.g. \"stops\": [{\"offset\": 0, \"color\": \"#FF0000\"}, {\"offset\": 1, \"color\": \"#0000FF\"}]",
        );
    };
    if !(MIN_GRADIENT_STOPS..=MAX_GRADIENT_STOPS).contains(&stops.len()) {
        return err(
            format!("{what}: {} stops", stops.len()),
            format!("a gradient needs {MIN_GRADIENT_STOPS}..={MAX_GRADIENT_STOPS} stops"),
        );
    }
    let mut out = Vec::with_capacity(stops.len());
    for (i, s) in stops.iter().enumerate() {
        let offset = check_range(&format!("{what}.stops[{i}].offset"), s.offset, 0.0, 1.0)? as f32;
        if out.last().is_some_and(|p: &GradientStop| p.offset > offset) {
            return err(format!("{what}: stop offsets are not in ascending order"), "sort the stops by offset");
        }
        out.push(GradientStop::new(offset, parse_color(&s.color)?));
    }
    Ok(out)
}

/// Fields of `spec` that do not apply to its type.
fn reject_fields(what: &str, spec: &PaintSpec, allowed: &[&str]) -> ToolResult<()> {
    let present = [
        ("color", spec.color.is_some()),
        ("stops", spec.stops.is_some()),
        ("angle", spec.angle.is_some()),
        ("start", spec.start.is_some()),
        ("end", spec.end.is_some()),
        ("center", spec.center.is_some()),
        ("radius", spec.radius.is_some()),
    ];
    if let Some((f, _)) = present.iter().find(|(f, on)| *on && !allowed.contains(f)) {
        let kind = format!("{:?}", spec.kind).to_lowercase();
        return err(format!("{what}: {f} does not apply to type {kind}"), format!("{kind} takes {}", allowed.join(", ")));
    }
    Ok(())
}

/// A model paint from tool input; `what` names the field in errors.
pub(crate) fn paint_from(what: &str, p: &PaintIn) -> ToolResult<Paint> {
    let spec = match p {
        PaintIn::Hex(s) => return Ok(Paint::Solid(parse_color(s)?)),
        PaintIn::Paint(spec) => spec,
    };
    let base = match spec.kind {
        PaintType::Solid => {
            reject_fields(what, spec, &["color"])?;
            let Some(c) = &spec.color else {
                return err(format!("{what}: a solid paint needs color"), "e.g. {\"type\": \"solid\", \"color\": \"#1E88E5\"}");
            };
            Paint::Solid(parse_color(c)?)
        }
        PaintType::Linear => {
            reject_fields(what, spec, &["stops", "angle", "start", "end"])?;
            let stops = stops_from(what, &spec.stops)?;
            match (spec.angle, spec.start, spec.end) {
                (a, None, None) => {
                    let a = check_range(&format!("{what}.angle"), a.unwrap_or(0.0), -3600.0, 3600.0)?;
                    Paint::LinearGradient(Gradient::linear_at(a, stops))
                }
                (None, Some(s), Some(e)) => {
                    let (start, end) = (unit_point(&format!("{what}.start"), s)?, unit_point(&format!("{what}.end"), e)?);
                    Paint::LinearGradient(Gradient { stops, start, end })
                }
                _ => return err(format!("{what}: give angle, or both start and end"), "e.g. \"angle\": 90 for top to bottom"),
            }
        }
        PaintType::Radial => {
            reject_fields(what, spec, &["stops", "center", "radius"])?;
            let mut g = Gradient::new(PaintKind::Radial, stops_from(what, &spec.stops)?);
            if let Some(c) = spec.center {
                g.start = unit_point(&format!("{what}.center"), c)?;
            }
            let r = check_range(&format!("{what}.radius"), spec.radius.unwrap_or(0.5), 0.001, MAX_UNIT)?;
            g.end = g.start + kurbo::Vec2::new(r, 0.0);
            Paint::RadialGradient(g)
        }
        PaintType::Angular => {
            reject_fields(what, spec, &["stops", "center", "angle"])?;
            let mut g = Gradient::new(PaintKind::Angular, stops_from(what, &spec.stops)?);
            if let Some(c) = spec.center {
                g.start = unit_point(&format!("{what}.center"), c)?;
            }
            g.end = g.start + kurbo::Vec2::new(0.5, 0.0);
            g.set_angle_about(check_range(&format!("{what}.angle"), spec.angle.unwrap_or(0.0), -3600.0, 3600.0)?, true);
            Paint::AngularGradient(g)
        }
    };
    let opacity = check_range(&format!("{what}.opacity"), spec.opacity.unwrap_or(1.0), 0.0, 1.0)? as f32;
    let paint = base.with_style(opacity, spec.visible.unwrap_or(true));
    debug_assert!(paint.is_valid());
    Ok(paint)
}

pub(crate) fn stroke_from(what: &str, s: &StrokeIn) -> ToolResult<Stroke> {
    let paint = paint_from(&format!("{what}.color"), &s.color)?;
    let width = check_range(&format!("{what}.width"), s.width, 0.0, MAX_STROKE_WIDTH)?;
    Ok(Stroke { paint, width })
}

fn list<I, T>(one: &Option<Option<I>>, many: &Option<Vec<I>>, names: (&str, &str), f: impl Fn(&str, &I) -> ToolResult<T>) -> ToolResult<Option<Vec<T>>> {
    let (one_name, many_name) = names;
    match (one, many) {
        (Some(_), Some(_)) => err(format!("give {one_name} or {many_name}, not both"), format!("{many_name} replaces the whole list")),
        (Some(None), None) => Ok(Some(Vec::new())),
        (Some(Some(p)), None) => Ok(Some(vec![f(one_name, p)?])),
        (None, Some(v)) => {
            if v.len() > MAX_PAINTS {
                return err(format!("{many_name} has {} entries", v.len()), format!("at most {MAX_PAINTS}"));
            }
            v.iter().enumerate().map(|(i, p)| f(&format!("{many_name}[{i}]"), p)).collect::<ToolResult<Vec<T>>>().map(Some)
        }
        (None, None) => Ok(None),
    }
}

/// The new fill list from `fill` / `fills` (`None`: unchanged).
pub(crate) fn fills_param(fill: &Option<Option<PaintIn>>, fills: &Option<Vec<PaintIn>>) -> ToolResult<Option<Vec<Paint>>> {
    list(fill, fills, ("fill", "fills"), paint_from)
}

/// The new stroke list from `stroke` / `strokes` (`None`: unchanged).
pub(crate) fn strokes_param(stroke: &Option<Option<StrokeIn>>, strokes: &Option<Vec<StrokeIn>>) -> ToolResult<Option<Vec<Stroke>>> {
    list(stroke, strokes, ("stroke", "strokes"), stroke_from)
}

pub(crate) fn opacity_param(v: Option<f64>) -> ToolResult<Option<f32>> {
    v.map(|v| check_range("opacity", v, 0.0, 1.0).map(|v| v as f32)).transpose()
}

fn pt(p: Point) -> [f64; 2] {
    [round3(p.x), round3(p.y)]
}

/// How a paint is reported: a hex string for a plain solid colour (as before gradients
/// existed), else a paint object that `update` accepts back.
pub(crate) fn paint_out(p: &Paint) -> PaintIn {
    if let (Paint::Solid(c), 1.0, true) = (p, p.opacity(), p.visible()) {
        return PaintIn::Hex(format_color(*c));
    }
    let stops = |g: &Gradient| Some(g.stops.iter().map(|s| StopIn { offset: round3(f64::from(s.offset)), color: format_color(s.color) }).collect());
    let mut spec = PaintSpec {
        kind: PaintType::Solid,
        color: None,
        stops: None,
        angle: None,
        start: None,
        end: None,
        center: None,
        radius: None,
        opacity: (p.opacity() != 1.0).then(|| round3(f64::from(p.opacity()))),
        visible: (!p.visible()).then_some(false),
    };
    match p.base() {
        Paint::Solid(c) => spec.color = Some(format_color(*c)),
        Paint::LinearGradient(g) => {
            spec.kind = PaintType::Linear;
            spec.stops = stops(g);
            let through_centre = Gradient::linear_at(g.angle(), Vec::new());
            if (through_centre.start - g.start).hypot() < 1e-6 && (through_centre.end - g.end).hypot() < 1e-6 {
                spec.angle = Some(round3(g.angle()));
            } else {
                (spec.start, spec.end) = (Some(pt(g.start)), Some(pt(g.end)));
            }
        }
        Paint::RadialGradient(g) => {
            spec.kind = PaintType::Radial;
            spec.stops = stops(g);
            spec.center = Some(pt(g.start));
            spec.radius = Some(round3((g.end - g.start).hypot()));
        }
        Paint::AngularGradient(g) => {
            spec.kind = PaintType::Angular;
            spec.stops = stops(g);
            spec.center = Some(pt(g.start));
            spec.angle = Some(round3(g.angle()));
        }
        Paint::Styled { .. } => {}
    }
    PaintIn::Paint(spec)
}

pub(crate) fn stroke_out(s: &Stroke) -> StrokeOut {
    StrokeOut { color: paint_out(&s.paint), width: s.width }
}

pub(crate) fn blend_to_model(b: BlendModeIn) -> BlendMode {
    match b {
        BlendModeIn::Normal => BlendMode::Normal,
        BlendModeIn::Multiply => BlendMode::Multiply,
        BlendModeIn::Screen => BlendMode::Screen,
        BlendModeIn::Overlay => BlendMode::Overlay,
        BlendModeIn::Darken => BlendMode::Darken,
        BlendModeIn::Lighten => BlendMode::Lighten,
        BlendModeIn::ColorDodge => BlendMode::ColorDodge,
        BlendModeIn::ColorBurn => BlendMode::ColorBurn,
        BlendModeIn::HardLight => BlendMode::HardLight,
        BlendModeIn::SoftLight => BlendMode::SoftLight,
        BlendModeIn::Difference => BlendMode::Difference,
        BlendModeIn::Exclusion => BlendMode::Exclusion,
        BlendModeIn::Hue => BlendMode::Hue,
        BlendModeIn::Saturation => BlendMode::Saturation,
        BlendModeIn::Color => BlendMode::Color,
        BlendModeIn::Luminosity => BlendMode::Luminosity,
    }
}

pub(crate) fn blend_from_model(b: BlendMode) -> BlendModeIn {
    match b {
        BlendMode::Normal => BlendModeIn::Normal,
        BlendMode::Multiply => BlendModeIn::Multiply,
        BlendMode::Screen => BlendModeIn::Screen,
        BlendMode::Overlay => BlendModeIn::Overlay,
        BlendMode::Darken => BlendModeIn::Darken,
        BlendMode::Lighten => BlendModeIn::Lighten,
        BlendMode::ColorDodge => BlendModeIn::ColorDodge,
        BlendMode::ColorBurn => BlendModeIn::ColorBurn,
        BlendMode::HardLight => BlendModeIn::HardLight,
        BlendMode::SoftLight => BlendModeIn::SoftLight,
        BlendMode::Difference => BlendModeIn::Difference,
        BlendMode::Exclusion => BlendModeIn::Exclusion,
        BlendMode::Hue => BlendModeIn::Hue,
        BlendMode::Saturation => BlendModeIn::Saturation,
        BlendMode::Color => BlendModeIn::Color,
        BlendMode::Luminosity => BlendModeIn::Luminosity,
    }
}
