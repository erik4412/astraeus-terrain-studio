struct Globals {
    view_proj: mat4x4<f32>,
    camera_pos: vec4<f32>,      // xyz, camera distance
    origin_spacing: vec4<f32>,  // origin xyz, spacing
    dims: vec4<f32>,            // columns, rows, colour range lo, hi
    brush: vec4<f32>,           // x, z, radius, visible
    brush_color: vec4<f32>,
    brush_extra: vec4<f32>,     // flatten world y, flatten visible, falloff id, inner ring
    mode: vec4<f32>,            // colour mode (0 clay, 1 elevation, 2 slope, 3 material), wireframe, contour interval (0 = off), grid
    overlays: vec4<f32>,        // protection, selection, layer mask, water level visible
    hull: vec4<f32>,            // sample-centre hull: min x, min z, max x, max z
    light_dir: vec4<f32>,       // xyz, water world y
    palette: array<vec4<f32>, 24>,
};

@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var heights: texture_2d<f32>;
@group(0) @binding(2) var materials: texture_2d<u32>;
@group(0) @binding(3) var masks: texture_2d<f32>;   // r = protection, g = selection, b = layer mask

fn h_at(i: i32, j: i32) -> f32 {
    let c = clamp(vec2<i32>(i, j), vec2<i32>(0, 0), vec2<i32>(i32(g.dims.x) - 1, i32(g.dims.y) - 1));
    return textureLoad(heights, c, 0).r;
}

fn cell_of(p: vec2<f32>) -> vec2<i32> {
    let q = (p - g.origin_spacing.xz) / g.origin_spacing.w;
    return clamp(vec2<i32>(floor(q)), vec2<i32>(0, 0), vec2<i32>(i32(g.dims.x) - 1, i32(g.dims.y) - 1));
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
    let world = vec3<f32>(g.origin_spacing.x + (f32(i) + 0.5) * s, g.origin_spacing.y + h, g.origin_spacing.z + (f32(j) + 0.5) * s);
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

fn slope_ramp(deg: f32) -> vec3<f32> {
    let flat = vec3<f32>(0.10, 0.32, 0.14);
    let mild = vec3<f32>(0.55, 0.55, 0.10);
    let steep = vec3<f32>(0.75, 0.30, 0.06);
    let cliff = vec3<f32>(0.70, 0.06, 0.08);
    if (deg < 15.0) { return mix(flat, mild, deg / 15.0); }
    if (deg < 35.0) { return mix(mild, steep, (deg - 15.0) / 20.0); }
    return mix(steep, cliff, clamp((deg - 35.0) / 20.0, 0.0, 1.0));
}

fn line_aa(v: f32) -> f32 {
    let w = max(fwidth(v), 1e-5);
    let d = abs(fract(v + 0.5) - 0.5) / w;
    return 1.0 - min(d, 1.0);
}

@fragment
fn fs_terrain(in: VsOut) -> @location(0) vec4<f32> {
    let n = normalize(in.normal);
    let l = normalize(g.light_dir.xyz);
    let cell = cell_of(in.world.xz);
    let mode = g.mode.x;
    var base = vec3<f32>(0.42, 0.42, 0.40);
    if (mode > 0.5 && mode < 1.5) {
        base = elevation_ramp(clamp((in.height - g.dims.z) / max(g.dims.w - g.dims.z, 1e-3), 0.0, 1.0));
    } else if (mode > 1.5 && mode < 2.5) {
        base = slope_ramp(degrees(acos(clamp(n.y, 0.0, 1.0))));
    } else if (mode > 2.5) {
        let m = textureLoad(materials, cell, 0).r;
        base = g.palette[min(m, 23u)].rgb;
    }
    let sky = vec3<f32>(0.30, 0.33, 0.38);
    let ground = vec3<f32>(0.10, 0.09, 0.085);
    let ambient = mix(ground, sky, n.y * 0.5 + 0.5);
    let key = max(dot(n, l), 0.0);
    let fill = max(dot(n, normalize(vec3<f32>(-l.x, 0.35, -l.z))), 0.0) * 0.18;
    let slope_dark = mix(0.72, 1.0, pow(clamp(n.y, 0.0, 1.0), 6.0));
    var color = base * (ambient * 0.6 + vec3<f32>(1.0, 0.96, 0.90) * key * 1.3 + fill) * slope_dark;

    if (g.mode.y > 0.5) {
        let gp = (in.world.xz - g.origin_spacing.xz) / g.origin_spacing.w - vec2<f32>(0.5);
        let w = fwidth(gp);
        let d = abs(fract(gp + vec2<f32>(0.5)) - vec2<f32>(0.5)) / max(w, vec2<f32>(1e-5));
        let line = 1.0 - min(min(d.x, d.y), 1.0);
        let fade = 1.0 - smoothstep(0.25, 0.6, max(w.x, w.y));
        color = mix(color, vec3<f32>(0.02, 0.02, 0.025), line * fade * 0.7);
    }
    if (g.mode.z > 0.0) {
        let v = in.height / g.mode.z;
        let major = line_aa(v / 5.0);
        color = mix(color, vec3<f32>(0.0, 0.0, 0.0), max(line_aa(v) * 0.35, major * 0.7));
    }
    let mk = textureLoad(masks, cell, 0);
    if (g.overlays.x > 0.5 && mk.r > 0.001) {
        // Protection: red tint with diagonal hatching.
        let hatch = step(0.5, fract((in.world.x + in.world.z) / (g.origin_spacing.w * 3.0)));
        color = mix(color, vec3<f32>(0.85, 0.18, 0.15), mk.r * (0.28 + 0.2 * hatch));
    }
    if (g.overlays.y > 0.5) {
        // Selection: outside dims, inside tints.
        color = mix(color * 0.55, mix(color, vec3<f32>(0.95, 0.75, 0.30), 0.18), mk.g);
    }
    if (g.overlays.z > 0.5) {
        color = mix(color, vec3<f32>(0.30, 0.55, 0.95), (1.0 - mk.b) * 0.45);
    }

    if (g.brush.w > 0.5) {
        let d = distance(in.world.xz, g.brush.xy);
        let r = g.brush.z;
        let fw = max(fwidth(d), 1e-4);
        let ring = 1.0 - smoothstep(0.0, 1.6 * fw, abs(d - r));
        let inner = 1.0 - smoothstep(0.0, 1.2 * fw, abs(d - r * g.brush_extra.w));
        let wgt = falloff(d / r, g.brush_extra.z);
        color = mix(color, g.brush_color.rgb, wgt * 0.16);
        color = mix(color, g.brush_color.rgb, ring * 0.95);
        color = mix(color, g.brush_color.rgb, inner * 0.25);
        let dot_r = 1.0 - smoothstep(0.0, 1.5 * fw, d - max(r * 0.015, 2.0 * fw));
        color = mix(color, g.brush_color.rgb, dot_r);
        if (g.brush_extra.y > 0.5 && d < r) {
            let dy = in.world.y - g.brush_extra.x;
            let fy = max(fwidth(dy), 1e-4);
            let contour = 1.0 - smoothstep(0.0, 1.5 * fy, abs(dy));
            color = mix(color, vec3<f32>(1.0, 1.0, 1.0), contour * 0.9);
        }
    }
    return vec4<f32>(color, 1.0);
}

// ---- Overlay planes: instance 0 = ground grid, 1 = flatten target disc, 2 = water level ----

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
    var half: vec2<f32>;
    var y: f32;
    let hull_c = 0.5 * (g.hull.xy + g.hull.zw);
    let hull_h = 0.5 * (g.hull.zw - g.hull.xy) + vec2<f32>(0.5 * g.origin_spacing.w);
    if (inst == 0u) {
        centre = hull_c;
        let e = max(hull_h.x, hull_h.y) * 8.0 + 2048.0;
        half = vec2<f32>(e, e);
        y = g.origin_spacing.y;
    } else if (inst == 1u) {
        centre = g.brush.xy;
        half = vec2<f32>(g.brush.z, g.brush.z);
        y = g.brush_extra.x;
    } else {
        centre = hull_c;
        half = hull_h;
        y = g.light_dir.w;
    }
    let world = vec3<f32>(centre.x + c.x * half.x, y, centre.y + c.y * half.y);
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
        // The terrain owns its footprint; the ground grid only surrounds it.
        if (p.x > g.hull.x && p.x < g.hull.z && p.y > g.hull.y && p.y < g.hull.w) {
            discard;
        }
        let minor = grid_line(p, 32.0);
        let major = grid_line(p, 256.0);
        let dist = distance(in.world, g.camera_pos.xyz);
        let fade = 1.0 - smoothstep(g.camera_pos.w * 0.8, g.camera_pos.w * 4.0, dist);
        let a = max(minor * 0.16, major * 0.38) * fade;
        if (a < 0.003) { discard; }
        return vec4<f32>(vec3<f32>(0.55, 0.57, 0.62), a);
    }
    if (in.kind == 2u) {
        return vec4<f32>(0.05, 0.22, 0.30, 0.55);
    }
    let d = distance(in.world.xz, g.brush.xy) / g.brush.z;
    if (d > 1.0) { discard; }
    let fw = fwidth(d);
    let rim = 1.0 - smoothstep(0.0, 2.0 * fw, 1.0 - d);
    return vec4<f32>(vec3<f32>(0.35, 0.85, 0.80), 0.16 + rim * 0.7);
}

