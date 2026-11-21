//! Brush strokes: event-rate-independent dab sampling, before-state capture,
//! cancellation and commit into a single undoable [`Edit`].
//!
//! Sampling model: the cursor path between input samples is treated as a
//! straight segment traversed at constant speed. A dab is emitted whenever
//! the travelled distance since the previous dab reaches `dab_spacing`, or the
//! elapsed time reaches [`MAX_DAB_DT`], whichever comes first. Each dab applies
//! the brush for the time elapsed since the previous dab. Splitting the same
//! segment into more input samples therefore produces the same dabs.

use std::collections::BTreeMap;

use crate::brush::{BrushSettings, DabOp};
use crate::heightfield::{Heightfield, MAX_ABS_COORD, Rect, union_opt};
use crate::history::{Edit, Patch};

/// Longest time one dab may integrate; also the rate of dabs for a stationary brush.
pub const MAX_DAB_DT: f64 = 1.0 / 120.0;
/// Tile edge used for before-state capture.
pub const TILE: u32 = 32;
/// Safety cap per input sample (e.g. after a long stall).
/// shortcut: excess time beyond this many dabs is dropped; revisit if strokes over huge stalls matter.
const MAX_DABS_PER_SAMPLE: usize = 20_000;

pub struct Stroke {
    op: DabOp,
    settings: BrushSettings,
    last: (f32, f32, f64),
    acc_d: f32,
    acc_t: f64,
    dab_spacing: f32,
    captured: BTreeMap<(u32, u32), Vec<f32>>,
    dirty: Option<Rect>,
    touched: Option<Rect>,
    scratch: Vec<f32>,
    dabs: u64,
}

impl Stroke {
    /// Starts a stroke at world (x, z) and time `t` (seconds). No height changes yet.
    pub fn begin(field: &Heightfield, op: DabOp, settings: BrushSettings, x: f32, z: f32, t: f64) -> Self {
        let settings = settings.sanitized();
        let dab_spacing = (settings.radius * 0.1).max(field.spec().spacing * 0.25);
        Self {
            op,
            settings,
            last: (x, z, t),
            acc_d: 0.0,
            acc_t: 0.0,
            dab_spacing,
            captured: BTreeMap::new(),
            dirty: None,
            touched: None,
            scratch: Vec::new(),
            dabs: 0,
        }
    }

    pub fn op(&self) -> DabOp {
        self.op
    }
    pub fn dab_count(&self) -> u64 {
        self.dabs
    }

    /// Moves the brush to (x, z) at time `t`, applying every dab along the way.
    /// Call with an unchanged position each frame to keep a held brush working.
    pub fn add_sample(&mut self, field: &mut Heightfield, x: f32, z: f32, t: f64) {
        if !(x.is_finite() && z.is_finite() && t.is_finite()) {
            return;
        }
        let (x0, z0, t0) = self.last;
        let (dx, dz) = (x - x0, z - z0);
        let len = (dx * dx + dz * dz).sqrt();
        let dur = (t - t0).max(0.0);
        let mut u = 0.0f64;
        for _ in 0..MAX_DABS_PER_SAMPLE {
            let du_d = if len > 0.0 { ((self.dab_spacing - self.acc_d) / len) as f64 } else { f64::INFINITY };
            let du_t = if dur > 0.0 { (MAX_DAB_DT - self.acc_t) / dur } else { f64::INFINITY };
            let du = du_d.min(du_t);
            if u + du > 1.0 {
                self.acc_d += ((1.0 - u) as f32) * len;
                self.acc_t += (1.0 - u) * dur;
                break;
            }
            u += du;
            let dt = self.acc_t + du * dur;
            self.acc_d = 0.0;
            self.acc_t = 0.0;
            self.dab(field, x0 + dx * u as f32, z0 + dz * u as f32, dt);
        }
        self.last = (x, z, t);
    }

