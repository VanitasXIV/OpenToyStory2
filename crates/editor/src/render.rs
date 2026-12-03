//! Draws an [`EditorLevel`] into an offscreen colour + depth target. The launcher shows the
//! colour texture inside egui; the headless check (`examples/editor_shot.rs`) reads it back to a
//! PNG. The shading follows the game's level shader (vertex colour bytes 1–3 doubled, colour-key
//! alpha test, reversed depth), without its lighting extras.

use glam::Vec3;
use ts2::scene::{Batch, Blend, GpuVertex};
use wgpu::util::DeviceExt;

use crate::camera::{Camera, WORLD_SCALE};
use crate::level::EditorLevel;

pub const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const CLEAR: wgpu::Color = wgpu::Color { r: 0.10, g: 0.11, b: 0.14, a: 1.0 };

const SHADER: &str = r#"
struct Uniforms {
    view_proj: mat4x4<f32>,
    // x: world scale; yzw: the highlight colour
    params: vec4<f32>,
};
@group(0) @binding(0) var<uniform> u: Uniforms;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
};

@vertex
fn vs_main(@location(0) pos: vec3<f32>, @location(1) uv: vec2<f32>, @location(2) color: vec4<f32>) -> VOut {
    var o: VOut;
    // Game space is +Y down; negating Y and Z together is a rotation, not a mirror.
    o.pos = u.view_proj * vec4<f32>(vec3<f32>(pos.x, -pos.y, -pos.z) * u.params.x, 1.0);
    o.uv = uv;
    o.color = color;
    return o;
}

fn shaded(i: VOut) -> vec4<f32> {
    let t = textureSample(tex, samp, i.uv);
    // PS1 convention: 0x80 = 1.0. Byte 0 is alpha.
    return vec4<f32>(t.rgb * i.color.yzw * 2.0, t.a * i.color.x);
}

@fragment
fn fs_opaque(i: VOut) -> @location(0) vec4<f32> {
    let c = shaded(i);
    if (textureSample(tex, samp, i.uv).a < 0.5) { discard; }
    return vec4<f32>(c.rgb, 1.0);
}

@fragment
fn fs_blend(i: VOut) -> @location(0) vec4<f32> {
    return shaded(i);
}

@fragment
fn fs_highlight(i: VOut) -> @location(0) vec4<f32> {
    return vec4<f32>(u.params.yzw, 0.45);
}
"#;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniforms {
    view_proj: [[f32; 4]; 4],
    params: [f32; 4],
}

struct GpuBatch {
    buffer: wgpu::Buffer,
    count: u32,
    texture: usize,
    blend: Blend,
}

pub struct Target {
    pub color: wgpu::Texture,
    pub view: wgpu::TextureView,
    depth: wgpu::TextureView,
    pub size: [u32; 2],
}

pub struct Renderer {
    opaque: wgpu::RenderPipeline,
    alpha: wgpu::RenderPipeline,
    additive: wgpu::RenderPipeline,
    highlight_pipe: wgpu::RenderPipeline,
    uniforms: wgpu::Buffer,
    uniform_group: wgpu::BindGroup,
    tex_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    /// The level's textures in `.ngn` order, then plain white (for untextured triangles).
    textures: Vec<wgpu::BindGroup>,
    batches: Vec<GpuBatch>,
    /// Creatures and pickup markers, re-uploaded after edits.
    actors: Vec<GpuBatch>,
    highlight: Option<GpuBatch>,
    pub target: Option<Target>,
    /// The level's `texture_version`, `actor_version` and `geometry_version` last uploaded.
    versions: (u64, u64, u64),
}