// ---- Coloured lines and triangles (overlays, water ribbons) ----

struct ColOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn vs_color(@location(0) pos: vec3<f32>, @location(1) color: vec4<f32>) -> ColOut {
    // Pull slightly toward the camera so overlays on the surface win the depth test.
    let to_eye = g.camera_pos.xyz - pos;
    let p = pos + normalize(to_eye) * min(length(to_eye) * 0.002, 2.0);
    var out: ColOut;
    out.clip = g.view_proj * vec4<f32>(p, 1.0);
    out.color = color;
    return out;
}

@fragment
fn fs_color(in: ColOut) -> @location(0) vec4<f32> {
    return in.color;
}

// ---- Supporting meshes ----

struct Instance {
    model: mat4x4<f32>,
    color: vec4<f32>,
};
@group(1) @binding(0) var<uniform> inst: Instance;

struct MeshOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
};

@vertex
fn vs_mesh(@location(0) pos: vec3<f32>, @location(1) normal: vec3<f32>) -> MeshOut {
    var out: MeshOut;
    out.clip = g.view_proj * inst.model * vec4<f32>(pos, 1.0);
    out.normal = normalize((inst.model * vec4<f32>(normal, 0.0)).xyz);
    return out;
}

@fragment
fn fs_mesh(in: MeshOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    var n = normalize(in.normal);
    if (!front) { n = -n; }
    let l = normalize(g.light_dir.xyz);
    let ambient = mix(vec3<f32>(0.10, 0.09, 0.085), vec3<f32>(0.30, 0.33, 0.38), n.y * 0.5 + 0.5);
    let c = inst.color.rgb * (ambient * 0.7 + vec3<f32>(1.0, 0.96, 0.9) * max(dot(n, l), 0.0) * 1.1);
    return vec4<f32>(c, 1.0);
}
