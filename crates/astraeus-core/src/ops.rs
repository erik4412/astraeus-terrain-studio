//! Structured terrain operations: one-shot edits (ramp, stamp) and long-running
//! procedural operations (noise, thermal and hydraulic erosion).
//!
//! [`OperationSpec`] is serialisable. It is the contract a future AI
//! assistant (or a script) would produce: a validated command with an explicit
//! scope. It runs through the same preview → layer → undo path as the UI, so
//! every result is an inspectable, editable, undoable layer. Protection and
//! selection weights are applied by [`Document::edit_weights`] for every
//! operation; no operation can bypass them.

use std::sync::atomic::{AtomicBool, AtomicU32};

use serde::{Deserialize, Serialize};

use crate::document::{Document, LayerSource};
use crate::erosion::{self, HydraulicParams, Progress, ThermalParams};
use crate::heightfield::{Heightfield, Rect};
use crate::noise::NoiseParams;
use crate::spline::world_rect;
use crate::stamp::{Stamp, StampPlacement};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scope {
    WholeTerrain,
    Selection,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum OperationSpec {
    Noise { params: NoiseParams, scope: Scope },
    Thermal { params: ThermalParams, scope: Scope },
    Hydraulic { params: HydraulicParams, scope: Scope },
}

impl OperationSpec {
    pub fn validate(&self, doc: &Document) -> Result<(), String> {
        let scope = match self {
            OperationSpec::Noise { params, scope } => {
                params.validate()?;
                scope
            }
            OperationSpec::Thermal { params, scope } => {
                if params.iterations == 0 || params.iterations > 2000 || !(0.0..=89.0).contains(&params.talus_deg) {
                    return Err("thermal: iterations 1–2000, talus 0–89°".into());
                }
                scope
            }
            OperationSpec::Hydraulic { params, scope } => {
                if params.droplets == 0 || params.droplets > 5_000_000 || params.max_steps > 500 || params.radius > 8 {
                    return Err("hydraulic: 1–5,000,000 droplets, ≤500 steps, radius ≤8".into());
                }
                scope
            }
        };
        if *scope == Scope::Selection && !doc.selection_active {
            return Err("this operation is scoped to the selection, but nothing is selected".into());
        }
        Ok(())
    }

    pub fn layer_name(&self) -> String {
        match self {
            OperationSpec::Noise { params, .. } => format!("Noise (seed {})", params.seed),
            OperationSpec::Thermal { .. } => "Thermal erosion".into(),
            OperationSpec::Hydraulic { params, .. } => format!("Hydraulic erosion (seed {})", params.seed),
        }
    }

    pub fn source(&self) -> LayerSource {
        match self {
            OperationSpec::Noise { params, scope } => LayerSource::Noise { params: *params, scoped_to_selection: *scope == Scope::Selection },
            OperationSpec::Thermal { params, .. } => LayerSource::Thermal { params: *params },
            OperationSpec::Hydraulic { params, .. } => LayerSource::Hydraulic { params: *params },
        }
    }

    /// Rebuilds the spec stored in a procedural layer, for regeneration.
    pub fn from_source(src: &LayerSource) -> Option<Self> {
        Some(match src {
            LayerSource::Noise { params, scoped_to_selection } => OperationSpec::Noise {
                params: *params,
                scope: if *scoped_to_selection { Scope::Selection } else { Scope::WholeTerrain },
            },
            LayerSource::Thermal { params } => OperationSpec::Thermal { params: *params, scope: Scope::WholeTerrain },
            LayerSource::Hydraulic { params } => OperationSpec::Hydraulic { params: *params, scope: Scope::WholeTerrain },
            _ => return None,
        })
    }
}

/// Everything an operation reads, captured on the UI thread so the work can run elsewhere.
pub struct OpInput {
    pub composite: Heightfield,
    /// Full-raster edit weights: selection term (when scoped) × (1 − protection).
    pub weights: Vec<f32>,
}

impl OpInput {
    pub fn capture(doc: &Document, composite: &Heightfield, scope: Scope) -> Self {
        let full = doc.spec.full_rect();
        let mut weights = doc.protect.read_rect(full);
        for w in &mut weights {
            *w = 1.0 - w.clamp(0.0, 1.0);
        }
        if scope == Scope::Selection {
            for (w, s) in weights.iter_mut().zip(doc.selection.read_rect(full)) {
                *w *= s.clamp(0.0, 1.0);
            }
        }
        Self { composite: composite.clone(), weights }
    }
}

pub enum OpError {
    Cancelled,
    Invalid(String),
    Locked(crate::Locked),
}

/// Runs a procedural operation and returns the layer delta (full raster). Refused when `ed` does not include it.
pub fn run(ed: crate::Edition, spec: &OperationSpec, input: &OpInput, progress: &AtomicU32, cancel: &AtomicBool) -> Result<Vec<f32>, OpError> {
    ed.check_operation(spec).map_err(OpError::Locked)?;
    let s = *input.composite.spec();
    let (c, r) = (s.columns as usize, s.rows as usize);
    let p = Progress { value: progress, cancel };
    let mut delta = vec![0.0f32; c * r];
    match spec {
        OperationSpec::Noise { params, .. } => {
            params.validate().map_err(OpError::Invalid)?;
            for j in 0..r {
                for i in 0..c {
                    let k = j * c + i;
                    if input.weights[k] > 0.0 {
                        let (x, z) = s.sample_xz(i as u32, j as u32);
                        delta[k] = params.amplitude * params.sample(x, z) * input.weights[k];
                    }
                }
                if j % 16 == 0 {
                    progress.store((j * 1000 / r) as u32, std::sync::atomic::Ordering::Relaxed);
                    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                        return Err(OpError::Cancelled);
                    }
                }
            }
        }
        OperationSpec::Thermal { params, .. } => {
            let mut h = input.composite.heights().to_vec();
            erosion::thermal(&mut h, c, r, s.spacing, params, &input.weights, &p).map_err(|_| OpError::Cancelled)?;
            for (k, d) in delta.iter_mut().enumerate() {
                *d = h[k] - input.composite.heights()[k];
            }
        }
        OperationSpec::Hydraulic { params, .. } => {
            let mut h = input.composite.heights().to_vec();
            erosion::hydraulic(&mut h, c, r, s.spacing, params, &input.weights, &p).map_err(|_| OpError::Cancelled)?;
            for (k, d) in delta.iter_mut().enumerate() {
                *d = h[k] - input.composite.heights()[k];
            }
        }
    }
    // Belt and braces: a zero weight must mean an exactly unchanged sample.
    for (d, w) in delta.iter_mut().zip(&input.weights) {
        if *w <= 0.0 || !d.is_finite() {
            *d = 0.0;
        }
    }
    progress.store(1000, std::sync::atomic::Ordering::Relaxed);
    Ok(delta)
}

