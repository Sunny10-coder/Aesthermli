//! Glass compositor: one wgpu pipeline (Direct3D 12 on Windows) plus a CPU
//! reference path for machines without a GPU.
//!
//! `snapshot` renders the launcher frame to a PNG. On this Linux CI box there is
//! no GPU driver, so it exercises the reference path; on Windows the same call
//! runs the WGSL shader through D3D12. Both write the same composition.
//!
//! `snapshot_with_ui` paints the interactive surface on top: query, caret and
//! result rows, laid out by `aether-ui` and rasterised by `fontdue`.

pub mod paint;
pub mod surface;
pub mod surfaces;
pub mod system;
pub mod text;
pub mod ui;

use aether_core::{Rgba, Tokens};
use paint::{Canvas, Faces};
use text::Typeface;
use ui::SurfaceLayout;

use aether_glass::optics::Rect;
use aether_glass::reference::{backdrop, Frame};
use aether_glass::shader::{GlassUniform, WGSL};
use aether_glass::MaterialId;
use std::fmt;
use std::io::BufWriter;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub enum RendererError {
    Io(std::io::Error),
    Encoded(png::EncodingError),
    Gpu(String),
    Readback(String),
}

impl fmt::Display for RendererError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RendererError::Io(e) => write!(f, "snapshot io error: {e}"),
            RendererError::Encoded(e) => write!(f, "png encode error: {e}"),
            RendererError::Gpu(e) => write!(f, "gpu error: {e}"),
            RendererError::Readback(e) => write!(f, "gpu readback error: {e}"),
        }
    }
}

impl std::error::Error for RendererError {}

impl From<std::io::Error> for RendererError {
    fn from(e: std::io::Error) -> Self {
        RendererError::Io(e)
    }
}

