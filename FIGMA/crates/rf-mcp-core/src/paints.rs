//! Paint input (hex strings and paint objects) and output, layer opacity and blend modes.

use kurbo::Point;
use rf_model::{
    BlendMode, Gradient, GradientStop, Paint, PaintKind, Stroke, MAX_GRADIENT_STOPS, MAX_PAINTS, MIN_GRADIENT_STOPS,
};

use crate::{check_range, err, format_color, parse_color, round3, ToolResult};
use crate::{BlendModeIn, ImageModeIn, PaintIn, PaintSpec, PaintType, StopIn, StrokeIn, StrokeOut, MAX_STROKE_WIDTH};
use rf_model::{ImagePaint, ImageScaleMode};
use crate::{ArrowIn, StrokeAlignIn, StrokeCapIn, StrokeJoinIn, StrokeOptionsOut};
use rf_model::{ArrowHead, StrokeAlign, StrokeCap, StrokeJoin, MAX_DASHES, MIN_DASHES};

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
        ("image_path", spec.image_path.is_some()),
        ("image", spec.image.is_some()),
        ("mode", spec.mode.is_some()),
        ("adjust", spec.adjust.is_some()),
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
        PaintType::Image => {
            reject_fields(what, spec, &["image", "image_path", "mode", "adjust"])?;
            // `Session` has replaced image_path by the stored image's id.
            let Some(id) = spec.image.as_deref().filter(|_| spec.image_path.is_none()) else {
                return err(format!("{what}: an image paint needs image_path"), "e.g. {\"type\": \"image\", \"image_path\": \"photo.png\", \"mode\": \"fill\"}");
            };
            let id = rf_model::ImageId(id.to_string());
            if !id.is_valid() {
                return err(format!("{what}: {:?} is not an image id", crate::truncate(&id.0, 40)), "use image_path, or an image id reported by get_nodes");
            }
            let mode = match spec.mode.unwrap_or(ImageModeIn::Fill) {
                ImageModeIn::Fill => ImageScaleMode::Fill,
                ImageModeIn::Fit => ImageScaleMode::Fit,
                ImageModeIn::Crop => ImageScaleMode::Crop,
                ImageModeIn::Tile => ImageScaleMode::Tile,
            };
            let mut ip = ImagePaint::new(id, mode);
            if let Some(a) = spec.adjust {
                let vals = [a.exposure, a.contrast, a.saturation, a.temperature, a.tint];
                for (i, v) in vals.into_iter().enumerate() {
                    let name = rf_model::ImageAdjust::NAMES[i].to_lowercase();
                    *ip.adjust.value_mut(i) = check_range(&format!("{what}.adjust.{name}"), v.unwrap_or(0.0), -1.0, 1.0)?;
                }
            }
            Paint::Image(ip)
        }
    };
    let opacity = check_range(&format!("{what}.opacity"), spec.opacity.unwrap_or(1.0), 0.0, 1.0)? as f32;
    let paint = base.with_style(opacity, spec.visible.unwrap_or(true));
    debug_assert!(paint.is_valid());
    Ok(paint)
}

pub(crate) fn stroke_from(what: &str, s: &StrokeIn) -> ToolResult<Stroke> {
    let paint = paint_from(&format!("{what}.color"), &s.color)?;
    if paint.image().is_some() {
        return err(format!("{what}: image paints are for fills only"), "use a colour or gradient for strokes");
    }
    let width = check_range(&format!("{what}.width"), s.width, 0.0, MAX_STROKE_WIDTH)?;
    let mut out = Stroke::new(paint, width);
    if let Some(a) = s.align {
        out.align = match a {
            StrokeAlignIn::Center => StrokeAlign::Center,
            StrokeAlignIn::Inside => StrokeAlign::Inside,
            StrokeAlignIn::Outside => StrokeAlign::Outside,
        };
    }
    if let Some(c) = s.cap {
        out.cap = match c {
            StrokeCapIn::Butt => StrokeCap::Butt,
            StrokeCapIn::Round => StrokeCap::Round,
            StrokeCapIn::Square => StrokeCap::Square,
        };
    }
    if let Some(j) = s.join {
        out.join = match j {
            StrokeJoinIn::Miter => StrokeJoin::Miter,
            StrokeJoinIn::Round => StrokeJoin::Round,
            StrokeJoinIn::Bevel => StrokeJoin::Bevel,
        };
    }
    if let Some(d) = &s.dashes {
        if !rf_model::valid_dashes(d) {
            return err(
                format!("{what}.dashes is not a valid pattern"),
                format!("[] for solid, or {MIN_DASHES}..={MAX_DASHES} positive lengths such as [8, 4]"),
            );
        }
        out.dashes = d.clone();
    }
    out.start_arrow = s.start_arrow.map_or(ArrowHead::None, arrow_to_model);
    out.end_arrow = s.end_arrow.map_or(ArrowHead::None, arrow_to_model);
    debug_assert!(out.options_valid());
    Ok(out)
}

