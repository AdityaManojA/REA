//! Animated GIF encoding (prototype recordings): RGBA8 frames of one size, each shown for
//! the same time, looping forever. Uses the `image` crate's GIF encoder (palette per frame).

use std::cell::RefCell;
use std::io::Write;
use std::rc::Rc;

use image::codecs::gif::{GifEncoder, Repeat};
use image::{Delay, Frame, RgbaImage};

use crate::IoError;

/// Most frames one GIF may hold.
pub const MAX_GIF_FRAMES: usize = 1200;

/// The bytes written so far, shared with the encoder that writes them.
#[derive(Clone, Default)]
struct Shared(Rc<RefCell<Vec<u8>>>);

impl Write for Shared {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A looping GIF built one frame at a time (so a long recording never holds every frame's
/// pixels at once).
pub struct GifWriter {
    enc: GifEncoder<Shared>,
    out: Shared,
    width: u32,
    height: u32,
    delay: Delay,
    frames: usize,
}

impl GifWriter {
    /// Frames of `width` × `height` px, each shown for `delay_ms` (GIF counts in hundredths
    /// of a second, so this rounds to 10 ms).
    pub fn new(width: u32, height: u32, delay_ms: u32) -> Result<GifWriter, IoError> {
        if width == 0 || height == 0 || width > u32::from(u16::MAX) || height > u32::from(u16::MAX) {
            return Err(IoError::Encode(format!("a GIF frame of {width} × {height} px is not possible")));
        }
        let out = Shared::default();
        // Speed 10 of 1..=30: a good palette at a fraction of the slowest setting's time.
        let mut enc = GifEncoder::new_with_speed(out.clone(), 10);
        enc.set_repeat(Repeat::Infinite).map_err(|e| IoError::Encode(e.to_string()))?;
        Ok(GifWriter { enc, out, width, height, delay: Delay::from_numer_denom_ms(delay_ms.max(10), 1), frames: 0 })
    }

    /// Adds a frame of straight-alpha RGBA8 pixels.
    pub fn push(&mut self, rgba: Vec<u8>) -> Result<(), IoError> {
        if self.frames >= MAX_GIF_FRAMES {
            return Err(IoError::Encode(format!("a GIF holds at most {MAX_GIF_FRAMES} frames")));
        }
        let img = RgbaImage::from_raw(self.width, self.height, rgba).ok_or_else(|| IoError::Encode("a frame has the wrong number of pixels".into()))?;
        self.enc.encode_frame(Frame::from_parts(img, 0, 0, self.delay)).map_err(|e| IoError::Encode(e.to_string()))?;
        self.frames += 1;
        Ok(())
    }

    pub fn frames(&self) -> usize {
        self.frames
    }

    /// The GIF file's bytes (an error when no frame was added).
    pub fn finish(self) -> Result<Vec<u8>, IoError> {
        if self.frames == 0 {
            return Err(IoError::Encode("a GIF needs at least one frame".into()));
        }
        let GifWriter { enc, out, .. } = self;
        drop(enc); // writes the trailer
        let bytes = out.0.take();
        Ok(bytes)
    }
}

/// Encodes `frames` (straight-alpha RGBA8, each `width` × `height`) as a looping GIF showing
/// each for `delay_ms`.
pub fn encode_gif(width: u32, height: u32, frames: &[Vec<u8>], delay_ms: u32) -> Result<Vec<u8>, IoError> {
    let mut w = GifWriter::new(width, height, delay_ms)?;
    for f in frames {
        w.push(f.clone())?;
    }
    w.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::AnimationDecoder;

    #[test]
    fn frames_round_trip_with_their_delay_and_bad_input_is_refused() {
        let red: Vec<u8> = (0..4 * 3).flat_map(|_| [255, 0, 0, 255]).collect();
        let blue: Vec<u8> = (0..4 * 3).flat_map(|_| [0, 0, 255, 255]).collect();
        let gif = encode_gif(4, 3, &[red.clone(), blue], 100).unwrap();
        assert!(gif.starts_with(b"GIF89a"));
        let dec = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(&gif)).unwrap();
        let frames = dec.into_frames().collect_frames().unwrap();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].delay().numer_denom_ms(), (100, 1));
        let p = frames[1].buffer().get_pixel(1, 1).0;
        assert!(p[2] > 200 && p[0] < 50, "{p:?}");
        assert!(encode_gif(4, 3, &[], 100).is_err());
        assert!(encode_gif(4, 4, &[red], 100).is_err());
    }
}
