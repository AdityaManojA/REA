//! GPU setup and presentation: wgpu device, vello renderer, window surface.

use std::fmt;
use std::sync::Arc;

use vello::peniko::Color;
use vello::wgpu::{self, rwh};
use vello::{AaConfig, AaSupport, RenderParams, RendererOptions, Scene};

use crate::colour_vision::{ColourVision, Filter};
use crate::effects::Effects;

/// Which graphics API wgpu may use. `Auto` lets wgpu pick the best available.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BackendChoice {
    #[default]
    Auto,
    Vulkan,
    Dx12,
    Gl,
}

impl BackendChoice {
    /// Parses `auto`, `vulkan`, `dx12` or `gl` (case-insensitive).
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "vulkan" | "vk" => Some(Self::Vulkan),
            "dx12" | "d3d12" => Some(Self::Dx12),
            "gl" | "opengl" | "gles" => Some(Self::Gl),
            _ => None,
        }
    }

    pub fn backends(self) -> wgpu::Backends {
        match self {
            Self::Auto => wgpu::Backends::all(),
            Self::Vulkan => wgpu::Backends::VULKAN,
            Self::Dx12 => wgpu::Backends::DX12,
            Self::Gl => wgpu::Backends::GL,
        }
    }
}

#[derive(Debug)]
pub enum RenderError {
    NoAdapter(BackendChoice),
    Device(String),
    Surface(String),
    Vello(String),
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoAdapter(b) => write!(
                f,
                "no GPU adapter found for backend {b:?}. Update your graphics driver, \
                 or try another backend with --backend dx12|vulkan|gl"
            ),
            Self::Device(e) => write!(f, "could not open the GPU device: {e}"),
            Self::Surface(e) => write!(f, "window surface error: {e}"),
            Self::Vello(e) => write!(f, "vello renderer error: {e}"),
        }
    }
}

impl std::error::Error for RenderError {}

/// Anything wgpu can draw into: in practice a `winit::window::Window`.
pub trait SurfaceWindow:
    rwh::HasWindowHandle + rwh::HasDisplayHandle + fmt::Debug + Send + Sync + 'static
{
}
impl<T: rwh::HasWindowHandle + rwh::HasDisplayHandle + fmt::Debug + Send + Sync + 'static>
    SurfaceWindow for T
{
}

/// Tries `request(false)` (a real GPU), then `request(true)` (a software fallback adapter).
/// Returns the first adapter found and whether it came from the fallback request.
fn first_adapter<T>(mut request: impl FnMut(bool) -> Option<T>) -> Option<(T, bool)> {
    [false, true].into_iter().find_map(|fallback| request(fallback).map(|a| (a, fallback)))
}

pub(crate) struct Gpu {
    pub(crate) adapter: wgpu::Adapter,
    /// The adapter is a software fallback (found only by the second request).
    fallback: bool,
    pub(crate) device: wgpu::Device,
    pub(crate) queue: wgpu::Queue,
    pub(crate) vello: vello::Renderer,
    /// Off-screen effects of the scenes this renders (results kept between frames).
    pub(crate) effects: Effects,
}

/// PCI vendor id of Intel GPUs.
const INTEL: u32 = 0x8086;

/// wgpu 30's Vulkan backend makes older Intel Windows drivers (`igvk64.dll`, e.g. HD Graphics
/// 530 / UHD 620 / UHD 630) crash with an access violation inside `request_device`: it creates
/// a descriptor pool with no pool sizes for an empty bind group layout (gfx-rs/wgpu#9845,
/// #11112). The same GPUs work through DX12, so with `Auto` that is used instead.
fn avoid_vulkan(info: &wgpu::AdapterInfo, backend: BackendChoice) -> bool {
    backend == BackendChoice::Auto && info.backend == wgpu::Backend::Vulkan && info.vendor == INTEL
}

