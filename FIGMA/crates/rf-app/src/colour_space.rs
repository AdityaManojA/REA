//! Colour models of the colour picker: HSL, HSB and OKLCH to and from sRGB, all channels
//! 0..1 except hue (degrees) and OKLCH chroma (0 to about 0.4).

/// The hue (degrees), and the largest and smallest channel.
fn hue_max_min([r, g, b]: [f32; 3]) -> (f32, f32, f32) {
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    let h = if d <= f32::EPSILON {
        0.0
    } else if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h * 60.0, max, min)
}

/// The colour of hue `h` with chroma `c`, lifted so its smallest channel is `m`.
fn from_chroma(h: f32, c: f32, m: f32) -> [f32; 3] {
    let k = h.rem_euclid(360.0) / 60.0;
    let x = c * (1.0 - (k % 2.0 - 1.0).abs());
    let [r, g, b] = match k as u8 {
        0 => [c, x, 0.0],
        1 => [x, c, 0.0],
        2 => [0.0, c, x],
        3 => [0.0, x, c],
        4 => [x, 0.0, c],
        _ => [c, 0.0, x],
    };
    [r + m, g + m, b + m].map(|v| v.clamp(0.0, 1.0))
}

pub fn rgb_to_hsb(rgb: [f32; 3]) -> [f32; 3] {
    let (h, max, min) = hue_max_min(rgb);
    let s = if max <= 0.0 { 0.0 } else { (max - min) / max };
    [h, s, max]
}

pub fn hsb_to_rgb([h, s, v]: [f32; 3]) -> [f32; 3] {
    let c = v * s;
    from_chroma(h, c, v - c)
}

pub fn rgb_to_hsl(rgb: [f32; 3]) -> [f32; 3] {
    let (h, max, min) = hue_max_min(rgb);
    let l = (max + min) / 2.0;
    let d = 1.0 - (2.0 * l - 1.0).abs();
    let s = if d <= f32::EPSILON { 0.0 } else { ((max - min) / d).min(1.0) };
    [h, s, l]
}

pub fn hsl_to_rgb([h, s, l]: [f32; 3]) -> [f32; 3] {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    from_chroma(h, c, l - c / 2.0)
}

/// sRGB encoded to linear light.
pub fn to_linear(v: f32) -> f32 {
    if v <= 0.040_45 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn to_srgb(v: f32) -> f32 {
    if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

/// [OKLab](https://bottosson.github.io/posts/oklab/) as lightness, chroma, hue.
pub fn rgb_to_oklch(rgb: [f32; 3]) -> [f32; 3] {
    let [r, g, b] = rgb.map(to_linear);
    let l = (0.412_221_47 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_84 * g + 0.629_978_7 * b).cbrt();
    let lightness = 0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s;
    let a = 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s;
    let b = 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s;
    let chroma = a.hypot(b);
    let hue = if chroma < 1e-4 { 0.0 } else { b.atan2(a).to_degrees().rem_euclid(360.0) };
    [lightness, chroma, hue]
}

/// A colour outside sRGB is clipped channel by channel.
pub fn oklch_to_rgb([lightness, chroma, hue]: [f32; 3]) -> [f32; 3] {
    let (sin, cos) = hue.to_radians().sin_cos();
    let (a, b) = (chroma * cos, chroma * sin);
    let l = (lightness + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
    let m = (lightness - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
    let s = (lightness - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
    [
        4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
        -1.268_438 * l + 2.609_757_4 * m - 0.341_319_4 * s,
        -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
    ]
    .map(|v| to_srgb(v.clamp(0.0, 1.0)).clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f32; 3], b: [f32; 3], tol: f32) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() <= tol)
    }

    #[test]
    fn known_values() {
        let red = [1.0, 0.0, 0.0];
        assert!(close(rgb_to_hsb(red), [0.0, 1.0, 1.0], 1e-4));
        assert!(close(rgb_to_hsl(red), [0.0, 1.0, 0.5], 1e-4));
        // CSS Color 4: oklch(62.8% 0.2577 29.23) is sRGB red.
        assert!(close(rgb_to_oklch(red), [0.628, 0.2577, 29.23], 0.01), "{:?}", rgb_to_oklch(red));
        assert!(close(rgb_to_oklch([1.0, 1.0, 1.0]), [1.0, 0.0, 0.0], 1e-3));
        assert!(close(hsl_to_rgb([120.0, 1.0, 0.25]), [0.0, 0.5, 0.0], 1e-4));
        assert!(close(hsb_to_rgb([240.0, 0.5, 1.0]), [0.5, 0.5, 1.0], 1e-4));
    }

    #[test]
    fn every_model_round_trips_the_8_bit_colours() {
        for r in (0..=255).step_by(51) {
            for g in (0..=255).step_by(17) {
                for b in (0..=255).step_by(85) {
                    let rgb = [r, g, b].map(|v| v as f32 / 255.0);
                    let tol = 0.5 / 255.0;
                    assert!(close(hsb_to_rgb(rgb_to_hsb(rgb)), rgb, tol), "hsb {rgb:?}");
                    assert!(close(hsl_to_rgb(rgb_to_hsl(rgb)), rgb, tol), "hsl {rgb:?}");
                    assert!(close(oklch_to_rgb(rgb_to_oklch(rgb)), rgb, tol), "oklch {rgb:?}");
                }
            }
        }
    }
}
