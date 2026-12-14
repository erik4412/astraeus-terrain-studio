//! Coastline tool (F41, Pro): reshapes the band along the sea level into a beach with shallows, or into sea cliffs.
//!
//! The shoreline is where the terrain crosses the sea level W. `signed_distance` gives every sample its distance
//! (studs, 3-4 chamfer) to the nearest sample of the other side: positive on land (h ≥ W), negative in the water.
//! Within `width` studs of the shore the terrain moves toward the target profile with a smooth fade:
//!
//! * Beach: `W + d·tan(slope)` on land; in the water `W − min(|d|·tan(slope), shallows)`.
//! * Cliffs: land rises to at least `W + cliff`; the water next to it is dug to `W − shallows`.

use crate::heightfield::TerrainSpec;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoastMode {
    Beach,
    Cliffs,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CoastParams {
    pub mode: CoastMode,
    /// Band width on each side of the shoreline, studs.
    pub width: f32,
    /// Beach slope, degrees.
    pub slope_deg: f32,
    /// Depth of the shallows (beach) or of the water at the cliff foot, studs.
    pub shallows: f32,
    /// Cliff top above the sea, studs.
    pub cliff: f32,
}

impl Default for CoastParams {
    fn default() -> Self {
        Self { mode: CoastMode::Beach, width: 48.0, slope_deg: 6.0, shallows: 4.0, cliff: 24.0 }
    }
}

/// Signed distance (studs) to the shoreline at `level`: + on land, − in the water. 3-4 chamfer, two passes.
pub fn signed_distance(spec: &TerrainSpec, heights: &[f32], level: f32) -> Vec<f32> {
    let (c, r) = (spec.columns as usize, spec.rows as usize);
    let land: Vec<bool> = heights.iter().map(|h| *h >= level).collect();
    let big = f32::MAX / 4.0;
    // Distance to the nearest sample of the other class (0 next to it): seed samples that touch the other class.
    let mut d = vec![big; c * r];
    for j in 0..r {
        for i in 0..c {
            let k = j * c + i;
            let edge = [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)].iter().any(|&(di, dj)| {
                let (ni, nj) = (i as i64 + di, j as i64 + dj);
                ni >= 0 && nj >= 0 && (ni as usize) < c && (nj as usize) < r && land[nj as usize * c + ni as usize] != land[k]
            });
            if edge {
                d[k] = 0.5; // half a sample from the crossing
            }
        }
    }
    let (a, b) = (1.0f32, std::f32::consts::SQRT_2);
    for j in 0..r {
        for i in 0..c {
            let k = j * c + i;
            let mut v = d[k];
            if i > 0 { v = v.min(d[k - 1] + a); }
            if j > 0 { v = v.min(d[k - c] + a); }
            if i > 0 && j > 0 { v = v.min(d[k - c - 1] + b); }
            if i + 1 < c && j > 0 { v = v.min(d[k - c + 1] + b); }
            d[k] = v;
        }
    }
    for j in (0..r).rev() {
        for i in (0..c).rev() {
            let k = j * c + i;
            let mut v = d[k];
            if i + 1 < c { v = v.min(d[k + 1] + a); }
            if j + 1 < r { v = v.min(d[k + c] + a); }
            if i + 1 < c && j + 1 < r { v = v.min(d[k + c + 1] + b); }
            if i > 0 && j + 1 < r { v = v.min(d[k + c - 1] + b); }
            d[k] = v;
        }
    }
    d.iter().zip(&land).map(|(v, l)| if *l { v * spec.spacing } else { -v * spec.spacing }).collect()
}

/// Full-raster height change for the coast band. `level` = sea level relative to the datum.
pub fn coastline_change(spec: &TerrainSpec, heights: &[f32], level: f32, p: &CoastParams) -> Vec<f32> {
    let sd = signed_distance(spec, heights, level);
    let w = p.width.max(spec.spacing);
    let tan = p.slope_deg.clamp(0.1, 80.0).to_radians().tan();
    heights
        .iter()
        .zip(&sd)
        .map(|(&h, &d)| {
            let t = (1.0 - d.abs() / w).clamp(0.0, 1.0);
            let fade = t * t * (3.0 - 2.0 * t);
            if fade <= 0.0 {
                return 0.0;
            }
            let target = match p.mode {
                CoastMode::Beach if d >= 0.0 => level + d * tan,
                CoastMode::Beach => level - (-d * tan).min(p.shallows),
                CoastMode::Cliffs if d >= 0.0 => h.max(level + p.cliff),
                CoastMode::Cliffs => h.min(level - p.shallows),
            };
            (target - h) * fade
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 40 × 8 at 4 studs: a 30° ramp along +X crossing the sea level 0 at x = 0.
    fn ramp() -> (TerrainSpec, Vec<f32>) {
        let s = TerrainSpec::from_footprint(160.0, 32.0, 4.0).unwrap();
        let t = 30f32.to_radians().tan();
        (s, (0..40 * 8).map(|k| s.sample_xz(k % 40, k / 40).0 * t).collect())
    }

    #[test]
    fn distance_is_signed_and_grows_from_the_shore() {
        let (s, h) = ramp();
        let d = signed_distance(&s, &h, 0.0);
        let at = |i: usize| d[4 * 40 + i];
        assert!(at(25) > 0.0 && at(15) < 0.0);
        assert!((at(30) - at(25) - 20.0).abs() < 0.5, "5 samples = 20 studs further");
    }

    #[test]
    fn beach_flattens_the_shore_and_cliffs_raise_it() {
        let (s, h) = ramp();
        let p = CoastParams { width: 40.0, slope_deg: 5.0, shallows: 3.0, ..Default::default() };
        let ch = coastline_change(&s, &h, 0.0, &p);
        let after = |i: usize| h[4 * 40 + i] + ch[4 * 40 + i];
        let near = ((after(22) - after(20)) / 8.0).atan().to_degrees();
        assert!(near < 12.0, "gentle beach near the shore: {near}°");
        assert!(after(18) >= -3.0, "near the shore the shallows are at most 3 studs deep: {}", after(18));
        assert!(after(15) > h[4 * 40 + 15], "deeper water is raised toward the shelf (fading out)");
        assert_eq!(ch[4 * 40 + 39], 0.0, "far inland unchanged");
        let cl = coastline_change(&s, &h, 0.0, &CoastParams { mode: CoastMode::Cliffs, width: 40.0, cliff: 20.0, shallows: 3.0, ..Default::default() });
        assert!(h[4 * 40 + 20] + cl[4 * 40 + 20] > 10.0, "cliff top by the shore");
        assert!(cl.iter().zip(&h).all(|(c, h)| *h < 0.0 || *c >= 0.0), "cliffs never lower land");
    }
}
