//! GPU terrain display, camera and picking.
//!
//! Heights live in an `R32Float` texture that the vertex shader samples; the
//! grid itself is implicit (vertex index → sample). Edits upload only the
//! dirty rectangle. The viewport renders into an offscreen MSAA target that
//! the UI composites as an image.

pub mod camera;
pub mod pick;

use astraeus_core::{Heightfield, Rect};
use bytemuck::{Pod, Zeroable};
pub use camera::Camera;
use glam::Vec3;
pub use pick::{HeightBounds, pick};

pub const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const SAMPLES: u32 = 4;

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
    flags: [f32; 4],
    hull: [f32; 4],
    light_dir: [f32; 4],
}

#[derive(Clone, Copy, Debug)]
pub struct BrushVisual {
    pub x: f32,
    pub z: f32,
    pub radius: f32,
    /// Linear RGB.
    pub color: [f32; 3],
    /// Falloff curve index matching `Falloff::ALL`.
    pub falloff: u32,
    /// World Y of the flatten target to preview.
    pub flatten_y: Option<f32>,
}

#[derive(Clone, Copy, Debug)]
pub struct ViewOptions {
    pub wireframe: bool,
    pub elevation_colors: bool,
    pub grid: bool,
}

pub struct ViewportRenderer {
    terrain_pipeline: wgpu::RenderPipeline,
    overlay_pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    uniforms: wgpu::Buffer,
    heights: wgpu::Texture,
    bind_group: wgpu::BindGroup,
    indices: wgpu::Buffer,
    index_count: u32,
    dims: (u32, u32),
    targets: Option<Targets>,
}

struct Targets {
    size: [u32; 2],
    msaa: wgpu::TextureView,
    depth: wgpu::TextureView,
    resolve: wgpu::TextureView,
}

