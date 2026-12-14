//! Vegetation preview. Placements are never drawn as final Roblox instances: each one is a
//! GPU instance of a proxy (crossed cards for clumps, a box for heroes) with near/mid/far
//! thinning in the vertex shader, plus a draped overlay for per-cell density heat, cell
//! boundaries and the mask being edited, and native-grass tufts only on the Grass material.

use bytemuck::{Pod, Zeroable};

use crate::{COLOR_FORMAT, DEPTH_FORMAT, SAMPLES};

/// One proxy instance (64 bytes, vertex buffer with instance step).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct VegInstance {
    pub pos: [f32; 3],
    /// 0 = clump (cards), 1 = hero (box).
    pub kind: f32,
    /// Proxy size (placeholder size × scale).
    pub size: [f32; 3],
    /// Stable 0–1 value used for mid-range thinning (the placement's keep hash).
    pub hash: f32,
    /// (cos yaw, sin yaw).
    pub dir: [f32; 2],
    /// Horizontal top offset per stud of height (lean).
    pub lean: [f32; 2],
    pub color: [f32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VegOptions {
    pub instances: bool,
    pub heat: bool,
    pub cells: bool,
    pub mask: bool,
    /// Native grass preview: blade height in studs (None = off).
    pub native_grass: Option<f32>,
    /// Clumps: all within `near`, a `mid_keep` fraction up to `far`, none beyond. Heroes up to `hero_far`.
    pub near: f32,
    pub far: f32,
    pub mid_keep: f32,
    pub hero_far: f32,
    /// Grass preview centre (world x, z) and radius in samples.
    pub grass_centre: [f32; 2],
    pub grass_radius: u32,
    pub grass_material: u32,
}

impl Default for VegOptions {
    fn default() -> Self {
        Self {
            instances: true,
            heat: false,
            cells: false,
            mask: false,
            native_grass: None,
            near: 160.0,
            far: 480.0,
            mid_keep: 0.35,
            hero_far: 2000.0,
            grass_centre: [0.0, 0.0],
            grass_radius: 48,
            grass_material: 7,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Params {
    cell: [f32; 4],
    dims: [f32; 4],
    flags: [f32; 4],
    lod: [f32; 4],
    grass: [f32; 4],
    misc: [f32; 4],
}

pub struct VegetationRenderer {
    inst_pipeline: wgpu::RenderPipeline,
    grass_pipeline: wgpu::RenderPipeline,
    heat_pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    params: wgpu::Buffer,
    bind: wgpu::BindGroup,
    heat: wgpu::Texture,
    mask: wgpu::Texture,
    heat_dims: (u32, u32),
    mask_dims: (u32, u32),
    instances: Option<(wgpu::Buffer, u64)>,
    clumps: u32,
    heroes: u32,
    cell_origin: [f32; 2],
    pub opts: VegOptions,
}

fn texture(device: &wgpu::Device, label: &str, (w, h): (u32, u32), format: wgpu::TextureFormat) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: w.max(1), height: h.max(1), depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

impl VegetationRenderer {
    /// `terrain_layout` is the renderer's group-0 layout (globals, heights, materials, masks).
    pub fn new(device: &wgpu::Device, terrain_layout: &wgpu::BindGroupLayout) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("vegetation.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("vegetation.wgsl").into()),
        });
        let tex_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("vegetation"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
                tex_entry(1),
                tex_entry(2),
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("vegetation"),
            bind_group_layouts: &[Some(terrain_layout), Some(&layout)],
            immediate_size: 0,
        });
        let attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32, 2 => Float32x3, 3 => Float32, 4 => Float32x2, 5 => Float32x2, 6 => Float32x4];
        let inst_buf = [Some(wgpu::VertexBufferLayout { array_stride: std::mem::size_of::<VegInstance>() as u64, step_mode: wgpu::VertexStepMode::Instance, attributes: &attrs })];
        let make = |label: &str, vs: &str, fs: &str, buffers: &[Option<wgpu::VertexBufferLayout>], depth_write: bool, blend: Option<wgpu::BlendState>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pl),
                vertex: wgpu::VertexState { module: &shader, entry_point: Some(vs), compilation_options: Default::default(), buffers },
                primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, ..Default::default() },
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
        let inst_pipeline = make("vegetation instances", "vs_inst", "fs_inst", &inst_buf, true, None);
        let grass_pipeline = make("native grass", "vs_grass", "fs_inst", &[], true, None);
        let heat_pipeline = make("vegetation overlay", "vs_heat", "fs_heat", &[], false, Some(wgpu::BlendState::ALPHA_BLENDING));
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vegetation params"),
            size: std::mem::size_of::<Params>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let heat = texture(device, "vegetation heat", (1, 1), wgpu::TextureFormat::Rgba8Unorm);
        let mask = texture(device, "vegetation mask", (1, 1), wgpu::TextureFormat::R8Unorm);
        let bind = Self::bind(device, &layout, &params, &heat, &mask);
        Self {
            inst_pipeline,
            grass_pipeline,
            heat_pipeline,
            layout,
            params,
            bind,
            heat,
            mask,
            heat_dims: (1, 1),
            mask_dims: (1, 1),
            instances: None,
            clumps: 0,
            heroes: 0,
            cell_origin: [0.0, 0.0],
            opts: VegOptions::default(),
        }
    }

    fn bind(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, params: &wgpu::Buffer, heat: &wgpu::Texture, mask: &wgpu::Texture) -> wgpu::BindGroup {
        let (hv, mv) = (heat.create_view(&Default::default()), mask.create_view(&Default::default()));
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vegetation"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: params.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&hv) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&mv) },
            ],
        })
    }

    /// Instances: clumps first (`clumps` of them), heroes after.
    pub fn set_instances(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, inst: &[VegInstance], clumps: u32) {
        let need = std::mem::size_of_val(inst) as u64;
        if need > 0 && self.instances.as_ref().is_none_or(|(_, cap)| *cap < need) {
            let cap = need.next_power_of_two();
            let buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("vegetation instances"),
                size: cap,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.instances = Some((buf, cap));
        }
        if let Some((b, _)) = &self.instances
            && need > 0
        {
            queue.write_buffer(b, 0, bytemuck::cast_slice(inst));
        }
        self.clumps = clumps.min(inst.len() as u32);
        self.heroes = inst.len() as u32 - self.clumps;
    }

    /// Per-cell RGBA heat (`cells` = cell columns × rows, row-major) and the cell grid origin.
    pub fn set_heat(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, cells: (u32, u32), rgba: &[u8], origin: [f32; 2]) {
        if cells != self.heat_dims {
            self.heat = texture(device, "vegetation heat", cells, wgpu::TextureFormat::Rgba8Unorm);
            self.heat_dims = cells;
            self.bind = Self::bind(device, &self.layout, &self.params, &self.heat, &self.mask);
        }
        self.cell_origin = origin;
        write(queue, &self.heat, cells, rgba, 4);
    }

    /// The mask shown by the overlay (u8 per terrain sample).
    pub fn set_mask(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, dims: (u32, u32), data: &[u8]) {
        if dims != self.mask_dims {
            self.mask = texture(device, "vegetation mask", dims, wgpu::TextureFormat::R8Unorm);
            self.mask_dims = dims;
            self.bind = Self::bind(device, &self.layout, &self.params, &self.heat, &self.mask);
        }
        write(queue, &self.mask, dims, data, 1);
    }

    pub fn instance_count(&self) -> u32 {
        self.clumps + self.heroes
    }

    /// Writes the per-frame parameters (call before the render pass).
    pub fn prepare(&self, queue: &wgpu::Queue) {
        let o = &self.opts;
        let f = |b: bool| b as u32 as f32;
        let p = Params {
            cell: [self.cell_origin[0], self.cell_origin[1], 64.0, 0.0],
            dims: [self.heat_dims.0 as f32, self.heat_dims.1 as f32, 0.0, 0.0],
            flags: [f(o.heat), f(o.cells), f(o.mask), 0.0],
            lod: [o.near, o.far, o.mid_keep, o.hero_far],
            grass: [o.grass_centre[0], o.grass_centre[1], o.grass_radius as f32, o.native_grass.unwrap_or(0.0)],
            misc: [o.grass_material as f32, 0.0, 0.0, 0.0],
        };
        queue.write_buffer(&self.params, 0, bytemuck::bytes_of(&p));
    }

    /// Draws inside the viewport pass. `terrain` is the group-0 bind group; `grid` and `grid_count`
    /// are the terrain index buffer, reused for the draped overlay.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, terrain: &wgpu::BindGroup, grid: &wgpu::Buffer, grid_count: u32) {
        let o = &self.opts;
        pass.set_bind_group(0, terrain, &[]);
        pass.set_bind_group(1, &self.bind, &[]);
        if o.instances
            && let Some((b, _)) = &self.instances
            && self.clumps + self.heroes > 0
        {
            pass.set_pipeline(&self.inst_pipeline);
            pass.set_vertex_buffer(0, b.slice(..));
            if self.clumps > 0 {
                pass.draw(0..12, 0..self.clumps);
            }
            if self.heroes > 0 {
                pass.draw(12..48, self.clumps..self.clumps + self.heroes);
            }
        }
        if o.native_grass.is_some() {
            let side = 2 * o.grass_radius + 1;
            pass.set_pipeline(&self.grass_pipeline);
            pass.draw(0..12, 0..side * side);
        }
        if o.heat || o.cells || o.mask {
            pass.set_pipeline(&self.heat_pipeline);
            pass.set_index_buffer(grid.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..grid_count, 0, 0..1);
        }
    }
}

