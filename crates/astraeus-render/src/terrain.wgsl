struct Globals {
    view_proj: mat4x4<f32>,
    camera_pos: vec4<f32>,
    origin_spacing: vec4<f32>, // origin xyz, spacing
    dims: vec4<f32>,           // columns, rows, colour range lo, hi
    brush: vec4<f32>,          // x, z, radius, visible
    brush_color: vec4<f32>,
    brush_extra: vec4<f32>,    // flatten world y, flatten visible, falloff id, unused
    flags: vec4<f32>,          // wireframe, elevation colours, grid, ortho
    hull: vec4<f32>,           // sample-centre hull: min x, min z, max x, max z
    light_dir: vec4<f32>,
};

@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var heights: texture_2d<f32>;

fn h_at(i: i32, j: i32) -> f32 {
    let c = clamp(vec2<i32>(i, j), vec2<i32>(0, 0), vec2<i32>(i32(g.dims.x) - 1, i32(g.dims.y) - 1));
    return textureLoad(heights, c, 0).r;
}

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) height: f32,
};

@vertex
fn vs_terrain(@builtin(vertex_index) vi: u32) -> VsOut {
    let cols = u32(g.dims.x);
    let i = i32(vi % cols);
    let j = i32(vi / cols);
    let s = g.origin_spacing.w;
    let h = h_at(i, j);
    let world = vec3<f32>(
        g.origin_spacing.x + (f32(i) + 0.5) * s,
        g.origin_spacing.y + h,
        g.origin_spacing.z + (f32(j) + 0.5) * s,
    );
    let i0 = max(i - 1, 0);
    let i1 = min(i + 1, i32(g.dims.x) - 1);
    let j0 = max(j - 1, 0);
    let j1 = min(j + 1, i32(g.dims.y) - 1);
    let dhdx = (h_at(i1, j) - h_at(i0, j)) / (f32(i1 - i0) * s);
    let dhdz = (h_at(i, j1) - h_at(i, j0)) / (f32(j1 - j0) * s);
    var out: VsOut;
    out.clip = g.view_proj * vec4<f32>(world, 1.0);
    out.world = world;
    out.normal = normalize(vec3<f32>(-dhdx, 1.0, -dhdz));
    out.height = h;
    return out;
}

fn falloff(t: f32, id: f32) -> f32 {
    if (t >= 1.0) { return 0.0; }
    if (id < 0.5) { return 1.0 - t * t * (3.0 - 2.0 * t); }
    if (id < 1.5) { return 1.0 - t; }
    if (id < 2.5) { return sqrt(1.0 - t * t); }
    return 1.0;
}

fn elevation_ramp(t: f32) -> vec3<f32> {
    let c0 = vec3<f32>(0.035, 0.09, 0.13);
    let c1 = vec3<f32>(0.10, 0.24, 0.20);
    let c2 = vec3<f32>(0.42, 0.36, 0.20);
    let c3 = vec3<f32>(0.80, 0.78, 0.74);
    if (t < 0.33) { return mix(c0, c1, t / 0.33); }
    if (t < 0.66) { return mix(c1, c2, (t - 0.33) / 0.33); }
    return mix(c2, c3, (t - 0.66) / 0.34);
}

