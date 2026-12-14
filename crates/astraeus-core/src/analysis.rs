//! Terrain analysis (read only).
//!
//! * Cut and fill (F36, Pro): volumes moved relative to a reference terrain.

/// Cut (removed) and fill (added) volumes in studs³ between a reference and the current heights.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CutFill {
    pub cut: f64,
    pub fill: f64,
    /// Deepest cut and highest fill, studs (both ≥ 0).
    pub max_cut: f32,
    pub max_fill: f32,
    /// Samples that changed by more than 0.01 stud.
    pub changed: usize,
}

impl CutFill {
    pub fn net(&self) -> f64 {
        self.fill - self.cut
    }
}

/// Each sample stands for a `spacing × spacing` column. Arrays must have equal length.
pub fn cut_fill(reference: &[f32], current: &[f32], spacing: f32) -> CutFill {
    let area = (spacing * spacing) as f64;
    let mut r = CutFill::default();
    for (a, b) in reference.iter().zip(current) {
        let d = b - a;
        if d.abs() > 0.01 {
            r.changed += 1;
        }
        if d > 0.0 {
            r.fill += d as f64 * area;
            r.max_fill = r.max_fill.max(d);
        } else {
            r.cut += -d as f64 * area;
            r.max_cut = r.max_cut.max(-d);
        }
    }
    r
}

/// Distance in studs from every sample to the nearest `true` sample (0 there), 3-4 chamfer in two passes.
/// All samples get `f32::MAX / 4` when no sample is `true`.
pub fn distance_to(columns: u32, rows: u32, spacing: f32, target: &[bool]) -> Vec<f32> {
    let (c, r) = (columns as usize, rows as usize);
    let big = f32::MAX / 4.0;
    let mut d: Vec<f32> = target.iter().map(|t| if *t { 0.0 } else { big }).collect();
    if !target.iter().any(|t| *t) {
        return d;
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
    d.iter().map(|v| v * spacing).collect()
}

/// Flow map (F52): D8 flow accumulation — every sample sends its rain (1 + everything flowing into it) to its
/// steepest lower neighbour (8-connected). Returned as a 0–1 mask, `ln(1 + acc) / ln(1 + max)`, so channels show.
pub fn flow_map(columns: u32, rows: u32, heights: &[f32]) -> Vec<f32> {
    let (c, r) = (columns as usize, rows as usize);
    let mut order: Vec<usize> = (0..c * r).collect();
    order.sort_unstable_by(|a, b| heights[*b].total_cmp(&heights[*a]));
    let mut acc = vec![1.0f32; c * r];
    for &k in &order {
        let (i, j) = ((k % c) as i64, (k / c) as i64);
        let mut best: Option<(usize, f32)> = None;
        for (di, dj) in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)] {
            let (ni, nj) = (i + di, j + dj);
            if ni < 0 || nj < 0 || ni >= c as i64 || nj >= r as i64 {
                continue;
            }
            let n = nj as usize * c + ni as usize;
            let drop = (heights[k] - heights[n]) / if di != 0 && dj != 0 { std::f32::consts::SQRT_2 } else { 1.0 };
            if drop > 0.0 && best.is_none_or(|(_, d)| drop > d) {
                best = Some((n, drop));
            }
        }
        if let Some((n, _)) = best {
            acc[n] += acc[k];
        }
    }
    let max = acc.iter().cloned().fold(1.0f32, f32::max).ln_1p();
    acc.iter().map(|a| a.ln_1p() / max).collect()
}

/// Sediment map (F52): the deposits (positive deltas) of every hydraulic-erosion layer, as a 0–1 mask
/// (each layer weighted by its opacity). All zeros when the project has no hydraulic layer.
pub fn sediment_map(doc: &crate::Document) -> Vec<f32> {
    let mut out = vec![0.0f32; doc.spec.sample_count()];
    for l in doc.layers.iter().filter(|l| l.visible && matches!(l.source, crate::LayerSource::Hydraulic { .. })) {
        for (o, d) in out.iter_mut().zip(l.delta.to_vec()) {
            *o += d.max(0.0) * l.opacity;
        }
    }
    let max = out.iter().cloned().fold(0.0f32, f32::max);
    if max > 0.0 {
        out.iter_mut().for_each(|v| *v /= max);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distance_to_water() {
        let mut t = vec![false; 10 * 3];
        t[10 + 2] = true;
        let d = distance_to(10, 3, 4.0, &t);
        assert_eq!((d[10 + 2], d[10 + 5]), (0.0, 12.0));
        assert!((d[3] - 4.0 * std::f32::consts::SQRT_2).abs() < 1e-4, "diagonal");
        assert!(distance_to(4, 4, 4.0, &[false; 16]).iter().all(|v| *v > 1e30), "no water: far everywhere");
    }

    #[test]
    fn flow_gathers_in_the_valley() {
        // A V-shaped valley along column 5 sloping down toward row 9.
        let (c, r) = (11u32, 10u32);
        let h: Vec<f32> = (0..c * r).map(|k| ((k % c) as f32 - 5.0).abs() * 2.0 + (r - k / c) as f32).collect();
        let f = flow_map(c, r, &h);
        let at = |i: u32, j: u32| f[(j * c + i) as usize];
        assert!(f.iter().all(|v| (0.0..=1.0).contains(v)));
        assert!(at(5, 9) > 0.95, "the outlet collects the most: {}", at(5, 9));
        assert!(at(5, 5) > at(1, 5), "valley floor above slopes");
    }

    #[test]
    fn volumes_add_up() {
        let reference = vec![10.0; 6];
        let current = vec![10.0, 12.0, 8.0, 7.0, 10.005, 10.0];
        let r = cut_fill(&reference, &current, 4.0);
        // The 0.005-stud change counts toward the volume but not as a changed sample.
        assert!((r.fill - 2.005 * 16.0).abs() < 1e-3 && r.cut == 5.0 * 16.0, "{r:?}");
        assert_eq!((r.max_fill, r.max_cut, r.changed), (2.0, 3.0, 3));
        assert!((r.net() + 47.92).abs() < 1e-3);
    }
}
