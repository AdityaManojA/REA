//! PSD import (Adobe's published file format): a frame the size of the canvas holding one
//! image layer per pixel layer and one group per layer folder, with position, opacity,
//! visibility and blend mode. 8-bit RGB and greyscale. Text and shape layers arrive as
//! pixels; layer masks, clipping and layer styles are left out and counted.

use kurbo::{Affine, Size};
use rf_model::{BlendMode, ImageScaleMode, NewNode, NodeId, NodeKind};

use crate::foreign::Build;
use crate::{bad, IoError};

/// Most pixels decoded from one file.
const MAX_PIXELS: u64 = 100_000_000;

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], IoError> {
        if n > self.0.len() {
            return Err(bad("the PSD file is cut off"));
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], IoError> {
        Ok(self.take(N)?.try_into().expect("N bytes"))
    }

    fn u8(&mut self) -> Result<u8, IoError> {
        Ok(self.array::<1>()?[0])
    }

    fn u16(&mut self) -> Result<u16, IoError> {
        Ok(u16::from_be_bytes(self.array()?))
    }

    fn i16(&mut self) -> Result<i16, IoError> {
        Ok(i16::from_be_bytes(self.array()?))
    }

    fn u32(&mut self) -> Result<u32, IoError> {
        Ok(u32::from_be_bytes(self.array()?))
    }

    fn i32(&mut self) -> Result<i32, IoError> {
        Ok(i32::from_be_bytes(self.array()?))
    }

    /// A block preceded by its 32-bit length.
    fn block(&mut self) -> Result<Reader<'a>, IoError> {
        let n = self.u32()? as usize;
        Ok(Reader(self.take(n)?))
    }
}

struct Layer {
    top: i32,
    left: i32,
    width: u32,
    height: u32,
    /// Channel id and data length.
    channels: Vec<(i16, usize)>,
    blend: [u8; 4],
    opacity: u8,
    clipped: bool,
    visible: bool,
    name: String,
    /// 1 and 2 open a folder's record (above its layers), 3 marks its bottom.
    section: u32,
    text: bool,
    styled: bool,
}

fn record(r: &mut Reader) -> Result<Layer, IoError> {
    let (top, left, bottom, right) = (r.i32()?, r.i32()?, r.i32()?, r.i32()?);
    let mut channels = Vec::new();
    for _ in 0..r.u16()? {
        channels.push((r.i16()?, r.u32()? as usize));
    }
    r.take(4)?;
    let blend = r.array()?;
    let opacity = r.u8()?;
    let clipped = r.u8()? != 0;
    let visible = r.u8()? & 2 == 0;
    r.u8()?;
    let mut extra = r.block()?;
    extra.block()?;
    extra.block()?;
    let len = extra.u8()?;
    let name = String::from_utf8_lossy(extra.take(usize::from(len))?).into_owned();
    // The Pascal string is padded to four bytes.
    extra.take((4 - (usize::from(len) + 1) % 4) % 4)?;
    let side = |a: i32, b: i32| u32::try_from(i64::from(b) - i64::from(a)).unwrap_or(0);
    let mut layer = Layer {
        top,
        left,
        width: side(left, right),
        height: side(top, bottom),
        channels,
        blend,
        opacity,
        clipped,
        visible,
        name,
        section: 0,
        text: false,
        styled: false,
    };
    while extra.0.len() >= 12 {
        extra.take(4)?;
        let key = extra.array::<4>()?;
        let mut data = extra.block()?;
        if data.0.len() % 2 == 1 {
            extra.take(1.min(extra.0.len()))?;
        }
        match &key {
            b"luni" => {
                let n = data.u32()? as usize;
                let units = data.take(n.saturating_mul(2))?;
                let units: Vec<u16> = units.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
                layer.name = String::from_utf16_lossy(&units).trim_end_matches('\0').to_string();
            }
            b"lsct" => layer.section = data.u32()?,
            b"TySh" => layer.text = true,
            b"lfx2" | b"lrFX" => layer.styled = true,
            _ => {}
        }
    }
    Ok(layer)
}

