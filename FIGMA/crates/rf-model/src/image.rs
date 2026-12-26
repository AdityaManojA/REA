//! Images stored in a document as content-addressed blobs of their original encoded bytes,
//! image paints, and per-node export settings.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use kurbo::Affine;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Largest encoded image accepted, in bytes.
pub const MAX_IMAGE_BYTES: usize = 32 * 1024 * 1024;
/// Largest image side accepted, in pixels.
pub const MAX_IMAGE_SIDE: u32 = 16_384;
/// Largest total decoded size (4 bytes per pixel) of all images in a document.
pub const MAX_DECODED_BYTES: u64 = 256 * 1024 * 1024;

/// FNV-1a 128 of the encoded bytes as 32 lowercase hex digits.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ImageId(pub String);

impl ImageId {
    /// The id of `bytes`.
    pub fn of(bytes: &[u8]) -> ImageId {
        const OFFSET: u128 = 0x6c62272e07bb014262b821756295c58d;
        const PRIME: u128 = 0x0000000001000000000000000000013b;
        let mut h = OFFSET;
        for b in bytes {
            h ^= u128::from(*b);
            h = h.wrapping_mul(PRIME);
        }
        ImageId(format!("{h:032x}"))
    }

    /// 32 lowercase hex digits.
    pub fn is_valid(&self) -> bool {
        self.0.len() == 32 && self.0.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    }
}

impl fmt::Display for ImageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ImageFormat {
    Png,
    Jpeg,
    Webp,
    Gif,
}

impl ImageFormat {
    /// MIME type ("image/png").
    pub fn mime(self) -> &'static str {
        match self {
            ImageFormat::Png => "image/png",
            ImageFormat::Jpeg => "image/jpeg",
            ImageFormat::Webp => "image/webp",
            ImageFormat::Gif => "image/gif",
        }
    }

    /// From the file's magic bytes.
    pub fn sniff(bytes: &[u8]) -> Option<ImageFormat> {
        if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            Some(ImageFormat::Png)
        } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
            Some(ImageFormat::Jpeg)
        } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
            Some(ImageFormat::Webp)
        } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
            Some(ImageFormat::Gif)
        } else {
            None
        }
    }
}

/// An image's original encoded bytes (base64 in the file) and its pixel size. Decoded pixels
/// are never stored in the model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImageBlob {
    pub format: ImageFormat,
    pub width: u32,
    pub height: u32,
    #[serde(serialize_with = "ser_b64", deserialize_with = "de_b64")]
    pub bytes: Arc<[u8]>,
}

impl ImageBlob {
    /// Decoded size in bytes (RGBA8).
    pub fn decoded_bytes(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height) * 4
    }

    /// Sides in 1..=`MAX_IMAGE_SIDE`, at most `MAX_IMAGE_BYTES` encoded and of the format its
    /// bytes start with (the pixel size is checked by whoever decodes it).
    pub fn check(&self) -> Result<(), ImageError> {
        if self.bytes.len() > MAX_IMAGE_BYTES {
            return Err(ImageError::TooLarge(self.bytes.len()));
        }
        if !(1..=MAX_IMAGE_SIDE).contains(&self.width) || !(1..=MAX_IMAGE_SIDE).contains(&self.height) {
            return Err(ImageError::BadSize(self.width, self.height));
        }
        if ImageFormat::sniff(&self.bytes) != Some(self.format) {
            return Err(ImageError::Format);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageError {
    TooLarge(usize),
    BadSize(u32, u32),
    Format,
    /// Adding the image would take the document's decoded total over `MAX_DECODED_BYTES`.
    DocumentFull,
}

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ImageError::TooLarge(n) => write!(f, "image file is {} MB; the limit is {} MB", n / (1024 * 1024), MAX_IMAGE_BYTES / (1024 * 1024)),
            ImageError::BadSize(w, h) => write!(f, "image is {w} × {h} px; each side must be 1 to {MAX_IMAGE_SIDE} px"),
            ImageError::Format => f.write_str("not a PNG, JPEG, WebP or GIF image"),
            ImageError::DocumentFull => write!(f, "the document's images would exceed {} MB decoded", MAX_DECODED_BYTES / (1024 * 1024)),
        }
    }
}