fn texture_groups(device: &wgpu::Device, queue: &wgpu::Queue, layout: &wgpu::BindGroupLayout, sampler: &wgpu::Sampler, level: &EditorLevel) -> Vec<wgpu::BindGroup> {
    let white = ts2::bmp::Image { width: 1, height: 1, rgba: vec![255; 4] };
    let mut images: Vec<ts2::bmp::Image> = level.ngn.textures.iter().map(|t| ts2::bmp::decode(&t.bmp, Some(ts2::bmp::PC_KEY)).unwrap_or_else(|| white.clone())).collect();
    images.push(white);
    images
        .iter()
        .map(|img| {
            let size = wgpu::Extent3d { width: img.width.max(1), height: img.height.max(1), depth_or_array_layers: 1 };
            let tex = device.create_texture_with_data(
                queue,
                &wgpu::TextureDescriptor { label: None, size, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format: COLOR_FORMAT, usage: wgpu::TextureUsages::TEXTURE_BINDING, view_formats: &[] },
                wgpu::util::TextureDataOrder::LayerMajor,
                &img.rgba,
            );
            let view = tex.create_view(&Default::default());
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout,
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) }, wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(sampler) }],
            })
        })
        .collect()
}

fn upload(device: &wgpu::Device, b: &Batch, white: usize) -> Option<GpuBatch> {
    if b.vertices.is_empty() {
        return None;
    }
    let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("editor batch"), contents: bytemuck::cast_slice(&b.vertices), usage: wgpu::BufferUsages::VERTEX });
    Some(GpuBatch { buffer, count: b.vertices.len() as u32, texture: b.texture.filter(|&t| t < white).unwrap_or(white), blend: b.blend })
}