impl From<png::EncodingError> for RendererError {
    fn from(e: png::EncodingError) -> Self {
        RendererError::Encoded(e)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    Gpu,
    Cpu,
}

impl Backend {
    pub fn as_str(self) -> &'static str {
        match self {
            Backend::Gpu => "gpu",
            Backend::Cpu => "cpu-reference",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendPolicy {
    /// Use the GPU when one exists, otherwise the reference rasterizer.
    Auto,
    /// Always use the deterministic CPU rasterizer (CI, golden images).
    Cpu,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub width: u32,
    pub height: u32,
    pub backend: Backend,
    pub path: PathBuf,
    pub bytes: u64,
    /// Non-fatal note, e.g. why the GPU path was skipped.
    pub note: Option<String>,
}

/// Renders one glass frame and writes it as an RGBA PNG.
pub fn snapshot(
    frame: &Frame,
    material: MaterialId,
    tokens: &Tokens,
    path: &Path,
    policy: BackendPolicy,
) -> Result<Snapshot, RendererError> {
    let (rgba, backend, note) = match policy {
        BackendPolicy::Cpu => (render_cpu(frame, material), Backend::Cpu, None),
        BackendPolicy::Auto => match render_gpu(frame, material, tokens) {
            Ok(pixels) => (pixels, Backend::Gpu, None),
            Err(e) => (
                render_cpu(frame, material),
                Backend::Cpu,
                Some(format!("gpu unavailable: {e}")),
            ),
        },
    };
    write_png(path, frame.width, frame.height, &rgba)?;
    let bytes = std::fs::metadata(path)?.len();
    Ok(Snapshot {
        width: frame.width,
        height: frame.height,
        backend,
        path: path.to_path_buf(),
        bytes,
        note,
    })
}

/// The system typeface at every size the surface paints.
pub struct SurfaceFace {
    pub typeface: Typeface,
    pub faces: Faces,
}

impl SurfaceFace {
    /// Loads the machine's UI face. `None` when no font exists, so the caller can
    /// still render chrome-only frames instead of failing.
    pub fn system(tokens: &Tokens) -> Option<SurfaceFace> {
        let typeface = Typeface::system()?;
        let faces = Faces::new(&typeface, tokens);
        Some(SurfaceFace { typeface, faces })
    }

    pub fn name(&self) -> &str {
        self.typeface.name()
    }
}

/// Renders the glass frame, paints the interactive surface on top, writes a PNG.
pub fn snapshot_with_ui(
    frame: &Frame,
    ui: &aether_ui::ShellFrame,
    face: Option<&SurfaceFace>,
    material: MaterialId,
    tokens: &Tokens,
    path: &Path,
    policy: BackendPolicy,
) -> Result<Snapshot, RendererError> {
    let (mut rgba, backend, note) = match policy {
        BackendPolicy::Cpu => (render_cpu(frame, material), Backend::Cpu, None),
        BackendPolicy::Auto => match render_gpu(frame, material, tokens) {
            Ok(pixels) => (pixels, Backend::Gpu, None),
            Err(e) => (
                render_cpu(frame, material),
                Backend::Cpu,
                Some(format!("gpu unavailable: {e}")),
            ),
        },
    };
    let panel = paint::Rect::new(frame.panel.x, frame.panel.y, frame.panel.w, frame.panel.h);
    let layout = SurfaceLayout::for_panel(panel);
    {
        let mut canvas = Canvas::new(frame.width, frame.height, &mut rgba);
        ui::compose(&mut canvas, &layout, ui, tokens, face.map(|f| &f.faces));
    }
    write_png(path, frame.width, frame.height, &rgba)?;
    let bytes = std::fs::metadata(path)?.len();
    Ok(Snapshot {
        width: frame.width,
        height: frame.height,
        backend,
        path: path.to_path_buf(),
        bytes,
        note,
    })
}

/// Renders the ambient layer — dock, notch, widgets — over the glass backdrop.
///
/// Every surface is optional, so one function serves `--surface dock`,
/// `--surface notch` and the combined desktop shot.
#[allow(clippy::too_many_arguments)]
pub fn snapshot_ambient(
    frame: &Frame,
    dock: Option<&aether_dock::DockModel>,
    notch: Option<&aether_notch::Notch>,
    widgets: Option<&aether_widgets::Engine>,
    face: Option<&SurfaceFace>,
    tokens: &Tokens,
    path: &Path,
) -> Result<Snapshot, RendererError> {
    // Ambient surfaces sit on the desktop, so the frame is the wallpaper, not a
    // glass panel: the dock and notch bring their own glass.
    let mut rgba = backdrop_rgba(frame);
    {
        let mut canvas = Canvas::new(frame.width, frame.height, &mut rgba);
        let faces = face.map(|f| &f.faces);
        if let Some(notch) = notch {
            surfaces::notch(&mut canvas, frame.width as f32, notch, tokens, faces);
        }
        if let Some(dock) = dock {
            let area = paint::Rect::new(0.0, 0.0, frame.width as f32, frame.height as f32);
            surfaces::dock(&mut canvas, area, dock, tokens, faces);
        }
        if let Some(engine) = widgets {
            let board = paint::Rect::new(
                80.0,
                120.0,
                (frame.width as f32 - 160.0).min(520.0),
                frame.height as f32 - 240.0,
            );
            surfaces::widgets(&mut canvas, board, engine, tokens, faces);
        }
    }
    write_png(path, frame.width, frame.height, &rgba)?;
    let bytes = std::fs::metadata(path)?.len();
    Ok(Snapshot {
        width: frame.width,
        height: frame.height,
        backend: Backend::Cpu,
        path: path.to_path_buf(),
        bytes,
        note: Some("ambient surfaces over the desktop backdrop".into()),
    })
}

/// Renders one system surface — task manager, snap hint or settings — over the
/// desktop backdrop.
#[allow(clippy::too_many_arguments)]
pub fn snapshot_system(
    frame: &Frame,
    what: &str,
    manager: Option<&aether_processes::TaskManager>,
    preview: Option<&aether_settings::Preview>,
    profiles: &[&str],
    active: Option<&str>,
    face: Option<&SurfaceFace>,
    tokens: &Tokens,
    path: &Path,
) -> Result<Snapshot, RendererError> {
    let mut rgba = backdrop_rgba(frame);
    {
        let mut canvas = Canvas::new(frame.width, frame.height, &mut rgba);
        let faces = face.map(|f| &f.faces);
        let area = paint::Rect::new(0.0, 0.0, frame.width as f32, frame.height as f32);
        match what {
            "tasks" => {
                let sheet =
                    paint::Rect::new(area.w * 0.12, area.h * 0.10, area.w * 0.76, area.h * 0.80);
                if let Some(manager) = manager {
                    system::tasks(&mut canvas, sheet, manager, tokens, faces);
                }
            }
            "snap" => {
                system::snap_hint(
                    &mut canvas,
                    area,
                    aether_wm::SnapLayout::Quarters,
                    Some(1),
                    tokens,
                );
            }
            "settings" => {
                let sheet =
                    paint::Rect::new(area.w * 0.16, area.h * 0.12, area.w * 0.68, area.h * 0.72);
                if let Some(preview) = preview {
                    system::settings(&mut canvas, sheet, preview, profiles, active, tokens, faces);
                }
            }
            other => {
                return Err(RendererError::Io(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!("unknown system surface {other}"),
                )))
            }
        }
    }
    write_png(path, frame.width, frame.height, &rgba)?;
    let bytes = std::fs::metadata(path)?.len();
    Ok(Snapshot {
        width: frame.width,
        height: frame.height,
        backend: Backend::Cpu,
        path: path.to_path_buf(),
        bytes,
        note: None,
    })
}

/// The deterministic CPU path: same optics, no driver.
pub fn render_cpu(frame: &Frame, material: MaterialId) -> Vec<u8> {
    let rgb = aether_glass::reference::render(frame, material);
    rgba_from_rgb(&rgb)
}

fn rgba_from_rgb(rgb: &[u8]) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(rgb.len() / 3 * 4);
    for px in rgb.chunks(3) {
        rgba.extend_from_slice(px);
        rgba.push(255);
    }
    rgba
}

fn write_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), RendererError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = std::fs::File::create(path)?;
    let writer = BufWriter::new(file);
    let mut encoder = png::Encoder::new(writer, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Default);
    let mut header = encoder.write_header()?;
    header.write_image_data(rgba)?;
    Ok(())
}

