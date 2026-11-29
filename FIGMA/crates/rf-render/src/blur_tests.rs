//! The blur shader on whatever adapter the machine has (llvmpipe on Linux, WARP on Windows
//! CI). Skips its pixel checks, loudly, when there is no adapter.

use super::*;
use crate::gpu::read_back;
use crate::{offscreen_device, BackendChoice, RenderError};

const N: u32 = 48;

fn device() -> Option<(wgpu::Device, wgpu::Queue)> {
    match offscreen_device(BackendChoice::Auto) {
        Ok(d) => Some(d),
        Err(RenderError::NoAdapter(_)) => {
            println!("SKIPPED: no GPU adapter; blur pixel checks not run");
            None
        }
        Err(e) => panic!("device: {e}"),
    }
}

/// An `N` × `N` straight-alpha texture: opaque `rgb` where `inside(x, y)`, else transparent.
fn upload(device: &wgpu::Device, queue: &wgpu::Queue, rgb: [u8; 3], inside: impl Fn(u32, u32) -> bool) -> wgpu::Texture {
    let t = texture(device, N, N, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST);
    let mut px = Vec::with_capacity((N * N * 4) as usize);
    for y in 0..N {
        for x in 0..N {
            px.extend_from_slice(&if inside(x, y) { [rgb[0], rgb[1], rgb[2], 255] } else { [0; 4] });
        }
    }
    queue.write_texture(
        t.as_image_copy(),
        &px,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(N * 4), rows_per_image: None },
        wgpu::Extent3d { width: N, height: N, depth_or_array_layers: 1 },
    );
    t
}

fn blur(src_inside: impl Fn(u32, u32) -> bool, params: BlurParams) -> Option<Vec<u8>> {
    let (device, queue) = device()?;
    let src = upload(&device, &queue, [0, 0, 255], src_inside);
    let blur = Blur::new(&device);
    let mut encoder = device.create_command_encoder(&Default::default());
    let out = blur.run(&device, &mut encoder, &src, &src, &params);
    queue.submit([encoder.finish()]);
    Some(read_back(&device, &queue, &out).expect("read back"))
}

fn at(px: &[u8], x: u32, y: u32) -> [u8; 4] {
    let i = ((y * N + x) * 4) as usize;
    px[i..i + 4].try_into().unwrap()
}

/// 16..32 square.
fn square(x: u32, y: u32) -> bool {
    (16..32).contains(&x) && (16..32).contains(&y)
}

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];

#[test]
fn gaussian_falls_off_across_an_edge() {
    let p = BlurParams { sigma: 2.0, offset: [0.0, 0.0], finish: Finish::DropShadow { color: RED, knockout: false } };
    let Some(px) = blur(square, p) else { return };
    // Along the middle row: deep inside ~opaque, at the edge ~half, 3 sigma out ~clear.
    let a = |x| at(&px, x, 24)[3];
    assert!(a(24) >= 250, "centre {}", a(24));
    // Pixel centres half a texel either side of the edge: Phi(0.25) = 0.599 and 0.401.
    assert!((148..=158).contains(&a(16)) && (97..=107).contains(&a(15)), "edge: {} {}", a(15), a(16));
    assert!(a(10) <= 3, "3 sigma outside: {}", a(10));
    assert!(a(13) > a(11) && a(11) > a(10), "monotone falloff");
    // Symmetric about the square.
    assert!(a(15).abs_diff(a(32)) <= 2, "{} vs {}", a(15), a(32));
    // Shadow colour regardless of the source colour.
    assert_eq!(&at(&px, 24, 24)[..3], &[255, 0, 0]);
}

#[test]
fn offset_moves_and_knockout_cuts_the_source_shape() {
    let p = BlurParams { sigma: 0.0, offset: [6.0, 0.0], finish: Finish::DropShadow { color: RED, knockout: false } };
    let Some(px) = blur(square, p) else { return };
    assert_eq!(at(&px, 20, 24)[3], 0, "left of the shifted shape");
    assert_eq!(at(&px, 36, 24)[3], 255, "the shifted shape");
    let p = BlurParams { finish: Finish::DropShadow { color: RED, knockout: true }, ..p };
    let Some(px) = blur(square, p) else { return };
    assert_eq!(at(&px, 28, 24)[3], 0, "under the source shape: cut out");
    assert_eq!(at(&px, 36, 24)[3], 255, "beside it: kept");
}

#[test]
fn inner_shadow_stays_inside_the_mask() {
    let p = BlurParams { sigma: 1.0, offset: [0.0, 4.0], finish: Finish::InnerShadow { color: RED } };
    let Some(px) = blur(square, p) else { return };
    for (x, y) in [(10, 10), (24, 12), (24, 40), (40, 24)] {
        assert_eq!(at(&px, x, y)[3], 0, "outside at {x},{y}");
    }
    assert!(at(&px, 24, 16)[3] > 200, "top inside edge is shadowed: {}", at(&px, 24, 16)[3]);
    assert!(at(&px, 24, 30)[3] < 5, "bottom inside edge is not: {}", at(&px, 24, 30)[3]);
}

#[test]
fn layer_blur_keeps_colour_and_softens() {
    let p = BlurParams { sigma: 3.0, offset: [0.0, 0.0], finish: Finish::Blur };
    let Some(px) = blur(square, p) else { return };
    let edge = at(&px, 16, 24);
    assert!((100..=155).contains(&edge[3]), "edge half covered: {edge:?}");
    assert!(edge[2] >= 250 && edge[0] <= 5, "straight colour stays blue: {edge:?}");
    assert!(at(&px, 8, 24)[3] < 3);
}