impl ViewportRenderer {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, field: &Heightfield) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("terrain.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("terrain.wgsl").into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("terrain"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("terrain"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |label, vs, fs, depth_write, blend: Option<wgpu::BlendState>, cull| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pl),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState { cull_mode: cull, ..Default::default() },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(depth_write),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState { count: SAMPLES, ..Default::default() },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: COLOR_FORMAT,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let terrain_pipeline = pipeline("terrain", "vs_terrain", "fs_terrain", true, None, None);
        let overlay_pipeline =
            pipeline("overlay", "vs_overlay", "fs_overlay", false, Some(wgpu::BlendState::ALPHA_BLENDING), None);
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: std::mem::size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let (heights, bind_group, indices, index_count) = Self::terrain_resources(device, &layout, &uniforms, field);
        let mut r = Self {
            terrain_pipeline,
            overlay_pipeline,
            layout,
            uniforms,
            heights,
            bind_group,
            indices,
            index_count,
            dims: (field.spec().columns, field.spec().rows),
            targets: None,
        };
        r.upload_region(queue, field, field.spec().full_rect());
        r
    }

    fn terrain_resources(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        uniforms: &wgpu::Buffer,
        field: &Heightfield,
    ) -> (wgpu::Texture, wgpu::BindGroup, wgpu::Buffer, u32) {
        let s = field.spec();
        let heights = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("heights"),
            size: wgpu::Extent3d { width: s.columns, height: s.rows, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = heights.create_view(&Default::default());
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("terrain"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniforms.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&view) },
            ],
        });
        let (c, r) = (s.columns, s.rows);
        let mut idx = Vec::with_capacity(((c - 1) * (r - 1) * 6) as usize);
        for j in 0..r - 1 {
            for i in 0..c - 1 {
                let a = j * c + i;
                let (b, cc, d) = (a + 1, a + c + 1, a + c);
                // Diagonal a→cc matches Heightfield::surface_height.
                idx.extend_from_slice(&[a, cc, b, a, d, cc]);
            }
        }
        let indices = wgpu::util::DeviceExt::create_buffer_init(
            device,
            &wgpu::util::BufferInitDescriptor {
                label: Some("grid indices"),
                contents: bytemuck::cast_slice(&idx),
                usage: wgpu::BufferUsages::INDEX,
            },
        );
        (heights, bind_group, indices, idx.len() as u32)
    }

    /// Replaces the terrain (new or opened project).
    pub fn set_terrain(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, field: &Heightfield) {
        let dims = (field.spec().columns, field.spec().rows);
        if dims != self.dims {
            let (h, bg, i, n) = Self::terrain_resources(device, &self.layout, &self.uniforms, field);
            (self.heights, self.bind_group, self.indices, self.index_count, self.dims) = (h, bg, i, n, dims);
        }
        self.upload_region(queue, field, field.spec().full_rect());
    }

    /// Uploads only `rect` of the height raster.
    pub fn upload_region(&mut self, queue: &wgpu::Queue, field: &Heightfield, rect: Rect) {
        let rect = rect.intersect(field.spec().full_rect());
        if rect.is_empty() {
            return;
        }
        let data = field.read_rect(rect);
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.heights,
                mip_level: 0,
                origin: wgpu::Origin3d { x: rect.x0, y: rect.y0, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(&data),
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(rect.width() * 4), rows_per_image: None },
            wgpu::Extent3d { width: rect.width(), height: rect.height(), depth_or_array_layers: 1 },
        );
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
        self.targets = Some(Targets {
            size,
            msaa: tex("viewport msaa", COLOR_FORMAT, SAMPLES, ra),
            depth: tex("viewport depth", DEPTH_FORMAT, SAMPLES, ra),
            resolve: tex("viewport colour", COLOR_FORMAT, 1, ra | wgpu::TextureUsages::TEXTURE_BINDING),
        });
        true
    }

    /// The resolved colour of the last frame (for compositing in the UI).
    pub fn output_view(&self) -> Option<&wgpu::TextureView> {
        self.targets.as_ref().map(|t| &t.resolve)
    }

    /// Renders one viewport frame. Returns true when the output texture was recreated.
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: [u32; 2],
        camera: &Camera,
        field: &Heightfield,
        color_range: (f32, f32),
        brush: Option<BrushVisual>,
        view: ViewOptions,
    ) -> bool {
        let size = [size[0].max(1), size[1].max(1)];
        let recreated = self.ensure_targets(device, size);
        let s = field.spec();
        let (fw, fl) = s.footprint();
        let half = s.spacing * 0.5;
        let eye = camera.eye();
        let b = brush;
        let g = Globals {
            view_proj: camera.view_proj(size[0] as f32 / size[1] as f32).to_cols_array_2d(),
            camera_pos: [eye.x, eye.y, eye.z, camera.distance],
            origin_spacing: [s.origin[0], s.origin[1], s.origin[2], s.spacing],
            dims: [s.columns as f32, s.rows as f32, color_range.0, color_range.1],
            brush: b.map_or([0.0; 4], |b| [b.x, b.z, b.radius, 1.0]),
            brush_color: b.map_or([0.0; 4], |b| [b.color[0], b.color[1], b.color[2], 1.0]),
            brush_extra: b.map_or([0.0; 4], |b| {
                [b.flatten_y.unwrap_or(0.0), b.flatten_y.is_some() as u32 as f32, b.falloff as f32, 0.0]
            }),
            flags: [view.wireframe as u32 as f32, view.elevation_colors as u32 as f32, view.grid as u32 as f32, camera.ortho as u32 as f32],
            hull: [s.origin[0] + half, s.origin[2] + half, s.origin[0] + fw - half, s.origin[2] + fl - half],
            light_dir: { let l = Vec3::new(0.6, 0.5, 0.3).normalize(); [l.x, l.y, l.z, 0.0] },
        };
        queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&g));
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
                        load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.0065, g: 0.0070, b: 0.0085, a: 1.0 }),
                        store: wgpu::StoreOp::Discard,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &t.depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.bind_group, &[]);
            pass.set_pipeline(&self.terrain_pipeline);
            pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..self.index_count, 0, 0..1);
            let instances = if b.is_some_and(|b| b.flatten_y.is_some()) { 2 } else { 1 };
            let first = if view.grid { 0 } else { 1 };
            if first < instances {
                pass.set_pipeline(&self.overlay_pipeline);
                pass.draw(0..6, first..instances);
            }
        }
        queue.submit([enc.finish()]);
        recreated
    }
}
