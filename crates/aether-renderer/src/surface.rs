//! The live presenter: one swap-chain frame made of two passes.
//!
//! 1. The glass pass: the existing WGSL shader refracts whatever texture is bound
//!    as the backdrop. On Windows that texture is a frame from
//!    `Windows.Graphics.Capture`, so the panel really bends the desktop behind it;
//!    headless it is the procedural backdrop.
//! 2. The overlay pass: the surface chrome and text, composited with straight
//!    alpha. The overlay texture only changes when the UI does, so a frame costs
//!    two draws.

use aether_core::Tokens;
use aether_glass::reference::Frame;
use aether_glass::shader::{uniform_for, WGSL};
use aether_glass::MaterialId;

/// A source image for the glass pass, RGBA8 in sRGB.
#[derive(Debug, Clone, PartialEq)]
pub struct Backdrop {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Backdrop {
    /// The procedural desktop used by the snapshot and when capture is off.
    pub fn procedural(frame: &Frame) -> Backdrop {
        let mut rgba = Vec::with_capacity((frame.width * frame.height * 4) as usize);
        for y in 0..frame.height {
            for x in 0..frame.width {
                let c = aether_glass::reference::backdrop(frame, x as f32 + 0.5, y as f32 + 0.5);
                rgba.push((c.r.clamp(0.0, 1.0) * 255.0).round() as u8);
                rgba.push((c.g.clamp(0.0, 1.0) * 255.0).round() as u8);
                rgba.push((c.b.clamp(0.0, 1.0) * 255.0).round() as u8);
                rgba.push(255);
            }
        }
        Backdrop {
            width: frame.width,
            height: frame.height,
            rgba,
        }
    }

    /// A captured monitor frame (BGRA from WinRT is converted by the capture layer).
    pub fn from_rgba(width: u32, height: u32, rgba: Vec<u8>) -> Backdrop {
        Backdrop {
            width,
            height,
            rgba,
        }
    }
}

const OVERLAY_WGSL: &str = r#"
@group(0) @binding(0) var overlay_tex: texture_2d<f32>;
@group(0) @binding(1) var overlay_sampler: sampler;

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VOut {
    var corners = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0)
    );
    let p = corners[idx];
    var out: VOut;
    out.pos = vec4<f32>(p, 0.0, 1.0);
    out.uv = vec2<f32>((p.x + 1.0) * 0.5, 1.0 - (p.y + 1.0) * 0.5);
    return out;
}

@fragment
fn fs_main(in: VOut) -> @location(0) vec4<f32> {
    let c = textureSample(overlay_tex, overlay_sampler, in.uv);
    if (c.a <= 0.002) {
        discard;
    }
    return c;
}
"#;

/// Owns the surface, both pipelines and both textures.
pub struct Presenter {
    device: wgpu::Device,
    queue: wgpu::Queue,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    glass_pipeline: wgpu::RenderPipeline,
    glass_bind_group: wgpu::BindGroup,
    uniform_buffer: wgpu::Buffer,
    overlay_pipeline: wgpu::RenderPipeline,
    overlay_bind_group: wgpu::BindGroup,
    overlay_texture: wgpu::Texture,
    overlay_view: wgpu::TextureView,
    overlay_sampler: wgpu::Sampler,
    backdrop_texture: wgpu::Texture,
    backdrop_size: (u32, u32),
    /// Last backdrop generation written, so the caller can avoid re-uploading.
    backdrop_serial: u64,
}

impl std::fmt::Debug for Presenter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Presenter")
            .field("size", &(self.config.width, self.config.height))
            .field("format", &self.config.format)
            .finish()
    }
}