/// The same GPU as `adapter` through DX12, if the instance has it (and it can present to `surface`).
fn dx12_twin(instance: &wgpu::Instance, adapter: &wgpu::Adapter, surface: Option<&wgpu::Surface<'_>>) -> Option<wgpu::Adapter> {
    let info = adapter.get_info();
    pollster::block_on(instance.enumerate_adapters(wgpu::Backends::DX12)).into_iter().find(|a| {
        let i = a.get_info();
        i.vendor == info.vendor && i.device == info.device && surface.is_none_or(|s| a.is_surface_supported(s))
    })
}

/// vello's GPU pipeline stages crash Microsoft's software adapter (WARP, "Microsoft Basic
/// Render Driver") with an access violation in `d3d10warp.dll` while the work executes; with
/// its CPU stages (only fine rasterisation left on the device) WARP renders correctly.
fn needs_cpu_stages(info: &wgpu::AdapterInfo) -> bool {
    info.backend == wgpu::Backend::Dx12 && info.device_type == wgpu::DeviceType::Cpu
}

/// Picks the adapter (see `first_adapter`) and opens the device. Returns the adapter and
/// whether it came from the software fallback request.
fn open_device(
    instance: &wgpu::Instance,
    backend: BackendChoice,
    surface: Option<&wgpu::Surface<'_>>,
) -> Result<(wgpu::Adapter, bool, wgpu::Device, wgpu::Queue), RenderError> {
    // The browser cannot block on the GPU: it opens the window's device with `Renderer::new_web`.
    if cfg!(target_arch = "wasm32") {
        return Err(RenderError::Device("the browser has no off-screen device; draw with the window's".into()));
    }
    // First the requested backend(s) with a real GPU; if none, once more allowing a software
    // adapter (e.g. WARP on Windows) so the app still starts on machines without a usable GPU.
    let (mut adapter, fallback) = first_adapter(|force_fallback_adapter| {
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter,
            compatible_surface: surface,
            ..Default::default()
        }))
        .ok()
    })
    .ok_or(RenderError::NoAdapter(backend))?;
    if cfg!(windows) && avoid_vulkan(&adapter.get_info(), backend) {
        if let Some(dx12) = dx12_twin(instance, &adapter, surface) {
            adapter = dx12;
        }
    }
    let wanted = wgpu::Features::CLEAR_TEXTURE | wgpu::Features::PIPELINE_CACHE;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("rf"),
        required_features: adapter.features() & wanted,
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .map_err(|e| RenderError::Device(e.to_string()))?;
    Ok((adapter, fallback, device, queue))
}

/// Opens the GPU device the app would use, without a window: for drawing off-screen with
/// other wgpu renderers (e.g. the UI).
pub fn offscreen_device(backend: BackendChoice) -> Result<(wgpu::Device, wgpu::Queue), RenderError> {
    let (_, _, device, queue) = open_device(&instance(backend, None), backend, None)?;
    Ok((device, queue))
}

impl Gpu {
    fn new(
        instance: &wgpu::Instance,
        backend: BackendChoice,
        surface: Option<&wgpu::Surface<'_>>,
    ) -> Result<Self, RenderError> {
        let (adapter, fallback, device, queue) = open_device(instance, backend, surface)?;
        Self::with_device(adapter, fallback, device, queue)
    }

    /// vello on an opened device.
    fn with_device(adapter: wgpu::Adapter, fallback: bool, device: wgpu::Device, queue: wgpu::Queue) -> Result<Self, RenderError> {
        let vello = vello::Renderer::new(
            &device,
            RendererOptions {
                use_cpu: needs_cpu_stages(&adapter.get_info()),
                antialiasing_support: AaSupport::area_only(),
                num_init_threads: None,
                pipeline_cache: None,
            },
        )
        .map_err(|e| RenderError::Vello(e.to_string()))?;
        Ok(Self { adapter, fallback, device, queue, vello, effects: Effects::default() })
    }

    /// A device without a window, for tests.
    #[cfg(test)]
    pub(crate) fn headless() -> Result<Self, RenderError> {
        Self::new(&instance(BackendChoice::Auto, None), BackendChoice::Auto, None)
    }