/// Builds the backdrop texture bytes (RGBA8, sRGB) for the GPU pass.
fn backdrop_rgba(frame: &Frame) -> Vec<u8> {
    let mut rgba = Vec::with_capacity((frame.width * frame.height * 4) as usize);
    for y in 0..frame.height {
        for x in 0..frame.width {
            let c: Rgba = backdrop(frame, x as f32 + 0.5, y as f32 + 0.5);
            rgba.push((c.r.clamp(0.0, 1.0) * 255.0).round() as u8);
            rgba.push((c.g.clamp(0.0, 1.0) * 255.0).round() as u8);
            rgba.push((c.b.clamp(0.0, 1.0) * 255.0).round() as u8);
            rgba.push(255);
        }
    }
    rgba
}

fn render_gpu(
    frame: &Frame,
    material: MaterialId,
    tokens: &Tokens,
) -> Result<Vec<u8>, RendererError> {
    use wgpu::util::DeviceExt;

    let width = frame.width.max(1);
    let height = frame.height.max(1);
    let size = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };

    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::default());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::LowPower,
        compatible_surface: None,
        force_fallback_adapter: false,
    }))
    .ok_or_else(|| RendererError::Gpu("no compatible adapter".into()))?;

    let (device, queue) = pollster::block_on(adapter.request_device(
        &wgpu::DeviceDescriptor {
            label: Some("aether-glass"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            memory_hints: wgpu::MemoryHints::Performance,
        },
        None,
    ))
    .map_err(|e| RendererError::Gpu(e.to_string()))?;

    let backdrop_bytes = backdrop_rgba(frame);
    let backdrop_texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("aether-backdrop"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::ImageCopyTexture {
            texture: &backdrop_texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &backdrop_bytes,
        wgpu::ImageDataLayout {
            offset: 0,
            bytes_per_row: Some(4 * width),
            rows_per_image: Some(height),
        },
        size,
    );

    let target_texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("aether-target"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let target_view = target_texture.create_view(&wgpu::TextureViewDescriptor::default());
    let backdrop_view = backdrop_texture.create_view(&wgpu::TextureViewDescriptor::default());

    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("aether-linear"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });

    let uniform = GlassUniform::new(
        width,
        height,
        frame.panel,
        &material.spec(),
        tokens,
        tokens.accent,
        frame.time,
    );
    let uniform_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("aether-glass-uniform"),
        contents: uniform.bytes(),
        usage: wgpu::BufferUsages::UNIFORM,
    });

    let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("aether-glass-bindings"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(
                        std::mem::size_of::<GlassUniform>() as u64
                    ),
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    });

    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("aether-glass-bind-group"),
        layout: &bind_group_layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&backdrop_view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(&sampler),
            },
        ],
    });

    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("aether-glass.wgsl"),
        source: wgpu::ShaderSource::Wgsl(WGSL.into()),
    });

    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("aether-glass-layout"),
        bind_group_layouts: &[&bind_group_layout],
        push_constant_ranges: &[],
    });

    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("aether-glass-pipeline"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: "vs_main",
            buffers: &[],
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: "fs_main",
            targets: &[Some(wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: Default::default(),
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview: None,
        cache: None,
    });

    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("aether-glass-encoder"),
    });
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("aether-glass-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target_view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.draw(0..3, 0..1);
    }

    let unpadded = 4 * width;
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let padded = unpadded.div_ceil(align) * align;
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("aether-readback"),
        size: (padded as u64) * (height as u64),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    encoder.copy_texture_to_buffer(
        wgpu::ImageCopyTexture {
            texture: &target_texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::ImageCopyBuffer {
            buffer: &readback,
            layout: wgpu::ImageDataLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(height),
            },
        },
        size,
    );

    queue.submit(Some(encoder.finish()));

    let slice = readback.slice(..);
    let (sender, receiver) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        let _ = sender.send(result);
    });
    device.poll(wgpu::Maintain::Wait);
    match receiver.recv() {
        Ok(Ok(())) => {}
        Ok(Err(e)) => return Err(RendererError::Readback(e.to_string())),
        Err(e) => return Err(RendererError::Readback(e.to_string())),
    }

    let mapped = slice.get_mapped_range();
    let mut rgba = Vec::with_capacity((unpadded as usize) * height as usize);
    for row in 0..height as usize {
        let start = row * padded as usize;
        let end = start + unpadded as usize;
        rgba.extend_from_slice(&mapped[start..end]);
    }
    drop(mapped);
    readback.unmap();
    Ok(rgba)
}