impl Presenter {
    /// Creates a presenter on a window handle (any `wgpu` surface target).
    pub fn new<T>(target: T, width: u32, height: u32) -> Result<Presenter, String>
    where
        T: Into<wgpu::SurfaceTarget<'static>>,
    {
        let width = width.max(1);
        let height = height.max(1);
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::all(),
            ..Default::default()
        });
        let surface = instance
            .create_surface(target)
            .map_err(|e| format!("cannot create surface: {e}"))?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
        }))
        .ok_or("no GPU adapter for this surface")?;
        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("aether-surface"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::default(),
                memory_hints: wgpu::MemoryHints::Performance,
            },
            None,
        ))
        .map_err(|e| format!("no device: {e}"))?;

        let caps = surface.get_capabilities(&adapter);
        // Prefer an sRGB target so the panel matches the snapshot pipeline.
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| f.is_srgb())
            .unwrap_or(caps.formats[0]);
        let present_mode = if caps.present_modes.contains(&wgpu::PresentMode::Mailbox) {
            wgpu::PresentMode::Mailbox
        } else {
            wgpu::PresentMode::AutoVsync
        };
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width,
            height,
            present_mode,
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &config);

        // Glass resources.
        let glass_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("aether-surface-glass-layout"),
            entries: &[uniform_entry(0), texture_entry(1), sampler_entry(2)],
        });
        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("aether-surface-uniform"),
            size: std::mem::size_of::<aether_glass::shader::GlassUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let backdrop_texture =
            create_rgba_texture(&device, width, height, "aether-surface-backdrop");
        let backdrop_view = backdrop_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let backdrop_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("aether-surface-backdrop-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let glass_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("aether-surface-glass-bindings"),
            layout: &glass_layout,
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
                    resource: wgpu::BindingResource::Sampler(&backdrop_sampler),
                },
            ],
        });
        let glass_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("aether-surface-glass.wgsl"),
            source: wgpu::ShaderSource::Wgsl(WGSL.into()),
        });
        let glass_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("aether-surface-glass"),
            layout: Some(
                &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("aether-surface-glass-pipeline-layout"),
                    bind_group_layouts: &[&glass_layout],
                    push_constant_ranges: &[],
                }),
            ),
            vertex: wgpu::VertexState {
                module: &glass_shader,
                entry_point: "vs_main",
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &glass_shader,
                entry_point: "fs_main",
                targets: &[Some(wgpu::ColorTargetState {
                    format,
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

        // Overlay resources.
        let overlay_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("aether-surface-overlay-layout"),
            entries: &[texture_entry(0), sampler_entry(1)],
        });
        let overlay_texture = create_rgba_texture(&device, width, height, "aether-surface-overlay");
        let overlay_view = overlay_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let overlay_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("aether-surface-overlay-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let overlay_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("aether-surface-overlay-bindings"),
            layout: &overlay_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&overlay_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&overlay_sampler),
                },
            ],
        });
        let overlay_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("aether-surface-overlay.wgsl"),
            source: wgpu::ShaderSource::Wgsl(OVERLAY_WGSL.into()),
        });
        let overlay_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("aether-surface-overlay"),
            layout: Some(
                &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("aether-surface-overlay-pipeline-layout"),
                    bind_group_layouts: &[&overlay_layout],
                    push_constant_ranges: &[],
                }),
            ),
            vertex: wgpu::VertexState {
                module: &overlay_shader,
                entry_point: "vs_main",
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &overlay_shader,
                entry_point: "fs_main",
                targets: &[Some(wgpu::ColorTargetState {
                    format,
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

        Ok(Presenter {
            device,
            queue,
            surface,
            config,
            glass_pipeline,
            glass_bind_group,
            uniform_buffer,
            overlay_pipeline,
            overlay_bind_group,
            overlay_texture,
            overlay_view,
            overlay_sampler,
            backdrop_texture,
            backdrop_size: (width, height),
            backdrop_serial: 0,
        })
    }

    pub fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        let width = width.max(1);
        let height = height.max(1);
        if (width, height) == (self.config.width, self.config.height) {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);
        // Texture sizes cannot change in place, so rebuild the per-size resources.
        self.rebuild_textures(width, height);
    }

    fn rebuild_textures(&mut self, width: u32, height: u32) {
        self.backdrop_texture =
            create_rgba_texture(&self.device, width, height, "aether-surface-backdrop");
        let backdrop_texture = &self.backdrop_texture;
        let backdrop_view = backdrop_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let layout = self.glass_pipeline.get_bind_group_layout(0);
        let backdrop_sampler = self.device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("aether-surface-backdrop-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        self.glass_bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("aether-surface-glass-bindings"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.uniform_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&backdrop_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&backdrop_sampler),
                },
            ],
        });
        self.overlay_texture =
            create_rgba_texture(&self.device, width, height, "aether-surface-overlay");
        self.overlay_view = self
            .overlay_texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let overlay_layout = self.overlay_pipeline.get_bind_group_layout(0);
        self.overlay_bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("aether-surface-overlay-bindings"),
            layout: &overlay_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&self.overlay_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.overlay_sampler),
                },
            ],
        });
        self.backdrop_size = (width, height);
        self.backdrop_serial = 0;
    }

    /// Uploads a backdrop image. Wrong-sized images are stretched by the shader's
    /// sampler, so a capture that changes size never breaks the pass.
    pub fn set_backdrop(&mut self, backdrop: &Backdrop) {
        if backdrop.rgba.len() < (backdrop.width * backdrop.height * 4) as usize {
            return;
        }
        let width = self.config.width;
        let height = self.config.height;
        let resized = if backdrop.width == width && backdrop.height == height {
            backdrop.rgba.clone()
        } else {
            scale_rgba(backdrop, width, height)
        };
        self.queue.write_texture(
            wgpu::ImageCopyTexture {
                texture: &self.backdrop_texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &resized,
            wgpu::ImageDataLayout {
                offset: 0,
                bytes_per_row: Some(4 * width),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        self.backdrop_serial = self.backdrop_serial.wrapping_add(1);
    }

    /// Uploads the composed chrome (RGBA8, window-sized).
    pub fn set_overlay(&mut self, rgba: &[u8], width: u32, height: u32) {
        if rgba.len() < (width * height * 4) as usize {
            return;
        }
        self.queue.write_texture(
            wgpu::ImageCopyTexture {
                texture: &self.overlay_texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::ImageDataLayout {
                offset: 0,
                bytes_per_row: Some(4 * width),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width: width.min(self.config.width),
                height: height.min(self.config.height),
                depth_or_array_layers: 1,
            },
        );
    }

    /// Draws one frame. The caller decides what the glass refracts.
    pub fn render(
        &mut self,
        frame: &Frame,
        material: MaterialId,
        tokens: &Tokens,
    ) -> Result<(), String> {
        let uniform = uniform_for(
            material,
            tokens,
            self.config.width,
            self.config.height,
            frame.panel,
        );
        self.queue
            .write_buffer(&self.uniform_buffer, 0, uniform.bytes());

        let output = match self.surface.get_current_texture() {
            Ok(texture) => texture,
            Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                self.surface.configure(&self.device, &self.config);
                return Ok(());
            }
            Err(wgpu::SurfaceError::Timeout) => return Ok(()),
            Err(e) => return Err(format!("surface error: {e}")),
        };
        let view = match self.config.alpha_mode {
            wgpu::CompositeAlphaMode::PostMultiplied | wgpu::CompositeAlphaMode::PreMultiplied => {
                output.texture.create_view(&wgpu::TextureViewDescriptor {
                    format: Some(self.config.format),
                    ..Default::default()
                })
            }
            _ => output
                .texture
                .create_view(&wgpu::TextureViewDescriptor::default()),
        };

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("aether-surface-encoder"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("aether-surface-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.glass_pipeline);
            pass.set_bind_group(0, &self.glass_bind_group, &[]);
            pass.draw(0..3, 0..1);
            pass.set_pipeline(&self.overlay_pipeline);
            pass.set_bind_group(0, &self.overlay_bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit(Some(encoder.finish()));
        output.present();
        Ok(())
    }
}

fn uniform_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: wgpu::BufferSize::new(std::mem::size_of::<
                aether_glass::shader::GlassUniform,
            >() as u64),
        },
        count: None,
    }
}

fn texture_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn sampler_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    }
}

