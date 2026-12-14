//! Wavefront OBJ loader for reference and composition meshes.
//!
//! Chosen because it is plain text, widely exported (Blender, Plasticity,
//! Roblox Studio "Export Selection"), and needs no extra dependency.
//! Supported: `v x y z`, `f` with `v`, `v/vt`, `v//vn` or `v/vt/vn` indices
//! (1-based or negative), polygons (fan-triangulated). Ignored: texture
//! coordinates, normals (flat normals are computed), materials, groups,
//! lines, curves. Units are taken as studs.

use std::path::Path;

pub const MAX_TRIANGLES: usize = 4_000_000;
pub const MAX_FILE_BYTES: u64 = 512 << 20;

pub struct MeshData {
    /// Three vertices per triangle (flat shading).
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub min: [f32; 3],
    pub max: [f32; 3],
}

impl MeshData {
    pub fn triangle_count(&self) -> usize {
        self.positions.len() / 3
    }
}

pub fn load_obj(path: &Path) -> Result<MeshData, String> {
    let len = std::fs::metadata(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?.len();
    if len > MAX_FILE_BYTES {
        return Err(format!("{} is larger than the 512 MB limit", path.display()));
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    parse_obj(&text)
}

/// Blender OBJ as terrain (F128): the mesh's top surface sampled on `spec`'s grid. The mesh is centred on the
/// footprint; `studs_per_unit` scales it (Blender metres → studs ≈ 3.57), or with `fit` it is scaled to fit the
/// footprint. Heights are relative to the mesh's lowest point. `None` where no triangle covers a sample.
pub fn rasterize_top(mesh: &MeshData, spec: &astraeus_core::TerrainSpec, studs_per_unit: f32, fit: bool) -> Vec<Option<f32>> {
    let (fw, fl) = spec.footprint();
    let (mw, ml) = ((mesh.max[0] - mesh.min[0]).max(1e-6), (mesh.max[2] - mesh.min[2]).max(1e-6));
    let k = if fit { (fw / mw).min(fl / ml) } else { studs_per_unit.max(1e-6) };
    let (cx, cz) = ((mesh.min[0] + mesh.max[0]) * 0.5, (mesh.min[2] + mesh.max[2]) * 0.5);
    let (ox, oz) = (spec.origin[0] + fw * 0.5, spec.origin[2] + fl * 0.5);
    let w = |p: [f32; 3]| [ox + (p[0] - cx) * k, (p[1] - mesh.min[1]) * k, oz + (p[2] - cz) * k];
    let (c, r) = (spec.columns as usize, spec.rows as usize);
    let mut out: Vec<Option<f32>> = vec![None; c * r];
    for t in mesh.positions.as_chunks::<3>().0 {
        let (a, b, d) = (w(t[0]), w(t[1]), w(t[2]));
        let area = (b[0] - a[0]) * (d[2] - a[2]) - (d[0] - a[0]) * (b[2] - a[2]);
        if area.abs() < 1e-9 {
            continue; // vertical or degenerate in plan view
        }
        let g = |x: f32, z: f32| spec.world_to_grid(x, z);
        let (g0, g1, g2) = (g(a[0], a[2]), g(b[0], b[2]), g(d[0], d[2]));
        let i0 = g0.0.min(g1.0).min(g2.0).ceil().max(0.0) as usize;
        let i1 = (g0.0.max(g1.0).max(g2.0).floor().max(-1.0) as isize).min(c as isize - 1);
        let j0 = g0.1.min(g1.1).min(g2.1).ceil().max(0.0) as usize;
        let j1 = (g0.1.max(g1.1).max(g2.1).floor().max(-1.0) as isize).min(r as isize - 1);
        if i1 < 0 || j1 < 0 {
            continue;
        }
        for j in j0..=j1 as usize {
            for i in i0..=i1 as usize {
                let (x, z) = spec.sample_xz(i as u32, j as u32);
                let u = ((x - a[0]) * (d[2] - a[2]) - (d[0] - a[0]) * (z - a[2])) / area;
                let v = ((b[0] - a[0]) * (z - a[2]) - (x - a[0]) * (b[2] - a[2])) / area;
                if u < -1e-5 || v < -1e-5 || u + v > 1.0 + 1e-5 {
                    continue;
                }
                let y = a[1] + (b[1] - a[1]) * u + (d[1] - a[1]) * v;
                let o = &mut out[j * c + i];
                *o = Some(o.map_or(y, |h: f32| h.max(y)));
            }
        }
    }
    out
}

pub fn parse_obj(text: &str) -> Result<MeshData, String> {
    let mut verts: Vec<[f32; 3]> = Vec::new();
    let mut positions = Vec::new();
    for (ln, line) in text.lines().enumerate() {
        let mut it = line.split_whitespace();
        match it.next() {
            Some("v") => {
                let mut p = [0.0f32; 3];
                for c in &mut p {
                    *c = it
                        .next()
                        .and_then(|t| t.parse().ok())
                        .filter(|v: &f32| v.is_finite())
                        .ok_or_else(|| format!("line {}: invalid vertex", ln + 1))?;
                }
                verts.push(p);
            }
            Some("f") => {
                let idx: Result<Vec<usize>, String> = it
                    .map(|t| {
                        let first = t.split('/').next().unwrap_or("");
                        let i: i64 = first.parse().map_err(|_| format!("line {}: invalid face index '{t}'", ln + 1))?;
                        let n = verts.len() as i64;
                        let k = if i > 0 { i - 1 } else { n + i };
                        if k < 0 || k >= n {
                            return Err(format!("line {}: face index {i} out of range", ln + 1));
                        }
                        Ok(k as usize)
                    })
                    .collect();
                let idx = idx?;
                if idx.len() < 3 {
                    return Err(format!("line {}: face needs at least 3 vertices", ln + 1));
                }
                for k in 1..idx.len() - 1 {
                    positions.extend_from_slice(&[verts[idx[0]], verts[idx[k]], verts[idx[k + 1]]]);
                }
                if positions.len() / 3 > MAX_TRIANGLES {
                    return Err(format!("mesh exceeds {MAX_TRIANGLES} triangles"));
                }
            }
            _ => {}
        }
    }
    if positions.is_empty() {
        return Err("the file contains no faces".into());
    }
    let mut normals = Vec::with_capacity(positions.len());
    let (mut min, mut max) = ([f32::MAX; 3], [f32::MIN; 3]);
    for t in positions.chunks_exact(3) {
        let (a, b, c) = (t[0], t[1], t[2]);
        let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        let n = if l > 0.0 { [n[0] / l, n[1] / l, n[2] / l] } else { [0.0, 1.0, 0.0] };
        normals.extend_from_slice(&[n, n, n]);
        for p in t {
            for a in 0..3 {
                min[a] = min[a].min(p[a]);
                max[a] = max[a].max(p[a]);
            }
        }
    }
    Ok(MeshData { positions, normals, min, max })
}

#[cfg(test)]
mod raster_tests {
    use super::*;

    #[test]
    fn obj_top_surface_is_rasterised() {
        // A 2 × 2 unit square ramp rising 1 unit along +X, as two triangles.
        let m = parse_obj("v -1 0 -1\nv 1 1 -1\nv 1 1 1\nv -1 0 1\nf 1 2 3\nf 1 3 4\n").unwrap();
        let s = astraeus_core::TerrainSpec::from_footprint(64.0, 64.0, 4.0).unwrap(); // 16 × 16
        let h = rasterize_top(&m, &s, 10.0, false); // 20 × 20 studs in the middle, 10 studs high
        let at = |x: f32, z: f32| {
            let (gx, gz) = s.world_to_grid(x, z);
            h[gz.round() as usize * 16 + gx.round() as usize]
        };
        let (cx, cz) = (s.origin[0] + 32.0, s.origin[2] + 32.0);
        assert!((at(cx, cz).unwrap() - 5.0).abs() < 1.5, "middle of the ramp: {:?}", at(cx, cz));
        assert!(at(cx + 8.0, cz).unwrap() > at(cx - 8.0, cz).unwrap(), "rises along +X");
        assert!(at(s.origin[0] + 2.0, s.origin[2] + 2.0).is_none(), "outside the mesh");
        let fit = rasterize_top(&m, &s, 1.0, true);
        assert!(fit.iter().filter(|v| v.is_some()).count() > 200, "fitted to the whole footprint");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_quads_and_negative_indices() {
        let m = parse_obj("# cube face\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nvn 0 0 1\nf 1//1 2//1 3//1 4//1\nf -4 -3 -2\n").unwrap();
        assert_eq!(m.triangle_count(), 3);
        assert_eq!(m.max, [1.0, 1.0, 0.0]);
        assert!(parse_obj("v 0 0 0\nf 1 2 3\n").is_err());
        assert!(parse_obj("v 0 nan 0\n").is_err());
        assert!(parse_obj("v 0 0 0\n").is_err());
    }
}