/// Stylise filter (F74, Pro).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StyleKind {
    /// Flat triangular facets over a coarse grid (`size` = facet size in samples).
    LowPoly,
    /// Flat steps with short risers (`size` = step height in studs).
    Terraced,
    /// Rounded, blurred forms (`size` = blur radius in samples).
    Smooth,
}

impl StyleKind {
    pub const ALL: [StyleKind; 3] = [StyleKind::LowPoly, StyleKind::Terraced, StyleKind::Smooth];
    pub fn label(self) -> &'static str {
        match self {
            StyleKind::LowPoly => "Low-poly",
            StyleKind::Terraced => "Terraced",
            StyleKind::Smooth => "Smooth",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct StyleParams {
    pub kind: StyleKind,
    pub size: f32,
    /// 0–1: blend between the terrain and the stylised result.
    pub strength: f32,
}

impl Default for StyleParams {
    fn default() -> Self {
        Self { kind: StyleKind::LowPoly, size: 8.0, strength: 1.0 }
    }
}

/// Requested composite change (full raster) for the stylise filter; `Document::apply_height_change` then applies
/// the selection and protection weights.
pub fn stylise_change(comp: &Heightfield, p: &StyleParams) -> Vec<f32> {
    let s = *comp.spec();
    let (c, r) = (s.columns as usize, s.rows as usize);
    let h = comp.heights();
    let strength = if p.strength.is_finite() { p.strength.clamp(0.0, 1.0) } else { 0.0 };
    let styled: Vec<f32> = match p.kind {
        StyleKind::LowPoly => {
            let n = if p.size.is_finite() { p.size.round().clamp(2.0, 512.0) as usize } else { 8 };
            let at = |i: usize, j: usize| h[j.min(r - 1) * c + i.min(c - 1)];
            (0..r * c)
                .map(|k| {
                    let (i, j) = (k % c, k / c);
                    let (x0, z0) = (i / n * n, j / n * n);
                    let (x1, z1) = ((x0 + n).min(c - 1), (z0 + n).min(r - 1));
                    let u = if x1 > x0 { (i - x0) as f32 / (x1 - x0) as f32 } else { 0.0 };
                    let v = if z1 > z0 { (j - z0) as f32 / (z1 - z0) as f32 } else { 0.0 };
                    let (h00, h10, h01, h11) = (at(x0, z0), at(x1, z0), at(x0, z1), at(x1, z1));
                    // Two planar triangles per cell, split along the 10–01 diagonal.
                    if u + v <= 1.0 { h00 + u * (h10 - h00) + v * (h01 - h00) } else { h11 + (1.0 - u) * (h01 - h11) + (1.0 - v) * (h10 - h11) }
                })
                .collect()
        }
        StyleKind::Terraced => {
            let step = if p.size.is_finite() { p.size.clamp(0.5, 1000.0) } else { 8.0 };
            h.iter()
                .map(|&v| {
                    let q = (v / step).floor();
                    let f = v / step - q;
                    let t = ((f - 0.85) / 0.15).clamp(0.0, 1.0); // riser: the top 15 % of each step
                    (q + t * t * (3.0 - 2.0 * t)) * step
                })
                .collect()
        }
        StyleKind::Smooth => {
            let rad = if p.size.is_finite() { p.size.round().clamp(1.0, 64.0) as usize } else { 4 };
            let mut a = h.to_vec();
            for _ in 0..2 {
                a = box_blur(&a, c, r, rad, true);
                a = box_blur(&a, c, r, rad, false);
            }
            a
        }
    };
    styled.iter().zip(h).map(|(t, o)| (t - o) * strength).collect()
}

/// One box-blur pass along rows (`horizontal`) or columns, edges clamped (running sum, O(n)).
fn box_blur(src: &[f32], c: usize, r: usize, rad: usize, horizontal: bool) -> Vec<f32> {
    let (len, lines) = if horizontal { (c, r) } else { (r, c) };
    let idx = |line: usize, k: usize| if horizontal { line * c + k } else { k * c + line };
    let mut out = vec![0.0f32; src.len()];
    let w = (2 * rad + 1) as f64;
    for line in 0..lines {
        let get = |k: isize| src[idx(line, k.clamp(0, len as isize - 1) as usize)] as f64;
        let mut sum: f64 = (-(rad as isize)..=rad as isize).map(get).sum();
        for k in 0..len {
            out[idx(line, k)] = (sum / w) as f32;
            sum += get(k as isize + rad as isize + 1) - get(k as isize - rad as isize);
        }
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RampParams {
    /// World x, z and elevation (relative to datum) of each end.
    pub start: [f32; 3],
    pub end: [f32; 3],
    pub width: f32,
    pub falloff: f32,
}

/// Requested composite change for a straight ramp between two points (capsule footprint).
pub fn ramp_change(doc: &Document, comp: &Heightfield, p: &RampParams) -> (Rect, Vec<f32>) {
    let reach = p.width * 0.5 + p.falloff;
    let rect = world_rect(
        &doc.spec,
        p.start[0].min(p.end[0]) - reach,
        p.start[1].min(p.end[1]) - reach,
        p.start[0].max(p.end[0]) + reach,
        p.start[1].max(p.end[1]) + reach,
    );
    let (ex, ez) = (p.end[0] - p.start[0], p.end[1] - p.start[1]);
    let l2 = ex * ex + ez * ez;
    let mut change = Vec::with_capacity(rect.width() as usize * rect.height() as usize);
    for j in rect.y0..rect.y1 {
        for i in rect.x0..rect.x1 {
            let (x, z) = doc.spec.sample_xz(i, j);
            let t = if l2 > 0.0 { (((x - p.start[0]) * ex + (z - p.start[1]) * ez) / l2).clamp(0.0, 1.0) } else { 0.0 };
            let (px, pz) = (p.start[0] + ex * t, p.start[1] + ez * t);
            let d = ((x - px).powi(2) + (z - pz).powi(2)).sqrt();
            let hw = p.width * 0.5;
            let w = if d <= hw {
                1.0
            } else if p.falloff > 0.0 {
                let u = (1.0 - (d - hw) / p.falloff).clamp(0.0, 1.0);
                u * u * (3.0 - 2.0 * u)
            } else {
                0.0
            };
            let target = p.start[2] + (p.end[2] - p.start[2]) * t;
            change.push((target - comp.get(i, j)) * w);
        }
    }
    (rect, change)
}

/// Crater / impact tool settings (F33, Pro).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CraterParams {
    /// Bowl depth below the height at the centre, studs.
    pub depth: f32,
    /// Rim height above the surrounding ground, studs.
    pub rim: f32,
    /// Rim width as a share of the radius.
    pub rim_width: f32,
    /// Ejecta roughness 0–1 (noise on the rim and the blanket outside it).
    pub roughness: f32,
    pub seed: u32,
}

impl Default for CraterParams {
    fn default() -> Self {
        Self { depth: 16.0, rim: 5.0, rim_width: 0.25, roughness: 0.4, seed: 1 }
    }
}

/// Requested change for one crater of `radius` at (x, z). With r = distance / radius and hc the height at the centre:
/// inside (r < 0.85, blended to r = 1) the ground moves to the bowl `hc − depth·(1 − r²)`; a Gaussian rim
/// `rim·exp(−((r − 1)/rim_width)²)` is added everywhere; ejecta noise `roughness·rim·n(x, z)·exp(−3·max(r − 1, 0))`
/// roughens the rim and the blanket out to 2 radii.
pub fn crater_change(comp: &Heightfield, x: f32, z: f32, radius: f32, p: &CraterParams) -> (Rect, Vec<f32>) {
    let s = *comp.spec();
    let reach = radius * 2.0;
    let rect = world_rect(&s, x - reach, z - reach, x + reach, z + reach);
    let hc = comp.surface_height(x, z).unwrap_or(0.0);
    let noise = NoiseParams { seed: p.seed, feature_size: (radius * 0.15).max(s.spacing), amplitude: 1.0, octaves: 3, persistence: 0.5, lacunarity: 2.0, ridged: false, tile: None };
    let rw = p.rim_width.clamp(0.02, 2.0);
    let mut change = Vec::with_capacity(rect.width() as usize * rect.height() as usize);
    for j in rect.y0..rect.y1 {
        for i in rect.x0..rect.x1 {
            let (sx, sz) = s.sample_xz(i, j);
            let r = (sx - x).hypot(sz - z) / radius.max(1e-3);
            if r >= 2.0 {
                change.push(0.0);
                continue;
            }
            let h = comp.get(i, j);
            let t = ((r - 0.85) / 0.15).clamp(0.0, 1.0);
            let inside = 1.0 - t * t * (3.0 - 2.0 * t);
            let bowl = hc - p.depth * (1.0 - r * r).max(0.0);
            let rim = p.rim * (-((r - 1.0) / rw).powi(2)).exp();
            let ejecta = p.roughness.clamp(0.0, 1.0) * p.rim * noise.sample(sx, sz) * (-3.0 * (r - 1.0).max(0.0)).exp();
            let fade = 1.0 - ((r - 1.6) / 0.4).clamp(0.0, 1.0); // reach zero by 2 radii
            change.push(inside * (bowl - h) + (rim + ejecta) * fade);
        }
    }
    (rect, change)
}

/// Ground slope in degrees at sample (i, j) from central differences (edges clamped).
pub fn slope_deg(comp: &Heightfield, i: u32, j: u32) -> f32 {
    let s = comp.spec();
    let (c, r) = (s.columns, s.rows);
    let (l, rr, u, d) = (comp.get(i.saturating_sub(1), j), comp.get((i + 1).min(c - 1), j), comp.get(i, j.saturating_sub(1)), comp.get(i, (j + 1).min(r - 1)));
    let (dx, dz) = ((rr - l) / (2.0 * s.spacing), (d - u) / (2.0 * s.spacing));
    dx.hypot(dz).atan().to_degrees()
}

/// Auto-fix (F95): full-terrain change that removes single-sample spikes and pits (a sample above or below all 8
/// neighbours by more than `threshold` from their median is set to the median) and, with `edges`, border samples
/// that jump more than `threshold` from their inward neighbour (set to it). Returns the change and the fixed samples.
pub fn autofix_change(comp: &Heightfield, threshold: f32, spikes: bool, edges: bool) -> (Vec<f32>, Vec<(u32, u32)>) {
    let s = comp.spec();
    let (c, r) = (s.columns, s.rows);
    let mut change = vec![0.0f32; (c * r) as usize];
    let mut fixed = Vec::new();
    let t = threshold.max(0.01);
    if spikes && c >= 3 && r >= 3 {
        for j in 1..r - 1 {
            for i in 1..c - 1 {
                let h = comp.get(i, j);
                let mut nb = [(-1i32, -1i32), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)].map(|(di, dj)| comp.get((i as i32 + di) as u32, (j as i32 + dj) as u32));
                nb.sort_by(f32::total_cmp);
                let med = (nb[3] + nb[4]) * 0.5;
                if (h > nb[7] || h < nb[0]) && (h - med).abs() > t {
                    change[(j * c + i) as usize] = med - h;
                    fixed.push((i, j));
                }
            }
        }
    }
    if edges && c >= 2 && r >= 2 {
        let mut fix = |i: u32, j: u32, ii: u32, jj: u32, change: &mut Vec<f32>| {
            let (h, inner) = (comp.get(i, j), comp.get(ii, jj));
            if (h - inner).abs() > t {
                change[(j * c + i) as usize] = inner - h;
                fixed.push((i, j));
            }
        };
        for i in 0..c {
            let ii = i.clamp(1, c - 2);
            fix(i, 0, ii, 1, &mut change);
            fix(i, r - 1, ii, r - 2, &mut change);
        }
        for j in 1..r - 1 {
            fix(0, j, 1, j, &mut change);
            fix(c - 1, j, c - 2, j, &mut change);
        }
    }
    (change, fixed)
}

/// Terrain statistics (F93).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TerrainStats {
    pub min: f32,
    pub max: f32,
    pub mean: f32,
    pub mean_slope_deg: f32,
    pub max_slope_deg: f32,
    /// Share of samples below `water` (when given).
    pub below_water: f32,
    /// (material index, share of samples), largest first.
    pub materials: Vec<(u8, f32)>,
}

/// Terrain statistics (F93) of the composite and its resolved material indices (`mats`, one per sample).
pub fn terrain_stats(comp: &Heightfield, mats: &[u8], water: Option<f32>) -> TerrainStats {
    let s = comp.spec();
    let h = comp.heights();
    let n = h.len().max(1) as f64;
    let (mut lo, mut hi, mut sum, mut slope_sum, mut slope_max, mut wet) = (f32::MAX, f32::MIN, 0.0f64, 0.0f64, 0.0f32, 0u64);
    for j in 0..s.rows {
        for i in 0..s.columns {
            let v = comp.get(i, j);
            (lo, hi, sum) = (lo.min(v), hi.max(v), sum + v as f64);
            let a = slope_deg(comp, i, j);
            (slope_sum, slope_max) = (slope_sum + a as f64, slope_max.max(a));
            wet += water.is_some_and(|w| v < w) as u64;
        }
    }
    let mut counts = [0u64; 256];
    for m in mats {
        counts[*m as usize] += 1;
    }
    let total = mats.len().max(1) as f32;
    let mut materials: Vec<(u8, f32)> = counts.iter().enumerate().filter(|(_, c)| **c > 0).map(|(k, c)| (k as u8, *c as f32 / total)).collect();
    materials.sort_by(|a, b| b.1.total_cmp(&a.1));
    TerrainStats { min: lo, max: hi, mean: (sum / n) as f32, mean_slope_deg: (slope_sum / n) as f32, max_slope_deg: slope_max, below_water: wet as f32 / n as f32, materials }
}

/// Gameplay slope map (F84): shares of samples that are walkable (≤ `walk_deg`), hard (≤ `hard_deg`) and blocked.
pub fn gameplay_slope_shares(comp: &Heightfield, walk_deg: f32, hard_deg: f32) -> [f32; 3] {
    let s = comp.spec();
    let mut n = [0u64; 3];
    for j in 0..s.rows {
        for i in 0..s.columns {
            let a = slope_deg(comp, i, j);
            n[if a <= walk_deg { 0 } else if a <= hard_deg.max(walk_deg) { 1 } else { 2 }] += 1;
        }
    }
    let t = (n[0] + n[1] + n[2]).max(1) as f32;
    [n[0] as f32 / t, n[1] as f32 / t, n[2] as f32 / t]
}

/// Sketch to terrain (F151): turns a painted sketch into relief.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SketchParams {
    /// Mountains (raise) or valleys (lower).
    pub raise: bool,
    /// Peak height (or depth) at the middle of a filled sketch, studs.
    pub relief: f32,
    /// How far the shapes spread beyond the strokes, studs (box blur radius, two passes).
    pub softness: f32,
    /// 0 = smooth domes, 1 = fully broken by ridged noise.
    pub roughness: f32,
    pub seed: u32,
}