impl std::error::Error for ImageError {}

/// Total decoded size of `images`.
pub fn decoded_total(images: &BTreeMap<ImageId, ImageBlob>) -> u64 {
    images.values().map(ImageBlob::decoded_bytes).sum()
}

/// How an image fills a node's box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum ImageScaleMode {
    /// Covers the box, keeping its aspect ratio, centred (cropping the overflow).
    #[default]
    Fill,
    /// Fits inside the box, keeping its aspect ratio, centred (the rest stays empty).
    Fit,
    /// `crop` places the image in the box.
    Crop,
    /// Repeats from the box's top-left corner at its pixel size times `scale`.
    Tile,
}

impl ImageScaleMode {
    pub const ALL: [ImageScaleMode; 4] = [ImageScaleMode::Fill, ImageScaleMode::Fit, ImageScaleMode::Crop, ImageScaleMode::Tile];

    pub fn name(self) -> &'static str {
        match self {
            ImageScaleMode::Fill => "Fill",
            ImageScaleMode::Fit => "Fit",
            ImageScaleMode::Crop => "Crop",
            ImageScaleMode::Tile => "Tile",
        }
    }
}

fn identity() -> Affine {
    Affine::IDENTITY
}

fn is_identity(a: &Affine) -> bool {
    *a == Affine::IDENTITY
}

fn one() -> f64 {
    1.0
}

fn is_one(v: &f64) -> bool {
    *v == 1.0
}

/// Tile scale range.
pub const MIN_TILE_SCALE: f64 = 0.01;
pub const MAX_TILE_SCALE: f64 = 100.0;

/// An image fill. Its opacity and visibility come from `Paint::Styled` like any paint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImagePaint {
    pub image: ImageId,
    #[serde(default)]
    pub mode: ImageScaleMode,
    /// Crop: maps the image's unit square to the node's unit box (identity stretches it over
    /// the box).
    #[serde(default = "identity", skip_serializing_if = "is_identity")]
    pub crop: Affine,
    /// Tile: world units per image pixel.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub scale: f64,
    /// Colour adjustments applied to the image's pixels (none by default).
    #[serde(default, skip_serializing_if = "ImageAdjust::is_identity")]
    pub adjust: ImageAdjust,
}

impl ImagePaint {
    pub fn new(image: ImageId, mode: ImageScaleMode) -> Self {
        ImagePaint { image, mode, crop: Affine::IDENTITY, scale: 1.0, adjust: ImageAdjust::default() }
    }

    /// A well-formed id, a finite invertible crop and a tile scale in range.
    pub fn is_valid(&self) -> bool {
        let c = self.crop.as_coeffs();
        self.image.is_valid()
            && c.iter().all(|v| v.is_finite() && v.abs() <= 1e6)
            && self.crop.determinant().abs() > 1e-12
            && self.scale.is_finite()
            && (MIN_TILE_SCALE..=MAX_TILE_SCALE).contains(&self.scale)
            && self.adjust.is_valid()
    }