@fragment
fn fs_terrain(in: VsOut) -> @location(0) vec4<f32> {
    let n = normalize(in.normal);
    let l = normalize(g.light_dir.xyz);
    var base = vec3<f32>(0.42, 0.42, 0.40);
    if (g.flags.y > 0.5) {
        let t = clamp((in.height - g.dims.z) / max(g.dims.w - g.dims.z, 1e-3), 0.0, 1.0);
        base = elevation_ramp(t);
    }
    let sky = vec3<f32>(0.30, 0.33, 0.38);
    let ground = vec3<f32>(0.10, 0.09, 0.085);
    let ambient = mix(ground, sky, n.y * 0.5 + 0.5);
    let key = max(dot(n, l), 0.0);
    let fill = max(dot(n, normalize(vec3<f32>(-l.x, 0.35, -l.z))), 0.0) * 0.18;
    // Steep faces darken slightly so relief reads even under flat light.
    let slope = mix(0.72, 1.0, pow(clamp(n.y, 0.0, 1.0), 6.0));
    var color = base * (ambient * 0.6 + vec3<f32>(1.0, 0.96, 0.90) * key * 1.3 + fill) * slope;

    // Cell wireframe on the sample grid.
    if (g.flags.x > 0.5) {
        let gp = (in.world.xz - g.origin_spacing.xz) / g.origin_spacing.w - vec2<f32>(0.5);
        let w = fwidth(gp);
        let d = abs(fract(gp + vec2<f32>(0.5)) - vec2<f32>(0.5)) / max(w, vec2<f32>(1e-5));
        let line = 1.0 - min(min(d.x, d.y), 1.0);
        let fade = 1.0 - smoothstep(0.25, 0.6, max(w.x, w.y));
        color = mix(color, vec3<f32>(0.02, 0.02, 0.025), line * fade * 0.7);
    }

    // Brush footprint, projected onto the surface.
    if (g.brush.w > 0.5) {
        let d = distance(in.world.xz, g.brush.xy);
        let r = g.brush.z;
        let fw = max(fwidth(d), 1e-4);
        let ring = 1.0 - smoothstep(0.0, 1.6 * fw, abs(d - r));
        let inner = 1.0 - smoothstep(0.0, 1.2 * fw, abs(d - r * 0.5));
        let wgt = falloff(d / r, g.brush_extra.z);
        color = mix(color, g.brush_color.rgb, wgt * 0.16);
        color = mix(color, g.brush_color.rgb, ring * 0.95);
        color = mix(color, g.brush_color.rgb, inner * 0.25);
        let dot_r = 1.0 - smoothstep(0.0, 1.5 * fw, d - max(r * 0.015, 2.0 * fw));
        color = mix(color, g.brush_color.rgb, dot_r);
        // Where the flatten target plane meets the surface.
        if (g.brush_extra.y > 0.5 && d < r) {
            let dy = in.world.y - g.brush_extra.x;
            let fy = max(fwidth(dy), 1e-4);
            let contour = 1.0 - smoothstep(0.0, 1.5 * fy, abs(dy));
            color = mix(color, vec3<f32>(1.0, 1.0, 1.0), contour * 0.9);
        }
    }
    return vec4<f32>(color, 1.0);
}

// ---- Overlays: instance 0 = ground grid, instance 1 = flatten target disc ----

struct OvOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) @interpolate(flat) kind: u32,
};

@vertex
fn vs_overlay(@builtin(vertex_index) vi: u32, @builtin(instance_index) inst: u32) -> OvOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0),
    );
    let c = corners[vi];
    var centre: vec2<f32>;
    var half: f32;
    var y: f32;
    if (inst == 0u) {
        centre = 0.5 * (g.hull.xy + g.hull.zw);
        half = max(g.hull.z - g.hull.x, g.hull.w - g.hull.y) * 4.0 + 2048.0;
        y = g.origin_spacing.y;
    } else {
        centre = g.brush.xy;
        half = g.brush.z;
        y = g.brush_extra.x;
    }
    let world = vec3<f32>(centre.x + c.x * half, y, centre.y + c.y * half);
    var out: OvOut;
    out.clip = g.view_proj * vec4<f32>(world, 1.0);
    out.world = world;
    out.kind = inst;
    return out;
}

fn grid_line(p: vec2<f32>, cell: f32) -> f32 {
    let q = p / cell;
    let w = fwidth(q);
    let d = abs(fract(q + vec2<f32>(0.5)) - vec2<f32>(0.5)) / max(w, vec2<f32>(1e-5));
    let fade = 1.0 - smoothstep(0.15, 0.5, max(w.x, w.y));
    return (1.0 - min(min(d.x, d.y), 1.0)) * fade;
}

@fragment
fn fs_overlay(in: OvOut) -> @location(0) vec4<f32> {
    if (in.kind == 0u) {
        let p = in.world.xz;
        if (p.x > g.hull.x && p.x < g.hull.z && p.y > g.hull.y && p.y < g.hull.w) {
            discard;
        }
        let minor = grid_line(p, 32.0);
        let major = grid_line(p, 256.0);
        let dist = distance(in.world, g.camera_pos.xyz);
        let fade = 1.0 - smoothstep(g.camera_pos.w * 0.6, g.camera_pos.w * 2.5, dist);
        let a = max(minor * 0.22, major * 0.5) * fade;
        if (a < 0.003) { discard; }
        return vec4<f32>(vec3<f32>(0.55, 0.57, 0.62), a);
    }
    let d = distance(in.world.xz, g.brush.xy) / g.brush.z;
    if (d > 1.0) { discard; }
    let fw = fwidth(d);
    let rim = 1.0 - smoothstep(0.0, 2.0 * fw, 1.0 - d);
    return vec4<f32>(vec3<f32>(0.35, 0.85, 0.80), 0.16 + rim * 0.7);
}
