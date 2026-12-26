//! Image fills: decoding (cached per thread, never stored in the model) and drawing with
//! vello image brushes.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Cursor;

use kurbo::{Affine, BezPath, Rect, Size};
use rf_model::{Document, ImageAdjust, ImageFormat, ImageId, ImagePaint, ImageScaleMode, Paint, MAX_IMAGE_SIDE};
use vello::peniko::{self, Blob, Brush, Extend, Fill, ImageAlphaType, ImageBrush, ImageData, ImageQuality};
use vello::Scene;

/// Decoded images are drawn at most this many pixels per side (scaled down when larger):
/// vello packs every image of a frame into one atlas of at most 8192 × 8192.
pub const MAX_DRAW_SIDE: u32 = 4096;
/// Decoding allocates at most this much.
const MAX_DECODE_ALLOC: u64 = 512 * 1024 * 1024;

/// Decoded straight-alpha RGBA8 pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Decodes `bytes` (PNG, JPEG, WebP or GIF — the first frame) to RGBA8 with size and
/// allocation limits (each side at most `MAX_IMAGE_SIDE`). Never panics on malformed input.
pub fn decode_image(bytes: &[u8]) -> Result<DecodedImage, String> {
    let format = match ImageFormat::sniff(bytes) {
        Some(ImageFormat::Png) => image::ImageFormat::Png,
        Some(ImageFormat::Jpeg) => image::ImageFormat::Jpeg,
        Some(ImageFormat::Webp) => image::ImageFormat::WebP,
        Some(ImageFormat::Gif) => image::ImageFormat::Gif,
        None => return Err("not a PNG, JPEG, WebP or GIF image".into()),
    };
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_SIDE);
    limits.max_image_height = Some(MAX_IMAGE_SIDE);
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(limits);
    // Decoders are third-party code fed untrusted bytes: contain any panic as an error.
    let decoded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || reader.decode())).map_err(|_| "the image decoder failed".to_string())?;
    let rgba = decoded.map_err(|e| e.to_string())?.into_rgba8();
    let (width, height) = rgba.dimensions();
    if width == 0 || height == 0 {
        return Err("image has no pixels".into());
    }
    Ok(DecodedImage { width, height, rgba: rgba.into_raw() })
}

/// `img` scaled down so neither side exceeds `max_side` (unchanged when it fits).
fn fit_side(img: DecodedImage, max_side: u32) -> DecodedImage {
    let longest = img.width.max(img.height);
    if longest <= max_side {
        return img;
    }
    let s = f64::from(max_side) / f64::from(longest);
    let w = ((f64::from(img.width) * s).round() as u32).max(1);
    let h = ((f64::from(img.height) * s).round() as u32).max(1);
    let Some(buf) = image::RgbaImage::from_raw(img.width, img.height, img.rgba) else {
        return DecodedImage { width: 1, height: 1, rgba: vec![0; 4] };
    };
    let small = image::imageops::resize(&buf, w, h, image::imageops::FilterType::Triangle);
    DecodedImage { width: w, height: h, rgba: small.into_raw() }
}

struct Entry {
    data: Option<ImageData>,
    used: bool,
}

thread_local! {
    static CACHE: RefCell<HashMap<(ImageId, [u64; 5]), Entry>> = RefCell::new(HashMap::new());
}

/// The decoded image `id` of `doc` with `adjust` applied (decoding it on first use); `None`
/// when it is missing or does not decode.
fn cached(doc: &Document, id: &ImageId, adjust: &ImageAdjust) -> Option<ImageData> {
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        let e = c.entry((id.clone(), adjust.key())).or_insert_with(|| {
            let data = doc.image(id).and_then(|b| decode_image(&b.bytes).ok()).map(|d| {
                let mut d = fit_side(d, MAX_DRAW_SIDE);
                adjust.apply(&mut d.rgba);
                ImageData {
                    data: Blob::from(d.rgba),
                    format: peniko::ImageFormat::Rgba8,
                    alpha_type: ImageAlphaType::Alpha,
                    width: d.width,
                    height: d.height,
                }
            });
            Entry { data, used: false }
        });
        e.used = true;
        e.data.clone()
    })
}

/// The image of `ip` with its adjustments applied, encoded as PNG (for exports that embed
/// image bytes); `None` when the paint has no adjustments or the image is missing or does
/// not decode.
pub fn adjusted_png(doc: &Document, ip: &ImagePaint) -> Option<Vec<u8>> {
    if ip.adjust.is_identity() {
        return None;
    }
    let mut d = decode_image(&doc.image(&ip.image)?.bytes).ok()?;
    ip.adjust.apply(&mut d.rgba);
    let img = image::RgbaImage::from_raw(d.width, d.height, d.rgba)?;
    let mut out = Vec::new();
    img.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png).ok()?;
    Some(out)
}

