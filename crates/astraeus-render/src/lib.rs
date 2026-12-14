//! GPU terrain display, overlays, supporting meshes, camera and picking.
//!
//! Heights (R32Float), resolved materials (R8Uint) and masks (RGBA8:
//! protection, selection, layer mask) live in textures sampled by the shaders;
//! the terrain grid itself is implicit (vertex index → sample). Edits upload
//! only dirty rectangles. Depth is reversed-Z with an infinite far plane, so
//! precision holds from 0.05 studs to tens of thousands of studs.

pub mod camera;
pub mod pick;
pub mod water;
// [wave2:B] begin
pub mod vegetation;
// [wave2:B] end

use std::collections::HashMap;

use astraeus_core::{Heightfield, Rect};
use bytemuck::{Pod, Zeroable};
pub use camera::Camera;
use glam::{Mat4, Vec3};
pub use pick::{HeightBounds, pick};
use wgpu::util::DeviceExt;

pub const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// The 3D view's normal background (linear).
pub const DEFAULT_CLEAR: [f64; 4] = [0.0065, 0.0070, 0.0085, 1.0];
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const SAMPLES: u32 = 4;
const INSTANCE_STRIDE: u64 = 256;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Globals {
    view_proj: [[f32; 4]; 4],
    camera_pos: [f32; 4],
    origin_spacing: [f32; 4],
    dims: [f32; 4],
    brush: [f32; 4],
    brush_color: [f32; 4],
    brush_extra: [f32; 4],
    mode: [f32; 4],
    overlays: [f32; 4],
    hull: [f32; 4],
    light_dir: [f32; 4],
    /// x = material blend softness (F64).
    extra: [f32; 4],
    palette: [[f32; 4]; 24],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct ColorVertex {
    pub pos: [f32; 3],
    pub color: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct MeshVertex {
    pos: [f32; 3],
    normal: [f32; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorMode {
    Clay,
    Elevation,
    Slope,
    Material,
    /// Curvature (F90): hollows blue, ridges orange.
    Curvature,
    /// Gameplay slope map (F84): walkable, hard, blocked.
    Gameplay,
}

impl ColorMode {
    pub const ALL: [ColorMode; 6] = [ColorMode::Clay, ColorMode::Elevation, ColorMode::Slope, ColorMode::Material, ColorMode::Curvature, ColorMode::Gameplay];
    pub fn label(self) -> &'static str {
        match self {
            ColorMode::Clay => "Shaded",
            ColorMode::Elevation => "Elevation",
            ColorMode::Slope => "Slope",
            ColorMode::Material => "Material",
            ColorMode::Curvature => "Curvature",
            ColorMode::Gameplay => "Gameplay",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewOptions {
    pub color_mode: ColorMode,
    pub wireframe: bool,
    /// Contour interval in studs; 0 hides contours.
    pub contour_interval: f32,
    pub grid: bool,
    pub show_protection: bool,
    pub show_selection: bool,
    pub show_layer_mask: bool,
    pub water: bool,
    /// Material view blend between neighbouring cells (F64): 0 = hard cell edges, 1 = soft.
    pub material_softness: f32,
    /// Gameplay slope map (F84): walkable up to `walk_deg`, hard up to `hard_deg`, blocked above.
    pub walk_deg: f32,
    pub hard_deg: f32,
    /// Sun preview (F118): compass direction the light comes from and its height above the horizon, degrees.
    pub sun_azimuth: f32,
    pub sun_elevation: f32,
    /// Reference image overlay opacity (F125); 0 hides it.
    pub reference_opacity: f32,
}

/// Default sun (the original fixed light direction (0.6, 0.5, 0.3)).
pub const DEFAULT_SUN: (f32, f32) = (63.43, 36.7);

/// Unit vector toward the sun from azimuth (0 = +Z, 90 = +X) and elevation, degrees.
pub fn sun_dir(azimuth: f32, elevation: f32) -> Vec3 {
    let (a, e) = (azimuth.to_radians(), elevation.clamp(1.0, 90.0).to_radians());
    Vec3::new(e.cos() * a.sin(), e.sin(), e.cos() * a.cos()).normalize()
}

#[derive(Clone, Copy, Debug)]
pub struct BrushVisual {
    pub x: f32,
    pub z: f32,
    pub radius: f32,
    pub color: [f32; 3],
    pub falloff: u32,
    pub flatten_y: Option<f32>,
}

pub struct MeshInstance<'a> {
    pub key: &'a str,
    pub model: Mat4,
    pub color: [f32; 3],
}

#[derive(Clone, Copy)]
pub struct FrameInputs<'a> {
    pub size: [u32; 2],
    pub camera: &'a Camera,
    pub field: &'a Heightfield,
    pub color_range: (f32, f32),
    pub brush: Option<BrushVisual>,
    pub view: ViewOptions,
    pub water_y: Option<f32>,
    pub lines: &'a [ColorVertex],
    pub triangles: &'a [ColorVertex],
    pub meshes: &'a [MeshInstance<'a>],
    /// Per material index: linear RGB, and surface variation (0–1) in the fourth channel.
    pub palette: &'a [[f32; 4]],
}

struct GpuMesh {
    vertices: wgpu::Buffer,
    count: u32,
}

pub struct ViewportRenderer {
    /// Background clear colour (linear RGBA); alpha 0 gives a transparent background in [`Self::read_view`].
    pub clear: [f64; 4],
    terrain_pipeline: wgpu::RenderPipeline,
    overlay_pipeline: wgpu::RenderPipeline,
    line_pipeline: wgpu::RenderPipeline,
    tri_pipeline: wgpu::RenderPipeline,
    mesh_pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    inst_layout: wgpu::BindGroupLayout,
    uniforms: wgpu::Buffer,
    heights: wgpu::Texture,
    materials: wgpu::Texture,
    masks: wgpu::Texture,
    reference: wgpu::Texture,
    bind_group: wgpu::BindGroup,
    indices: wgpu::Buffer,
    index_count: u32,
    dims: (u32, u32),
    targets: Option<Targets>,
    meshes: HashMap<String, GpuMesh>,
    dyn_buffer: Option<(wgpu::Buffer, u64)>,
    inst_buffer: Option<(wgpu::Buffer, wgpu::BindGroup, u64)>,
    // [wave2:B] begin
    pub vegetation: vegetation::VegetationRenderer,
    // [wave2:B] end
}

struct Targets {
    size: [u32; 2],
    msaa: wgpu::TextureView,
    depth: wgpu::TextureView,
    resolve: wgpu::TextureView,
    /// The resolved colour texture itself, for [`ViewportRenderer::read_view`] (F114).
    resolve_tex: wgpu::Texture,
}

impl ViewportRenderer {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, field: &Heightfield) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("terrain.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("terrain.wgsl").into()),
        });
        let tex_entry = |binding, sample_type| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Texture { sample_type, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("terrain"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
                tex_entry(1, wgpu::TextureSampleType::Float { filterable: false }),
                tex_entry(2, wgpu::TextureSampleType::Uint),
                tex_entry(3, wgpu::TextureSampleType::Float { filterable: false }),
                tex_entry(4, wgpu::TextureSampleType::Float { filterable: false }),
            ],
        });
        let inst_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("mesh instance"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: wgpu::BufferSize::new(80),
                },
                count: None,
            }],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("terrain"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let mesh_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("mesh"),
            bind_group_layouts: &[Some(&layout), Some(&inst_layout)],
            immediate_size: 0,
        });
        let color_attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x4];
        let mesh_attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3];
        let make = |label: &str,
                    layout: &wgpu::PipelineLayout,
                    vs: &str,
                    fs: &str,
                    buffers: &[Option<wgpu::VertexBufferLayout>],
                    topology,
                    depth_write: bool,
                    blend: Option<wgpu::BlendState>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                vertex: wgpu::VertexState { module: &shader, entry_point: Some(vs), compilation_options: Default::default(), buffers },
                primitive: wgpu::PrimitiveState { topology, ..Default::default() },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(depth_write),
                    depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState { count: SAMPLES, ..Default::default() },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format: COLOR_FORMAT, blend, write_mask: wgpu::ColorWrites::ALL })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let tri = wgpu::PrimitiveTopology::TriangleList;
        let alpha = Some(wgpu::BlendState::ALPHA_BLENDING);
        let color_buf = [Some(wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<ColorVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &color_attrs,
        })];
        let mesh_buf = [Some(wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<MeshVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &mesh_attrs,
        })];
        let terrain_pipeline = make("terrain", &pl, "vs_terrain", "fs_terrain", &[], tri, true, None);
        let overlay_pipeline = make("overlay", &pl, "vs_overlay", "fs_overlay", &[], tri, false, alpha);
        let line_pipeline = make("lines", &pl, "vs_color", "fs_color", &color_buf, wgpu::PrimitiveTopology::LineList, false, alpha);
        let tri_pipeline = make("triangles", &pl, "vs_color", "fs_color", &color_buf, tri, false, alpha);
        let mesh_pipeline = make("mesh", &mesh_pl, "vs_mesh", "fs_mesh", &mesh_buf, tri, true, None);
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: std::mem::size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let (heights, materials, masks, reference, bind_group, indices, index_count) = Self::terrain_resources(device, &layout, &uniforms, field);
        // [wave2:B] begin
        let vegetation = vegetation::VegetationRenderer::new(device, &layout);
        // [wave2:B] end
        let mut r = Self {
            terrain_pipeline,
            overlay_pipeline,
            line_pipeline,
            tri_pipeline,
            mesh_pipeline,
            layout,
            inst_layout,
            uniforms,
            heights,
            materials,
            masks,
            reference,
            bind_group,
            indices,
            index_count,
            dims: (field.spec().columns, field.spec().rows),
            targets: None,
            clear: DEFAULT_CLEAR,
            meshes: HashMap::new(),
            dyn_buffer: None,
            inst_buffer: None,
            // [wave2:B] begin
            vegetation,
            // [wave2:B] end
        };
        r.upload_heights(queue, field, field.spec().full_rect());
        r
    }

    #[allow(clippy::type_complexity)]
    fn terrain_resources(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        uniforms: &wgpu::Buffer,
        field: &Heightfield,
    ) -> (wgpu::Texture, wgpu::Texture, wgpu::Texture, wgpu::Texture, wgpu::BindGroup, wgpu::Buffer, u32) {
        let s = field.spec();
        let tex = |label, format| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: s.columns, height: s.rows, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        };
        let heights = tex("heights", wgpu::TextureFormat::R32Float);
        let materials = tex("materials", wgpu::TextureFormat::R8Uint);
        let masks = tex("masks", wgpu::TextureFormat::Rgba8Unorm);
        // Reference image overlay (F125), one texel per sample; sRGB so the shader reads linear colour.
        let reference = tex("reference", wgpu::TextureFormat::Rgba8UnormSrgb);
        let (hv, mv, kv) = (heights.create_view(&Default::default()), materials.create_view(&Default::default()), masks.create_view(&Default::default()));
        let rv = reference.create_view(&Default::default());
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("terrain"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniforms.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&hv) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&mv) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&kv) },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&rv) },
            ],
        });
        let (c, r) = (s.columns, s.rows);
        // The view draws at most VIEW_GRID points per side; larger terrains use every Nth sample. The shader reads
        // heights by sample index, so the data, picking and exports stay full resolution. (A full 4096² index list
        // would be ~400 MB, above wgpu's default 256 MiB buffer limit.)
        const VIEW_GRID: u32 = 2048;
        let step = c.max(r).div_ceil(VIEW_GRID).max(1) as usize;
        let axis = |n: u32| -> Vec<u32> {
            let mut v: Vec<u32> = (0..n).step_by(step).collect();
            if v.last() != Some(&(n - 1)) {
                v.push(n - 1);
            }
            v
        };
        let (xs, zs) = (axis(c), axis(r));
        let mut idx = Vec::with_capacity((xs.len() - 1) * (zs.len() - 1) * 6);
        for z in zs.windows(2) {
            for x in xs.windows(2) {
                let (a, b) = (z[0] * c + x[0], z[0] * c + x[1]);
                let (cc, d) = (z[1] * c + x[1], z[1] * c + x[0]);
                idx.extend_from_slice(&[a, cc, b, a, d, cc]);
            }
        }
        let indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("grid indices"),
            contents: bytemuck::cast_slice(&idx),
            usage: wgpu::BufferUsages::INDEX,
        });
        (heights, materials, masks, reference, bind_group, indices, idx.len() as u32)
    }

    /// Replaces the terrain dimensions if needed and uploads all heights.
    pub fn set_terrain(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, field: &Heightfield) {
        let dims = (field.spec().columns, field.spec().rows);
        if dims != self.dims {
            let (h, m, k, rf, bg, i, n) = Self::terrain_resources(device, &self.layout, &self.uniforms, field);
            (self.heights, self.materials, self.masks, self.reference, self.bind_group, self.indices, self.index_count, self.dims) = (h, m, k, rf, bg, i, n, dims);
        }
        self.upload_heights(queue, field, field.spec().full_rect());
    }

    fn write(queue: &wgpu::Queue, tex: &wgpu::Texture, rect: Rect, bytes: &[u8], bpp: u32) {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: tex, mip_level: 0, origin: wgpu::Origin3d { x: rect.x0, y: rect.y0, z: 0 }, aspect: wgpu::TextureAspect::All },
            bytes,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(rect.width() * bpp), rows_per_image: None },
            wgpu::Extent3d { width: rect.width(), height: rect.height(), depth_or_array_layers: 1 },
        );
    }

    pub fn upload_heights(&mut self, queue: &wgpu::Queue, field: &Heightfield, rect: Rect) {
        let rect = rect.intersect(field.spec().full_rect());
        if !rect.is_empty() {
            Self::write(queue, &self.heights, rect, bytemuck::cast_slice(&field.read_rect(rect)), 4);
        }
    }

    /// `values` row-major over `rect`.
    pub fn upload_materials(&mut self, queue: &wgpu::Queue, rect: Rect, values: &[u8]) {
        if !rect.is_empty() {
            Self::write(queue, &self.materials, rect, values, 1);
        }
    }

    /// RGBA8 per sample: protection, selection, layer mask, unused (row-major over `rect`).
    /// Reference image overlay (F125): RGBA8 (sRGB), one pixel per terrain sample, row 0 = min Z.
    pub fn upload_reference(&mut self, queue: &wgpu::Queue, rgba: &[u8]) {
        let (c, r) = self.dims;
        if rgba.len() == c as usize * r as usize * 4 {
            Self::write(queue, &self.reference, Rect { x0: 0, y0: 0, x1: c, y1: r }, rgba, 4);
        }
    }

    pub fn upload_masks(&mut self, queue: &wgpu::Queue, rect: Rect, rgba: &[u8]) {
        if !rect.is_empty() {
            Self::write(queue, &self.masks, rect, rgba, 4);
        }
    }

    pub fn has_mesh(&self, key: &str) -> bool {
        self.meshes.contains_key(key)
    }

    /// Uploads flat-shaded triangles (3 vertices per triangle) for `key`.
    pub fn add_mesh(&mut self, device: &wgpu::Device, key: &str, positions: &[[f32; 3]], normals: &[[f32; 3]]) {
        let verts: Vec<MeshVertex> = positions.iter().zip(normals).map(|(p, n)| MeshVertex { pos: *p, normal: *n }).collect();
        let vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("mesh"),
            contents: bytemuck::cast_slice(&verts),
            usage: wgpu::BufferUsages::VERTEX,
        });
        self.meshes.insert(key.to_owned(), GpuMesh { vertices, count: verts.len() as u32 });
    }

    pub fn remove_mesh(&mut self, key: &str) {
        self.meshes.remove(key);
    }

    fn ensure_targets(&mut self, device: &wgpu::Device, size: [u32; 2]) -> bool {
        if self.targets.as_ref().is_some_and(|t| t.size == size) {
            return false;
        }
        let tex = |label, format, samples, usage| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: samples,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        let ra = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let resolve_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("viewport colour"),
            size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: COLOR_FORMAT,
            usage: ra | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        self.targets = Some(Targets {
            size,
            msaa: tex("viewport msaa", COLOR_FORMAT, SAMPLES, ra),
            depth: tex("viewport depth", DEPTH_FORMAT, SAMPLES, ra),
            resolve: resolve_tex.create_view(&Default::default()),
            resolve_tex,
        });
        true
    }

    pub fn output_view(&self) -> Option<&wgpu::TextureView> {
        self.targets.as_ref().map(|t| &t.resolve)
    }

    fn vertex_buffer(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, data: &[u8]) -> wgpu::Buffer {
        let need = (data.len() as u64).max(64).next_power_of_two();
        if self.dyn_buffer.as_ref().is_none_or(|(_, cap)| *cap < need) {
            let b = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("overlay vertices"),
                size: need,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.dyn_buffer = Some((b, need));
        }
        let b = self.dyn_buffer.as_ref().unwrap().0.clone();
        if !data.is_empty() {
            queue.write_buffer(&b, 0, data);
        }
        b
    }

    /// Renders one viewport frame. Returns true when the output texture was recreated.
    /// Reads back the last rendered 3D view: size and RGBA8 sRGB pixels, top row first (F114).
    pub fn read_view(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> Option<([u32; 2], Vec<u8>)> {
        let t = self.targets.as_ref()?;
        let [w, h] = t.size;
        let row = (w * 4).div_ceil(256) * 256;
        let buf = device.create_buffer(&wgpu::BufferDescriptor { label: Some("view readback"), size: row as u64 * h as u64, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("view readback") });
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture: &t.resolve_tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::TexelCopyBufferInfo { buffer: &buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(h) } },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        queue.submit([enc.finish()]);
        let slice = buf.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None }).ok()?;
        let data = slice.get_mapped_range().ok()?;
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h as usize {
            out.extend_from_slice(&data[y * row as usize..y * row as usize + w as usize * 4]);
        }
        drop(data);
        buf.unmap();
        Some(([w, h], out))
    }

    pub fn render(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, f: FrameInputs) -> bool {
        let size = [f.size[0].max(1), f.size[1].max(1)];
        let recreated = self.ensure_targets(device, size);
        let s = f.field.spec();
        let (fw, fl) = s.footprint();
        let half = s.spacing * 0.5;
        let eye = f.camera.eye();
        let b = f.brush;
        let mut palette = [[0.0f32; 4]; 24];
        for (k, c) in f.palette.iter().take(24).enumerate() {
            palette[k] = *c;
        }
        let v = f.view;
        let flag = |b: bool| b as u32 as f32;
        let mode = match v.color_mode {
            ColorMode::Clay => 0.0,
            ColorMode::Elevation => 1.0,
            ColorMode::Slope => 2.0,
            ColorMode::Material => 3.0,
            ColorMode::Gameplay => 4.0,
            ColorMode::Curvature => 5.0,
        };
        let g = Globals {
            view_proj: f.camera.view_proj(size[0] as f32 / size[1] as f32).to_cols_array_2d(),
            camera_pos: [eye.x, eye.y, eye.z, f.camera.distance],
            origin_spacing: [s.origin[0], s.origin[1], s.origin[2], s.spacing],
            dims: [s.columns as f32, s.rows as f32, f.color_range.0, f.color_range.1],
            brush: b.map_or([0.0; 4], |b| [b.x, b.z, b.radius, 1.0]),
            brush_color: b.map_or([0.0; 4], |b| [b.color[0], b.color[1], b.color[2], 1.0]),
            brush_extra: b.map_or([0.0; 4], |b| [b.flatten_y.unwrap_or(0.0), flag(b.flatten_y.is_some()), b.falloff as f32, 0.5]),
            mode: [mode, flag(v.wireframe), v.contour_interval.max(0.0), flag(v.grid)],
            overlays: [flag(v.show_protection), flag(v.show_selection), flag(v.show_layer_mask), flag(f.water_y.is_some() && v.water)],
            hull: [s.origin[0] + half, s.origin[2] + half, s.origin[0] + fw - half, s.origin[2] + fl - half],
            light_dir: {
                let l = sun_dir(v.sun_azimuth, v.sun_elevation);
                [l.x, l.y, l.z, f.water_y.unwrap_or(0.0)]
            },
            extra: [v.material_softness.clamp(0.0, 1.0), v.walk_deg, v.hard_deg.max(v.walk_deg), v.reference_opacity.clamp(0.0, 1.0)],
            palette,
        };
        queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&g));
        // Overlay geometry: lines then triangles in one buffer.
        let mut bytes: Vec<u8> = Vec::new();
        bytes.extend_from_slice(bytemuck::cast_slice(f.lines));
        bytes.extend_from_slice(bytemuck::cast_slice(f.triangles));
        let vb = self.vertex_buffer(device, queue, &bytes);
        // Mesh instance uniforms.
        let drawable: Vec<&MeshInstance> = f.meshes.iter().filter(|m| self.meshes.contains_key(m.key)).collect();
        if !drawable.is_empty() {
            let need = INSTANCE_STRIDE * drawable.len() as u64;
            if self.inst_buffer.as_ref().is_none_or(|(_, _, cap)| *cap < need) {
                let cap = need.next_power_of_two();
                let buf = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("mesh instances"),
                    size: cap,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("mesh instances"),
                    layout: &self.inst_layout,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &buf, offset: 0, size: wgpu::BufferSize::new(80) }),
                    }],
                });
                self.inst_buffer = Some((buf, bg, cap));
            }
            let mut data = vec![0u8; need as usize];
            for (k, m) in drawable.iter().enumerate() {
                let o = k * INSTANCE_STRIDE as usize;
                data[o..o + 64].copy_from_slice(bytemuck::cast_slice(&m.model.to_cols_array()));
                data[o + 64..o + 80].copy_from_slice(bytemuck::cast_slice(&[m.color[0], m.color[1], m.color[2], 1.0f32]));
            }
            queue.write_buffer(&self.inst_buffer.as_ref().unwrap().0, 0, &data);
        }
        // [wave2:B] begin
        self.vegetation.prepare(queue);
        // [wave2:B] end
        let t = self.targets.as_ref().unwrap();
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("viewport") });
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("viewport"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &t.msaa,
                    depth_slice: None,
                    resolve_target: Some(&t.resolve),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r: self.clear[0], g: self.clear[1], b: self.clear[2], a: self.clear[3] }),
                        store: wgpu::StoreOp::Discard,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &t.depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Discard }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.bind_group, &[]);
            // The gradient backdrop, unless a capture asked for another background (F114).
            if self.clear == DEFAULT_CLEAR {
                pass.set_pipeline(&self.overlay_pipeline);
                pass.draw(0..6, 3..4);
            }
            pass.set_pipeline(&self.terrain_pipeline);
            pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..self.index_count, 0, 0..1);
            if let Some((_, bg, _)) = &self.inst_buffer {
                pass.set_pipeline(&self.mesh_pipeline);
                for (k, m) in drawable.iter().enumerate() {
                    let gm = &self.meshes[m.key];
                    pass.set_bind_group(1, bg, &[(k as u64 * INSTANCE_STRIDE) as u32]);
                    pass.set_vertex_buffer(0, gm.vertices.slice(..));
                    pass.draw(0..gm.count, 0..1);
                }
            }
            // [wave2:B] begin
            self.vegetation.draw(&mut pass, &self.bind_group, &self.indices, self.index_count);
            // [wave2:B] end
            pass.set_pipeline(&self.overlay_pipeline);
            if v.grid {
                pass.draw(0..6, 0..1);
            }
            if b.is_some_and(|b| b.flatten_y.is_some()) {
                pass.draw(0..6, 1..2);
            }
            if f.water_y.is_some() && v.water {
                pass.draw(0..6, 2..3);
            }
            let stride = std::mem::size_of::<ColorVertex>() as u64;
            if !f.triangles.is_empty() {
                pass.set_pipeline(&self.tri_pipeline);
                pass.set_vertex_buffer(0, vb.slice(f.lines.len() as u64 * stride..));
                pass.draw(0..f.triangles.len() as u32, 0..1);
            }
            if !f.lines.is_empty() {
                pass.set_pipeline(&self.line_pipeline);
                pass.set_vertex_buffer(0, vb.slice(..));
                pass.draw(0..f.lines.len() as u32, 0..1);
            }
        }
        queue.submit([enc.finish()]);
        recreated
    }
}

#[cfg(test)]
mod sun_tests {
    #[test]
    fn default_sun_matches_the_old_light() {
        let d = super::sun_dir(super::DEFAULT_SUN.0, super::DEFAULT_SUN.1);
        let old = glam::Vec3::new(0.6, 0.5, 0.3).normalize();
        assert!(d.distance(old) < 1e-3, "{d} vs {old}");
        assert!(super::sun_dir(0.0, 90.0).y > 0.999);
    }
}

#[cfg(test)]
mod shader_tests {
    #[test]
    fn wgsl_parses_and_validates() {
        let module = naga::front::wgsl::parse_str(include_str!("terrain.wgsl")).unwrap_or_else(|e| panic!("{}", e.emit_to_string(include_str!("terrain.wgsl"))));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{e:?}"));
    }
}