    /// Image (pixel) space to the node's local space for a box of `size`, for an image of
    /// `iw` × `ih` pixels.
    pub fn image_to_local(&self, size: kurbo::Size, iw: f64, ih: f64) -> Affine {
        let (w, h) = (size.width, size.height);
        let (iw, ih) = (iw.max(1.0), ih.max(1.0));
        match self.mode {
            ImageScaleMode::Fill | ImageScaleMode::Fit => {
                let (sx, sy) = (w / iw, h / ih);
                let s = if self.mode == ImageScaleMode::Fill { sx.max(sy) } else { sx.min(sy) };
                Affine::translate(((w - iw * s) / 2.0, (h - ih * s) / 2.0)) * Affine::scale(s)
            }
            ImageScaleMode::Tile => Affine::scale(self.scale),
            ImageScaleMode::Crop => {
                let side = |v: f64| if v.abs() > 1e-9 { v } else { 1.0 };
                Affine::scale_non_uniform(side(w), side(h)) * self.crop * Affine::scale_non_uniform(1.0 / iw, 1.0 / ih)
            }
        }
    }
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

/// Colour adjustments of an image paint, each in -1..=1 with 0 meaning unchanged. They are
/// applied to the decoded straight-alpha RGBA pixels when drawing and exporting.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct ImageAdjust {
    /// Brightness in stops: -1 halves, +1 doubles the light.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub exposure: f64,
    /// -1 flattens to mid grey, +1 doubles the spread about mid grey.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub contrast: f64,
    /// -1 is greyscale, +1 doubles the colourfulness.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub saturation: f64,
    /// Negative is cooler (bluer), positive warmer (more orange).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub temperature: f64,
    /// Negative is greener, positive more magenta.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub tint: f64,
}

impl ImageAdjust {
    /// The adjustments' names, in the order of `values`.
    pub const NAMES: [&'static str; 5] = ["Exposure", "Contrast", "Saturation", "Temperature", "Tint"];

    /// No change at all.
    pub fn is_identity(&self) -> bool {
        self.values() == [0.0; 5]
    }

    /// Every value finite and in -1..=1.
    pub fn is_valid(&self) -> bool {
        self.values().iter().all(|v| v.is_finite() && (-1.0..=1.0).contains(v))
    }

    pub fn values(&self) -> [f64; 5] {
        [self.exposure, self.contrast, self.saturation, self.temperature, self.tint]
    }

    /// The value at `NAMES[i]`, mutably.
    pub fn value_mut(&mut self, i: usize) -> &mut f64 {
        match i {
            0 => &mut self.exposure,
            1 => &mut self.contrast,
            2 => &mut self.saturation,
            3 => &mut self.temperature,
            _ => &mut self.tint,
        }
    }

    /// A hashable key for caches of adjusted pixels.
    pub fn key(&self) -> [u64; 5] {
        self.values().map(f64::to_bits)
    }

    /// Applies the adjustments to straight-alpha RGBA8 pixels in place (alpha unchanged).
    /// Works on the sRGB-encoded values: exposure scales, then contrast about mid grey,
    /// saturation about the luma, then temperature and tint as channel gains.
    pub fn apply(&self, rgba: &mut [u8]) {
        if self.is_identity() || !self.is_valid() {
            return;
        }
        let gain = 2f64.powf(self.exposure);
        let contrast = 1.0 + self.contrast;
        let sat = 1.0 + self.saturation;
        let (t, tint) = (self.temperature * 0.2, self.tint * 0.2);
        let channel_gain = [1.0 + t, 1.0 - tint, 1.0 - t];
        for px in rgba.as_chunks_mut::<4>().0 {
            let mut c = [px[0], px[1], px[2]].map(|v| f64::from(v) / 255.0 * gain);
            c = c.map(|v| (v - 0.5) * contrast + 0.5);
            let luma = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
            for (i, v) in c.iter_mut().enumerate() {
                *v = (luma + (*v - luma) * sat) * channel_gain[i];
                px[i] = (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }
    }
}

/// File format of an export setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum ExportFormat {
    #[default]
    Png,
    Jpg,
    Svg,
    Pdf,
}

impl ExportFormat {
    pub const ALL: [ExportFormat; 4] = [ExportFormat::Png, ExportFormat::Jpg, ExportFormat::Svg, ExportFormat::Pdf];

    /// File extension ("png").
    pub fn ext(self) -> &'static str {
        match self {
            ExportFormat::Png => "png",
            ExportFormat::Jpg => "jpg",
            ExportFormat::Svg => "svg",
            ExportFormat::Pdf => "pdf",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            ExportFormat::Png => "PNG",
            ExportFormat::Jpg => "JPG",
            ExportFormat::Svg => "SVG",
            ExportFormat::Pdf => "PDF",
        }
    }
}

/// Inclusive export scale range.
pub const MIN_EXPORT_SCALE: f64 = 0.01;
pub const MAX_EXPORT_SCALE: f64 = 8.0;
/// At most this many export settings per node, and this many chars per suffix.
pub const MAX_EXPORT_SETTINGS: usize = 16;
pub const MAX_SUFFIX_CHARS: usize = 64;

/// One file to write when the node is exported.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportSetting {
    pub format: ExportFormat,
    pub scale: f64,
    /// Appended to the node's name in the file name ("@2x").
    #[serde(default)]
    pub suffix: String,
}