    fn dab(&mut self, field: &mut Heightfield, cx: f32, cz: f32, dt: f64) {
        if dt <= 0.0 {
            return;
        }
        let spec = *field.spec();
        let r = self.settings.radius;
        let (gx, gz) = spec.world_to_grid(cx, cz);
        let rg = r / spec.spacing;
        let lo = |g: f32| (g - rg).ceil().max(0.0) as u32;
        let hi = |g: f32, n: u32| ((g + rg).floor() + 1.0).clamp(0.0, n as f32) as u32;
        let rect = Rect { x0: lo(gx), y0: lo(gz), x1: hi(gx, spec.columns), y1: hi(gz, spec.rows) };
        if rect.is_empty() {
            return;
        }
        self.capture(field, rect);
        self.dabs += 1;
        let falloff = self.settings.falloff;
        let weight = |i: u32, j: u32| {
            let (ddx, ddz) = ((i as f32 - gx) * spec.spacing, (j as f32 - gz) * spec.spacing);
            falloff.weight((ddx * ddx + ddz * ddz).sqrt() / r)
        };
        let dt = dt as f32;
        match self.op {
            DabOp::Raise { sign } => {
                let amount = sign * self.settings.raise_rate * dt;
                for j in rect.y0..rect.y1 {
                    for i in rect.x0..rect.x1 {
                        let w = weight(i, j);
                        if w > 0.0 {
                            let k = field.index(i, j);
                            let h = &mut field.heights_mut()[k];
                            *h = (*h + amount * w).clamp(-MAX_ABS_COORD, MAX_ABS_COORD);
                        }
                    }
                }
            }
            DabOp::Flatten { target } => {
                // (1 - rate)^(dt * w): exact under time subdivision.
                let keep = 1.0 - self.settings.flatten_rate;
                for j in rect.y0..rect.y1 {
                    for i in rect.x0..rect.x1 {
                        let w = weight(i, j);
                        if w > 0.0 {
                            let f = 1.0 - keep.powf(dt * w);
                            let k = field.index(i, j);
                            let h = &mut field.heights_mut()[k];
                            *h += (target - *h) * f;
                        }
                    }
                }
            }
            DabOp::Smooth => {
                // Stable source: every sample reads neighbours from a snapshot taken before this dab.
                let src = Rect {
                    x0: rect.x0.saturating_sub(1),
                    y0: rect.y0.saturating_sub(1),
                    x1: (rect.x1 + 1).min(spec.columns),
                    y1: (rect.y1 + 1).min(spec.rows),
                };
                self.scratch.clear();
                self.scratch.extend(field.read_rect(src));
                let sw = src.width() as i64;
                let (sx1, sy1) = (src.x1 as i64 - 1, src.y1 as i64 - 1);
                let rate = self.settings.smooth_rate;
                for j in rect.y0..rect.y1 {
                    for i in rect.x0..rect.x1 {
                        let w = weight(i, j);
                        if w <= 0.0 {
                            continue;
                        }
                        let mut sum = 0.0;
                        for oj in -1..=1i64 {
                            for oi in -1..=1i64 {
                                // Edge samples replicate (the snapshot is clamped to the raster).
                                let si = (i as i64 + oi).clamp(src.x0 as i64, sx1) - src.x0 as i64;
                                let sj = (j as i64 + oj).clamp(src.y0 as i64, sy1) - src.y0 as i64;
                                sum += self.scratch[(sj * sw + si) as usize];
                            }
                        }
                        let f = 1.0 - (-rate * dt * w).exp();
                        let k = field.index(i, j);
                        let h = &mut field.heights_mut()[k];
                        *h += (sum / 9.0 - *h) * f;
                    }
                }
            }
        }
        self.dirty = union_opt(self.dirty, rect);
        self.touched = union_opt(self.touched, rect);
    }

    fn capture(&mut self, field: &Heightfield, rect: Rect) {
        let spec = field.spec();
        for ty in rect.y0 / TILE..=(rect.y1 - 1) / TILE {
            for tx in rect.x0 / TILE..=(rect.x1 - 1) / TILE {
                self.captured.entry((tx, ty)).or_insert_with(|| field.read_rect(tile_rect(tx, ty, spec.columns, spec.rows)));
            }
        }
    }

    /// Region changed since the previous call (for GPU upload).
    pub fn take_dirty(&mut self) -> Option<Rect> {
        self.dirty.take()
    }

    /// Restores the starting state exactly. Returns the region to refresh.
    pub fn cancel(self, field: &mut Heightfield) -> Option<Rect> {
        let spec = *field.spec();
        for (&(tx, ty), before) in &self.captured {
            field.write_rect(tile_rect(tx, ty, spec.columns, spec.rows), before);
        }
        self.touched
    }

    /// Finishes the stroke. Returns `None` when nothing changed bit-for-bit.
    pub fn commit(self, field: &Heightfield, label: &str) -> Option<Edit> {
        let spec = field.spec();
        let patches: Vec<Patch> = self
            .captured
            .into_iter()
            .filter_map(|((tx, ty), before)| {
                let rect = tile_rect(tx, ty, spec.columns, spec.rows);
                let after = field.read_rect(rect);
                let changed = before.iter().zip(&after).any(|(a, b)| a.to_bits() != b.to_bits());
                changed.then_some(Patch { rect, before, after })
            })
            .collect();
        Edit::new(label, patches)
    }
}

