//! Deterministic placement, schema §10.3–§10.8. f64 only, no fused multiply-add, no
//! trigonometry, operations in the order the contract writes them. WorldForger's Luau port
//! (`AstraeusVegetation`) must produce identical placements; `examples/vegetation_golden.rs`
//! is the cross-check.
//!
//! Conventions where the contract leaves a detail open (also in the issues log and the golden
//! file's `notes`):
//! - along_spline: at most 1 000 000 candidates per layer (summed over its splines, in order);
//!   a segment of length 0 is never selected;
//!   the bucket cell is `min(floor((x − ox)/64), cellCols − 1)` after the footprint test.
//! - Spacing and avoidance compare `d² < r²` (strict).
//! - Avoidance uses the other layer's eligible-and-spaced set without its own avoidance.
//! - Distance rules with no target spline use `dist = +∞`.
//! - Manual instances: every method, every tier, also in locked cells, not budgeted;
//!   `k = 4 000 000 000 + index`, `keep = 0`, `shade = 1`, `y = h − sink·scale`.

use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};

use super::hash::*;
use super::sample::Grid;
use super::{CELL, Generator, MANUAL_K0, Measure, Method, Sides, VegetationLayer, material_table, parse_cell_id};
use crate::spline::SampleF32;
use crate::water::nearest_on_polyline;

/// An enabled spline as the placement sees it: uuid, kind slug and its §5.4 f32 polyline.
#[derive(Clone, Debug)]
pub struct VegSpline {
    pub uuid: String,
    pub kind: String,
    pub pl: Vec<SampleF32>,
}

impl VegSpline {
    /// The enabled splines of a document or package, with their §5.4 f32 polylines.
    pub fn from_splines(splines: &[crate::spline::Spline]) -> Vec<VegSpline> {
        splines.iter().filter(|s| s.enabled).map(|s| VegSpline { uuid: s.uuid.clone(), kind: s.kind.slug().into(), pl: s.polyline_f32() }).collect()
    }
}

/// A polyline with bounding boxes over runs of segments, for exact culled nearest-point queries.
/// Results equal `water::nearest_on_polyline` over the whole polyline (same segment chosen, same
/// tie rule), because only runs whose box lies farther than a known upper bound are skipped.
pub struct Chunked<'a> {
    pub pl: &'a [SampleF32],
    boxes: Vec<(usize, [f64; 4])>,
    /// Largest half-width on the polyline.
    pub max_hw: f64,
}

const RUN: usize = 32;
const MARGIN: f64 = 1e-6;

impl<'a> Chunked<'a> {
    pub fn new(pl: &'a [SampleF32]) -> Self {
        let mut boxes = vec![];
        let mut s = 0;
        while s + 1 < pl.len() {
            let e = (s + RUN).min(pl.len() - 1);
            let mut b = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
            for q in &pl[s..=e] {
                b = [b[0].min(q.x as f64), b[1].min(q.z as f64), b[2].max(q.x as f64), b[3].max(q.z as f64)];
            }
            boxes.push((s, b));
            s = e;
        }
        Self { pl, boxes, max_hw: pl.iter().map(|q| q.w as f64 * 0.5).fold(0.0, f64::max) }
    }

    fn lb(b: &[f64; 4], x: f64, z: f64) -> f64 {
        let dx = (b[0] - x).max(x - b[2]).max(0.0);
        let dz = (b[1] - z).max(z - b[3]).max(0.0);
        (dx * dx + dz * dz).sqrt()
    }

    /// Lower bound of the distance from (x, z) to the polyline.
    pub fn min_lb(&self, x: f64, z: f64) -> f64 {
        self.boxes.iter().map(|(_, b)| Self::lb(b, x, z)).fold(f64::INFINITY, f64::min)
    }

    /// (distance, y, half-width) of the nearest point, identical to `nearest_on_polyline`.
    pub fn nearest(&self, x: f64, z: f64) -> Option<(f64, f64, f64)> {
        if self.pl.len() < 2 {
            return nearest_on_polyline(self.pl, x, z);
        }
        let run = |s: usize| nearest_on_polyline(&self.pl[s..=(s + RUN).min(self.pl.len() - 1)], x, z);
        let (k, _) = self.boxes.iter().enumerate().min_by(|a, b| Self::lb(&a.1.1, x, z).total_cmp(&Self::lb(&b.1.1, x, z)))?;
        let upper = run(self.boxes[k].0)?.0 + MARGIN;
        let mut best: Option<(f64, f64, f64)> = None;
        for (s, b) in &self.boxes {
            if Self::lb(b, x, z) > upper {
                continue;
            }
            if let Some(r) = run(*s)
                && best.is_none_or(|bb| r.0 < bb.0)
            {
                best = Some(r);
            }
        }
        best
    }
}

/// §8.2 column water surface relative to `origin.y` at package (x, z), without the dry test.
pub type WaterFn<'a> = &'a (dyn Fn(f64, f64) -> Option<f64> + Sync);

/// Everything placement reads: the exported rasters, masks, splines and the water rule.
pub struct PlaceCtx<'a> {
    pub grid: Grid<'a>,
    /// Material index per sample (`Material::index`, the package palette order).
    pub materials: &'a [u8],
    /// Mask payloads by id (`mask.<id>`), u8 at the terrain dims.
    pub masks: BTreeMap<String, &'a [u8]>,
    pub splines: Vec<VegSpline>,
    pub water: Option<WaterFn<'a>>,
    /// W at sample centres for the shoreline rule, filled on demand (bits; NOT_YET = unknown).
    water_cache: Vec<AtomicU64>,
}