impl Default for SketchParams {
    fn default() -> Self {
        Self { raise: true, relief: 80.0, softness: 40.0, roughness: 0.5, seed: 1 }
    }
}

/// Sketch to terrain (F151): height change over the whole terrain from `sketch` (0–1 per sample, e.g. the selection):
/// blurred (two separable box passes of `softness`), shaped with smoothstep, scaled by `relief` and roughened by the
/// existing ridged fractal noise (feature size = 2 × softness). Negative for valleys.
pub fn sketch_change(spec: &crate::heightfield::TerrainSpec, sketch: &[f32], p: &SketchParams) -> Vec<f32> {
    let (c, r) = (spec.columns as usize, spec.rows as usize);
    let rad = ((p.softness.max(0.0) / spec.spacing).round() as usize).max(1);
    let mut s: Vec<f32> = sketch.iter().map(|v| v.clamp(0.0, 1.0)).collect();
    for _ in 0..2 {
        s = box_blur(&box_blur(&s, c, r, rad, true), c, r, rad, false);
    }
    let noise = NoiseParams { seed: p.seed, feature_size: (p.softness * 2.0).max(spec.spacing * 2.0), amplitude: 1.0, octaves: 4, persistence: 0.5, lacunarity: 2.0, ridged: true, tile: None };
    let rough = p.roughness.clamp(0.0, 1.0);
    let sign = if p.raise { 1.0 } else { -1.0 };
    let relief = if p.relief.is_finite() { p.relief.clamp(0.0, 4000.0) } else { 0.0 };
    let mut out = Vec::with_capacity(c * r);
    for j in 0..r {
        for i in 0..c {
            let t = s[j * c + i];
            if t <= 1e-4 {
                out.push(0.0);
                continue;
            }
            let shaped = t * t * (3.0 - 2.0 * t);
            let (x, z) = spec.sample_xz(i as u32, j as u32);
            let n = 0.5 + 0.5 * noise.sample(x, z);
            out.push(sign * relief * shaped * (1.0 - rough + rough * n));
        }
    }
    out
}