fn write(queue: &wgpu::Queue, t: &wgpu::Texture, (w, h): (u32, u32), data: &[u8], bpp: u32) {
    if w == 0 || h == 0 || data.len() < (w * h * bpp) as usize {
        return;
    }
    queue.write_texture(
        wgpu::TexelCopyTextureInfo { texture: t, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        data,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * bpp), rows_per_image: Some(h) },
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
    );
}

#[cfg(test)]
mod tests {
    #[test]
    fn wgsl_parses_and_validates() {
        let src = include_str!("vegetation.wgsl");
        let module = naga::front::wgsl::parse_str(src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(src)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(std::mem::size_of::<super::VegInstance>(), 64);
    }
}

#[cfg(test)]
mod bench {
    use super::*;
    use crate::{Camera, ColorMode, FrameInputs, ViewOptions, ViewportRenderer};

    fn block_on<F: std::future::Future>(f: F) -> F::Output {
        let mut f = std::pin::pin!(f);
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        loop {
            if let std::task::Poll::Ready(v) = f.as_mut().poll(&mut cx) {
                return v;
            }
            std::thread::yield_now();
        }
    }

    /// Preview frame time on the local GPU: `cargo test -p astraeus-render --release -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn preview_frame_time() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let Ok(adapter) = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, ..Default::default() })) else {
            eprintln!("no GPU adapter; skipped");
            return;
        };
        let (device, queue) = block_on(adapter.request_device(&Default::default())).expect("device");
        let spec = astraeus_core::TerrainSpec { columns: 2048, rows: 1536, spacing: 4.0, origin: [-4096.0, 0.0, -3072.0] };
        let field = astraeus_core::Heightfield::flat(spec, 10.0).unwrap();
        let mut r = ViewportRenderer::new(&device, &queue, &field);
        r.upload_materials(&queue, spec.full_rect(), &vec![7u8; spec.sample_count()]);
        let palette = [[0.3f32, 0.5, 0.2, 0.1]; 22];
        let mut cam = Camera::default();
        cam.target = glam::Vec3::new(0.0, 10.0, 0.0);
        cam.distance = 300.0;
        let view = ViewOptions { color_mode: ColorMode::Material, wireframe: false, contour_interval: 0.0, grid: false, show_protection: false, show_selection: false, show_layer_mask: false, water: false, material_softness: 0.7, walk_deg: 35.0, hard_deg: 55.0, sun_azimuth: crate::DEFAULT_SUN.0, sun_elevation: crate::DEFAULT_SUN.1, reference_opacity: 0.0 };
        let mut frame = |r: &mut ViewportRenderer| {
            r.render(&device, &queue, FrameInputs { size: [1920, 1080], camera: &cam, field: &field, color_range: (0.0, 20.0), brush: None, view, water_y: None, lines: &[], triangles: &[], meshes: &[], palette: &palette });
            device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None }).unwrap();
        };
        let time = |r: &mut ViewportRenderer, frame: &mut dyn FnMut(&mut ViewportRenderer)| {
            for _ in 0..5 {
                frame(r);
            }
            let t = std::time::Instant::now();
            for _ in 0..30 {
                frame(r);
            }
            t.elapsed().as_secs_f64() * 1000.0 / 30.0
        };
        r.vegetation.opts.instances = false;
        let base = time(&mut r, &mut frame);
        println!("adapter: {:?}", adapter.get_info().name);
        println!("terrain only 1920x1080 MSAA4, 2048x1536 grid: {base:.2} ms");
        for n in [100_000u32, 400_000, 1_000_000] {
            let mut h = 1u32;
            let inst: Vec<VegInstance> = (0..n)
                .map(|k| {
                    h = astraeus_core::vegetation::hash::mix(h, k);
                    let u = |s| astraeus_core::vegetation::hash::u01(astraeus_core::vegetation::hash::mix(h, s)) as f32;
                    let hero = k % 20 == 0;
                    VegInstance { pos: [u(1) * 1600.0 - 800.0, 10.0, u(2) * 1600.0 - 800.0], kind: hero as u32 as f32, size: if hero { [4.0, 12.0, 4.0] } else { [1.2, 2.0, 1.2] }, hash: u(3), dir: [1.0, 0.0], lean: [0.0, 0.0], color: [0.3, 0.6, 0.2, 1.0] }
                })
                .collect();
            let (clumps, heroes): (Vec<_>, Vec<_>) = inst.into_iter().partition(|i| i.kind < 0.5);
            let nc = clumps.len() as u32;
            let all: Vec<VegInstance> = clumps.into_iter().chain(heroes).collect();
            r.vegetation.set_instances(&device, &queue, &all, nc);
            r.vegetation.opts = VegOptions { instances: true, heat: true, cells: true, native_grass: Some(2.0), ..Default::default() };
            r.vegetation.set_heat(&device, &queue, (128, 96), &vec![120u8; 128 * 96 * 4], [-4096.0, -3072.0]);
            let ms = time(&mut r, &mut frame);
            println!("{n:>8} proxies + heat + cells + native grass ({} tufts): {ms:.2} ms (+{:.2})", (2 * r.vegetation.opts.grass_radius + 1).pow(2), ms - base);
        }
    }
}
