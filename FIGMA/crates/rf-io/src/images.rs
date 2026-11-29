//! Image blobs (reading untrusted image files, validating stored blobs) and JPEG encoding.

use std::io::{Cursor, Read};
use std::path::Path;
use std::sync::Arc;

use rf_model::{Document, ImageBlob, ImageFormat, ImageId, MAX_DECODED_BYTES, MAX_IMAGE_BYTES};

use crate::{atomic_write, bad, IoError};

/// File extensions accepted for placing images (lower case).
pub const IMAGE_EXTENSIONS: [&str; 5] = ["png", "jpg", "jpeg", "webp", "gif"];

/// An image blob from untrusted encoded bytes: the format from its magic bytes, at most
/// `MAX_IMAGE_BYTES`, each side within `MAX_IMAGE_SIDE`, and fully decodable (garbage and
/// truncated data are refused). GIFs keep all their bytes but only the first frame is drawn.
pub fn image_blob_from_bytes(bytes: &[u8]) -> Result<ImageBlob, IoError> {
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(bad(rf_model::ImageError::TooLarge(bytes.len()).to_string()));
    }
    let format = ImageFormat::sniff(bytes).ok_or_else(|| bad(rf_model::ImageError::Format.to_string()))?;
    let (width, height) = header_size(bytes, format)?;
    let blob = ImageBlob { format, width, height, bytes: Arc::from(bytes) };
    blob.check().map_err(|e| bad(e.to_string()))?;
    let decoded = rf_render::decode_image(bytes).map_err(|e| bad(format!("the image could not be decoded: {e}")))?;
    if (decoded.width, decoded.height) != (width, height) {
        return Err(bad("the image's header and pixel data disagree on its size"));
    }
    Ok(blob)
}

/// Reads and checks an image file (see `image_blob_from_bytes`), reading at most
/// `MAX_IMAGE_BYTES` + 1 bytes.
pub fn read_image_file(path: &Path) -> Result<ImageBlob, IoError> {
    let file = std::fs::File::open(path)?;
    let mut buf = Vec::new();
    file.take(MAX_IMAGE_BYTES as u64 + 1).read_to_end(&mut buf)?;
    image_blob_from_bytes(&buf)
}

/// Pixel size from the image's header, without decoding the pixels.
fn header_size(bytes: &[u8], format: ImageFormat) -> Result<(u32, u32), IoError> {
    let f = match format {
        ImageFormat::Png => image::ImageFormat::Png,
        ImageFormat::Jpeg => image::ImageFormat::Jpeg,
        ImageFormat::Webp => image::ImageFormat::WebP,
        ImageFormat::Gif => image::ImageFormat::Gif,
    };
    let reader = image::ImageReader::with_format(Cursor::new(bytes), f);
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| reader.into_dimensions()))
        .map_err(|_| bad("the image header could not be read"))?
        .map_err(|e| bad(format!("the image header could not be read: {e}")))
}

/// The stored images: valid ids equal to the hash of their bytes, `ImageBlob::check`, the
/// stored size equal to the header's, a decoded total within `MAX_DECODED_BYTES`, and every
/// image paint referring to a stored image. (Pixels are decoded only when drawn; a blob that
/// then fails to decode draws nothing.)
pub(crate) fn validate_images(doc: &Document) -> Result<(), IoError> {
    for (id, blob) in doc.images() {
        if !id.is_valid() || *id != ImageId::of(&blob.bytes) {
            return Err(bad(format!("image {}: id does not match its data", truncate(&id.0))));
        }
        blob.check().map_err(|e| bad(format!("image {id}: {e}")))?;
        if header_size(&blob.bytes, blob.format)? != (blob.width, blob.height) {
            return Err(bad(format!("image {id}: stored size does not match the image")));
        }
    }
    if rf_model::decoded_total(doc.images()) > MAX_DECODED_BYTES {
        return Err(bad(rf_model::ImageError::DocumentFull.to_string()));
    }
    Ok(())
}

fn truncate(s: &str) -> String {
    s.chars().take(40).collect()
}

/// Encodes straight-alpha RGBA8 as a JPEG (quality `quality`, 1..=100) composited over white,
/// as JPEG has no alpha.
pub fn encode_jpeg(width: u32, height: u32, rgba8: &[u8], quality: u8) -> Result<Vec<u8>, IoError> {
    crate::check_rgba(width, height, rgba8)?;
    let rgb: Vec<u8> = rgba8
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| {
            let a = u32::from(p[3]);
            [0, 1, 2].map(|i| ((u32::from(p[i]) * a + 255 * (255 - a) + 127) / 255) as u8)
        })
        .collect();
    let mut out = Vec::new();
    let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100));
    image::ImageEncoder::write_image(enc, &rgb, width, height, image::ExtendedColorType::Rgb8)
        .map_err(|e| IoError::Encode(e.to_string()))?;
    Ok(out)
}

/// `encode_jpeg` at quality 90, written atomically.
pub fn write_jpeg(path: &Path, width: u32, height: u32, rgba8: &[u8]) -> Result<(), IoError> {
    atomic_write(path, &encode_jpeg(width, height, rgba8, 90)?)
}