/// PackBits: one row of `width` bytes appended to `out`.
fn unpack(mut data: &[u8], width: usize, out: &mut Vec<u8>) {
    let end = out.len() + width;
    while out.len() < end {
        let Some((&n, rest)) = data.split_first() else { break };
        data = rest;
        if n < 128 {
            let take = (usize::from(n) + 1).min(data.len());
            out.extend_from_slice(&data[..take]);
            data = &data[take..];
        } else if n > 128 {
            let Some((&v, rest)) = data.split_first() else { break };
            data = rest;
            out.extend(std::iter::repeat_n(v, 257 - usize::from(n)));
        }
    }
    out.resize(end, 0);
}

/// `count` planes of `width` x `height` bytes sharing one compression header (one plane for
/// a layer channel, all of them for the merged image).
fn planes(r: &mut Reader, width: usize, height: usize, count: usize) -> Result<Option<Vec<Vec<u8>>>, IoError> {
    match r.u16()? {
        0 => (0..count).map(|_| r.take(width * height).map(<[u8]>::to_vec)).collect::<Result<_, _>>().map(Some),
        1 => {
            let lengths: Vec<usize> = (0..height * count).map(|_| r.u16().map(usize::from)).collect::<Result<_, _>>()?;
            let mut out = Vec::new();
            for rows in lengths.chunks(height.max(1)).take(count) {
                let mut plane = Vec::with_capacity(width * height);
                for &n in rows {
                    unpack(r.take(n)?, width, &mut plane);
                }
                out.push(plane);
            }
            out.resize(count, vec![0; width * height]);
            Ok(Some(out))
        }
        _ => Ok(None),
    }
}

fn blend(key: [u8; 4]) -> Option<BlendMode> {
    use BlendMode as B;
    Some(match &key {
        b"norm" | b"pass" => B::Normal,
        b"mul " => B::Multiply,
        b"scrn" => B::Screen,
        b"over" => B::Overlay,
        b"dark" => B::Darken,
        b"lite" => B::Lighten,
        b"div " => B::ColorDodge,
        b"idiv" => B::ColorBurn,
        b"hLit" => B::HardLight,
        b"sLit" => B::SoftLight,
        b"diff" => B::Difference,
        b"smud" => B::Exclusion,
        b"hue " => B::Hue,
        b"sat " => B::Saturation,
        b"colr" => B::Color,
        b"lum " => B::Luminosity,
        _ => return None,
    })
}

fn image_node(b: &mut Build, parent: NodeId, name: &str, width: u32, height: u32, rgba: &[u8]) -> Result<Option<NodeId>, IoError> {
    let png = crate::encode_png(width, height, rgba)?;
    let Some(fill) = b.image_paint(&png, ImageScaleMode::Fill) else { return Ok(None) };
    let mut n = NewNode::new(NodeKind::RoundedRectangle, name, Size::new(f64::from(width), f64::from(height)));
    n.fills = vec![fill];
    b.add(parent, n).map(Some)
}

/// Interleaves colour planes (one grey or three) and alpha.
fn rgba(colour: &[Vec<u8>], alpha: Option<&Vec<u8>>, pixels: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(pixels * 4);
    for i in 0..pixels {
        for c in 0..3 {
            out.push(colour[c.min(colour.len() - 1)][i]);
        }
        out.push(alpha.map_or(255, |a| a[i]));
    }
    out
}