impl Renderer {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, level: &EditorLevel) -> Renderer {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("editor"), source: wgpu::ShaderSource::Wgsl(SHADER.into()) });
        let uniform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                count: None,
            }],
        });
        let tex_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry { binding: 1, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[&uniform_layout, &tex_layout], push_constant_ranges: &[] });
        let vertex_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<GpuVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Unorm8x4],
        };
        let pipeline = |entry: &str, blend: Option<wgpu::BlendState>, depth_write: bool, compare: wgpu::CompareFunction| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: Some(&layout),
                vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs_main"), compilation_options: Default::default(), buffers: std::slice::from_ref(&vertex_layout) },
                // No culling: the editor shows both faces, as it picks both.
                primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
                depth_stencil: Some(wgpu::DepthStencilState { format: DEPTH_FORMAT, depth_write_enabled: depth_write, depth_compare: compare, stencil: Default::default(), bias: Default::default() }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format: COLOR_FORMAT, blend, write_mask: wgpu::ColorWrites::ALL })],
                }),
                multiview: None,
                cache: None,
            })
        };
        let additive = wgpu::BlendState {
            color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::SrcAlpha, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
            alpha: wgpu::BlendComponent::OVER,
        };
        use wgpu::CompareFunction::{Always, GreaterEqual};
        let opaque = pipeline("fs_opaque", None, true, GreaterEqual);
        let alpha = pipeline("fs_blend", Some(wgpu::BlendState::ALPHA_BLENDING), false, GreaterEqual);
        let additive = pipeline("fs_blend", Some(additive), false, GreaterEqual);
        let highlight_pipe = pipeline("fs_highlight", Some(wgpu::BlendState::ALPHA_BLENDING), false, Always);

        let uniforms = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: std::mem::size_of::<Uniforms>() as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let uniform_group = device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &uniform_layout, entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniforms.as_entire_binding() }] });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let textures = texture_groups(device, queue, &tex_layout, &sampler, level);
        let white = textures.len() - 1;
        let batches = level.geometry.iter().filter_map(|b| upload(device, b, white)).collect();
        let actors = level.actors.iter().filter_map(|b| upload(device, b, white)).collect();
        let versions = (level.texture_version, level.actor_version, level.geometry_version);
        Renderer { opaque, alpha, additive, highlight_pipe, uniforms, uniform_group, tex_layout, sampler, textures, batches, actors, highlight: None, target: None, versions }
    }

    /// Re-uploads what the level's edits changed since the last call: textures, creatures and
    /// pickups. True if anything was.
    pub fn sync(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, level: &EditorLevel) -> bool {
        let mut changed = false;
        if self.versions.0 != level.texture_version {
            self.textures = texture_groups(device, queue, &self.tex_layout, &self.sampler, level);
            changed = true;
        }
        if self.versions.1 != level.actor_version {
            let white = self.textures.len() - 1;
            self.actors = level.actors.iter().filter_map(|b| upload(device, b, white)).collect();
            changed = true;
        }
        if self.versions.2 != level.geometry_version {
            let white = self.textures.len() - 1;
            self.batches = level.geometry.iter().filter_map(|b| upload(device, b, white)).collect();
            changed = true;
        }
        self.versions = (level.texture_version, level.actor_version, level.geometry_version);
        changed
    }

    /// Sets the triangles drawn highlighted (none to clear).
    pub fn set_highlight(&mut self, device: &wgpu::Device, tris: &[[Vec3; 3]]) {
        let white = self.textures.len() - 1;
        let vertices = tris.iter().flat_map(|t| t.map(|p| GpuVertex { pos: p.to_array(), uv: [0.0; 2], color: [0xFF; 4] })).collect();
        self.highlight = upload(device, &Batch { texture: None, blend: Blend::Alpha, vertices }, white);
    }

    /// Makes the target `size` pixels; true if it was (re)made.
    pub fn resize(&mut self, device: &wgpu::Device, size: [u32; 2]) -> bool {
        let size = [size[0].max(1), size[1].max(1)];
        if self.target.as_ref().is_some_and(|t| t.size == size) {
            return false;
        }
        let extent = wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 };
        let make = |format, usage| {
            device.create_texture(&wgpu::TextureDescriptor { label: Some("editor view"), size: extent, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format, usage, view_formats: &[] })
        };
        let color = make(COLOR_FORMAT, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC);
        let depth = make(DEPTH_FORMAT, wgpu::TextureUsages::RENDER_ATTACHMENT).create_view(&Default::default());
        let view = color.create_view(&Default::default());
        self.target = Some(Target { color, view, depth, size });
        true
    }

    /// Draws the level seen by `cam` into the target.
    pub fn render(&self, device: &wgpu::Device, queue: &wgpu::Queue, cam: &Camera) {
        let Some(target) = &self.target else { return };
        let aspect = target.size[0] as f32 / target.size[1] as f32;
        let u = Uniforms { view_proj: cam.view_proj(aspect).to_cols_array_2d(), params: [WORLD_SCALE, 1.0, 0.15, 0.95] };
        queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&u));
        let mut enc = device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("editor"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &target.view, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(CLEAR), store: wgpu::StoreOp::Store } })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &target.depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Store }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_bind_group(0, &self.uniform_group, &[]);
            // Opaque first, then the blended ones over them.
            for pass_blend in [false, true] {
                for b in self.batches.iter().chain(&self.actors).filter(|b| (b.blend != Blend::Opaque) == pass_blend) {
                    pass.set_pipeline(match b.blend {
                        Blend::Opaque => &self.opaque,
                        Blend::Additive => &self.additive,
                        _ => &self.alpha,
                    });
                    pass.set_bind_group(1, &self.textures[b.texture], &[]);
                    pass.set_vertex_buffer(0, b.buffer.slice(..));
                    pass.draw(0..b.count, 0..1);
                }
            }
            if let Some(h) = &self.highlight {
                pass.set_pipeline(&self.highlight_pipe);
                pass.set_bind_group(1, &self.textures[h.texture], &[]);
                pass.set_vertex_buffer(0, h.buffer.slice(..));
                pass.draw(0..h.count, 0..1);
            }
        }
        queue.submit([enc.finish()]);
    }

    /// The target's pixels as tightly packed RGB rows (for PNG shots).
    pub fn read_rgb(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> Vec<u8> {
        let Some(target) = &self.target else { return Vec::new() };
        let [w, h] = target.size;
        let row = (w * 4).div_ceil(256) * 256;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: (row * h) as u64, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
        let mut enc = device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture: &target.color, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(h) } },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        queue.submit([enc.finish()]);
        let slice = buffer.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        device.poll(wgpu::Maintain::Wait);
        let data = slice.get_mapped_range();
        let mut out = Vec::with_capacity((w * h * 3) as usize);
        for y in 0..h {
            let start = (y * row) as usize;
            for px in data[start..start + (w * 4) as usize].chunks_exact(4) {
                out.extend_from_slice(&px[..3]);
            }
        }
        out
    }
}