    /// `headless` with vello's CPU stages (as on WARP), for tests.
    #[cfg(test)]
    pub(crate) fn headless_with_cpu_stages() -> Result<Self, RenderError> {
        let mut gpu = Self::headless()?;
        let options = RendererOptions { use_cpu: true, antialiasing_support: AaSupport::area_only(), num_init_threads: None, pipeline_cache: None };
        gpu.vello = vello::Renderer::new(&gpu.device, options).map_err(|e| RenderError::Vello(e.to_string()))?;
        Ok(gpu)
    }

    /// Storage texture vello renders into (it cannot write to most surface textures directly).
    pub(crate) fn target(&self, width: u32, height: u32, usage: wgpu::TextureUsages) -> wgpu::Texture {
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("rf target"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::STORAGE_BINDING | usage,
            view_formats: &[],
        })
    }

    /// Renders `scene`, with the off-screen effects this thread recorded while building it.
    pub(crate) fn render(
        &mut self,
        scene: &Scene,
        view: &wgpu::TextureView,
        width: u32,
        height: u32,
        background: Color,
    ) -> Result<(), RenderError> {
        self.effects.prepare(&self.device, &self.queue, &mut self.vello)?;
        let params = RenderParams {
            base_color: background,
            width,
            height,
            antialiasing_method: AaConfig::Area,
        };
        self.vello
            .render_to_texture(&self.device, &self.queue, scene, view, &params)
            .map_err(|e| RenderError::Vello(e.to_string()))
    }
}

fn instance(backend: BackendChoice, window: Option<Arc<dyn SurfaceWindow>>) -> wgpu::Instance {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = backend.backends();
    // The GL backend on Linux needs the display; other backends ignore it.
    desc.display = window.map(|w| Box::new(w) as _);
    wgpu::Instance::new(desc)
}

/// What `Renderer::render_with`'s callback may draw with: the current surface texture's view.
pub struct FrameTarget<'a> {
    pub device: &'a wgpu::Device,
    pub queue: &'a wgpu::Queue,
    pub encoder: &'a mut wgpu::CommandEncoder,
    pub view: &'a wgpu::TextureView,
    /// Physical pixels.
    pub size: (u32, u32),
}

/// Owns the GPU device, the vello renderer and the window surface.
pub struct Renderer {
    window: Arc<dyn SurfaceWindow>,
    instance: wgpu::Instance,
    gpu: Gpu,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    target: wgpu::Texture,
    target_view: wgpu::TextureView,
    blitter: wgpu::util::TextureBlitter,
    /// Colour-blindness preview: replaces the blit while on.
    filter: Option<Filter>,
}

impl Renderer {
    /// `width`/`height` are the window's physical size in pixels.
    pub fn new(
        window: Arc<dyn SurfaceWindow>,
        width: u32,
        height: u32,
        backend: BackendChoice,
    ) -> Result<Self, RenderError> {
        let instance = instance(backend, Some(window.clone()));
        let surface = instance
            .create_surface(window.clone())
            .map_err(|e| RenderError::Surface(e.to_string()))?;
        let gpu = Gpu::new(&instance, backend, Some(&surface))?;
        Self::with_gpu(window, instance, surface, gpu, width, height)
    }

