//! Brush strokes over a [`Document`]: event-rate-independent dab sampling,
//! height tools writing into a layer, and paint strokes for masks and materials.
//!
//! Sampling: the cursor path between input samples is a straight segment at
//! constant speed. A dab fires whenever travelled distance since the previous
//! dab reaches `spacing_pct`% of the radius, or elapsed time reaches
//! [`MAX_DAB_DT`]. Each dab integrates the time since the previous dab, so
//! the same path gives the same result at any input rate.
//!
//! A stroke keeps a snapshot of the document taken at its start. Cancelling
//! restores that snapshot exactly; committing returns the label for history.

use crate::brush::{BrushSettings, DabOp, noise_params, terrace_target};
use crate::document::{Document, EditError};
use crate::heightfield::{Heightfield, Rect, union_opt};
use crate::material::{Material, NO_OVERRIDE};
use crate::noise::NoiseParams;

pub const MAX_DAB_DT: f64 = 1.0 / 120.0;
/// shortcut: time beyond this many dabs per input sample is dropped (only after long stalls).
const MAX_DABS_PER_SAMPLE: usize = 20_000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PaintTarget {
    Protection,
    Selection,
    LayerMask(u64),
    Material(Material),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StrokeKind {
    /// Height change written into layer `layer`.
    Height { op: DabOp, layer: u64 },
    /// Mask or material paint; `erase` (Ctrl) removes instead of adds.
    Paint { target: PaintTarget, erase: bool, opacity: f32 },
}

impl StrokeKind {
    pub fn label(&self) -> String {
        match self {
            StrokeKind::Height { op, .. } => op.label().into(),
            StrokeKind::Paint { target, erase, .. } => {
                let what = match target {
                    PaintTarget::Protection => "protection".to_string(),
                    PaintTarget::Selection => "selection".to_string(),
                    PaintTarget::LayerMask(_) => "layer mask".to_string(),
                    PaintTarget::Material(m) => m.display_name().to_string(),
                };
                if *erase { format!("Erase {what}") } else { format!("Paint {what}") }
            }
        }
    }
}

pub struct Stroke {
    kind: StrokeKind,
    settings: BrushSettings,
    start: Document,
    last: (f32, f32, f64),
    acc_d: f32,
    acc_t: f64,
    dirty: Option<Rect>,
    touched: Option<Rect>,
    pressure: f32,
    noise: NoiseParams,
    dabs: u64,
    pub error: Option<EditError>,
}

impl Stroke {
    pub fn begin(doc: &Document, kind: StrokeKind, settings: BrushSettings, x: f32, z: f32, t: f64) -> Result<Self, EditError> {
        match kind {
            StrokeKind::Height { layer, .. } => {
                doc.editable_layer(layer)?;
            }
            StrokeKind::Paint { target: PaintTarget::LayerMask(id), .. } => {
                doc.layer(id).ok_or(EditError::NoActiveLayer)?;
            }
            _ => {}
        }
        let settings = settings.sanitized();
        Ok(Self {
            kind,
            noise: noise_params(&settings),
            settings,
            start: doc.clone(),
            last: (x, z, t),
            acc_d: 0.0,
            acc_t: 0.0,
            dirty: None,
            touched: None,
            pressure: 1.0,
            dabs: 0,
            error: None,
        })
    }

    pub fn kind(&self) -> StrokeKind {
        self.kind
    }
    pub fn dab_count(&self) -> u64 {
        self.dabs
    }
    /// Pen pressure in 0..1 (1 for a mouse).
    pub fn set_pressure(&mut self, p: f32) {
        self.pressure = if p.is_finite() { p.clamp(0.0, 1.0) } else { 1.0 };
    }

    fn radius(&self) -> f32 {
        if self.settings.pressure_radius { self.settings.radius * (0.2 + 0.8 * self.pressure) } else { self.settings.radius }
    }

    fn dab_spacing(&self, spacing: f32) -> f32 {
        (self.settings.radius * self.settings.spacing_pct / 100.0).max(spacing * 0.25)
    }

    /// Moves the brush to (x, z) at time `t` (seconds), applying every dab along the way.
    pub fn add_sample(
        &mut self,
        doc: &mut Document,
        comp: &mut Heightfield,
        x: f32,
        z: f32,
        t: f64,
        polylines: &[(u64, Vec<crate::spline::Sample>)],
    ) {
        if !(x.is_finite() && z.is_finite() && t.is_finite()) {
            return;
        }
        let (x0, z0, t0) = self.last;
        let (dx, dz) = (x - x0, z - z0);
        let len = (dx * dx + dz * dz).sqrt();
        let dur = (t - t0).max(0.0);
        let spacing = self.dab_spacing(doc.spec.spacing);
        let mut u = 0.0f64;
        for _ in 0..MAX_DABS_PER_SAMPLE {
            let du_d = if len > 0.0 { ((spacing - self.acc_d) / len) as f64 } else { f64::INFINITY };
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
            self.dab(doc, comp, x0 + dx * u as f32, z0 + dz * u as f32, dt, polylines);
        }
        self.last = (x, z, t);
    }

    fn dab_rect(&self, doc: &Document, cx: f32, cz: f32, r: f32) -> Rect {
        let s = doc.spec;
        let (gx, gz) = s.world_to_grid(cx, cz);
        let rg = r / s.spacing;
        let lo = |g: f32| (g - rg).ceil().max(0.0) as u32;
        let hi = |g: f32, n: u32| ((g + rg).floor() + 1.0).clamp(0.0, n as f32) as u32;
        Rect { x0: lo(gx), y0: lo(gz), x1: hi(gx, s.columns), y1: hi(gz, s.rows) }
    }

    fn weights(&self, doc: &Document, rect: Rect, cx: f32, cz: f32, r: f32) -> Vec<f32> {
        let s = doc.spec;
        let mut w = Vec::with_capacity(rect.width() as usize * rect.height() as usize);
        for j in rect.y0..rect.y1 {
            for i in rect.x0..rect.x1 {
                let (x, z) = s.sample_xz(i, j);
                w.push(self.settings.falloff.weight(((x - cx).powi(2) + (z - cz).powi(2)).sqrt() / r));
            }
        }
        w
    }

    fn dab(&mut self, doc: &mut Document, comp: &mut Heightfield, cx: f32, cz: f32, dt: f64, polylines: &[(u64, Vec<crate::spline::Sample>)]) {
        if dt <= 0.0 {
            return;
        }
        let r = self.radius();
        let rect = self.dab_rect(doc, cx, cz, r);
        if rect.is_empty() || r <= 0.0 {
            return;
        }
        let dt = dt as f32;
        let pw = if self.settings.pressure_strength { self.pressure } else { 1.0 };
        let w = self.weights(doc, rect, cx, cz, r);
        self.dabs += 1;
        match self.kind {
            StrokeKind::Height { op, layer } => {
                let change = self.height_change(doc, comp, rect, &w, op, dt, pw);
                match doc.apply_height_change(layer, rect, &change) {
                    Ok(true) => doc.evaluate(rect, comp, polylines),
                    Ok(false) => {}
                    Err(e) => self.error = Some(e),
                }
            }
            StrokeKind::Paint { target, erase, opacity } => {
                let a = (opacity * pw).clamp(0.0, 1.0);
                let rw = rect.width();
                let at = |i: u32, j: u32| w[((j - rect.y0) * rw + (i - rect.x0)) as usize];
                let paint = |v: &mut f32, k: f32| {
                    *v = if erase { v.min(1.0 - k * a) } else { v.max(k * a) };
                };
                match target {
                    PaintTarget::Protection => {
                        doc.protect.update_rect(rect, |i, j, v| paint(v, at(i, j)));
                        if !doc.splines.is_empty() {
                            doc.evaluate(rect, comp, polylines);
                        }
                    }
                    PaintTarget::Selection => {
                        if !doc.selection_active {
                            doc.selection.fill(0.0);
                            doc.selection_active = true;
                        }
                        doc.selection.update_rect(rect, |i, j, v| paint(v, at(i, j)));
                    }
                    PaintTarget::LayerMask(id) => {
                        let (c, rr) = (doc.spec.columns, doc.spec.rows);
                        if let Some(l) = doc.layer_mut(id) {
                            let m = l.mask.get_or_insert_with(|| crate::tiles::TiledRaster::new(c, rr, 1.0));
                            m.update_rect(rect, |i, j, v| paint(v, at(i, j)));
                            doc.evaluate(rect, comp, polylines);
                        }
                    }
                    PaintTarget::Material(m) => {
                        let sel = doc.selection_active.then(|| doc.selection.read_rect(rect));
                        let val = if erase { NO_OVERRIDE } else { m.index() };
                        doc.material_paint.update_rect(rect, |i, j, v| {
                            let k = ((j - rect.y0) * rw + (i - rect.x0)) as usize;
                            // Hard-edged: material maps need exact colours, no blending.
                            if w[k] > 0.0 && sel.as_ref().is_none_or(|s| s[k] >= 0.5) {
                                *v = val;
                            }
                        });
                    }
                }
            }
        }
        self.dirty = union_opt(self.dirty, rect);
        self.touched = union_opt(self.touched, rect);
    }

    #[allow(clippy::too_many_arguments)]
    fn height_change(&self, doc: &Document, comp: &Heightfield, rect: Rect, w: &[f32], op: DabOp, dt: f32, pw: f32) -> Vec<f32> {
        let s = &self.settings;
        let spec = doc.spec;
        let rw = rect.width() as usize;
        let mut change = vec![0.0f32; w.len()];
        let h = |k: usize| {
            let (i, j) = (rect.x0 + (k % rw) as u32, rect.y0 + (k / rw) as u32);
            comp.get(i, j)
        };
        let mean = if op.needs_mean() {
            let (mut sw, mut sh) = (0.0f64, 0.0f64);
            for (k, wk) in w.iter().enumerate() {
                sw += *wk as f64;
                sh += (*wk * h(k)) as f64;
            }
            if sw > 0.0 { (sh / sw) as f32 } else { 0.0 }
        } else {
            0.0
        };
        let smooth_src = matches!(op, DabOp::Smooth).then(|| {
            let k = ((self.radius() / spec.spacing) * 0.1).round().clamp(1.0, 8.0) as u32;
            box_mean(comp, rect, k)
        });
        for (k, wk) in w.iter().enumerate() {
            let wk = wk * pw;
            if wk <= 0.0 {
                continue;
            }
            let hk = h(k);
            change[k] = match op {
                DabOp::Raise { sign } => sign * s.raise_rate * dt * wk,
                DabOp::Smooth => (smooth_src.as_ref().unwrap()[k] - hk) * (1.0 - (-s.smooth_rate * dt * wk).exp()),
                DabOp::Flatten { target } => (target - hk) * (1.0 - (1.0 - s.flatten_rate).powf(dt * wk)),
                DabOp::Clay { sign } => {
                    if sign > 0.0 {
                        (s.clay_rate * dt * wk).min((mean + s.clay_depth - hk).max(0.0))
                    } else {
                        -(s.clay_rate * dt * wk).min((hk - (mean - s.clay_depth)).max(0.0))
                    }
                }
                DabOp::Scrape { sign } => {
                    if sign > 0.0 {
                        -(s.scrape_rate * dt * wk).min((hk - mean).max(0.0))
                    } else {
                        (s.scrape_rate * dt * wk).min((mean - hk).max(0.0))
                    }
                }
                DabOp::Terrace => {
                    let t = terrace_target(hk, s.terrace_step, s.terrace_offset, s.terrace_riser);
                    (t - hk) * (1.0 - (1.0 - s.terrace_rate).powf(dt * wk))
                }
                DabOp::Noise { sign } => {
                    let (i, j) = (rect.x0 + (k % rw) as u32, rect.y0 + (k / rw) as u32);
                    let (x, z) = spec.sample_xz(i, j);
                    sign * s.noise_rate * dt * wk * self.noise.sample(x, z)
                }
            };
        }
        change
    }

    /// Region changed since the previous call.
    pub fn take_dirty(&mut self) -> Option<Rect> {
        self.dirty.take()
    }

    /// Restores the document to the stroke's starting state. Returns the region to refresh.
    pub fn cancel(self, doc: &mut Document) -> Option<Rect> {
        *doc = self.start;
        self.touched
    }

    /// Ends the stroke. Returns (history label, touched region); None if nothing was touched.
    pub fn finish(self) -> Option<(String, Rect)> {
        self.touched.map(|r| (self.kind.label(), r))
    }

    pub fn start_document(&self) -> &Document {
        &self.start
    }
}

/// Box mean of radius `k` samples for every sample of `rect`, from a stable snapshot of `comp`.
fn box_mean(comp: &Heightfield, rect: Rect, k: u32) -> Vec<f32> {
    let s = comp.spec();
    let k = k as i64;
    let src = Rect {
        x0: rect.x0.saturating_sub(k as u32),
        y0: rect.y0.saturating_sub(k as u32),
        x1: (rect.x1 + k as u32).min(s.columns),
        y1: (rect.y1 + k as u32).min(s.rows),
    };
    let sw = src.width() as usize;
    let snap = comp.read_rect(src);
    let at = |i: i64, j: i64| {
        let i = i.clamp(0, s.columns as i64 - 1).clamp(src.x0 as i64, src.x1 as i64 - 1) - src.x0 as i64;
        let j = j.clamp(0, s.rows as i64 - 1).clamp(src.y0 as i64, src.y1 as i64 - 1) - src.y0 as i64;
        snap[j as usize * sw + i as usize]
    };
    // Horizontal pass over rect rows expanded vertically, then vertical pass.
    let rows = (rect.y0 as i64 - k)..(rect.y1 as i64 + k);
    let rw = rect.width() as usize;
    let mut horiz = Vec::with_capacity(rows.clone().count() * rw);
    for j in rows.clone() {
        for i in rect.x0 as i64..rect.x1 as i64 {
            let mut acc = 0.0;
            for o in -k..=k {
                acc += at(i + o, j);
            }
            horiz.push(acc / (2 * k + 1) as f32);
        }
    }
    let mut out = Vec::with_capacity(rw * rect.height() as usize);
    for j in 0..rect.height() as usize {
        for i in 0..rw {
            let mut acc = 0.0;
            for o in 0..=(2 * k as usize) {
                acc += horiz[(j + o) * rw + i];
            }
            out.push(acc / (2 * k + 1) as f32);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brush::{BrushSettings, Falloff, Tool};
    use crate::heightfield::{TerrainSpec, asymmetric_fixture};
    use crate::history::History;

    fn setup() -> (Document, Heightfield) {
        let d = Document::from_base(&asymmetric_fixture(TerrainSpec::from_footprint(512.0, 384.0, 4.0).unwrap()).unwrap());
        let c = d.composite();
        (d, c)
    }

    fn run(op: DabOp, events: usize) -> Heightfield {
        let (mut d, mut c) = setup();
        let s = BrushSettings { radius: 30.0, falloff: Falloff::Smooth, ..Default::default() };
        let (a, b, dur) = ((-150.0f32, -60.0f32), (140.0f32, 90.0f32), 1.3f64);
        let layer = d.active_layer;
        let mut st = Stroke::begin(&d, StrokeKind::Height { op, layer }, s, a.0, a.1, 0.0).unwrap();
        for k in 1..=events {
            let u = k as f32 / events as f32;
            st.add_sample(&mut d, &mut c, a.0 + (b.0 - a.0) * u, a.1 + (b.1 - a.1) * u, dur * k as f64 / events as f64, &[]);
        }
        let hold = (events / 4).max(1);
        for k in 1..=hold {
            st.add_sample(&mut d, &mut c, b.0, b.1, dur + 0.25 * k as f64 / hold as f64, &[]);
        }
        c
    }

    fn max_diff(a: &Heightfield, b: &Heightfield) -> f32 {
        a.heights().iter().zip(b.heights()).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max)
    }

    #[test]
    fn every_height_tool_is_event_rate_independent() {
        let ops = [
            DabOp::Raise { sign: 1.0 },
            DabOp::Smooth,
            DabOp::Flatten { target: 50.0 },
            DabOp::Clay { sign: 1.0 },
            DabOp::Scrape { sign: 1.0 },
            DabOp::Terrace,
            DabOp::Noise { sign: 1.0 },
        ];
        let base = setup().1;
        for op in ops {
            let slow = run(op, 7);
            let fast = run(op, 997);
            let effect = max_diff(&slow, &base);
            let d = max_diff(&slow, &fast);
            assert!(effect > 0.05, "{op:?} changed terrain by only {effect}");
            assert!(d < 2e-3 * effect.max(1.0), "{op:?}: 7 vs 997 events differ by {d} (effect {effect})");
            assert!(fast.heights().iter().all(|h| h.is_finite()));
        }
    }

    #[test]
    fn raise_amount_is_time_based() {
        let (mut d, mut c) = setup();
        let (x, z) = d.spec.sample_xz(64, 48);
        let before = c.get(64, 48);
        let s = BrushSettings { radius: 20.0, raise_rate: 10.0, falloff: Falloff::Constant, ..Default::default() };
        let layer = d.active_layer;
        let mut st = Stroke::begin(&d, StrokeKind::Height { op: DabOp::Raise { sign: 1.0 }, layer }, s, x, z, 0.0).unwrap();
        for k in 1..=60 {
            st.add_sample(&mut d, &mut c, x, z, k as f64 / 60.0, &[]);
        }
        let gained = c.get(64, 48) - before;
        assert!((gained - 10.0).abs() < 1e-3, "1 s at 10 studs/s gave {gained}");
    }

    #[test]
    fn clay_and_scrape_respect_their_planes() {
        let (mut d, mut c) = setup();
        let before = c.clone();
        let layer = d.active_layer;
        let s = BrushSettings { radius: 40.0, clay_rate: 500.0, scrape_rate: 500.0, clay_depth: 2.0, ..Default::default() };
        // Scrape only ever lowers.
        let mut st = Stroke::begin(&d, StrokeKind::Height { op: DabOp::Scrape { sign: 1.0 }, layer }, s, 0.0, 0.0, 0.0).unwrap();
        for k in 1..50 {
            st.add_sample(&mut d, &mut c, 0.0, 0.0, k as f64 * 0.02, &[]);
        }
        assert!(c.heights().iter().zip(before.heights()).all(|(a, b)| a <= b));
        assert!(c.heights().iter().zip(before.heights()).any(|(a, b)| a < b));
        // One clay dab cannot lift any sample more than `depth` above the brush mean.
        let (mut d, mut c) = setup();
        let before = c.clone();
        let mut st = Stroke::begin(&d, StrokeKind::Height { op: DabOp::Clay { sign: 1.0 }, layer }, s, 0.0, 0.0, 0.0).unwrap();
        st.add_sample(&mut d, &mut c, 0.0, 0.0, MAX_DAB_DT, &[]);
        assert_eq!(st.dab_count(), 1);
        let rise = c.heights().iter().zip(before.heights()).map(|(a, b)| a - b).fold(0.0, f32::max);
        assert!(rise > 0.0 && rise <= s.clay_depth + 1e-3 + 500.0 * MAX_DAB_DT as f32, "rise {rise}");
    }

    #[test]
    fn cancel_restores_exactly_and_protection_holds() {
        let (mut d, mut c) = setup();
        let orig = c.clone();
        let layer = d.active_layer;
        // Protect a band through the stroke.
        d.protect.update_rect(Rect { x0: 60, y0: 0, x1: 70, y1: 96 }, |_, _, v| *v = 1.0);
        let mut st = Stroke::begin(&d, StrokeKind::Height { op: DabOp::Raise { sign: 1.0 }, layer }, BrushSettings::default(), -40.0, 0.0, 0.0).unwrap();
        for k in 1..60 {
            st.add_sample(&mut d, &mut c, -40.0 + k as f32 * 2.0, 0.0, k as f64 * 0.02, &[]);
        }
        assert_ne!(c.heights(), orig.heights());
        for j in 0..96 {
            for i in 60..70 {
                assert_eq!(c.get(i, j).to_bits(), orig.get(i, j).to_bits(), "protected ({i},{j}) changed");
            }
        }
        let r = st.cancel(&mut d).unwrap();
        d.evaluate(r, &mut c, &[]);
        let bits = |h: &Heightfield| h.heights().iter().map(|v| v.to_bits()).collect::<Vec<_>>();
        assert_eq!(bits(&c), bits(&orig));
    }

    #[test]
    fn undo_redo_exact_with_layers_masks_and_materials() {
        let (mut d, mut c) = setup();
        let mut h = History::new(d.clone(), 1 << 30);
        let snapshot = |d: &Document| d.composite().heights().iter().map(|v| v.to_bits()).collect::<Vec<_>>();
        let mut states = vec![snapshot(&d)];
        let layer = d.active_layer;
        let kinds = [
            StrokeKind::Height { op: DabOp::Raise { sign: 1.0 }, layer },
            StrokeKind::Paint { target: PaintTarget::Protection, erase: false, opacity: 1.0 },
            StrokeKind::Height { op: DabOp::Smooth, layer },
            StrokeKind::Paint { target: PaintTarget::Material(Material::Rock), erase: false, opacity: 1.0 },
            StrokeKind::Height { op: DabOp::Terrace, layer },
        ];
        for (n, kind) in kinds.into_iter().enumerate() {
            let mut st = Stroke::begin(&d, kind, BrushSettings { radius: 40.0, ..Default::default() }, -50.0, -20.0, 0.0).unwrap();
            for k in 1..40 {
                st.add_sample(&mut d, &mut c, -50.0 + k as f32 * (2.0 + n as f32), -20.0 + k as f32, k as f64 * 0.016, &[]);
            }
            let (label, _) = st.finish().unwrap();
            h.push(&label, d.clone());
            states.push(snapshot(&d));
        }
        let mat_after = d.material_paint.to_vec();
        for s in states.iter().rev().skip(1) {
            let doc = h.undo().unwrap().clone();
            assert_eq!(&snapshot(&doc), s);
        }
        assert!(h.undo().is_none());
        for s in states.iter().skip(1) {
            let doc = h.redo().unwrap().clone();
            assert_eq!(&snapshot(&doc), s);
        }
        assert_eq!(h.current().material_paint.to_vec(), mat_after);
        h.undo();
        let cur = h.current().clone();
        h.push("x", cur);
        assert!(!h.can_redo(), "new edit clears redo");
    }

    #[test]
    fn hidden_layer_cannot_start_a_stroke() {
        let (mut d, _) = setup();
        let layer = d.active_layer;
        d.layer_mut(layer).unwrap().visible = false;
        assert!(Stroke::begin(&d, StrokeKind::Height { op: DabOp::Raise { sign: 1.0 }, layer }, BrushSettings::default(), 0.0, 0.0, 0.0).is_err());
        let _ = Tool::ALL;
    }
}