pub(crate) fn import(b: &mut Build, bytes: &[u8], name: &str) -> Result<(), IoError> {
    let mut r = Reader(bytes);
    if r.take(4)? != b"8BPS" {
        return Err(bad("not a PSD file"));
    }
    if r.u16()? != 1 {
        return Err(bad("large-document PSB files are not supported"));
    }
    r.take(6)?;
    let channel_count = usize::from(r.u16()?);
    let (height, width) = (r.u32()?, r.u32()?);
    let (depth, mode) = (r.u16()?, r.u16()?);
    if depth != 8 || !matches!(mode, 1 | 3) || width == 0 || height == 0 || width.max(height) > 30_000 {
        return Err(bad("only 8-bit RGB and greyscale PSD files are supported"));
    }
    let colours = if mode == 3 { 3 } else { 1 };
    r.block()?;
    r.block()?;
    let mut mask_info = r.block()?;
    let mut info = if mask_info.0.is_empty() { Reader(&[]) } else { mask_info.block()? };
    let mut layers = Vec::new();
    if info.0.len() >= 2 {
        for _ in 0..info.i16()?.unsigned_abs() {
            layers.push(record(&mut info)?);
        }
    }
    let mut frame = NewNode::new(NodeKind::Frame, name, Size::new(f64::from(width), f64::from(height)));
    frame.fills = Vec::new();
    let frame = b.add(b.page(), frame)?;
    let mut budget = MAX_PIXELS;
    let mut spend = |w: u32, h: u32| {
        budget = budget.checked_sub(u64::from(w) * u64::from(h)).ok_or_else(|| bad("the PSD has too many pixels to import"))?;
        Ok::<_, IoError>(())
    };
    if layers.is_empty() {
        spend(width, height)?;
        let pixels = width as usize * height as usize;
        let count = channel_count.clamp(colours, colours + 1);
        // The merged image: planes of every channel follow one header. Extra channels beyond
        // alpha only lengthen the row table.
        let all = planes(&mut r, width as usize, height as usize, channel_count.min(56))?;
        match all {
            Some(all) if all.len() >= count => {
                let data = rgba(&all[..colours], all.get(colours), pixels);
                image_node(b, frame, "Image", width, height, &data)?;
            }
            _ => return Err(bad("the PSD's image is compressed in a way rf cannot read")),
        }
        return Ok(());
    }
    // Records run bottom to top; a folder is its bottom marker, its layers, then its record.
    let mut parents = vec![frame];
    for layer in &layers {
        let mut data = Vec::new();
        for &(id, len) in &layer.channels {
            data.push((id, Reader(info.take(len)?)));
        }
        let parent = *parents.last().expect("the frame");
        let id = match layer.section {
            3 => {
                let group = b.add(parent, NewNode::new(NodeKind::Group, "Group", Size::ZERO))?;
                parents.push(group);
                continue;
            }
            1 | 2 if parents.len() > 1 => {
                let group = parents.pop().expect("a folder");
                if let Some(n) = b.doc.get_mut(group) {
                    n.name.clone_from(&layer.name);
                }
                group
            }
            _ => {
                if layer.width == 0 || layer.height == 0 {
                    b.skip("adjustment, fill or empty layer");
                    continue;
                }
                spend(layer.width, layer.height)?;
                let (w, h) = (layer.width as usize, layer.height as usize);
                let mut colour = vec![vec![0; w * h]; colours];
                let mut alpha = None;
                let mut unread = false;
                for (channel, mut r) in data {
                    let slot = match channel {
                        -1 => None,
                        c if c >= 0 && (c as usize) < colours => Some(c as usize),
                        _ => {
                            b.skip("layer mask");
                            continue;
                        }
                    };
                    match planes(&mut r, w, h, 1)?.and_then(|mut p| p.pop()) {
                        Some(plane) => match slot {
                            Some(c) => colour[c] = plane,
                            None => alpha = Some(plane),
                        },
                        None => unread = true,
                    }
                }
                if unread {
                    b.skip("ZIP-compressed layer");
                    continue;
                }
                let pixels = rgba(&colour, alpha.as_ref(), w * h);
                let Some(id) = image_node(b, parent, &layer.name, layer.width, layer.height, &pixels)? else { continue };
                if let Some(n) = b.doc.get_mut(id) {
                    n.transform = Affine::translate((f64::from(layer.left), f64::from(layer.top)));
                }
                id
            }
        };
        if layer.text {
            b.skip("text layer (imported as pixels)");
        }
        if layer.clipped {
            b.skip("clipping mask (not clipped)");
        }
        if layer.styled {
            b.skip("layer style");
        }
        let mode = blend(layer.blend).unwrap_or_else(|| {
            b.skip("blend mode");
            BlendMode::Normal
        });
        if let Some(n) = b.doc.get_mut(id) {
            n.visible = layer.visible;
            n.opacity = f32::from(layer.opacity) / 255.0;
            n.blend_mode = mode;
        }
    }
    Ok(())
}