fn create_rgba_texture(
    device: &wgpu::Device,
    width: u32,
    height: u32,
    label: &str,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

/// Nearest-neighbour scale so a monitor frame of any size fills the window.
fn scale_rgba(source: &Backdrop, width: u32, height: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        let sy = (y as u64 * source.height as u64 / height as u64).min(source.height as u64 - 1);
        for x in 0..width {
            let sx = (x as u64 * source.width as u64 / width as u64).min(source.width as u64 - 1);
            let index = ((sy as u32 * source.width + sx as u32) * 4) as usize;
            out.extend_from_slice(&source.rgba[index..index + 4]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_stretches_to_the_target_size() {
        let source = Backdrop::from_rgba(
            2,
            2,
            vec![
                10, 20, 30, 255, 40, 50, 60, 255, 70, 80, 90, 255, 100, 110, 120, 255,
            ],
        );
        let scaled = scale_rgba(&source, 4, 1);
        assert_eq!(scaled.len(), 4 * 4);
        assert_eq!(&scaled[0..4], &[10, 20, 30, 255]);
        assert_eq!(&scaled[12..16], &[40, 50, 60, 255]);
    }

    #[test]
    fn procedural_backdrop_matches_the_frame_size() {
        let frame = Frame::launcher(64, 48);
        let backdrop = Backdrop::procedural(&frame);
        assert_eq!(backdrop.width, 64);
        assert_eq!(backdrop.height, 48);
        assert_eq!(backdrop.rgba.len(), 64 * 48 * 4);
        assert!(backdrop.rgba.chunks(4).all(|p| p[3] == 255));
    }
}