const NOT_YET: u64 = 0x7FF8_DEAD_0000_0001;
const NO_WATER: u64 = 0x7FF8_DEAD_0000_0002;

impl<'a> PlaceCtx<'a> {
    pub fn new(grid: Grid<'a>, materials: &'a [u8], masks: BTreeMap<String, &'a [u8]>, splines: Vec<VegSpline>, water: Option<WaterFn<'a>>) -> Self {
        assert_eq!(materials.len(), grid.heights.len(), "material raster does not match the grid");
        let n = if water.is_some() { grid.heights.len() } else { 0 };
        Self { grid, materials, masks, splines, water, water_cache: (0..n).map(|_| AtomicU64::new(NOT_YET)).collect() }
    }

    pub fn footprint(&self) -> (f64, f64) {
        (self.grid.cols as f64 * self.grid.spacing, self.grid.rows as f64 * self.grid.spacing)
    }

    /// (cellCols, cellRows) = ceil(footprint / 64).
    pub fn cell_dims(&self) -> (u32, u32) {
        let (w, l) = self.footprint();
        ((w / CELL).ceil() as u32, (l / CELL).ceil() as u32)
    }

    /// §8.2 W at the centre of sample (i, j), cached.
    fn water_at_sample(&self, i: u32, j: u32) -> Option<f64> {
        let f = self.water?;
        let slot = &self.water_cache[self.grid.index(i, j)];
        let v = match slot.load(Ordering::Relaxed) {
            NOT_YET => {
                let x = self.grid.ox + (i as f64 + 0.5) * self.grid.spacing;
                let z = self.grid.oz + (j as f64 + 0.5) * self.grid.spacing;
                let v = f(x, z).map_or(NO_WATER, f64::to_bits);
                slot.store(v, Ordering::Relaxed);
                v
            }
            v => v,
        };
        (v != NO_WATER).then(|| f64::from_bits(v))
    }

    /// Target splines of a kind list / uuid filter, sorted by uuid (byte order).
    fn targets(&self, kinds: &[String], uuids: Option<&Vec<String>>) -> Vec<&VegSpline> {
        let mut t: Vec<&VegSpline> = self.splines.iter().filter(|s| kinds.contains(&s.kind) && uuids.is_none_or(|u| u.contains(&s.uuid))).collect();
        t.sort_by(|a, b| a.uuid.as_bytes().cmp(b.uuid.as_bytes()));
        t
    }
}

/// One candidate that passed §10.5 steps 1–8.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cand {
    /// Cell index `cz·cellCols + cx`.
    pub ci: u32,
    pub k: u32,
    /// `cand(k)` (or `hm` for along-spline); streams are `mix(hash, s)`.
    pub hash: u32,
    pub x: f64,
    pub z: f64,
    pub h: f64,
    /// Generator acceptance.
    pub a: f64,
    /// Density multiplier (step 8).
    pub m: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    pub cell: (u32, u32),
    pub k: u32,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    /// 1-based species index.
    pub species: u32,
    pub scale: f64,
    pub yaw: f64,
    pub lean_dir: f64,
    pub lean: f64,
    pub shade: f64,
    pub keep: u32,
}