fn arrow_to_model(a: ArrowIn) -> ArrowHead {
    match a {
        ArrowIn::None => ArrowHead::None,
        ArrowIn::Line => ArrowHead::Line,
        ArrowIn::Triangle => ArrowHead::Triangle,
        ArrowIn::Circle => ArrowHead::Circle,
        ArrowIn::Square => ArrowHead::Square,
    }
}

fn arrow_out(a: ArrowHead) -> Option<ArrowIn> {
    match a {
        ArrowHead::None => None,
        ArrowHead::Line => Some(ArrowIn::Line),
        ArrowHead::Triangle => Some(ArrowIn::Triangle),
        ArrowHead::Circle => Some(ArrowIn::Circle),
        ArrowHead::Square => Some(ArrowIn::Square),
    }
}

/// The stroke options that differ from the defaults.
fn stroke_options_out(s: &Stroke) -> StrokeOptionsOut {
    let d = Stroke::new(s.paint.clone(), s.width);
    StrokeOptionsOut {
        align: (s.align != d.align).then_some(match s.align {
            StrokeAlign::Center => StrokeAlignIn::Center,
            StrokeAlign::Inside => StrokeAlignIn::Inside,
            StrokeAlign::Outside => StrokeAlignIn::Outside,
        }),
        cap: (s.cap != d.cap).then_some(match s.cap {
            StrokeCap::Butt => StrokeCapIn::Butt,
            StrokeCap::Round => StrokeCapIn::Round,
            StrokeCap::Square => StrokeCapIn::Square,
        }),
        join: (s.join != d.join).then_some(match s.join {
            StrokeJoin::Miter => StrokeJoinIn::Miter,
            StrokeJoin::Round => StrokeJoinIn::Round,
            StrokeJoin::Bevel => StrokeJoinIn::Bevel,
        }),
        dashes: (!s.dashes.is_empty()).then(|| s.dashes.clone()),
        start_arrow: arrow_out(s.start_arrow),
        end_arrow: arrow_out(s.end_arrow),
        sides: s.sides.map(|v| [v.top, v.right, v.bottom, v.left]),
    }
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
        image_path: None,
        image: None,
        mode: None,
        image_size: None,
        adjust: None,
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
        Paint::Image(i) => {
            spec.kind = PaintType::Image;
            spec.image = Some(i.image.0.clone());
            spec.mode = Some(match i.mode {
                ImageScaleMode::Fill => ImageModeIn::Fill,
                ImageScaleMode::Fit => ImageModeIn::Fit,
                ImageScaleMode::Crop => ImageModeIn::Crop,
                ImageScaleMode::Tile => ImageModeIn::Tile,
            });
            if !i.adjust.is_identity() {
                let v = |x: f64| (x != 0.0).then(|| round3(x));
                let a = &i.adjust;
                spec.adjust = Some(crate::ImageAdjustIn {
                    exposure: v(a.exposure),
                    contrast: v(a.contrast),
                    saturation: v(a.saturation),
                    temperature: v(a.temperature),
                    tint: v(a.tint),
                });
            }
        }
        Paint::Styled { .. } => {}
    }
    PaintIn::Paint(spec)
}

/// `paint_out` with an image paint's pixel size from `doc` (never its bytes).
pub(crate) fn paint_out_in(doc: &rf_model::Document, p: &Paint) -> PaintIn {
    let mut out = paint_out(p);
    if let (PaintIn::Paint(spec), Some(i)) = (&mut out, p.image()) {
        spec.image_size = doc.image(&i.image).map(|b| [b.width, b.height]);
    }
    out
}

pub(crate) fn stroke_out(s: &Stroke) -> StrokeOut {
    StrokeOut { color: paint_out(&s.paint), width: s.width, options: stroke_options_out(s) }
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