/// Terrace generator (F83): flat building terraces on hillsides.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerraceParams {
    /// Height of each step, studs.
    pub step: f32,
    /// Share of each step taken by the sloped riser (0.02–0.9); the rest is flat.
    pub riser: f32,
    /// Elevation one terrace level lines up with (relative studs).
    pub offset: f32,
    /// Ground flatter than this keeps its shape (blends in over 5°), degrees.
    pub min_slope_deg: f32,
}

impl Default for TerraceParams {
    fn default() -> Self {
        Self { step: 12.0, riser: 0.2, offset: 0.0, min_slope_deg: 8.0 }
    }
}

/// Terrace generator (F83): full-terrain change toward `brush::terrace_target`, weighted by
/// `smoothstep((slope − min_slope) / 5°)` from the central-difference slope, so valley floors and plateaus stay.
pub fn terrace_change(comp: &Heightfield, p: &TerraceParams) -> Vec<f32> {
    let s = *comp.spec();
    let (c, r) = (s.columns, s.rows);
    let step = if p.step.is_finite() { p.step.clamp(0.5, 1000.0) } else { 12.0 };
    let riser = if p.riser.is_finite() { p.riser.clamp(0.02, 0.9) } else { 0.2 };
    let min = p.min_slope_deg.clamp(0.0, 89.0);
    let mut out = Vec::with_capacity((c * r) as usize);
    for j in 0..r {
        for i in 0..c {
            let h = comp.get(i, j);
            let t = ((slope_deg(comp, i, j) - min) / 5.0).clamp(0.0, 1.0);
            let w = t * t * (3.0 - 2.0 * t);
            out.push(w * (crate::brush::terrace_target(h, step, p.offset, riser) - h));
        }
    }
    out
}