/// A layer after the tier-independent steps 1–10, ready for any tier.
#[derive(Clone, Debug, Default)]
pub struct Staged {
    pub cell_cols: u32,
    /// Eligible and spaced (steps 1–8 and 10), sorted by (cell index, k).
    pub cands: Vec<Cand>,
    /// Parallel to `cands`: dropped by cross-layer avoidance (step 9).
    pub avoided: Vec<bool>,
    /// Count after steps 1–8.
    pub eligible: usize,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Placed {
    pub cells: BTreeMap<(u32, u32), Vec<Placement>>,
    /// Rule placements before the budget.
    pub before_budget: usize,
    pub budget_hit: bool,
    pub manual: usize,
}

impl Placed {
    pub fn total(&self) -> usize {
        self.cells.values().map(Vec::len).sum()
    }
}

/// Per-layer lookups resolved once.
struct Prep<'c> {
    ls: u32,
    allow: Option<[bool; 256]>,
    deny: [bool; 256],
    elev: [Option<f64>; 2],
    slope2: [Option<f64>; 2],
    require: Vec<(Option<&'c [u8]>, f64)>,
    exclude: Vec<(Option<&'c [u8]>, f64)>,
    density: Option<Option<&'c [u8]>>,
    patches: Option<(f64, f64, f64)>,
    distance: Vec<(Vec<Chunked<'c>>, Measure, Option<f64>, Option<f64>, f64)>,
    underwater: bool,
    shoreline: Option<(i64, f64)>,
    locked: HashSet<(u32, u32)>,
}

fn prep<'c>(ctx: &'c PlaceCtx, l: &VegetationLayer) -> Prep<'c> {
    let r = &l.rules;
    let mask = |p: &String| ctx.masks.get(p).copied();
    Prep {
        ls: layer_seed(l.seed, &l.uuid),
        allow: (!r.materials.allow.is_empty()).then(|| material_table(&r.materials.allow)),
        deny: material_table(&r.materials.deny),
        elev: r.elevation,
        slope2: r.slope_tan.map(|t| t.map(|t| t * t)),
        require: r.masks.require.iter().map(|m| (mask(&m.payload), m.threshold)).collect(),
        exclude: r.masks.exclude.iter().map(|m| (mask(&m.payload), m.threshold)).collect(),
        density: r.masks.density.as_ref().map(mask),
        patches: (l.placement.method == Method::Patches).then(|| (l.placement.patches.size, l.placement.patches.coverage, l.placement.patches.softness)),
        distance: r
            .distance
            .iter()
            .map(|d| (ctx.targets(std::slice::from_ref(&d.target), d.splines.as_ref()).into_iter().map(|s| Chunked::new(&s.pl)).collect(), d.measure, d.min, d.max, d.fade))
            .collect(),
        underwater: r.underwater,
        shoreline: (l.placement.method == Method::Shoreline).then(|| ((l.placement.shoreline.band / ctx.grid.spacing).ceil() as i64, l.placement.shoreline.max_above)),
        locked: l.locked_cells.iter().filter_map(|c| parse_cell_id(c)).collect(),
    }
}

#[inline]
fn mask_value(m: Option<&[u8]>, k: usize) -> f64 {
    m.map_or(0.0, |m| m[k] as f64 / 255.0)
}

/// §10.6 patch noise factor.
fn patch(ls: u32, ox: f64, oz: f64, x: f64, z: f64, size: f64, coverage: f64, softness: f64) -> f64 {
    let gx = (x - ox) / size;
    let gz = (z - oz) / size;
    let ix = gx.floor();
    let iz = gz.floor();
    let fx = gx - ix;
    let fz = gz - iz;
    let base = mix(ls, 0x5041_5443);
    let lat = |i: f64, j: f64| u01(mix(mix(base, u32_of(i as i64)), u32_of(j as i64)));
    let s = |t: f64| t * t * (3.0 - 2.0 * t);
    let (l00, l10, l01, l11) = (lat(ix, iz), lat(ix + 1.0, iz), lat(ix, iz + 1.0), lat(ix + 1.0, iz + 1.0));
    let n0 = l00 + (l10 - l00) * s(fx);
    let n1 = l01 + (l11 - l01) * s(fx);
    let n = n0 + (n1 - n0) * s(fz);
    ((n - (1.0 - coverage)) / softness.max(1e-6)).clamp(0.0, 1.0)
}

/// Steps 2–8 for a candidate already inside its cell and the footprint. Returns (h, m).
fn evaluate(ctx: &PlaceCtx, p: &Prep, x: f64, z: f64) -> Option<(f64, f64)> {
    let g = &ctx.grid;
    let (h, g2) = g.height_g2(x, z);
    let (i, j) = g.nearest(x, z);
    let k = g.index(i, j);
    let mat = ctx.materials[k] as usize;
    if p.elev[0].is_some_and(|lo| h < lo) || p.elev[1].is_some_and(|hi| h > hi) {
        return None;
    }
    if p.slope2[0].is_some_and(|lo| g2 < lo) || p.slope2[1].is_some_and(|hi| g2 > hi) {
        return None;
    }
    if p.allow.is_some_and(|a| !a[mat]) || p.deny[mat] {
        return None;
    }
    if let Some(wf) = ctx.water {
        let under = wf(x, z).is_some_and(|w| h < w);
        if under && !p.underwater {
            return None;
        }
        if let Some((rad, max_above)) = p.shoreline {
            if under {
                return None;
            }
            let (ci, cj) = (i as i64, j as i64);
            let (c, r) = (g.cols as i64, g.rows as i64);
            let hit = ((cj - rad).max(0)..=(cj + rad).min(r - 1)).any(|nj| {
                ((ci - rad).max(0)..=(ci + rad).min(c - 1)).any(|ni| ctx.water_at_sample(ni as u32, nj as u32).is_some_and(|ws| h - ws >= 0.0 && h - ws <= max_above))
            });
            if !hit {
                return None;
            }
        }
    } else if p.shoreline.is_some() {
        return None;
    }
    if p.require.iter().any(|(m, t)| mask_value(*m, k) < *t) || p.exclude.iter().any(|(m, t)| mask_value(*m, k) >= *t) {
        return None;
    }
    let mut m = 1.0;
    if let Some(d) = p.density {
        m *= mask_value(d, k);
    }
    if let Some((size, cov, soft)) = p.patches {
        m *= patch(p.ls, g.ox, g.oz, x, z, size, cov, soft);
    }
    for (pls, measure, min, max, fade) in &p.distance {
        let mut dist = f64::INFINITY;
        for pl in pls {
            if let Some((d, _, hw)) = pl.nearest(x, z) {
                dist = dist.min(if *measure == Measure::Edge { d - hw } else { d });
            }
        }
        let mut f = 1.0;
        if let Some(mn) = *min {
            if dist < mn {
                f = 0.0;
            } else if *fade > 0.0 {
                f = 1.0f64.min((dist - mn) / fade);
            }
        }
        if let Some(mx) = *max {
            if dist > mx {
                f = 0.0;
            } else if *fade > 0.0 {
                f *= 1.0f64.min((mx - dist) / fade);
            }
        }
        m *= f;
    }
    (m != 0.0).then_some((h, m))
}

/// Grid candidates (uniform / poisson / clusters) of cell (cx, cz) that pass steps 1–8.
fn cell_candidates(ctx: &PlaceCtx, l: &VegetationLayer, p: &Prep, cx: u32, cz: u32, cell_cols: u32, out: &mut Vec<Cand>) {
    if p.locked.contains(&(cx, cz)) {
        return;
    }
    let g = &ctx.grid;
    let (fw, fl) = ctx.footprint();
    let n = l.placement.density * 64.0 * 64.0 / 1000.0;
    if n <= 0.0 {
        return;
    }
    let (x0, x1) = (g.ox + CELL * cx as f64, g.ox + CELL * (cx + 1) as f64);
    let (z0, z1) = (g.oz + CELL * cz as f64, g.oz + CELL * (cz + 1) as f64);
    let ci = cz * cell_cols + cx;
    let cs = cell_seed(p.ls, cx as i64, cz as i64);
    let mut emit = |k: u32, hash: u32, x: f64, z: f64, a: f64| {
        let inside = x >= x0 && x < x1 && z >= z0 && z < z1 && x >= g.ox && x < g.ox + fw && z >= g.oz && z < g.oz + fl;
        if inside && let Some((h, m)) = evaluate(ctx, p, x, z) {
            out.push(Cand { ci, k, hash, x, z, h, a, m });
        }
    };
    match l.placement.method.generator() {
        Generator::Uniform => {
            let mc = n.ceil();
            let a = n / mc;
            for k in 0..mc as u32 {
                let hk = mix(cs, k);
                emit(k, hk, x0 + u01(mix(hk, S_X)) * 64.0, z0 + u01(mix(hk, S_Z)) * 64.0, a);
            }
        }
        Generator::Poisson => {
            let gn = n.sqrt().ceil();
            let pp = 64.0 / gn;
            let a = n / (gn * gn);
            let gi = gn as u32;
            let jit = l.placement.jitter;
            for k in 0..gi * gi {
                let (sx, sz) = ((k % gi) as f64, (k / gi) as f64);
                let hk = mix(cs, k);
                let x = x0 + (sx + 0.5 + (u01(mix(hk, S_X)) - 0.5) * jit) * pp;
                let z = z0 + (sz + 0.5 + (u01(mix(hk, S_Z)) - 0.5) * jit) * pp;
                emit(k, hk, x, z, a);
            }
        }
        Generator::Clusters => {
            let kq = 1.0f64.max((n / l.placement.clusters.size).ceil()) as u32;
            let mc = n.ceil();
            let a = n / mc;
            let r = l.placement.clusters.radius;
            let hc = mix(cs, 0x7FFF_FFFF);
            let centres: Vec<(f64, f64)> = (0..kq)
                .map(|q| {
                    let hq = mix(hc, q);
                    (x0 + u01(mix(hq, 1)) * 64.0, z0 + u01(mix(hq, 2)) * 64.0)
                })
                .collect();
            for k in 0..mc as u32 {
                let hk = mix(cs, k);
                let (qx, qz) = centres[(k % kq) as usize];
                let dx = (2.0 * u01(mix(hk, S_X)) - 1.0) * r;
                let dz = (2.0 * u01(mix(hk, S_Z)) - 1.0) * r;
                if dx * dx + dz * dz > r * r {
                    continue;
                }
                emit(k, hk, qx + dx, qz + dz, a);
            }
        }
        Generator::AlongSpline | Generator::None => {}
    }
}

/// Along-spline candidates of the whole layer (§10.4), bucketed into cells, passing steps 1–8.
fn spline_candidates(ctx: &PlaceCtx, l: &VegetationLayer, p: &Prep, cell_cols: u32, cell_rows: u32) -> Vec<Cand> {
    let pl = &l.placement;
    let a_s = &pl.along_spline;
    let mut out = vec![];
    if pl.density <= 0.0 {
        return out;
    }
    let g = &ctx.grid;
    let (fw, fl) = ctx.footprint();
    let (off0, off1) = (a_s.offset[0], a_s.offset[1]);
    let sides = if a_s.sides == Sides::Both { 2.0 } else { 1.0 };
    let band = 1.0f64.max((off1 - off0) * sides);
    let sp = 1000.0 / (pl.density * band);
    let mut generated = 0u32;
    'splines: for (si, s) in ctx.targets(&a_s.kinds, a_s.splines.as_ref()).into_iter().enumerate() {
        if s.pl.len() < 2 || si >= 4294 {
            continue;
        }
        // (start, len, end) per segment
        let mut segs = Vec::with_capacity(s.pl.len() - 1);
        let mut total = 0.0;
        for w in s.pl.windows(2) {
            let dx = w[1].x as f64 - w[0].x as f64;
            let dz = w[1].z as f64 - w[0].z as f64;
            let len = (dx * dx + dz * dz).sqrt();
            let start = total;
            total += len;
            segs.push((start, len, total));
        }
        let hs = mix(p.ls, str_hash(&s.uuid));
        let mut seg = 0usize;
        for m in 0..1_000_000u32 {
            let hm = mix(hs, m);
            let sd = (m as f64 + u01(mix(hm, S_ALONG))) * sp;
            if !(sd < total) {
                break;
            }
            if generated == 1_000_000 {
                break 'splines;
            }
            generated += 1;
            // s is non-decreasing in m, so the search resumes from the last segment.
            while seg < segs.len() && !(segs[seg].2 >= sd && segs[seg].1 > 0.0) {
                seg += 1;
            }
            if seg == segs.len() {
                break;
            }
            let (start, len, _) = segs[seg];
            let (a, b) = (s.pl[seg], s.pl[seg + 1]);
            let t = (sd - start) / len;
            let (ax, az) = (a.x as f64, a.z as f64);
            let (ex, ez) = (b.x as f64 - ax, b.z as f64 - az);
            let px = ax + ex * t;
            let pz = az + ez * t;
            let hwa = a.w as f64 * 0.5;
            let hw = hwa + (b.w as f64 * 0.5 - hwa) * t;
            let (nx, nz) = (-ez / len, ex / len);
            let left = match a_s.sides {
                Sides::Both => u01(mix(hm, S_SIDE)) < 0.5,
                Sides::Left => true,
                Sides::Right => false,
            };
            let off = hw + off0 + u01(mix(hm, S_OFFSET)) * (off1 - off0);
            let (x, z) = if left { (px + nx * off, pz + nz * off) } else { (px - nx * off, pz - nz * off) };
            if !(x >= g.ox && x < g.ox + fw && z >= g.oz && z < g.oz + fl) {
                continue;
            }
            let cx = (((x - g.ox) / CELL).floor() as u32).min(cell_cols - 1);
            let cz = (((z - g.oz) / CELL).floor() as u32).min(cell_rows - 1);
            if p.locked.contains(&(cx, cz)) {
                continue;
            }
            if let Some((h, mm)) = evaluate(ctx, p, x, z) {
                out.push(Cand { ci: cz * cell_cols + cx, k: si as u32 * 1_000_000 + m, hash: hm, x, z, h, a: 1.0, m: mm });
            }
        }
    }
    out.sort_by_key(|c| (c.ci, c.k));
    out
}