impl ExportSetting {
    pub fn new(format: ExportFormat, scale: f64) -> Self {
        ExportSetting { format, scale, suffix: String::new() }
    }

    /// Scale finite in `MIN_EXPORT_SCALE..=MAX_EXPORT_SCALE`; suffix of at most
    /// `MAX_SUFFIX_CHARS` chars with no path separators, control or reserved characters.
    pub fn is_valid(&self) -> bool {
        self.scale.is_finite()
            && (MIN_EXPORT_SCALE..=MAX_EXPORT_SCALE).contains(&self.scale)
            && self.suffix.chars().count() <= MAX_SUFFIX_CHARS
            && !self.suffix.chars().any(|c| c.is_control() || "/\\:*?\"<>|".contains(c))
    }
}

// ---- base64 (standard alphabet, padded) ----

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard padded base64 of `bytes`.
pub fn base64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16) | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8) | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(B64[(n >> (18 - 6 * i)) as usize & 63] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Decodes standard base64 (padding optional, ASCII whitespace ignored); `None` on any other
/// character or a malformed length.
pub fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut acc, mut bits, mut pad) = (0u32, 0u32, 0usize);
    for b in text.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => {
                pad += 1;
                continue;
            }
            b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return None,
        };
        if pad > 0 {
            return None; // data after padding
        }
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    (bits < 6 && pad <= 2).then_some(out)
}

fn ser_b64<S: Serializer>(bytes: &Arc<[u8]>, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&base64_encode(bytes))
}

