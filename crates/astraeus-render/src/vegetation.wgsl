// Vegetation preview: GPU-instanced proxies (crossed cards for clumps, boxes for heroes),
// a draped overlay (per-cell density heat, 64-stud cell boundaries, the edited mask) and
// Roblox native grass tufts, drawn only where the terrain material is Grass.
// Group 0 is the terrain bind group (same layout and Globals as terrain.wgsl).

struct Globals {
    view_proj: mat4x4<f32>,
    camera_pos: vec4<f32>,
    origin_spacing: vec4<f32>,
    dims: vec4<f32>,
    brush: vec4<f32>,
    brush_color: vec4<f32>,
    brush_extra: vec4<f32>,
    mode: vec4<f32>,
    overlays: vec4<f32>,
    hull: vec4<f32>,
    light_dir: vec4<f32>,
    extra: vec4<f32>, // must match terrain.wgsl / Globals in lib.rs
    palette: array<vec4<f32>, 24>,
};

@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var heights: texture_2d<f32>;
@group(0) @binding(2) var materials: texture_2d<u32>;

struct Params {
    cell: vec4<f32>,   // cell origin x, z, cell size, unused
    dims: vec4<f32>,   // cell columns, cell rows, unused, unused
    flags: vec4<f32>,  // heat, cell lines, mask, unused
    lod: vec4<f32>,    // near, far, mid-range keep fraction, hero far
    grass: vec4<f32>,  // centre x, z, radius in samples, blade height
    misc: vec4<f32>,   // Grass material index
};

@group(1) @binding(0) var<uniform> p: Params;
@group(1) @binding(1) var heat: texture_2d<f32>;
@group(1) @binding(2) var mask: texture_2d<f32>;

fn h_at(i: i32, j: i32) -> f32 {
    let c = clamp(vec2<i32>(i, j), vec2<i32>(0, 0), vec2<i32>(i32(g.dims.x) - 1, i32(g.dims.y) - 1));
    return textureLoad(heights, c, 0).r;
}

// ---- Draped overlay ----

struct HeatOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
};

@vertex
fn vs_heat(@builtin(vertex_index) vi: u32) -> HeatOut {
    let cols = u32(g.dims.x);
    let i = i32(vi % cols);
    let j = i32(vi / cols);
    let s = g.origin_spacing.w;
    let world = vec3<f32>(g.origin_spacing.x + (f32(i) + 0.5) * s, g.origin_spacing.y + h_at(i, j), g.origin_spacing.z + (f32(j) + 0.5) * s);
    let to_eye = g.camera_pos.xyz - world;
    let lifted = world + normalize(to_eye) * min(length(to_eye) * 0.002, 2.0);
    var out: HeatOut;
    out.clip = g.view_proj * vec4<f32>(lifted, 1.0);
    out.world = world;
    return out;
}

@fragment
fn fs_heat(in: HeatOut) -> @location(0) vec4<f32> {
    var col = vec3<f32>(0.0);
    var a = 0.0;
    let gp = (in.world.xz - p.cell.xy) / p.cell.z;
    let cell = clamp(vec2<i32>(floor(gp)), vec2<i32>(0, 0), vec2<i32>(i32(p.dims.x) - 1, i32(p.dims.y) - 1));
    if (p.flags.x > 0.5) {
        let h = textureLoad(heat, cell, 0);
        col = h.rgb;
        a = h.a;
    }
    if (p.flags.z > 0.5) {
        let q = (in.world.xz - g.origin_spacing.xz) / g.origin_spacing.w;
        let sc = clamp(vec2<i32>(floor(q)), vec2<i32>(0, 0), vec2<i32>(i32(g.dims.x) - 1, i32(g.dims.y) - 1));
        let m = textureLoad(mask, sc, 0).r;
        col = mix(col, vec3<f32>(0.85, 0.25, 0.85), m * 0.8);
        a = max(a, m * 0.5);
    }
    if (p.flags.y > 0.5) {
        let w = fwidth(gp);
        let d = abs(fract(gp + vec2<f32>(0.5)) - vec2<f32>(0.5)) / max(w, vec2<f32>(1e-5));
        let line = 1.0 - min(min(d.x, d.y), 1.0);
        col = mix(col, vec3<f32>(0.95, 0.95, 0.85), line);
        a = max(a, line * 0.75);
    }
    if (a < 0.003) {
        discard;
    }
    return vec4<f32>(col, a);
}

// ---- Instanced proxies ----

fn card_vertex(vi: u32) -> vec3<f32> {
    // Two crossed unit quads (x/y plane and z/y plane), 6 vertices each.
    var q = array<vec2<f32>, 6>(vec2<f32>(-0.5, 0.0), vec2<f32>(0.5, 0.0), vec2<f32>(0.5, 1.0), vec2<f32>(-0.5, 0.0), vec2<f32>(0.5, 1.0), vec2<f32>(-0.5, 1.0));
    let c = q[vi % 6u];
    if (vi < 6u) {
        return vec3<f32>(c.x, c.y, 0.0);
    }
    return vec3<f32>(0.0, c.y, c.x);
}