/// Uniform bucket grid over the footprint for exact radius queries (radius ≤ 32 ≤ 3 × 3 cells).
struct Index {
    bs: f64,
    bc: usize,
    br: usize,
    start: Vec<u32>,
    items: Vec<u32>,
}

impl Index {
    fn new(ctx: &PlaceCtx, pts: &[Cand]) -> Self {
        let bs = 16.0;
        let (fw, fl) = ctx.footprint();
        let (bc, br) = ((fw / bs).ceil().max(1.0) as usize, (fl / bs).ceil().max(1.0) as usize);
        let key = |c: &Cand| -> usize {
            let i = (((c.x - ctx.grid.ox) / bs).floor().max(0.0) as usize).min(bc - 1);
            let j = (((c.z - ctx.grid.oz) / bs).floor().max(0.0) as usize).min(br - 1);
            j * bc + i
        };
        let mut start = vec![0u32; bc * br + 1];
        for c in pts {
            start[key(c) + 1] += 1;
        }
        for i in 1..start.len() {
            start[i] += start[i - 1];
        }
        let mut fill = start.clone();
        let mut items = vec![0u32; pts.len()];
        for (n, c) in pts.iter().enumerate() {
            let b = key(c);
            items[fill[b] as usize] = n as u32;
            fill[b] += 1;
        }
        Self { bs, bc, br, start, items }
    }