    /// The browser build: WebGPU only (vello needs compute shaders, which WebGL lacks),
    /// opened without blocking. `window` is the page's canvas.
    #[cfg(target_arch = "wasm32")]
    pub async fn new_web(window: Arc<dyn SurfaceWindow>, width: u32, height: u32) -> Result<Self, RenderError> {
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::BROWSER_WEBGPU;
        let instance = wgpu::Instance::new(desc);
        let surface = instance.create_surface(window.clone()).map_err(|e| RenderError::Surface(e.to_string()))?;
        let options = wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, compatible_surface: Some(&surface), ..Default::default() };
        let adapter = instance.request_adapter(&options).await.map_err(|_| RenderError::Device("the browser offered no WebGPU adapter".into()))?;
        let wanted = wgpu::Features::CLEAR_TEXTURE;
        let desc = wgpu::DeviceDescriptor { label: Some("rf"), required_features: adapter.features() & wanted, required_limits: adapter.limits(), ..Default::default() };
        let (device, queue) = adapter.request_device(&desc).await.map_err(|e| RenderError::Device(e.to_string()))?;
        let gpu = Gpu::with_device(adapter, false, device, queue)?;
        Self::with_gpu(window, instance, surface, gpu, width, height)
    }

    /// Configures `surface` for `gpu` (the rest of `new`).
    fn with_gpu(window: Arc<dyn SurfaceWindow>, instance: wgpu::Instance, surface: wgpu::Surface<'static>, gpu: Gpu, width: u32, height: u32) -> Result<Self, RenderError> {
        let caps = surface.get_capabilities(&gpu.adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| matches!(f, wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm))
            .ok_or_else(|| {
                RenderError::Surface(format!("no supported 8-bit RGBA surface format in {:?}", caps.formats))
            })?;
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: width.max(1),
            height: height.max(1),
            present_mode: wgpu::PresentMode::AutoVsync,
            desired_maximum_frame_latency: 2,
            alpha_mode: wgpu::CompositeAlphaMode::Auto,
            view_formats: vec![],
            color_space: wgpu::SurfaceColorSpace::Auto,
        };
        let target = gpu.target(config.width, config.height, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC);
        let target_view = target.create_view(&Default::default());
        let blitter = wgpu::util::TextureBlitter::new(&gpu.device, format);
        surface.configure(&gpu.device, &config);
        Ok(Self { window, instance, gpu, surface, config, target, target_view, blitter, filter: None })
    }

    /// Shows the canvas as seen with a colour-vision deficiency (`None`: as it is). What
    /// `render_with`'s callback draws is not affected.
    pub fn set_colour_vision(&mut self, kind: Option<ColourVision>) {
        if self.filter.as_ref().map(|f| f.kind) != kind {
            self.filter = kind.map(|k| Filter::new(&self.gpu.device, self.config.format, k));
        }
    }

    /// The canvas colour at physical pixel (`x`, `y`) of the last frame: the scene only,
    /// without what `render_with`'s callback drew on top. `None` outside the surface or when
    /// it cannot be read.
    pub fn read_pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        // The browser cannot wait for the GPU (`read_pixel_then`).
        if cfg!(target_arch = "wasm32") || x >= self.config.width || y >= self.config.height {
            return None;
        }
        let px = read_region(&self.gpu.device, &self.gpu.queue, &self.target, (x, y), (1, 1)).ok()?;
        px.first_chunk().copied()
    }

    /// Human-readable adapter description, e.g. for a startup log line.
    pub fn adapter_info(&self) -> String {
        let i = self.gpu.adapter.get_info();
        let kind = if self.gpu.fallback { ", software fallback adapter" } else { "" };
        format!("{} ({:?}{kind})", i.name, i.backend)
    }

    /// Call on window resize. A zero size (minimised window) is ignored.
    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 || (width, height) == (self.config.width, self.config.height) {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.target = self.gpu.target(width, height, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC);
        self.target_view = self.target.create_view(&Default::default());
        self.surface.configure(&self.gpu.device, &self.config);
    }

    /// Recreates the surface from the window, for when the old one was lost.
    fn recreate_surface(&mut self) -> Result<(), RenderError> {
        self.surface = self
            .instance
            .create_surface(self.window.clone())
            .map_err(|e| RenderError::Surface(e.to_string()))?;
        self.surface.configure(&self.gpu.device, &self.config);
        Ok(())
    }

    fn acquire(&mut self) -> Result<Option<wgpu::SurfaceTexture>, RenderError> {
        use wgpu::CurrentSurfaceTexture as T;
        for _ in 0..2 {
            match self.surface.get_current_texture() {
                T::Success(frame) => return Ok(Some(frame)),
                T::Suboptimal(frame) => {
                    // Usable this frame; reconfigure so the next one matches.
                    drop(frame);
                    self.surface.configure(&self.gpu.device, &self.config);
                }
                T::Timeout | T::Occluded => return Ok(None),
                T::Outdated => self.surface.configure(&self.gpu.device, &self.config),
                T::Lost => self.recreate_surface()?,
                T::Validation => {
                    return Err(RenderError::Surface("validation error acquiring the next frame".into()))
                }
            }
        }
        Err(RenderError::Surface("surface stayed outdated after reconfiguring".into()))
    }

    /// The device, for creating resources that draw onto the window (e.g. a UI renderer).
    pub fn device(&self) -> &wgpu::Device {
        &self.gpu.device
    }

    /// Format of the window surface textures that `render_with`'s callback draws onto.
    pub fn surface_format(&self) -> wgpu::TextureFormat {
        self.config.format
    }

    /// Physical size of the surface in pixels.
    pub fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    /// Renders `scene` to the window. Skips silently when the window is occluded.
    pub fn render(&mut self, scene: &Scene, background: Color) -> Result<(), RenderError> {
        self.render_with(scene, background, |_| Vec::new())
    }

    /// Like `render`, then lets `on_top` record more drawing onto the surface texture (after
    /// the scene is blitted, before the frame is presented), e.g. a UI pass with `LoadOp::Load`.
    /// Command buffers it returns are submitted before its own encoder's commands.
    pub fn render_with(
        &mut self,
        scene: &Scene,
        background: Color,
        on_top: impl FnOnce(FrameTarget<'_>) -> Vec<wgpu::CommandBuffer>,
    ) -> Result<(), RenderError> {
        let Some(frame) = self.acquire()? else {
            return Ok(());
        };
        let (w, h) = (self.config.width, self.config.height);
        self.gpu.render(scene, &self.target_view, w, h, background)?;
        let surface_view = frame.texture.create_view(&Default::default());
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        match &self.filter {
            Some(f) => f.draw(&self.gpu.device, &mut encoder, &self.target_view, &surface_view),
            None => self.blitter.copy(&self.gpu.device, &mut encoder, &self.target_view, &surface_view),
        }
        let extra = on_top(FrameTarget {
            device: &self.gpu.device,
            queue: &self.gpu.queue,
            encoder: &mut encoder,
            view: &surface_view,
            size: (w, h),
        });
        self.gpu.queue.submit(extra.into_iter().chain([encoder.finish()]));
        self.gpu.queue.present(frame);
        Ok(())
    }
}