/// Building pad (F82): a flat rotated rectangle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PadParams {
    /// Size along the pad's own x and z axes, studs.
    pub width: f32,
    pub length: f32,
    /// Rotation about +Y, degrees.
    pub rotation_deg: f32,
    /// Blend distance from the pad edge back to the ground, studs.
    pub softness: f32,
}

impl Default for PadParams {
    fn default() -> Self {
        Self { width: 40.0, length: 40.0, rotation_deg: 0.0, softness: 12.0 }
    }
}

/// Building pad (F82): the change over its rect that moves the ground inside the rotated `width × length` rectangle
/// centred at (x, z) to `level` (relative height), blending back with `1 − smoothstep(d / softness)` where d is the
/// distance outside the rectangle.
pub fn pad_change(comp: &Heightfield, x: f32, z: f32, level: f32, p: &PadParams) -> (Rect, Vec<f32>) {
    let (rect, w) = pad_weights(comp.spec(), x, z, p);
    let mut k = 0;
    let mut change = Vec::with_capacity(w.len());
    for j in rect.y0..rect.y1 {
        for i in rect.x0..rect.x1 {
            change.push(w[k] * (level - comp.get(i, j)));
            k += 1;
        }
    }
    (rect, change)
}

/// The pad's blend weight per sample over its rect: 1 inside the rectangle, smoothstep falloff over the softness.
pub fn pad_weights(s: &crate::heightfield::TerrainSpec, x: f32, z: f32, p: &PadParams) -> (Rect, Vec<f32>) {
    let (hw, hl, soft) = (p.width.max(1.0) * 0.5, p.length.max(1.0) * 0.5, p.softness.max(0.0));
    let reach = hw.hypot(hl) + soft;
    let rect = world_rect(s, x - reach, z - reach, x + reach, z + reach);
    let (sn, cs) = p.rotation_deg.to_radians().sin_cos();
    let mut out = Vec::with_capacity(rect.width() as usize * rect.height() as usize);
    for j in rect.y0..rect.y1 {
        for i in rect.x0..rect.x1 {
            let (sx, sz) = s.sample_xz(i, j);
            let (dx, dz) = (sx - x, sz - z);
            let (u, v) = (dx * cs + dz * sn, -dx * sn + dz * cs);
            let d = ((u.abs() - hw).max(0.0)).hypot((v.abs() - hl).max(0.0));
            out.push(if d <= 0.0 {
                1.0
            } else if soft <= 0.0 {
                0.0
            } else {
                let t = (d / soft).clamp(0.0, 1.0);
                1.0 - t * t * (3.0 - 2.0 * t)
            });
        }
    }
    (rect, out)
}

/// Grab / lift brush (F18): the change, over `rect`, that drags the terrain under a brush from `start` by `delta`
/// (world studs) and lifts it by `lift` studs, relative to `orig` (the composite when the drag began).
/// Every point p moves to `p + w(p)·delta` with `w(p) = falloff(|p − start| / radius)` (as a sculpting grab moves
/// vertices). For each target q the source p solving `q = p + w(p)·delta` is found by a damped fixed-point
/// iteration; then `h'(q) = orig(p) + w(p)·lift`. Callers pass a `rect` covering the discs around `start` and
/// `start + delta`.
pub fn grab_change(orig: &Heightfield, rect: Rect, start: [f32; 2], delta: [f32; 2], lift: f32, radius: f32, falloff: crate::brush::Falloff) -> Vec<f32> {
    let s = *orig.spec();
    let r = radius.max(1e-3);
    let w = |p: [f32; 2]| falloff.weight((p[0] - start[0]).hypot(p[1] - start[1]) / r);
    let mut change = Vec::with_capacity(rect.width() as usize * rect.height() as usize);
    for j in rect.y0..rect.y1 {
        for i in rect.x0..rect.x1 {
            let (x, z) = s.sample_xz(i, j);
            // Drags longer than the radius fold the surface: two sources can land on q. Solve from q and from
            // q − delta and keep the converged one with the larger weight (the dragged material lies on top).
            let solve = |mut p: [f32; 2]| {
                for _ in 0..24 {
                    let wp = w(p);
                    p = [0.5 * p[0] + 0.5 * (x - wp * delta[0]), 0.5 * p[1] + 0.5 * (z - wp * delta[1])];
                }
                let wp = w(p);
                let res = (p[0] + wp * delta[0] - x).hypot(p[1] + wp * delta[1] - z);
                (p, wp, res)
            };
            let tol = 0.25 * s.spacing;
            let (a, b) = (solve([x, z]), solve([x - delta[0], z - delta[1]]));
            let (p, wp, _) = match (a.2 <= tol, b.2 <= tol) {
                (true, true) => if b.1 > a.1 { b } else { a },
                (false, true) => b,
                _ => a,
            };
            if wp <= 0.0 {
                change.push(0.0);
                continue;
            }
            let src = orig.surface_height(p[0], p[1]).unwrap_or(orig.get(i, j));
            change.push(src + wp * lift - orig.get(i, j));
        }
    }
    change
}