    /// Calls `f` with every point index whose bucket overlaps the square of radius `r` at (x, z).
    fn near(&self, ctx: &PlaceCtx, x: f64, z: f64, r: f64, mut f: impl FnMut(usize) -> bool) -> bool {
        let b = |v: f64, o: f64, n: usize| (((v - o) / self.bs).floor().max(0.0) as usize).min(n - 1);
        let (i0, i1) = (b(x - r, ctx.grid.ox, self.bc), b(x + r, ctx.grid.ox, self.bc));
        let (j0, j1) = (b(z - r, ctx.grid.oz, self.br), b(z + r, ctx.grid.oz, self.br));
        for j in j0..=j1 {
            for i in i0..=i1 {
                let k = j * self.bc + i;
                for &n in &self.items[self.start[k] as usize..self.start[k + 1] as usize] {
                    if f(n as usize) {
                        return true;
                    }
                }
            }
        }
        false
    }
}

fn par_map<T: Send>(n: usize, f: impl Fn(std::ops::Range<usize>) -> Vec<T> + Sync) -> Vec<T> {
    let threads = std::thread::available_parallelism().map_or(1, |t| t.get()).min(16);
    if n < 64 || threads <= 1 {
        return f(0..n);
    }
    let chunk = n.div_ceil(threads * 4);
    let ranges: Vec<_> = (0..n).step_by(chunk).map(|s| s..(s + chunk).min(n)).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut parts: Vec<(usize, Vec<T>)> = std::thread::scope(|sc| {
        let hs: Vec<_> = (0..threads)
            .map(|_| {
                sc.spawn(|| {
                    let mut mine = vec![];
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        if i >= ranges.len() {
                            break mine;
                        }
                        mine.push((i, f(ranges[i].clone())));
                    }
                })
            })
            .collect();
        hs.into_iter().flat_map(|h| h.join().expect("placement thread panicked")).collect()
    });
    parts.sort_by_key(|p| p.0);
    parts.into_iter().flat_map(|p| p.1).collect()
}