impl Renderer {
    /// The browser's `render_offscreen`: renders `scene` (build it right before: its effects
    /// are kept per thread) on the window's device and calls `done` with tightly packed
    /// RGBA8 rows once the GPU has copied them back (a later event; the browser cannot wait).
    #[cfg(target_arch = "wasm32")]
    pub fn render_offscreen_then(&mut self, scene: &Scene, width: u32, height: u32, background: Color, done: impl FnOnce(Result<Vec<u8>, RenderError>) + 'static) {
        let target = self.gpu.target(width, height, wgpu::TextureUsages::COPY_SRC);
        if let Err(e) = self.gpu.render(scene, &target.create_view(&Default::default()), width, height, background) {
            return done(Err(e));
        }
        read_then(&self.gpu, &target, (0, 0), (width, height), done);
    }

    /// The browser's `read_pixel`: `done` gets the pixel in a later event.
    #[cfg(target_arch = "wasm32")]
    pub fn read_pixel_then(&self, x: u32, y: u32, done: impl FnOnce(Option<[u8; 4]>) + 'static) {
        if x >= self.config.width || y >= self.config.height {
            return done(None);
        }
        read_then(&self.gpu, &self.target, (x, y), (1, 1), |px| done(px.ok().and_then(|p| p.first_chunk().copied())));
    }
}

