//! Roblox water preview (schema 1.2 §8.2): a surface at W in every column where W > S + 0.001.
//! Wet cells of one row with the same W are merged into one quad, so an ocean or a lake costs
//! a few quads per row; the grid is strided so the mesh stays below ~200 000 quads.

use astraeus_core::TerrainSpec;
use astraeus_core::water::DRY_EPS;

use crate::ColorVertex;

const MAX_QUADS: usize = 200_000;

/// Triangles for the water surface. `w` = column surface per sample (relative, NaN = none),
/// `heights` = terrain per sample (relative), `oy` = datum, `color` = linear RGB + alpha.
pub fn water_triangles(spec: &TerrainSpec, heights: &[f32], w: &[f32], oy: f32, color: [f32; 4]) -> Vec<ColorVertex> {
    let (c, r) = (spec.columns as usize, spec.rows as usize);
    let wet = |k: usize| !w[k].is_nan() && w[k] as f64 > heights[k] as f64 + DRY_EPS;
    let count = (0..c * r).filter(|k| wet(*k)).count();
    // Rows are strided when even merged runs could exceed the budget (rivers vary in W).
    let stride = (1..=16).find(|s| count / (s * s) <= MAX_QUADS).unwrap_or(16);
    let s = spec.spacing;
    let (ox, oz) = (spec.origin[0], spec.origin[2]);
    let mut out = Vec::new();
    for j in (0..r).step_by(stride) {
        let z0 = oz + j as f32 * s;
        let z1 = oz + ((j + stride).min(r)) as f32 * s;
        let mut i = 0;
        while i < c {
            let k = j * c + i;
            if !wet(k) {
                i += stride;
                continue;
            }
            let y = w[k];
            let mut e = i + stride;
            while e < c && wet(j * c + e) && (w[j * c + e] - y).abs() < 1e-3 {
                e += stride;
            }
            let (x0, x1) = (ox + i as f32 * s, ox + e.min(c) as f32 * s);
            let yy = y + oy;
            for (x, z) in [(x0, z0), (x1, z0), (x1, z1), (x0, z0), (x1, z1), (x0, z1)] {
                out.push(ColorVertex { pos: [x, yy, z], color });
            }
            i = e;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_runs_and_skips_dry_columns() {
        let spec = TerrainSpec::from_footprint(16.0, 8.0, 4.0).unwrap(); // 4 × 2
        let h = vec![0.0, 0.0, 5.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        let w = vec![2.0, 2.0, 2.0, 2.0, f32::NAN, 3.0, 3.0, 0.0005];
        let t = water_triangles(&spec, &h, &w, 10.0, [0.0, 0.3, 0.4, 0.6]);
        // Row 0: cells 0-1 (one quad), cell 2 is dry, cell 3 (one quad). Row 1: cells 1-2 (one quad); 3 is within 0.001.
        assert_eq!(t.len(), 3 * 6);
        assert_eq!(t[0].pos, [spec.origin[0], 12.0, spec.origin[2]]);
        assert_eq!(t[1].pos[0], spec.origin[0] + 8.0);
    }
}