/// Steps 1–8 and 10 (no avoidance) for one layer.
pub fn spaced(ctx: &PlaceCtx, l: &VegetationLayer) -> (Vec<Cand>, usize) {
    if !l.enabled {
        return (vec![], 0);
    }
    let (cc, cr) = ctx.cell_dims();
    let p = prep(ctx, l);
    let eligible: Vec<Cand> = match l.placement.method.generator() {
        Generator::None => vec![],
        Generator::AlongSpline => spline_candidates(ctx, l, &p, cc, cr),
        _ => par_map((cc * cr) as usize, |r| {
            let mut out = vec![];
            for ci in r {
                cell_candidates(ctx, l, &p, ci as u32 % cc, ci as u32 / cc, cc, &mut out);
            }
            out
        }),
    };
    let n = eligible.len();
    let ms = l.placement.min_spacing;
    if ms <= 0.0 || n < 2 {
        return (eligible, n);
    }
    let idx = Index::new(ctx, &eligible);
    let ms2 = ms * ms;
    let keep: Vec<bool> = par_map(n, |r| {
        r.map(|i| {
            let c = &eligible[i];
            let pr = mix(c.hash, S_PRIORITY);
            !idx.near(ctx, c.x, c.z, ms, |j| {
                let o = &eligible[j];
                if j == i {
                    return false;
                }
                let (dx, dz) = (o.x - c.x, o.z - c.z);
                dx * dx + dz * dz < ms2 && (mix(o.hash, S_PRIORITY), o.ci, o.k) < (pr, c.ci, c.k)
            })
        })
        .collect()
    });
    (eligible.into_iter().zip(keep).filter_map(|(c, k)| k.then_some(c)).collect(), n)
}

/// Steps 1–10 for layer `index`, given the spaced sets of all layers (`spaced_of(i)`).
fn stage_with<'s>(ctx: &PlaceCtx, layers: &[VegetationLayer], index: usize, own: (Vec<Cand>, usize), spaced_of: &dyn Fn(usize) -> &'s [Cand]) -> Staged {
    let l = &layers[index];
    let (cands, eligible) = own;
    let mut avoided = vec![false; cands.len()];
    let mut warnings = vec![];
    let me = (l.priority, l.uuid.as_bytes());
    for av in &l.rules.avoid_layers {
        let Some(oi) = layers.iter().position(|o| o.uuid == av.layer) else {
            warnings.push(format!("avoid_layers: layer {} not found; ignored", av.layer));
            continue;
        };
        let o = &layers[oi];
        if (o.priority, o.uuid.as_bytes()) >= me {
            warnings.push(format!("avoid_layers: '{}' does not sort before '{}' (priority, uuid); ignored", o.name, l.name));
            continue;
        }
        let other = spaced_of(oi);
        if other.is_empty() || av.distance <= 0.0 {
            continue;
        }
        let idx = Index::new(ctx, other);
        let d2 = av.distance * av.distance;
        let hits: Vec<bool> = par_map(cands.len(), |r| {
            r.map(|i| {
                let c = &cands[i];
                idx.near(ctx, c.x, c.z, av.distance, |j| {
                    let (dx, dz) = (other[j].x - c.x, other[j].z - c.z);
                    dx * dx + dz * dz < d2
                })
            })
            .collect()
        });
        for (a, h) in avoided.iter_mut().zip(hits) {
            *a |= h;
        }
    }
    Staged { cell_cols: ctx.cell_dims().0, cands, avoided, eligible, warnings }
}

/// Stages every layer (steps 1–10), computing each spaced set once.
pub fn stage_all(ctx: &PlaceCtx, layers: &[VegetationLayer]) -> Vec<Staged> {
    let sp: Vec<(Vec<Cand>, usize)> = layers.iter().map(|l| spaced(ctx, l)).collect();
    let view: Vec<&[Cand]> = sp.iter().map(|s| s.0.as_slice()).collect();
    let mut out = Vec::with_capacity(layers.len());
    for i in 0..layers.len() {
        out.push(stage_with(ctx, layers, i, sp[i].clone(), &|j| view[j]));
    }
    out
}

/// Stages one layer, computing only the spaced sets its avoidance needs.
pub fn stage(ctx: &PlaceCtx, layers: &[VegetationLayer], index: usize) -> Staged {
    let mut need: BTreeMap<usize, Vec<Cand>> = BTreeMap::new();
    for av in &layers[index].rules.avoid_layers {
        if let Some(oi) = layers.iter().position(|o| o.uuid == av.layer)
            && oi != index
        {
            need.entry(oi).or_insert_with(|| spaced(ctx, &layers[oi]).0);
        }
    }
    stage_with(ctx, layers, index, spaced(ctx, &layers[index]), &|j| need.get(&j).map_or(&[], |v| v.as_slice()))
}

impl Staged {
    /// Step 11, the budget (§10.8) and attributes (§10.7) at tier factor `tier`.
    pub fn finish(&self, ctx: &PlaceCtx, l: &VegetationLayer, tier: f64) -> Placed {
        let mut out = Placed::default();
        if !l.enabled {
            return out;
        }
        let mut kept: Vec<(u32, &Cand)> = self
            .cands
            .iter()
            .zip(&self.avoided)
            .filter(|(_, a)| !**a)
            .map(|(c, _)| (mix(c.hash, S_KEEP), c))
            .filter(|(keep, c)| u01(*keep) < c.a * tier * c.m)
            .collect();
        out.before_budget = kept.len();
        if kept.len() > l.budget as usize {
            kept.sort_by_key(|(keep, c)| (*keep, c.ci, c.k));
            kept.truncate(l.budget as usize);
            kept.sort_by_key(|(_, c)| (c.ci, c.k));
            out.budget_hit = true;
        }
        let total: f64 = l.species.iter().map(|s| s.weight).sum();
        let cc = self.cell_cols.max(1);
        for (keep, c) in kept {
            let r = |s: u32| u01(mix(c.hash, s));
            let u = r(S_SPECIES) * total;
            let mut cum = 0.0;
            let mut sp = l.species.len();
            for (i, s) in l.species.iter().enumerate() {
                cum += s.weight;
                if u < cum {
                    sp = i + 1;
                    break;
                }
            }
            let [lo, hi] = l.species[sp - 1].scale;
            let scale = lo + r(S_SCALE) * (hi - lo);
            let t = &l.transform;
            out.cells.entry((c.ci % cc, c.ci / cc)).or_default().push(Placement {
                cell: (c.ci % cc, c.ci / cc),
                k: c.k,
                x: c.x,
                y: c.h - t.sink * scale,
                z: c.z,
                species: sp as u32,
                scale,
                yaw: t.yaw[0] + r(S_YAW) * (t.yaw[1] - t.yaw[0]),
                lean_dir: r(S_LEAN_DIR) * 360.0,
                lean: t.lean_deg[0] + r(S_LEAN) * (t.lean_deg[1] - t.lean_deg[0]),
                shade: 1.0 - l.color.variation * r(S_COLOR),
                keep,
            });
        }
        for (i, mi) in l.manual_instances.iter().enumerate() {
            let Some(cell) = parse_cell_id(&mi.cell) else { continue };
            if mi.species == 0 || mi.species as usize > l.species.len() {
                continue;
            }
            let (h, _) = ctx.grid.height_g2(mi.x, mi.z);
            out.cells.entry(cell).or_default().push(Placement {
                cell,
                k: MANUAL_K0 + i as u32,
                x: mi.x,
                y: h - l.transform.sink * mi.scale,
                z: mi.z,
                species: mi.species,
                scale: mi.scale,
                yaw: mi.yaw,
                lean_dir: mi.lean_dir,
                lean: mi.lean_deg,
                shade: 1.0,
                keep: 0,
            });
            out.manual += 1;
        }
        out
    }
}