/// Requested composite change for one stamp placement; `sign` −1 subtracts. `comp` (the current composite) is read
/// by the `RaiseTo` / `LowerTo` blends (F12); samples outside the stamp square never change.
pub fn stamp_change(doc: &Document, comp: &Heightfield, stamp: &Stamp, at: &StampPlacement, sign: f32, blend: crate::stamp::StampBlend) -> (Rect, Vec<f32>) {
    let reach = at.radius * std::f32::consts::SQRT_2;
    let rect = world_rect(&doc.spec, at.x - reach, at.z - reach, at.x + reach, at.z + reach);
    let hc = comp.surface_height(at.x, at.z).unwrap_or(0.0);
    let mut change = Vec::with_capacity(rect.width() as usize * rect.height() as usize);
    for j in rect.y0..rect.y1 {
        for i in rect.x0..rect.x1 {
            let (x, z) = doc.spec.sample_xz(i, j);
            let (u, v) = at.to_stamp(x, z);
            let inside = (-1.0..=1.0).contains(&u) && (-1.0..=1.0).contains(&v);
            let s = sign * at.intensity * stamp.sample(u, v);
            change.push(if inside { blend.change(comp.get(i, j), hc, s) } else { 0.0 });
        }
    }
    (rect, change)
}

/// Product editions and the features they unlock. Development builds unlock
/// everything so verification is never blocked. No purchase flow exists.
pub mod entitlements {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Edition {
        Free,
        Pro,
        Development,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Feature {
        HydraulicErosion,
        CustomStamps,
        TerrainAbove1024,
        AiOperations,
    }

    impl Feature {
        pub fn label(self) -> &'static str {
            match self {
                Feature::HydraulicErosion => "Hydraulic erosion",
                Feature::CustomStamps => "Custom PNG stamps",
                Feature::TerrainAbove1024 => "Terrains above 1024 samples per axis",
                Feature::AiOperations => "AI-assisted operations",
            }
        }
    }

    /// Proposed boundary (BUSINESS/HQ decision pending): everything else is Free.
    pub fn allows(edition: Edition, _feature: Feature) -> bool {
        match edition {
            Edition::Development | Edition::Pro => true,
            Edition::Free => false,
        }
    }

    pub const BUILD_EDITION: Edition = Edition::Development;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heightfield::{TerrainSpec, asymmetric_fixture};

    #[test]
    fn stylise_low_poly_terraced_and_smooth() {
        let spec = TerrainSpec::from_footprint(128.0, 96.0, 4.0).unwrap();
        let comp = asymmetric_fixture(spec).unwrap();
        let h = comp.heights();
        let apply = |p: StyleParams| -> Vec<f32> { stylise_change(&comp, &p).iter().zip(h).map(|(d, o)| o + d).collect() };
        let (c, n) = (spec.columns as usize, 8usize);
        // Low-poly: grid vertices keep their height; each cell is two planes (zero second difference along a row inside one triangle).
        let lp = apply(StyleParams { kind: StyleKind::LowPoly, size: n as f32, strength: 1.0 });
        assert_eq!((lp[0], lp[n], lp[n * c + n]), (h[0], h[n], h[n * c + n]));
        let k = n * c + 1; // row z0 = 8 (v = 0): heights are linear in u
        assert!(((lp[k + 1] - lp[k]) - (lp[k + 2] - lp[k + 1])).abs() < 1e-3, "planar facet");
        // Terraced: values cluster on whole steps.
        let t = apply(StyleParams { kind: StyleKind::Terraced, size: 10.0, strength: 1.0 });
        let on_step = t.iter().filter(|v| (*v / 10.0 - (*v / 10.0).round()).abs() < 1e-3).count();
        assert!(on_step * 10 >= t.len() * 8, "most samples sit on a step: {on_step}/{}", t.len());
        // Smooth: less total variation; strength 0 changes nothing.
        let tv = |a: &[f32]| a.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f32>();
        let sm = apply(StyleParams { kind: StyleKind::Smooth, size: 3.0, strength: 1.0 });
        assert!(tv(&sm) < tv(h) * 0.9 && sm.iter().all(|v| v.is_finite()));
        assert!(stylise_change(&comp, &StyleParams { strength: 0.0, ..Default::default() }).iter().all(|d| *d == 0.0));
    }

    #[test]
    fn crater_has_a_bowl_a_rim_and_fades_out() {
        let s = TerrainSpec::from_footprint(256.0, 256.0, 4.0).unwrap();
        let flat = Heightfield::flat(s, 10.0).unwrap();
        let p = CraterParams { roughness: 0.0, ..Default::default() };
        let (rect, ch) = crater_change(&flat, 0.0, 0.0, 40.0, &p);
        let at = |x: f32| {
            let (gx, gz) = s.world_to_grid(x, 0.0);
            let (i, j) = (gx.round() as u32, gz.round() as u32);
            ch[((j - rect.y0) * rect.width() + (i - rect.x0)) as usize]
        };
        assert!((at(0.0) + p.depth).abs() < 1.0, "centre is depth below: {}", at(0.0));
        assert!(at(40.0) > p.rim * 0.8, "rim at the edge: {}", at(40.0));
        assert!(at(78.0).abs() < 0.05, "faded by two radii: {}", at(78.0));
        let rough = crater_change(&flat, 0.0, 0.0, 40.0, &CraterParams::default()).1;
        assert_ne!(rough, ch, "roughness adds ejecta");
    }

