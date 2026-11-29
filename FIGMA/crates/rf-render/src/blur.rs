//! The GPU side of effects: a separable Gaussian blur as two plain render passes (vertex and
//! fragment shaders only, so it runs on every adapter vello runs on, WARP included, whether
//! vello's own stages run on the CPU or the GPU).

use vello::wgpu;
use vello::wgpu::util::DeviceExt;

/// Texture format of every effect texture (what vello renders into and reads images from).
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// What the second pass makes of the blurred source.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Finish {
    /// `color` with the blurred alpha; with `knockout`, not where the mask is opaque.
    DropShadow { color: [f32; 4], knockout: bool },
    /// `color` where the blurred alpha is low, inside the mask.
    InnerShadow { color: [f32; 4] },
    /// The blurred source itself.
    Blur,
}

/// One blur: standard deviation and offset in texels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct BlurParams {
    pub sigma: f32,
    pub offset: [f32; 2],
    pub finish: Finish,
}

impl BlurParams {
    /// The shader's `Params` uniform (32 bytes, little-endian).
    fn uniform(&self) -> [u8; 32] {
        let (color, mode) = match self.finish {
            Finish::DropShadow { color, knockout } => (color, u32::from(knockout)),
            Finish::InnerShadow { color } => (color, 2),
            Finish::Blur => ([0.0; 4], 3),
        };
        let mut out = [0u8; 32];
        let floats = color.into_iter().chain(self.offset).chain([self.sigma]);
        for (i, f) in floats.enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&f.to_le_bytes());
        }
        out[28..32].copy_from_slice(&mode.to_le_bytes());
        out
    }
}

/// The two pipelines, made once per device.
pub(crate) struct Blur {
    layout: wgpu::BindGroupLayout,
    horizontal: wgpu::RenderPipeline,
    vertical: wgpu::RenderPipeline,
}

impl Blur {
    pub fn new(device: &wgpu::Device) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("rf blur"),
            source: wgpu::ShaderSource::Wgsl(include_str!("blur.wgsl").into()),
        });
        let texture = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rf blur"),
            entries: &[
                texture(0),
                texture(1),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("rf blur"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry: &str| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("rf blur"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format: FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        Self { horizontal: pipeline("fs_h"), vertical: pipeline("fs_v"), layout }
    }

    /// Records the blur of `src` (straight alpha, `TEXTURE_BINDING`) into a new texture of
    /// the same size (straight alpha; usable as a vello image: `COPY_SRC`). `mask` (same
    /// size) is what the shadow finishes cut out or keep.
    pub fn run(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        src: &wgpu::Texture,
        mask: &wgpu::Texture,
        params: &BlurParams,
    ) -> wgpu::Texture {
        let (w, h) = (src.width(), src.height());
        let middle = texture(device, w, h, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING);
        let out = texture(device, w, h, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("rf blur params"),
            contents: &params.uniform(),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let mask_view = mask.create_view(&Default::default());
        for (pipeline, input, target) in [(&self.horizontal, src, &middle), (&self.vertical, &middle, &out)] {
            let input = input.create_view(&Default::default());
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("rf blur"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&input) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&mask_view) },
                    wgpu::BindGroupEntry { binding: 2, resource: uniform.as_entire_binding() },
                ],
            });
            let view = target.create_view(&Default::default());
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("rf blur"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &bind, &[]);
            pass.draw(0..3, 0..1);
        }
        out
    }
}

/// A `w` × `h` effect texture.
pub(crate) fn texture(device: &wgpu::Device, w: u32, h: u32, usage: wgpu::TextureUsages) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("rf effect"),
        size: wgpu::Extent3d { width: w.max(1), height: h.max(1), depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage,
        view_formats: &[],
    })
}

#[cfg(test)]
#[path = "blur_tests.rs"]
mod tests;