/// The boundary-doc entry point: placements of layer `index` at tier factor `tier`, by cell.
pub fn place_layer(ctx: &PlaceCtx, layers: &[VegetationLayer], index: usize, tier: f64) -> BTreeMap<(u32, u32), Vec<Placement>> {
    stage(ctx, layers, index).finish(ctx, &layers[index], tier).cells
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::material::Material;
    use crate::vegetation::{AvoidLayer, MaskRef, Method, Species};

    struct World {
        h: Vec<f32>,
        m: Vec<u8>,
        mask: Vec<u8>,
    }

    const C: u32 = 80; // 320 × 240 studs at 4: 5 × 4 cells, partial last row
    const R: u32 = 60;

    fn world() -> World {
        let mut h = vec![];
        let mut m = vec![];
        let mut mask = vec![];
        for j in 0..R {
            for i in 0..C {
                h.push(if i < 40 { 10.0 } else { 10.0 + (i - 40) as f32 * 2.0 }); // flat west, 26.6° east
                m.push(if j < 30 { Material::Grass } else { Material::Rock }.index());
                mask.push(if i < 20 { 255 } else { 0 });
            }
        }
        World { h, m, mask }
    }

    fn ctx(w: &World) -> PlaceCtx<'_> {
        let grid = Grid { ox: -160.0, oz: -120.0, spacing: 4.0, cols: C, rows: R, heights: &w.h };
        let mut masks = BTreeMap::new();
        masks.insert("mask.a".to_string(), w.mask.as_slice());
        PlaceCtx::new(grid, &w.m, masks, vec![], None)
    }

    fn layer(method: Method, density: f64, spacing: f64) -> VegetationLayer {
        let mut l = VegetationLayer::new("t", 9);
        l.uuid = "00000000-0000-4000-8000-00000000abcd".into();
        l.placement.method = method;
        l.placement.density = density;
        l.placement.min_spacing = spacing;
        l.rules.slope_deg = [None, None];
        l.species.push(Species::new("B", 2.0, [1.0, 2.0], [1.0; 3], [1.0; 3]));
        l.normalize();
        l
    }

    fn keys(p: &Placed) -> Vec<(u32, u32, u32)> {
        p.cells.values().flatten().map(|q| (q.cell.0, q.cell.1, q.k)).collect()
    }

    #[test]
    fn deterministic_and_tier_subsets() {
        let w = world();
        let c = ctx(&w);
        for m in [Method::Uniform, Method::Poisson, Method::Clusters, Method::Patches] {
            let ls = vec![layer(m, 20.0, 2.0)];
            let a = stage(&c, &ls, 0);
            let b = stage(&ctx(&w), &ls, 0);
            assert_eq!(a.cands, b.cands, "{m:?} not deterministic");
            let lo = keys(&a.finish(&c, &ls[0], 0.25));
            let mid = keys(&a.finish(&c, &ls[0], 0.5));
            let hi = keys(&a.finish(&c, &ls[0], 1.0));
            assert!(!lo.is_empty() && lo.len() < mid.len() && mid.len() < hi.len(), "{m:?}");
            assert!(lo.iter().all(|k| mid.contains(k)) && mid.iter().all(|k| hi.contains(k)), "{m:?} tiers are not subsets");
            assert_eq!(place_layer(&c, &ls, 0, 0.5).values().flatten().count(), mid.len());
        }
    }

    #[test]
    fn spacing_holds_across_cell_borders() {
        let w = world();
        let c = ctx(&w);
        let ls = vec![layer(Method::Uniform, 60.0, 3.0)];
        let st = stage(&c, &ls, 0);
        assert!(st.eligible > st.cands.len(), "spacing dropped nothing");
        let mut across = 0;
        for (i, a) in st.cands.iter().enumerate() {
            for b in &st.cands[i + 1..] {
                let d2 = (a.x - b.x) * (a.x - b.x) + (a.z - b.z) * (a.z - b.z);
                assert!(d2 >= 9.0, "two spaced candidates {d2}² apart");
                across += (a.ci != b.ci && d2 < 36.0) as usize;
            }
        }
        assert!(across > 0, "no neighbours across cell borders were checked");
    }

    #[test]
    fn filters() {
        let w = world();
        let c = ctx(&w);
        let mut l = layer(Method::Poisson, 10.0, 0.0);
        l.rules.materials.allow = vec!["Grass".into()];
        let p = stage(&c, std::slice::from_ref(&l), 0).finish(&c, &l, 1.0);
        assert!(p.cells.values().flatten().all(|q| q.z < -120.0 + 120.0), "material allow leaked");
        l.rules.materials.allow.clear();
        l.rules.slope_deg = [None, Some(10.0)];
        l.normalize();
        let p = stage(&c, std::slice::from_ref(&l), 0).finish(&c, &l, 1.0);
        assert!(p.total() > 0 && p.cells.values().flatten().all(|q| q.x < -160.0 + 164.0), "slope filter leaked");
        l.rules.slope_deg = [None, None];
        l.normalize();
        l.rules.masks.require.push(MaskRef { payload: "mask.a".into(), threshold: 0.5 });
        let p = stage(&c, std::slice::from_ref(&l), 0).finish(&c, &l, 1.0);
        assert!(p.total() > 0 && p.cells.values().flatten().all(|q| q.x < -160.0 + 80.0), "require mask leaked");
        l.rules.masks.require.clear();
        l.rules.masks.exclude.push(MaskRef { payload: "mask.a".into(), threshold: 0.5 });
        let p = stage(&c, std::slice::from_ref(&l), 0).finish(&c, &l, 1.0);
        assert!(p.total() > 0 && p.cells.values().flatten().all(|q| q.x >= -160.0 + 80.0), "exclude mask leaked");
        l.rules.elevation = [Some(20.0), None];
        let p = stage(&c, std::slice::from_ref(&l), 0).finish(&c, &l, 1.0);
        assert!(p.cells.values().flatten().all(|q| q.y + 0.2 * 2.0 >= 20.0 - 1e-9), "elevation filter leaked");
    }

    #[test]
    fn budget_keeps_lowest_keys_and_locked_cells_are_empty() {
        let w = world();
        let c = ctx(&w);
        let mut l = layer(Method::Poisson, 20.0, 0.0);
        let full = stage(&c, std::slice::from_ref(&l), 0).finish(&c, &l, 1.0);
        l.budget = 100;
        let cut = stage(&c, std::slice::from_ref(&l), 0).finish(&c, &l, 1.0);
        assert!(cut.budget_hit && cut.total() == 100 && full.total() > 100);
        let mut all: Vec<(u32, u32, u32)> = full.cells.values().flatten().map(|q| (q.keep, q.cell.1 * 5 + q.cell.0, q.k)).collect();
        all.sort();
        let mut want: Vec<(u32, u32)> = all[..100].iter().map(|t| (t.1, t.2)).collect();
        let mut got: Vec<(u32, u32)> = cut.cells.values().flatten().map(|q| (q.cell.1 * 5 + q.cell.0, q.k)).collect();
        want.sort();
        got.sort();
        assert_eq!(got, want);
        l.budget = 200_000;
        l.locked_cells = vec!["c1_1".into()];
        let p = stage(&c, std::slice::from_ref(&l), 0).finish(&c, &l, 1.0);
        assert!(!p.cells.contains_key(&(1, 1)) && full.cells.contains_key(&(1, 1)));
    }

    #[test]
    fn chunked_nearest_equals_full_scan() {
        let mut sp = crate::spline::Spline::new(1, crate::spline::SplineKind::Road, "r", crate::spline::ControlPoint::new(-300.0, -200.0, 0.0));
        for (x, z) in [(-100.0, 150.0), (50.0, -80.0), (60.0, -79.0), (300.0, 260.0), (-250.0, 240.0)] {
            sp.points.push(crate::spline::ControlPoint::new(x, z, 1.0));
        }
        let pl = sp.polyline_f32();
        assert!(pl.len() > 200);
        let c = Chunked::new(&pl);
        let mut h = 7u32;
        for _ in 0..20_000 {
            h = mix(h, 1);
            let (x, z) = (u01(h) * 800.0 - 400.0, u01(mix(h, 2)) * 700.0 - 350.0);
            assert_eq!(c.nearest(x, z), nearest_on_polyline(&pl, x, z));
            assert!(c.min_lb(x, z) <= nearest_on_polyline(&pl, x, z).unwrap().0 + 1e-9);
        }
    }

    #[test]
    fn avoidance_only_of_earlier_layers() {
        let w = world();
        let c = ctx(&w);
        let mut a = layer(Method::Poisson, 10.0, 0.0);
        a.uuid = "a".into();
        let mut b = layer(Method::Poisson, 20.0, 0.0);
        b.uuid = "b".into();
        b.rules.avoid_layers.push(AvoidLayer { layer: "a".into(), distance: 4.0 });
        let ls = vec![a.clone(), b.clone()];
        let st = stage(&c, &ls, 1);
        assert!(st.avoided.iter().any(|x| *x) && st.warnings.is_empty());
        let all = stage_all(&c, &ls);
        assert_eq!(all[1].avoided, st.avoided);
        // b may not avoid a layer that sorts after it.
        a.priority = 5;
        let st = stage(&c, &[a, b], 1);
        assert!(st.avoided.iter().all(|x| !*x) && st.warnings.len() == 1);
    }
}
