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
