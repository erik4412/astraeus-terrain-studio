//! Selection transform (F25, Pro): move, rotate and scale the terrain inside the selection, with the selection's
//! soft edge blending the borders. The result is one height change in the active layer (protection still holds) and
//! the selection moves with the piece.
//!
//! For a target sample q, the source point is `p = c + R(−θ)·(q − c − offset) / scale` (c = selection centroid);
//! `w(p)` and `h(p)` are the selection and composite sampled bilinearly at p (0 outside the terrain).
//! `base(q)` is the composite (Copy) or, for Move, the composite blended toward the mean height of the ring just
//! outside the selection by `w(q)`. `result(q) = base(q) + w(p)·(h(p) + lift − base(q))`.

use crate::document::{Document, EditError};
use crate::heightfield::Heightfield;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SelectionTransform {
    /// World studs along X and Z.
    pub offset: [f32; 2],
    pub rotation_deg: f32,
    /// Horizontal scale about the selection centre (0.1–10).
    pub scale: f32,
    /// Vertical offset of the moved piece, studs.
    pub lift: f32,
    /// Keep the original (true) or fill it from its surroundings (false).
    pub copy: bool,
}

impl Default for SelectionTransform {
    fn default() -> Self {
        Self { offset: [0.0, 0.0], rotation_deg: 0.0, scale: 1.0, lift: 0.0, copy: false }
    }
}

fn bilinear(v: &[f32], c: usize, r: usize, x: f32, z: f32) -> f32 {
    if !(x >= 0.0 && z >= 0.0 && x <= (c - 1) as f32 && z <= (r - 1) as f32) {
        return 0.0;
    }
    let (i0, j0) = ((x.floor() as usize).min(c - 2), (z.floor() as usize).min(r - 2));
    let (fx, fz) = (x - i0 as f32, z - j0 as f32);
    let at = |i: usize, j: usize| v[j * c + i];
    let a = at(i0, j0) + (at(i0 + 1, j0) - at(i0, j0)) * fx;
    let b = at(i0, j0 + 1) + (at(i0 + 1, j0 + 1) - at(i0, j0 + 1)) * fx;
    a + (b - a) * fz
}

/// The full-raster height change and the moved selection, or `None` without an active, non-empty selection.
pub fn plan(doc: &Document, comp: &Heightfield, t: &SelectionTransform) -> Option<(Vec<f32>, Vec<f32>)> {
    if !doc.selection_active {
        return None;
    }
    let s = doc.spec;
    let (c, r) = (s.columns as usize, s.rows as usize);
    if c < 2 || r < 2 {
        return None;
    }
    let w = doc.selection.to_vec();
    let h = comp.heights();
    let (mut sw, mut sx, mut sz) = (0.0f64, 0.0f64, 0.0f64);
    for (k, &v) in w.iter().enumerate() {
        if v > 0.0 {
            sw += v as f64;
            sx += v as f64 * (k % c) as f64;
            sz += v as f64 * (k / c) as f64;
        }
    }
    if sw <= 0.0 {
        return None;
    }
    let (cx, cz) = ((sx / sw) as f32, (sz / sw) as f32);
    // Fill for Move: mean height of unselected samples touching the selection.
    let (mut ring, mut rn) = (0.0f64, 0u32);
    for j in 0..r {
        for i in 0..c {
            let k = j * c + i;
            if w[k] == 0.0 && [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)].iter().any(|&(di, dj)| {
                let (ni, nj) = (i as i64 + di, j as i64 + dj);
                ni >= 0 && nj >= 0 && (ni as usize) < c && (nj as usize) < r && w[nj as usize * c + ni as usize] > 0.0
            }) {
                ring += h[k] as f64;
                rn += 1;
            }
        }
    }
    let fill = if rn > 0 { (ring / rn as f64) as f32 } else { comp.min_max().0 };
    let scale = t.scale.clamp(0.1, 10.0);
    let (sin, cos) = (-t.rotation_deg.to_radians()).sin_cos();
    let (ox, oz) = (t.offset[0] / s.spacing, t.offset[1] / s.spacing);
    let mut change = vec![0.0f32; c * r];
    let mut moved = vec![0.0f32; c * r];
    for j in 0..r {
        for i in 0..c {
            let k = j * c + i;
            let (qx, qz) = (i as f32 - cx - ox, j as f32 - cz - oz);
            let (px, pz) = (cx + (cos * qx - sin * qz) / scale, cz + (sin * qx + cos * qz) / scale);
            let wp = bilinear(&w, c, r, px, pz).clamp(0.0, 1.0);
            let base = if t.copy { h[k] } else { h[k] + (fill - h[k]) * w[k] };
            let result = if wp > 0.0 { base + wp * (bilinear(h, c, r, px, pz) + t.lift - base) } else { base };
            change[k] = result - h[k];
            moved[k] = wp;
        }
    }
    Some((change, moved))
}

impl Document {
    /// Applies [`plan`] to `layer` in one edit: protection still limits the change; the old selection does not
    /// (it is replaced by the moved one).
    pub fn transform_selection(&mut self, layer: u64, comp: &Heightfield, t: &SelectionTransform) -> Result<bool, EditError> {
        let Some((change, moved)) = plan(self, comp, t) else { return Ok(false) };
        self.editable_layer(layer)?;
        let full = self.spec.full_rect();
        self.selection_active = false;
        let res = self.apply_height_change(layer, full, &change);
        let c = self.spec.columns as usize;
        self.selection.update_rect(full, |i, j, v| *v = moved[j as usize * c + i as usize]);
        self.selection_active = true;
        res
    }
}