/// Panel geometry for a launcher surface at a given window size.
pub fn launcher_frame(width: u32, height: u32) -> Frame {
    Frame::launcher(width, height)
}

/// Convenience used by tests and the settings preview.
pub fn panel_rect(frame: &Frame) -> Rect {
    frame.panel
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_snapshot_writes_a_readable_png() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("frame.png");
        let frame = Frame::launcher(320, 200);
        let snap = snapshot(
            &frame,
            MaterialId::LiquidGlass,
            &Tokens::default(),
            &path,
            BackendPolicy::Cpu,
        )
        .unwrap();
        assert_eq!(snap.backend, Backend::Cpu);
        assert_eq!((snap.width, snap.height), (320, 200));
        assert!(snap.bytes > 1024);

        let decoder = png::Decoder::new(std::fs::File::open(&path).unwrap());
        let mut reader = decoder.read_info().unwrap();
        let mut buf = vec![0u8; reader.output_buffer_size()];
        let info = reader.next_frame(&mut buf).unwrap();
        assert_eq!((info.width, info.height), (320, 200));
        let unique: std::collections::HashSet<u8> = buf.iter().copied().collect();
        assert!(unique.len() > 8, "image should not be a flat fill");
    }

    #[test]
    fn auto_policy_produces_an_image_and_names_its_backend() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("auto.png");
        let frame = Frame::launcher(160, 100);
        let snap = snapshot(
            &frame,
            MaterialId::CrystalClear,
            &Tokens::default(),
            &path,
            BackendPolicy::Auto,
        )
        .unwrap();
        assert!(path.exists());
        assert!(matches!(snap.backend, Backend::Gpu | Backend::Cpu));
        // On a machine without a GPU the note explains the fallback.
        if snap.backend == Backend::Cpu {
            assert!(snap.note.is_some());
        }
    }

    #[test]
    fn materials_produce_different_frames() {
        let frame = Frame::launcher(160, 100);
        let a = render_cpu(&frame, MaterialId::LiquidGlass);
        let b = render_cpu(&frame, MaterialId::Custom);
        assert_ne!(a, b);
    }

    #[test]
    fn backdrop_is_rgba_and_covers_the_frame() {
        let frame = Frame::launcher(64, 40);
        let px = backdrop_rgba(&frame);
        assert_eq!(px.len(), 64 * 40 * 4);
        assert!(px.chunks(4).all(|p| p[3] == 255));
    }
}