    #[test]
    fn grab_drags_a_peak_with_the_cursor_and_lift_raises() {
        let s = TerrainSpec::from_footprint(80.0, 80.0, 4.0).unwrap(); // 20 × 20, sample (i, j) at -40 + 4i + 2
        let peak = |i: u32, j: u32| if (i, j) == (5, 10) { 20.0 } else { 0.0 };
        let hs: Vec<f32> = (0..400).map(|k| peak(k % 20, k / 20)).collect();
        let orig = Heightfield::from_raw(s, hs).unwrap();
        let full = s.full_rect();
        let (px, pz) = s.sample_xz(5, 10);
        let ch = grab_change(&orig, full, [px, pz], [16.0, 0.0], 0.0, 12.0, crate::brush::Falloff::Smooth);
        let after = |i: u32, j: u32| orig.get(i, j) + ch[(j * 20 + i) as usize];
        assert!((after(9, 10) - 20.0).abs() < 1e-3, "the peak arrives 4 samples east: {}", after(9, 10));
        assert!(after(5, 10) < 1.0, "and has left its old place: {}", after(5, 10));
        assert_eq!(after(0, 0), 0.0, "far away unchanged");
        let lift = grab_change(&orig, full, [0.0, 0.0], [0.0, 0.0], 5.0, 12.0, crate::brush::Falloff::Constant);
        let (ci, cj) = (s.world_to_grid(0.0, 0.0).0.round() as u32, s.world_to_grid(0.0, 0.0).1.round() as u32);
        assert!((lift[(cj * 20 + ci) as usize] - 5.0).abs() < 1e-4 && lift[0] == 0.0, "lift inside the radius only");
    }

    #[test]
    fn noise_operation_respects_protection_and_scope() {
        let mut d = Document::from_base(&asymmetric_fixture(TerrainSpec::from_footprint(256.0, 256.0, 4.0).unwrap()).unwrap());
        d.protect.update_rect(Rect { x0: 0, y0: 0, x1: 64, y1: 10 }, |_, _, v| *v = 1.0);
        let comp = d.composite();
        let spec = OperationSpec::Noise { params: NoiseParams { feature_size: 40.0, ..Default::default() }, scope: Scope::WholeTerrain };
        spec.validate(&d).unwrap();
        let (p, c) = (AtomicU32::new(0), AtomicBool::new(false));
        let delta = run(crate::Edition::Free, &spec, &OpInput::capture(&d, &comp, Scope::WholeTerrain), &p, &c).ok().unwrap();
        assert!(delta[..640].iter().all(|v| *v == 0.0), "protected rows untouched");
        assert!(delta.iter().any(|v| *v != 0.0));
        let sel = OperationSpec::Noise { params: NoiseParams::default(), scope: Scope::Selection };
        assert!(sel.validate(&d).is_err(), "selection scope without a selection is rejected");
        let json = serde_json_like(&spec);
        assert!(json.contains("Noise"));
    }

    #[test]
    fn free_refuses_hydraulic_and_long_thermal_before_any_work() {
        let d = Document::from_base(&asymmetric_fixture(TerrainSpec::from_footprint(64.0, 64.0, 4.0).unwrap()).unwrap());
        let comp = d.composite();
        let input = OpInput::capture(&d, &comp, Scope::WholeTerrain);
        let (p, c) = (AtomicU32::new(0), AtomicBool::new(false));
        let hydro = OperationSpec::Hydraulic { params: HydraulicParams { droplets: 200, ..Default::default() }, scope: Scope::WholeTerrain };
        assert!(matches!(run(crate::Edition::Free, &hydro, &input, &p, &c), Err(OpError::Locked(crate::Locked(crate::Feature::HydraulicErosion)))));
        assert_eq!(p.load(std::sync::atomic::Ordering::Relaxed), 0, "nothing ran");
        assert!(run(crate::Edition::Pro, &hydro, &input, &p, &c).is_ok());
        let long = OperationSpec::Thermal { params: ThermalParams { iterations: 2000, ..Default::default() }, scope: Scope::WholeTerrain };
        assert!(matches!(run(crate::Edition::Free, &long, &input, &p, &c), Err(OpError::Locked(_))));
        let short = OperationSpec::Thermal { params: ThermalParams { iterations: 5, ..Default::default() }, scope: Scope::WholeTerrain };
        assert!(run(crate::Edition::Free, &short, &input, &p, &c).is_ok());
    }

    fn serde_json_like(s: &OperationSpec) -> String {
        format!("{s:?}")
    }

    #[test]
    fn ramp_reaches_endpoint_elevations() {
        let d = Document::from_base(&asymmetric_fixture(TerrainSpec::from_footprint(256.0, 256.0, 4.0).unwrap()).unwrap());
        let comp = d.composite();
        let p = RampParams { start: [-80.0, 0.0, 5.0], end: [80.0, 0.0, 45.0], width: 12.0, falloff: 8.0 };
        let (rect, ch) = ramp_change(&d, &comp, &p);
        let mut d2 = d.clone();
        let layer = d2.active_layer;
        d2.apply_height_change(layer, rect, &ch).unwrap();
        let c2 = d2.composite();
        let at = |x: f32| {
            let (gx, gz) = d.spec.world_to_grid(x, 0.0);
            c2.get(gx.round() as u32, gz.round() as u32)
        };
        assert!((at(-78.0) - 5.5).abs() < 1.0, "{}", at(-78.0));
        assert!((at(0.0) - 25.0).abs() < 1.0, "{}", at(0.0));
    }
}

#[cfg(test)]
mod pad_tests {
    use super::*;
    use crate::heightfield::TerrainSpec;

    #[test]
    fn sketches_become_mountains_or_valleys_where_painted() {
        let s = TerrainSpec::from_footprint(256.0, 256.0, 4.0).unwrap(); // 64 × 64
        let mut sk = vec![0.0f32; 64 * 64];
        for j in 24..40 {
            for i in 24..40 {
                sk[j * 64 + i] = 1.0;
            }
        }
        let p = SketchParams { raise: true, relief: 50.0, softness: 12.0, roughness: 0.0, seed: 3 };
        let up = sketch_change(&s, &sk, &p);
        assert!(up[32 * 64 + 32] > 40.0, "tall in the middle: {}", up[32 * 64 + 32]);
        assert_eq!(up[2 * 64 + 2], 0.0, "untouched far from the sketch");
        assert!(up[32 * 64 + 20] > 0.0 && up[32 * 64 + 20] < up[32 * 64 + 32], "soft edge");
        let down = sketch_change(&s, &sk, &SketchParams { raise: false, ..p });
        assert!(down[32 * 64 + 32] < -40.0);
        let rough = sketch_change(&s, &sk, &SketchParams { roughness: 1.0, ..p });
        assert!(rough.iter().zip(&up).any(|(a, b)| (a - b).abs() > 1.0) && rough.iter().all(|v| *v >= 0.0 && *v <= 50.0 + 1e-3));
    }