/// `read_region` without waiting (for the browser): `done` gets the rows once they are mapped.
#[cfg(target_arch = "wasm32")]
fn read_then(gpu: &Gpu, target: &wgpu::Texture, origin: (u32, u32), size: (u32, u32), done: impl FnOnce(Result<Vec<u8>, RenderError>) + 'static) {
    let (buffer, padded) = copy_out(&gpu.device, &gpu.queue, target, origin, size);
    let mapped = buffer.clone();
    buffer.map_async(wgpu::MapMode::Read, .., move |r| {
        let rows = r.map_err(|e| RenderError::Device(e.to_string())).and_then(|()| {
            let data = mapped.get_mapped_range(..).map_err(|e| RenderError::Device(e.to_string()))?;
            Ok(unpad(&data, size.0, size.1, padded))
        });
        done(rows);
    });
}

/// Renders `scene` without a window and returns tightly packed RGBA8 rows.
pub fn render_offscreen(
    backend: BackendChoice,
    scene: &Scene,
    width: u32,
    height: u32,
    background: Color,
) -> Result<Vec<u8>, RenderError> {
    let instance = instance(backend, None);
    let mut gpu = Gpu::new(&instance, backend, None)?;
    let target = gpu.target(width, height, wgpu::TextureUsages::COPY_SRC);
    let view = target.create_view(&Default::default());
    gpu.render(scene, &view, width, height, background)?;
    read_back(&gpu.device, &gpu.queue, &target)
}

/// Tightly packed RGBA8 rows of `target` (which needs `COPY_SRC`), after all submitted work.
pub(crate) fn read_back(device: &wgpu::Device, queue: &wgpu::Queue, target: &wgpu::Texture) -> Result<Vec<u8>, RenderError> {
    read_region(device, queue, target, (0, 0), (target.width(), target.height()))
}

/// `read_back` of the `size` block whose top-left pixel is `origin` (both inside `target`).
pub(crate) fn read_region(device: &wgpu::Device, queue: &wgpu::Queue, target: &wgpu::Texture, origin: (u32, u32), size: (u32, u32)) -> Result<Vec<u8>, RenderError> {
    let (buffer, padded) = copy_out(device, queue, target, origin, size);
    let (tx, rx) = std::sync::mpsc::channel();
    buffer.map_async(wgpu::MapMode::Read, .., move |r| {
        let _ = tx.send(r);
    });
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|e| RenderError::Device(e.to_string()))?;
    rx.recv()
        .map_err(|e| RenderError::Device(e.to_string()))?
        .map_err(|e| RenderError::Device(e.to_string()))?;
    let data = buffer
        .get_mapped_range(..)
        .map_err(|e| RenderError::Device(e.to_string()))?;
    Ok(unpad(&data, size.0, size.1, padded))
}

/// Submits a copy of the `size` block of `target` at `origin` into a new mappable buffer;
/// returns it and its row pitch in bytes.
fn copy_out(device: &wgpu::Device, queue: &wgpu::Queue, target: &wgpu::Texture, origin: (u32, u32), size: (u32, u32)) -> (wgpu::Buffer, u32) {
    let (width, height) = size;
    let row = width * 4;
    let padded = row.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("rf readback"),
        size: u64::from(padded * height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo { origin: wgpu::Origin3d { x: origin.0, y: origin.1, z: 0 }, ..target.as_image_copy() },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: None,
            },
        },
        wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
    );
    queue.submit([encoder.finish()]);
    (buffer, padded)
}

/// Tightly packed rows of a `width` × `height` RGBA8 copy whose rows are `padded` bytes apart.
fn unpad(data: &[u8], width: u32, height: u32, padded: u32) -> Vec<u8> {
    let row = width as usize * 4;
    let mut out = Vec::with_capacity(row * height as usize);
    for y in 0..height as usize {
        let start = y * padded as usize;
        out.extend_from_slice(&data[start..start + row]);
    }
    out
}

#[cfg(test)]
mod read_tests {
    use super::*;
    use vello::kurbo::{Affine, Rect};
    use vello::peniko::Fill;