fn box_vertex(vi: u32) -> array<vec3<f32>, 2> {
    // 6 faces × 2 triangles of a unit box on the ground (x, z in [-0.5, 0.5], y in [0, 1]).
    var q = array<vec2<f32>, 6>(vec2<f32>(-0.5, -0.5), vec2<f32>(0.5, -0.5), vec2<f32>(0.5, 0.5), vec2<f32>(-0.5, -0.5), vec2<f32>(0.5, 0.5), vec2<f32>(-0.5, 0.5));
    let f = vi / 6u;
    let c = q[vi % 6u];
    var pos: vec3<f32>;
    var n: vec3<f32>;
    switch f {
        case 0u: { pos = vec3<f32>(0.5, c.x + 0.5, c.y); n = vec3<f32>(1.0, 0.0, 0.0); }
        case 1u: { pos = vec3<f32>(-0.5, c.y + 0.5, c.x); n = vec3<f32>(-1.0, 0.0, 0.0); }
        case 2u: { pos = vec3<f32>(c.y, 1.0, c.x); n = vec3<f32>(0.0, 1.0, 0.0); }
        case 3u: { pos = vec3<f32>(c.x, 0.0, c.y); n = vec3<f32>(0.0, -1.0, 0.0); }
        case 4u: { pos = vec3<f32>(c.x, c.y + 0.5, 0.5); n = vec3<f32>(0.0, 0.0, 1.0); }
        default: { pos = vec3<f32>(c.y, c.x + 0.5, -0.5); n = vec3<f32>(0.0, 0.0, -1.0); }
    }
    return array<vec3<f32>, 2>(pos, n);
}

struct InstOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) color: vec3<f32>,
};

const CULLED: vec4<f32> = vec4<f32>(0.0, 0.0, -2.0, 1.0);

fn shade(base: vec3<f32>, n: vec3<f32>, up: f32) -> vec3<f32> {
    let l = g.light_dir.xyz;
    let lambert = abs(dot(normalize(n), l)) * 0.55 + 0.45;
    return base * lambert * (0.55 + 0.45 * up);
}

@vertex
fn vs_inst(
    @builtin(vertex_index) vi: u32,
    @location(0) pos: vec3<f32>,
    @location(1) kind: f32,
    @location(2) size: vec3<f32>,
    @location(3) hash: f32,
    @location(4) dir: vec2<f32>,
    @location(5) lean: vec2<f32>,
    @location(6) color: vec4<f32>,
) -> InstOut {
    var out: InstOut;
    let d = distance(g.camera_pos.xyz, pos);
    let hero = kind > 0.5;
    if ((hero && d > p.lod.w) || (!hero && (d > p.lod.y || (d > p.lod.x && hash > p.lod.z)))) {
        out.clip = CULLED;
        out.color = vec3<f32>(0.0);
        return out;
    }
    var local: vec3<f32>;
    var n: vec3<f32>;
    if (vi < 12u) {
        local = card_vertex(vi);
        n = select(vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(1.0, 0.0, 0.0), vi >= 6u);
    } else {
        let b = box_vertex(vi - 12u);
        local = b[0];
        n = b[1];
    }
    let s = local * size;
    let r = vec3<f32>(dir.x * s.x - dir.y * s.z, s.y, dir.y * s.x + dir.x * s.z);
    let rn = vec3<f32>(dir.x * n.x - dir.y * n.z, n.y, dir.y * n.x + dir.x * n.z);
    let world = pos + r + vec3<f32>(lean.x * s.y, 0.0, lean.y * s.y);
    out.clip = g.view_proj * vec4<f32>(world, 1.0);
    out.color = shade(color.rgb, rn, local.y);
    return out;
}

@fragment
fn fs_inst(in: InstOut) -> @location(0) vec4<f32> {
    return vec4<f32>(in.color, 1.0);
}

// ---- Native Roblox grass (Grass material only) ----

fn hash2(i: i32, j: i32) -> f32 {
    var x = u32(i) * 747796405u + u32(j) * 2891336453u;
    x = (x ^ (x >> 16u)) * 2246822519u;
    x = x ^ (x >> 13u);
    return f32(x & 0xFFFFu) / 65535.0;
}

@vertex
fn vs_grass(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> InstOut {
    var out: InstOut;
    out.color = vec3<f32>(0.0);
    let r = i32(p.grass.z);
    let side = 2 * r + 1;
    let s = g.origin_spacing.w;
    let ci = i32(floor((p.grass.x - g.origin_spacing.x) / s)) + i32(ii) % side - r;
    let cj = i32(floor((p.grass.y - g.origin_spacing.z) / s)) + i32(ii) / side - r;
    if (ci < 0 || cj < 0 || ci >= i32(g.dims.x) || cj >= i32(g.dims.y) || textureLoad(materials, vec2<i32>(ci, cj), 0).r != u32(p.misc.x)) {
        out.clip = CULLED;
        return out;
    }
    let jx = hash2(ci, cj) - 0.5;
    let jz = hash2(cj, ci) - 0.5;
    let x = g.origin_spacing.x + (f32(ci) + 0.5 + jx * 0.6) * s;
    let z = g.origin_spacing.z + (f32(cj) + 0.5 + jz * 0.6) * s;
    let pos = vec3<f32>(x, g.origin_spacing.y + h_at(ci, cj), z);
    if (distance(g.camera_pos.xyz, pos) > p.lod.y) {
        out.clip = CULLED;
        return out;
    }
    let local = card_vertex(vi % 12u);
    let world = pos + local * vec3<f32>(s * 0.9, p.grass.w, s * 0.9);
    out.clip = g.view_proj * vec4<f32>(world, 1.0);
    out.color = g.palette[u32(p.misc.x)].rgb * (0.7 + 0.5 * local.y);
    return out;
}