fn tile_rect(tx: u32, ty: u32, cols: u32, rows: u32) -> Rect {
    Rect { x0: tx * TILE, y0: ty * TILE, x1: ((tx + 1) * TILE).min(cols), y1: ((ty + 1) * TILE).min(rows) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brush::{BrushSettings, Falloff};
    use crate::heightfield::{TerrainSpec, asymmetric_fixture};
    use crate::history::History;

    fn field() -> Heightfield {
        asymmetric_fixture(TerrainSpec::from_footprint(512.0, 384.0, 4.0).unwrap()).unwrap()
    }

    /// Straight path at constant speed, delivered as `events` input samples.
    fn run(op: DabOp, events: usize) -> Heightfield {
        let mut f = field();
        let s = BrushSettings { radius: 30.0, falloff: Falloff::Smooth, ..Default::default() };
        let (a, b, dur) = ((-150.0f32, -60.0f32), (140.0f32, 90.0f32), 1.3f64);
        let mut st = Stroke::begin(&f, op, s, a.0, a.1, 0.0);
        for k in 1..=events {
            let u = k as f32 / events as f32;
            st.add_sample(&mut f, a.0 + (b.0 - a.0) * u, a.1 + (b.1 - a.1) * u, dur * k as f64 / events as f64);
        }
        // Hold still for 0.25 s at the end, delivered as frames.
        for k in 1..=(events / 4).max(1) {
            st.add_sample(&mut f, b.0, b.1, dur + 0.25 * k as f64 / (events / 4).max(1) as f64);
        }
        st.commit(&f, "test");
        f
    }

    fn max_diff(a: &Heightfield, b: &Heightfield) -> f32 {
        a.heights().iter().zip(b.heights()).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max)
    }

    #[test]
    fn event_frequency_independent() {
        for op in [DabOp::Raise { sign: 1.0 }, DabOp::Smooth, DabOp::Flatten { target: 50.0 }] {
            let slow = run(op, 7);
            let fast = run(op, 997);
            let base = field();
            let effect = max_diff(&slow, &base);
            let d = max_diff(&slow, &fast);
            assert!(effect > 1.0, "{op:?} should change the terrain noticeably, changed {effect}");
            assert!(d < 1e-3 * effect.max(1.0), "{op:?}: 7 vs 997 events differ by {d} (effect {effect})");
        }
    }

    #[test]
    fn raise_amount_is_time_based() {
        let mut f = field();
        let (x, z) = f.spec().sample_xz(64, 48);
        let before = f.get(64, 48);
        let s = BrushSettings { radius: 20.0, raise_rate: 10.0, falloff: Falloff::Constant, ..Default::default() };
        let mut st = Stroke::begin(&f, DabOp::Raise { sign: 1.0 }, s, x, z, 0.0);
        for k in 1..=60 {
            st.add_sample(&mut f, x, z, k as f64 / 60.0);
        }
        let gained = f.get(64, 48) - before;
        assert!((gained - 10.0).abs() < 1e-3, "1 s at 10 studs/s gave {gained}");
    }

    #[test]
    fn cancel_restores_exactly() {
        let mut f = field();
        let orig = f.clone();
        let mut st = Stroke::begin(&f, DabOp::Raise { sign: 1.0 }, BrushSettings::default(), 0.0, 0.0, 0.0);
        for k in 1..50 {
            st.add_sample(&mut f, k as f32 * 3.0, 0.0, k as f64 * 0.02);
        }
        assert_ne!(f, orig);
        st.cancel(&mut f);
        assert_eq!(bits(&f), bits(&orig));
    }

    fn bits(f: &Heightfield) -> Vec<u32> {
        f.heights().iter().map(|h| h.to_bits()).collect()
    }

    #[test]
    fn undo_redo_exact_with_overlapping_strokes() {
        let mut f = field();
        let mut h = History::new(64);
        let mut states = vec![bits(&f)];
        let ops = [DabOp::Raise { sign: 1.0 }, DabOp::Smooth, DabOp::Flatten { target: 33.3 }, DabOp::Raise { sign: -1.0 }];
        for (n, op) in ops.into_iter().enumerate() {
            let mut st = Stroke::begin(&f, op, BrushSettings { radius: 40.0, ..Default::default() }, -50.0, -20.0, 0.0);
            for k in 1..40 {
                st.add_sample(&mut f, -50.0 + k as f32 * (2.0 + n as f32), -20.0 + k as f32, k as f64 * 0.016);
            }
            h.push(st.commit(&f, op.label()).expect("stroke changed heights"));
            states.push(bits(&f));
        }
        for s in states.iter().rev().skip(1) {
            h.undo(&mut f).unwrap();
            assert_eq!(&bits(&f), s);
        }
        assert!(h.undo(&mut f).is_none());
        for s in states.iter().skip(1) {
            h.redo(&mut f).unwrap();
            assert_eq!(&bits(&f), s);
        }
        // New edit after undo clears redo.
        h.undo(&mut f);
        let mut st = Stroke::begin(&f, DabOp::Raise { sign: 1.0 }, BrushSettings::default(), 0.0, 0.0, 0.0);
        st.add_sample(&mut f, 10.0, 0.0, 0.1);
        h.push(st.commit(&f, "Raise").unwrap());
        assert!(!h.can_redo());
    }

    #[test]
    fn edges_are_predictable() {
        let mut f = field();
        let spec = *f.spec();
        // Brush centred beyond the min-X/min-Z corner still affects in-range samples only.
        let (x, z) = (spec.origin[0] - 5.0, spec.origin[2] - 5.0);
        let mut st = Stroke::begin(&f, DabOp::Smooth, BrushSettings { radius: 40.0, ..Default::default() }, x, z, 0.0);
        st.add_sample(&mut f, x, z, 0.5);
        assert!(f.heights().iter().all(|h| h.is_finite()));
        let mut st = Stroke::begin(&f, DabOp::Raise { sign: 1.0 }, BrushSettings::default(), x - 1e4, z, 0.0);
        st.add_sample(&mut f, x - 1e4, z, 0.5);
        assert!(st.commit(&f, "x").is_none(), "far-away brush changes nothing");
    }
}
