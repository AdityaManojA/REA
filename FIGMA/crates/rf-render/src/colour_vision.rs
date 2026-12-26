//! Colour-blindness preview: the finished canvas is redrawn through a colour matrix, in
//! linear light. The dichromacies use Machado, Oliveira and Fernandes (2009) at severity 1;
//! achromatopsia keeps the luminance only. It is a view of the window: exports and picked
//! colours are unaffected.

use vello::wgpu;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColourVision {
    Protanopia,
    Deuteranopia,
    Tritanopia,
    Achromatopsia,
}

impl ColourVision {
    pub const ALL: [ColourVision; 4] = [Self::Protanopia, Self::Deuteranopia, Self::Tritanopia, Self::Achromatopsia];

    pub fn name(self) -> &'static str {
        match self {
            Self::Protanopia => "Protanopia (no red)",
            Self::Deuteranopia => "Deuteranopia (no green)",
            Self::Tritanopia => "Tritanopia (no blue)",
            Self::Achromatopsia => "Achromatopsia (no colour)",
        }
    }

    /// Rows of the matrix from linear RGB to the simulated linear RGB.
    fn matrix(self) -> [[f32; 3]; 3] {
        match self {
            Self::Protanopia => [[0.152286, 1.052583, -0.204868], [0.114503, 0.786281, 0.099216], [-0.003882, -0.048116, 1.051998]],
            Self::Deuteranopia => [[0.367322, 0.860646, -0.227968], [0.280085, 0.672501, 0.047413], [-0.011820, 0.042940, 0.968881]],
            Self::Tritanopia => [[1.255528, -0.076749, -0.178779], [-0.078411, 0.930809, 0.147602], [0.004733, 0.691367, 0.303900]],
            Self::Achromatopsia => [[0.2126, 0.7152, 0.0722]; 3],
        }
    }

    /// The shader with this matrix written into it.
    fn source(self) -> String {
        let [r, g, b] = self.matrix().map(|[x, y, z]| format!("vec3<f32>({x:?}, {y:?}, {z:?})"));
        format!(
            "@group(0) @binding(0) var src: texture_2d<f32>;
@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {{
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}}
@fragment
fn fs_main(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {{
    let c = textureLoad(src, vec2<i32>(floor(pos.xy)), 0);
    let lin = select(pow((c.rgb + 0.055) / 1.055, vec3<f32>(2.4)), c.rgb / 12.92, c.rgb <= vec3<f32>(0.04045));
    let m = clamp(vec3<f32>(dot({r}, lin), dot({g}, lin), dot({b}, lin)), vec3<f32>(0.0), vec3<f32>(1.0));
    let out = select(1.055 * pow(m, vec3<f32>(1.0 / 2.4)) - 0.055, m * 12.92, m <= vec3<f32>(0.0031308));
    return vec4<f32>(out, c.a);
}}
"
        )
    }
}

/// The pass for one kind of colour vision and target format.
pub(crate) struct Filter {
    pub(crate) kind: ColourVision,
    pipeline: wgpu::RenderPipeline,
}

impl Filter {
    pub(crate) fn new(device: &wgpu::Device, format: wgpu::TextureFormat, kind: ColourVision) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("rf colour vision"),
            source: wgpu::ShaderSource::Wgsl(kind.source().into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("rf colour vision"),
            layout: None,
            vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs_main"), compilation_options: Default::default(), buffers: &[] },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        Filter { kind, pipeline }
    }

    /// Records the filtered copy of `src` onto `dst`, a view of the same size.
    pub(crate) fn draw(&self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, src: &wgpu::TextureView, dst: &wgpu::TextureView) {
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rf colour vision"),
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(src) }],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("rf colour vision"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: dst,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::{read_region, Gpu, RenderError};
    use vello::kurbo::{Affine, Rect};
    use vello::peniko::{Color, Fill};
    use vello::Scene;

    #[test]
    fn red_and_green_merge_for_red_green_blindness_and_grey_stays_grey() {
        let mut gpu = match Gpu::headless() {
            Ok(g) => g,
            Err(RenderError::NoAdapter(_)) => return println!("SKIPPED: no GPU adapter; colour-vision checks not run"),
            Err(e) => panic!("{e}"),
        };
        let src = gpu.target(48, 16, wgpu::TextureUsages::TEXTURE_BINDING);
        let mut scene = Scene::new();
        for (i, c) in [Color::from_rgb8(255, 0, 0), Color::from_rgb8(0, 255, 0), Color::from_rgb8(128, 128, 128)].into_iter().enumerate() {
            let x = 16.0 * i as f64;
            scene.fill(Fill::NonZero, Affine::IDENTITY, c, None, &Rect::new(x, 0.0, x + 16.0, 16.0));
        }
        let view = src.create_view(&Default::default());
        gpu.render(&scene, &view, 48, 16, Color::BLACK).unwrap();
        for kind in ColourVision::ALL {
            let filter = Filter::new(&gpu.device, wgpu::TextureFormat::Rgba8Unorm, kind);
            let out = gpu.target(48, 16, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            filter.draw(&gpu.device, &mut encoder, &view, &out.create_view(&Default::default()));
            gpu.queue.submit([encoder.finish()]);
            let px = |x| read_region(&gpu.device, &gpu.queue, &out, (x, 8), (1, 1)).unwrap();
            let (red, green, grey) = (px(8), px(24), px(40));
            for v in &grey[..3] {
                assert!(v.abs_diff(128) <= 2, "{kind:?} grey {grey:?}");
            }
            match kind {
                // Red and green become two shades of the same yellow-brown.
                ColourVision::Protanopia | ColourVision::Deuteranopia => {
                    assert!(red[2] < 60 && green[2] < 100 && red[0].abs_diff(red[1]) < 70, "{kind:?} {red:?} {green:?}");
                }
                // Luminance only: green is far lighter than red.
                ColourVision::Achromatopsia => {
                    assert!(red[0] == red[1] && red[1] == red[2] && red[0].abs_diff(127) <= 2 && green[0].abs_diff(220) <= 2, "{red:?} {green:?}");
                }
                ColourVision::Tritanopia => assert!(red[0] > 200 && green[1] > 180, "{red:?} {green:?}"),
            }
        }
    }
}