/// Forgets the images not used since the last sweep.
pub(crate) fn sweep() {
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        c.retain(|_, e| std::mem::take(&mut e.used));
    });
}

/// Keeps the decoded image of `paint`, if one is cached, through the next sweep without
/// drawing it (its layer is off-screen for now).
pub(crate) fn keep(paint: &Paint) {
    let Some(ip) = paint.image() else { return };
    CACHE.with(|c| {
        if let Some(e) = c.borrow_mut().get_mut(&(ip.image.clone(), ip.adjust.key())) {
            e.used = true;
        }
    });
}

/// True when `paint` is a visible image paint (drawn if its image decodes).
pub(crate) fn is_drawn(paint: &Paint) -> bool {
    paint.image().is_some() && paint.visible() && paint.opacity() > 0.0
}

/// Fills `path` (local, under `t`) of a node of `size` with the image paint `paint`. Fill
/// and Tile paint the whole outline; Fit and Crop clip the image's own rectangle to it, so
/// the box outside the image stays empty.
pub(crate) fn fill(out: &mut Scene, doc: &Document, t: Affine, size: Size, path: &BezPath, paint: &Paint) {
    let Some(ip) = paint.image() else { return };
    if !is_drawn(paint) {
        return;
    }
    let (Some(blob), Some(data)) = (doc.image(&ip.image), cached(doc, &ip.image, &ip.adjust)) else { return };
    let (dw, dh) = (f64::from(data.width), f64::from(data.height));
    // The paint is placed by the image's real size; the drawn pixels may be scaled down.
    let bt = ip.image_to_local(size, f64::from(blob.width), f64::from(blob.height))
        * Affine::scale_non_uniform(f64::from(blob.width) / dw, f64::from(blob.height) / dh);
    if !bt.determinant().is_finite() || bt.determinant().abs() < 1e-18 {
        return;
    }
    let extend = if ip.mode == ImageScaleMode::Tile { Extend::Repeat } else { Extend::Pad };
    let brush = Brush::Image(ImageBrush::new(data).with_extend(extend).with_quality(ImageQuality::Medium).with_alpha(paint.opacity()));
    match ip.mode {
        ImageScaleMode::Fill | ImageScaleMode::Tile => out.fill(Fill::NonZero, t, &brush, Some(bt), path),
        ImageScaleMode::Fit | ImageScaleMode::Crop => {
            out.push_clip_layer(Fill::NonZero, t, path);
            out.fill(Fill::NonZero, t * bt, &brush, None, &Rect::new(0.0, 0.0, dw, dh));
            out.pop_layer();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::new();
        let img = image::RgbaImage::from_fn(w, h, |x, y| image::Rgba([x as u8, y as u8, 7, 255]));
        img.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    }

    #[test]
    fn decodes_png_and_rejects_garbage_and_truncation_without_panicking() {
        let bytes = png(3, 2);
        let d = decode_image(&bytes).unwrap();
        assert_eq!((d.width, d.height, d.rgba.len()), (3, 2, 24));
        assert_eq!(&d.rgba[4..8], &[1, 0, 7, 255]);
        // (Cutting only the 12-byte IEND trailer leaves every pixel intact; that may decode.)
        for n in [0, 1, 8, 20, bytes.len() / 2, bytes.len() - 13] {
            assert!(decode_image(&bytes[..n]).is_err(), "truncated at {n}");
        }
        let mut garbage = b"\x89PNG\r\n\x1a\n".to_vec();
        garbage.extend((0..500u32).map(|i| (i * 7919 % 251) as u8));
        assert!(decode_image(&garbage).is_err());
        for magic in [&[0xffu8, 0xd8, 0xff, 0, 1, 2][..], b"GIF89a\x01", b"RIFF\0\0\0\0WEBPVP8 "] {
            assert!(decode_image(magic).is_err());
        }
    }

    #[test]
    fn large_images_are_scaled_down_for_drawing() {
        let d = DecodedImage { width: 10, height: 4, rgba: vec![255; 160] };
        let s = fit_side(d, 5);
        assert_eq!((s.width, s.height, s.rgba.len()), (5, 2, 40));
    }
}

#[cfg(test)]
#[path = "image_tests.rs"]
mod pixel_tests;