fn de_b64<'de, D: Deserializer<'de>>(d: D) -> Result<Arc<[u8]>, D::Error> {
    let text = String::deserialize(d)?;
    // Base64 is 4/3 of the bytes; refuse before decoding anything oversized.
    if text.len() / 4 * 3 > MAX_IMAGE_BYTES + 3 {
        return Err(serde::de::Error::custom("image data larger than the limit"));
    }
    base64_decode(&text).map(Arc::from).ok_or_else(|| serde::de::Error::custom("invalid base64 image data"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_round_trips_and_rejects_garbage() {
        for n in 0..20 {
            let data: Vec<u8> = (0..n).map(|i| (i * 37 + 11) as u8).collect();
            let enc = base64_encode(&data);
            assert_eq!(enc.len() % 4, 0);
            assert_eq!(base64_decode(&enc).unwrap(), data, "{n}");
        }
        assert_eq!(base64_encode(b"Man"), "TWFu");
        assert_eq!(base64_encode(b"Ma"), "TWE=");
        assert_eq!(base64_decode("TWE").unwrap(), b"Ma");
        for bad in ["T$Fu", "TW=u", "T", "TWFu====="] {
            assert!(base64_decode(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn ids_are_stable_hex_and_differ_by_content() {
        let a = ImageId::of(b"hello");
        assert!(a.is_valid());
        assert_eq!(a, ImageId::of(b"hello"));
        assert_ne!(a, ImageId::of(b"hellp"));
        // FNV-1a 128 of the empty input is the offset basis.
        assert_eq!(ImageId::of(b"").0, "6c62272e07bb014262b821756295c58d");
        assert!(!ImageId("XYZ".into()).is_valid());
    }

    #[test]
    fn image_to_local_per_mode() {
        let size = kurbo::Size::new(200.0, 100.0);
        let p = |mode| ImagePaint::new(ImageId::of(b""), mode).image_to_local(size, 10.0, 10.0);
        // Fill: scale 20 (covers), centred vertically: y offset -50.
        assert_eq!(p(ImageScaleMode::Fill) * kurbo::Point::ZERO, kurbo::Point::new(0.0, -50.0));
        // Fit: scale 10, centred horizontally.
        assert_eq!(p(ImageScaleMode::Fit) * kurbo::Point::new(10.0, 10.0), kurbo::Point::new(150.0, 100.0));
        assert_eq!(p(ImageScaleMode::Tile) * kurbo::Point::new(10.0, 10.0), kurbo::Point::new(10.0, 10.0));
        assert_eq!(p(ImageScaleMode::Crop) * kurbo::Point::new(10.0, 10.0), kurbo::Point::new(200.0, 100.0));
    }

    #[test]
    fn image_adjustments_apply_and_old_paints_load_unchanged() {
        let old = r#"{"image":"6c62272e07bb014262b821756295c58d","mode":"Fill"}"#;
        let p: ImagePaint = serde_json::from_str(old).unwrap();
        assert!(p.adjust.is_identity() && p.is_valid());
        assert!(!serde_json::to_string(&p).unwrap().contains("adjust"));
        let mut px = [200u8, 100, 50, 128];
        ImageAdjust::default().apply(&mut px);
        assert_eq!(px, [200, 100, 50, 128]);
        let mut dark = px;
        ImageAdjust { exposure: -1.0, ..Default::default() }.apply(&mut dark);
        assert_eq!(dark, [100, 50, 25, 128]);
        let mut grey = px;
        ImageAdjust { saturation: -1.0, ..Default::default() }.apply(&mut grey);
        assert!(grey[0] == grey[1] && grey[1] == grey[2] && grey[3] == 128);
        let mut flat = px;
        ImageAdjust { contrast: -1.0, ..Default::default() }.apply(&mut flat);
        assert_eq!(flat, [128, 128, 128, 128]);
        let mut warm = [100u8, 100, 100, 255];
        ImageAdjust { temperature: 1.0, ..Default::default() }.apply(&mut warm);
        assert!(warm[0] > 100 && warm[2] < 100 && warm[1] == 100);
        let a = ImageAdjust { tint: 0.5, ..Default::default() };
        let q = ImagePaint { adjust: a, ..p.clone() };
        let back: ImagePaint = serde_json::from_str(&serde_json::to_string(&q).unwrap()).unwrap();
        assert_eq!(back, q);
        assert!(!ImagePaint { adjust: ImageAdjust { exposure: 2.0, ..a }, ..p }.is_valid());
    }

    #[test]
    fn pdf_is_an_export_format_and_old_settings_still_load() {
        assert!(ExportFormat::ALL.contains(&ExportFormat::Pdf));
        assert_eq!((ExportFormat::Pdf.ext(), ExportFormat::Pdf.name()), ("pdf", "PDF"));
        for f in ExportFormat::ALL {
            let json = serde_json::to_string(&ExportSetting::new(f, 2.0)).unwrap();
            assert_eq!(serde_json::from_str::<ExportSetting>(&json).unwrap().format, f);
        }
        let old = r#"{"format":"Svg","scale":1.0}"#;
        assert_eq!(serde_json::from_str::<ExportSetting>(old).unwrap().format, ExportFormat::Svg);
    }

    #[test]
    fn export_setting_validity() {
        assert!(ExportSetting::new(ExportFormat::Png, 2.0).is_valid());
        for s in [0.0, 8.5, f64::NAN] {
            assert!(!ExportSetting::new(ExportFormat::Png, s).is_valid());
        }
        let bad = ExportSetting { suffix: "../x".into(), ..ExportSetting::new(ExportFormat::Jpg, 1.0) };
        assert!(!bad.is_valid());
    }
}