    #[test]
    fn one_pixel_is_read_from_where_it_was_drawn() {
        let mut gpu = match Gpu::headless() {
            Ok(g) => g,
            Err(RenderError::NoAdapter(_)) => return println!("SKIPPED: no GPU adapter; pixel read-back check not run"),
            Err(e) => panic!("{e}"),
        };
        let target = gpu.target(64, 32, wgpu::TextureUsages::COPY_SRC);
        let mut scene = Scene::new();
        scene.fill(Fill::NonZero, Affine::IDENTITY, Color::from_rgb8(10, 200, 30), None, &Rect::new(40.0, 8.0, 48.0, 16.0));
        gpu.render(&scene, &target.create_view(&Default::default()), 64, 32, Color::WHITE).unwrap();
        let px = |x, y| read_region(&gpu.device, &gpu.queue, &target, (x, y), (1, 1)).unwrap();
        assert_eq!(px(44, 12), [10, 200, 30, 255]);
        assert_eq!(px(2, 2), [255, 255, 255, 255]);
    }
}

#[cfg(test)]
mod adapter_tests {
    use super::{avoid_vulkan, first_adapter, needs_cpu_stages, BackendChoice};
    use vello::wgpu::{AdapterInfo, Backend, DeviceType};

    fn info(name: &str, vendor: u32, device_type: DeviceType, backend: Backend) -> AdapterInfo {
        AdapterInfo {
            name: name.into(),
            vendor,
            device: 0,
            device_type,
            device_pci_bus_id: String::new(),
            driver: String::new(),
            driver_info: String::new(),
            backend,
            subgroup_min_size: 4,
            subgroup_max_size: 4,
            transient_saves_memory: None,
            limit_bucket: None,
        }
    }

    #[test]
    fn intel_vulkan_is_avoided_only_when_the_backend_is_left_to_us() {
        let intel_vk = info("Intel(R) HD Graphics 530", 0x8086, DeviceType::IntegratedGpu, Backend::Vulkan);
        assert!(avoid_vulkan(&intel_vk, BackendChoice::Auto));
        assert!(!avoid_vulkan(&intel_vk, BackendChoice::Vulkan));
        let nvidia_vk = info("NVIDIA GeForce GTX 1060", 0x10de, DeviceType::DiscreteGpu, Backend::Vulkan);
        assert!(!avoid_vulkan(&nvidia_vk, BackendChoice::Auto));
        let intel_dx12 = info("Intel(R) HD Graphics 530", 0x8086, DeviceType::IntegratedGpu, Backend::Dx12);
        assert!(!avoid_vulkan(&intel_dx12, BackendChoice::Auto));
    }

    #[test]
    fn only_warp_gets_vellos_cpu_stages() {
        assert!(needs_cpu_stages(&info("Microsoft Basic Render Driver", 0x1414, DeviceType::Cpu, Backend::Dx12)));
        // llvmpipe (Linux software GL) keeps the GPU stages, which work there.
        assert!(!needs_cpu_stages(&info("llvmpipe", 0x10005, DeviceType::Cpu, Backend::Gl)));
        assert!(!needs_cpu_stages(&info("NVIDIA GeForce GTX 1060", 0x10de, DeviceType::DiscreteGpu, Backend::Dx12)));
    }

    #[test]
    fn real_gpu_is_preferred_and_fallback_is_not_asked_for() {
        let mut asked = Vec::new();
        let got = first_adapter(|f| {
            asked.push(f);
            Some("gpu")
        });
        assert_eq!(got, Some(("gpu", false)));
        assert_eq!(asked, [false]);
    }

    #[test]
    fn falls_back_once_then_gives_up() {
        let got = first_adapter(|f| f.then_some("warp"));
        assert_eq!(got, Some(("warp", true)));
        let mut asked = Vec::new();
        let none: Option<(u8, bool)> = first_adapter(|f| {
            asked.push(f);
            None
        });
        assert_eq!(none, None);
        assert_eq!(asked, [false, true]);
    }
}