/// Warp settings (F37, Pro): domain-warp the selected terrain sideways by noise.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Warp {
    /// Largest sideways shift, studs.
    pub amplitude: f32,
    /// Size of the warp swirls, studs.
    pub feature_size: f32,
    pub seed: u32,
}

impl Default for Warp {
    fn default() -> Self {
        Self { amplitude: 12.0, feature_size: 64.0, seed: 1 }
    }
}

/// Full-raster change: every selected sample q takes the composite height at `q + amplitude·(n₁(q), n₂(q))`
/// (two independent noise fields in −1…1). Unselected samples get 0. The caller applies it with the normal edit
/// weights, so the selection's soft edge blends the warp and protection holds.
pub fn warp_change(doc: &Document, comp: &Heightfield, w: &Warp) -> Option<Vec<f32>> {
    if !doc.selection_active {
        return None;
    }
    let s = doc.spec;
    let n = |seed: u32| crate::noise::NoiseParams { seed, feature_size: w.feature_size.max(s.spacing), amplitude: 1.0, octaves: 3, persistence: 0.5, lacunarity: 2.0, ridged: false, tile: None };
    let (nx, nz) = (n(w.seed), n(w.seed.wrapping_add(7919)));
    let mut change = vec![0.0f32; s.sample_count()];
    for j in 0..s.rows {
        for i in 0..s.columns {
            if doc.selection.get(i, j) <= 0.0 {
                continue;
            }
            let (x, z) = s.sample_xz(i, j);
            let (sx, sz) = (x + w.amplitude * nx.sample(x, z), z + w.amplitude * nz.sample(x, z));
            let h = comp.get(i, j);
            change[(j * s.columns + i) as usize] = comp.surface_height(sx, sz).unwrap_or(h) - h;
        }
    }
    Some(change)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heightfield::TerrainSpec;
    use crate::tiles::TiledRaster;

    /// 20 × 20 at 4 studs, flat at 5 with a 3 × 3 bump of 25 at columns 4–6, rows 9–11, which is selected.
    fn setup() -> (Document, Heightfield) {
        let s = TerrainSpec::from_footprint(80.0, 80.0, 4.0).unwrap();
        let bump = |k: usize| (4..7).contains(&(k % 20)) && (9..12).contains(&(k / 20));
        let h = Heightfield::from_raw(s, (0..400).map(|k| if bump(k) { 25.0 } else { 5.0 }).collect()).unwrap();
        let mut d = Document::from_base(&h);
        d.selection = TiledRaster::from_slice(20, 20, &(0..400).map(|k| if bump(k) { 1.0 } else { 0.0 }).collect::<Vec<_>>());
        d.selection_active = true;
        (d, h)
    }

    #[test]
    fn move_carries_the_bump_and_fills_the_hole() {
        let (mut d, h) = setup();
        let layer = d.active_layer;
        let t = SelectionTransform { offset: [32.0, 0.0], ..Default::default() }; // 8 samples east
        assert!(d.transform_selection(layer, &h, &t).unwrap());
        let c = d.composite();
        assert_eq!(c.get(13, 10), 25.0, "bump arrives 8 columns east");
        assert_eq!(c.get(5, 10), 5.0, "the hole is filled from the ring around it");
        assert_eq!(c.get(0, 0), 5.0, "elsewhere unchanged");
        assert_eq!((d.selection.get(13, 10), d.selection.get(5, 10)), (1.0, 0.0), "selection moved with it");
    }

    #[test]
    fn copy_keeps_the_original_and_protection_holds() {
        let (mut d, h) = setup();
        let layer = d.active_layer;
        d.protect.set(14, 10, 1.0);
        let t = SelectionTransform { offset: [32.0, 0.0], copy: true, lift: 3.0, ..Default::default() };
        d.transform_selection(layer, &h, &t).unwrap();
        let c = d.composite();
        assert_eq!(c.get(5, 10), 25.0, "copy leaves the original");
        assert_eq!(c.get(13, 10), 28.0, "pasted with lift");
        assert_eq!(c.get(14, 10), 5.0, "protected sample unchanged");
    }

    #[test]
    fn warp_moves_only_selected_ground() {
        let (d, h) = setup();
        let ch = warp_change(&d, &h, &Warp { amplitude: 8.0, feature_size: 16.0, seed: 3 }).unwrap();
        assert!(ch.iter().enumerate().all(|(k, v)| *v == 0.0 || d.selection.to_vec()[k] > 0.0), "only inside the selection");
        assert!(ch.iter().any(|v| v.abs() > 0.5), "the bump is distorted");
        assert_eq!(warp_change(&d, &h, &Warp { amplitude: 0.0, ..Default::default() }).unwrap().iter().filter(|v| **v != 0.0).count(), 0, "zero amplitude: no change");
    }

    #[test]
    fn rotation_and_scale_about_the_centre() {
        let (d, h) = setup();
        // Rotating a centred square by 90° maps it onto itself; scaling ×2 grows the selected area about 4×.
        let (_, rot) = plan(&d, &h, &SelectionTransform { rotation_deg: 90.0, copy: true, ..Default::default() }).unwrap();
        assert_eq!(rot[10 * 20 + 5], 1.0);
        let (_, big) = plan(&d, &h, &SelectionTransform { scale: 2.0, copy: true, ..Default::default() }).unwrap();
        let area = |v: &[f32]| v.iter().sum::<f32>();
        let a0 = area(&d.selection.to_vec());
        assert!((area(&big) / a0 - 4.0).abs() < 1.5, "area {} vs {a0}", area(&big));
        let mut none = d.clone();
        none.selection_active = false;
        assert!(plan(&none, &h, &SelectionTransform::default()).is_none());
    }
}