    #[test]
    fn terraces_form_on_slopes_and_skip_flat_ground() {
        // Columns 0-15 flat at 3 studs; columns 16-63 a 1-in-2 slope (26.6°).
        let s = TerrainSpec::from_footprint(256.0, 64.0, 4.0).unwrap(); // 64 × 16
        let hs: Vec<f32> = (0..s.sample_count() as u32).map(|k| { let i = (k % 64) as f32; if i < 16.0 { 3.0 } else { 3.0 + (i - 16.0) * 2.0 } }).collect();
        let h = Heightfield::from_raw(s, hs.clone()).unwrap();
        let p = TerraceParams { step: 10.0, riser: 0.2, offset: 0.0, min_slope_deg: 8.0 };
        let ch = terrace_change(&h, &p);
        assert!((0..14).all(|i| ch[8 * 64 + i] == 0.0), "flat ground untouched");
        let out: Vec<f32> = (24..60).map(|i| hs[8 * 64 + i] + ch[8 * 64 + i]).collect();
        let flats = out.windows(2).filter(|w| (w[1] - w[0]).abs() < 1e-3).count();
        assert!(flats > 20, "mostly flat steps on the slope: {out:?}");
    }

    #[test]
    fn autofix_removes_spikes_pits_and_border_jumps() {
        let s = TerrainSpec::from_footprint(40.0, 40.0, 4.0).unwrap(); // 10 × 10
        let mut hs: Vec<f32> = (0..100).map(|k| (k % 10) as f32).collect(); // gentle ramp
        hs[44] = 60.0; // spike
        hs[66] = -40.0; // pit
        hs[5] = 90.0; // border jump on row 0
        hs[23] = 13.0; // a 10-stud bump: above all neighbours and over the threshold, so also a spike
        let h = Heightfield::from_raw(s, hs.clone()).unwrap();
        let (ch, fixed) = autofix_change(&h, 8.0, true, true);
        let out: Vec<f32> = hs.iter().zip(&ch).map(|(a, b)| a + b).collect();
        assert_eq!((out[44], out[66], out[5]), (4.0, 6.0, 5.0));
        assert!(fixed.contains(&(4, 4)) && fixed.contains(&(6, 6)) && fixed.contains(&(5, 0)));
        assert_eq!(fixed.len(), 4, "{fixed:?}");
        let (none, f) = autofix_change(&Heightfield::from_raw(s, (0..100).map(|k| (k % 10) as f32).collect()).unwrap(), 8.0, true, true);
        assert!(f.is_empty() && none.iter().all(|v| *v == 0.0), "a clean ramp needs no fixes");
    }

    #[test]
    fn stats_report_range_slope_water_and_materials() {
        let s = TerrainSpec::from_footprint(16.0, 16.0, 4.0).unwrap(); // 4 × 4
        let h = Heightfield::from_raw(s, (0..16).map(|k| (k % 4) as f32 * 4.0).collect()).unwrap(); // 45° ramp along x
        let st = terrain_stats(&h, &[1, 1, 1, 2, 1, 1, 1, 2, 1, 1, 1, 2, 1, 1, 1, 2], Some(5.0));
        assert_eq!((st.min, st.max, st.mean), (0.0, 12.0, 6.0));
        assert!((st.max_slope_deg - 45.0).abs() < 1e-3 && st.mean_slope_deg > 30.0);
        assert_eq!(st.below_water, 0.5);
        assert_eq!(st.materials, vec![(1, 0.75), (2, 0.25)]);
    }

    #[test]
    fn gameplay_shares_split_by_angle() {
        // Columns 0-31 flat; 32-47 a 1-in-2 slope (26.6°); 48-63 a 2-in-1 slope (63.4°).
        let s = TerrainSpec::from_footprint(256.0, 16.0, 4.0).unwrap(); // 64 × 4
        let col = |i: f32| if i < 32.0 { 0.0 } else if i < 48.0 { (i - 32.0) * 2.0 } else { 32.0 + (i - 48.0) * 8.0 };
        let h = Heightfield::from_raw(s, (0..256u32).map(|k| col((k % 64) as f32)).collect()).unwrap();
        let [w, hd, b] = gameplay_slope_shares(&h, 20.0, 45.0);
        assert!((w + hd + b - 1.0).abs() < 1e-5);
        assert!((w - 0.5).abs() < 0.04 && (hd - 0.25).abs() < 0.04 && (b - 0.25).abs() < 0.04, "{w} {hd} {b}");
        assert_eq!(gameplay_slope_shares(&h, 89.0, 89.0)[0], 1.0);
    }

    #[test]
    fn pad_is_flat_inside_and_blends_out() {
        let s = TerrainSpec::from_footprint(256.0, 256.0, 4.0).unwrap();
        let h = Heightfield::from_raw(s, (0..s.sample_count() as u32).map(|k| (k % 64) as f32 * 0.5).collect()).unwrap();
        let p = PadParams { width: 40.0, length: 20.0, rotation_deg: 90.0, softness: 8.0 };
        let (rect, ch) = pad_change(&h, 0.0, 0.0, 7.0, &p);
        let at = |x: f32, z: f32| {
            let (gx, gz) = s.world_to_grid(x, z);
            let (i, j) = (gx.round() as u32, gz.round() as u32);
            let k = ((j - rect.y0) * rect.width() + (i - rect.x0)) as usize;
            h.get(i, j) + ch[k]
        };
        // Rotated 90°: 20 studs along x, 40 along z.
        assert!((at(6.0, 18.0) - 7.0).abs() < 1e-4 && (at(-6.0, -18.0) - 7.0).abs() < 1e-4, "flat at the level inside");
        let (gx, gz) = s.world_to_grid(30.0, 0.0);
        assert_eq!(at(30.0, 0.0), h.get(gx.round() as u32, gz.round() as u32), "beyond the softness unchanged");
        assert!(ch.iter().all(|c| c.is_finite()));
    }
}
