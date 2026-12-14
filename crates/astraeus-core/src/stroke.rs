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
    /// Biome region (F61); painting one biome lowers the others under the brush.
    Biome(crate::biomes::Biome),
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
                    PaintTarget::Biome(b) => format!("{} biome", b.label()),
                };
                if *erase { format!("Erase {what}") } else { format!("Paint {what}") }
            }
        }
    }
}

/// Brush symmetry (F10) about a centre point in world x/z.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Symmetry {
    #[default]
    Off,
    /// Left ↔ right: x → 2·cx − x.
    MirrorX,
    /// Front ↔ back: z → 2·cz − z.
    MirrorZ,
    /// Both mirrors (4 copies).
    MirrorXZ,
    /// N copies rotated by 360°/N (2–16).
    Radial(u8),
}

impl Symmetry {
    pub fn label(self) -> String {
        match self {
            Symmetry::Off => "Off".into(),
            Symmetry::MirrorX => "Mirror X".into(),
            Symmetry::MirrorZ => "Mirror Z".into(),
            Symmetry::MirrorXZ => "Mirror X + Z".into(),
            Symmetry::Radial(n) => format!("Radial ×{n}"),
        }
    }

    /// The brush position and its symmetric copies (the original first). Copies closer than `min_gap` to an
    /// earlier one are dropped, so a dab on the axis is not applied twice.
    pub fn points(self, x: f32, z: f32, c: [f32; 2], min_gap: f32) -> Vec<[f32; 2]> {
        let (mx, mz) = (2.0 * c[0] - x, 2.0 * c[1] - z);
        let all: Vec<[f32; 2]> = match self {
            Symmetry::Off => vec![[x, z]],
            Symmetry::MirrorX => vec![[x, z], [mx, z]],
            Symmetry::MirrorZ => vec![[x, z], [x, mz]],
            Symmetry::MirrorXZ => vec![[x, z], [mx, z], [x, mz], [mx, mz]],
            Symmetry::Radial(n) => {
                let n = n.clamp(2, 16);
                (0..n)
                    .map(|k| {
                        let (s, co) = (k as f32 / n as f32 * std::f32::consts::TAU).sin_cos();
                        let (dx, dz) = (x - c[0], z - c[1]);
                        [c[0] + dx * co - dz * s, c[1] + dx * s + dz * co]
                    })
                    .collect()
            }
        };
        let mut out: Vec<[f32; 2]> = Vec::with_capacity(all.len());
        for p in all {
            if out.iter().all(|q| (p[0] - q[0]).hypot(p[1] - q[1]) >= min_gap) {
                out.push(p);
            }
        }
        out
    }
}

pub struct Stroke {
    kind: StrokeKind,
    settings: BrushSettings,
    symmetry: Symmetry,
    centre: [f32; 2],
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
            symmetry: Symmetry::Off,
            centre: [0.0, 0.0],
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
    /// Repeats every dab of this stroke symmetrically about `centre` (world x/z).
    pub fn set_symmetry(&mut self, symmetry: Symmetry, centre: [f32; 2]) {
        self.symmetry = symmetry;
        self.centre = centre;
    }

    /// Pen pressure in 0..1 (1 for a mouse), shaped by the brush's pressure curve (F17).
    pub fn set_pressure(&mut self, p: f32) {
        self.pressure = if p.is_finite() { p.clamp(0.0, 1.0).powf(self.settings.pressure_gamma) } else { 1.0 };
    }

    /// The pressure in effect after the curve.
    pub fn pressure(&self) -> f32 {
        self.pressure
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
            let (px, pz) = (x0 + dx * u as f32, z0 + dz * u as f32);
            for p in self.symmetry.points(px, pz, self.centre, doc.spec.spacing * 0.5) {
                self.dab(doc, comp, p[0], p[1], dt, polylines);
            }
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
                let change = self.height_change(doc, comp, rect, &w, op, dt, pw, (cx, cz));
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
                    PaintTarget::Biome(b) => {
                        // u8 region masks (255 = fully this biome); other biomes give way under the brush.
                        // Selection and protection limit it like every edit.
                        let ew = doc.edit_weights(rect);
                        let (c, rr) = (doc.spec.columns, doc.spec.rows);
                        let weight = |i: u32, j: u32| {
                            let k = ((j - rect.y0) * rw + (i - rect.x0)) as usize;
                            (w[k] * a * ew[k]).clamp(0.0, 1.0)
                        };
                        for other in crate::biomes::Biome::ALL {
                            let id = other.mask_id();
                            if other == b {
                                let m = doc.veg_masks.entry(id).or_insert_with(|| crate::tiles::TiledRaster::new(c, rr, 0u8));
                                m.update_rect(rect, |i, j, v| {
                                    let t = (weight(i, j) * 255.0) as u8;
                                    *v = if erase { (*v).min(255 - t) } else { (*v).max(t) };
                                });
                            } else if !erase && let Some(m) = doc.veg_masks.get_mut(&id) {
                                m.update_rect(rect, |i, j, v| *v = (*v).min(255 - (weight(i, j) * 255.0) as u8));
                            }
                        }
                    }
                    PaintTarget::Material(m) => {
                        // Selection and protection limit painting like every other edit (edit weight ≥ 0.5).
                        let ew = doc.edit_weights(rect);
                        let val = if erase { NO_OVERRIDE } else { m.index() };
                        doc.material_paint.update_rect(rect, |i, j, v| {
                            let k = ((j - rect.y0) * rw + (i - rect.x0)) as usize;
                            // Hard-edged: material maps need exact colours, no blending.
                            if w[k] > 0.0 && ew[k] >= 0.5 {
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
    fn height_change(&self, doc: &Document, comp: &Heightfield, rect: Rect, w: &[f32], op: DabOp, dt: f32, pw: f32, centre: (f32, f32)) -> Vec<f32> {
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
        let smooth_src = matches!(op, DabOp::Smooth | DabOp::Sharpen).then(|| {
            let k = ((self.radius() / spec.spacing) * 0.1).round().clamp(1.0, 8.0) as u32;
            if op == DabOp::Smooth && s.smooth_feature > 0.0 { bilateral_mean(comp, rect, k, s.smooth_feature) } else { box_mean(comp, rect, k) }
        });
        // Rocks (F35): this dab's boulders (x, z, radius, height), from a hash of the dab number and seed.
        let rocks: Vec<(f32, f32, f32, f32)> = if let DabOp::Rocks { .. } = op {
            let r = self.radius();
            use crate::vegetation::hash::{fmix, mix};
            let hash = |k: u32| fmix(mix(self.dabs as u32 ^ s.noise_seed.wrapping_mul(0x9E37_79B9), k));
            let unit = |k: u32| (hash(k) >> 8) as f32 / (1u32 << 24) as f32;
            let expected = s.rock_rate * dt * pw;
            let n = expected.floor() as u32 + u32::from(unit(0) < expected.fract());
            (0..n.min(64))
                .map(|q| {
                    let size = s.rock_size * 0.5 * (0.4 + 0.6 * unit(3 + 4 * q));
                    // Centres stay a rock radius inside the brush, so boulders are not clipped at its edge.
                    let (a, d) = (unit(1 + 4 * q) * std::f32::consts::TAU, (r - size).max(0.0) * unit(2 + 4 * q).sqrt());
                    (centre.0 + d * a.cos(), centre.1 + d * a.sin(), size, size * (0.5 + 0.4 * unit(4 + 4 * q)))
                })
                .collect()
        } else {
            vec![]
        };
        // Water erosion (F51): droplet erosion on a copy of the brush area, kept as a falloff-weighted change.
        if op == DabOp::Hydro {
            let (rw_, rh) = (rect.width() as usize, rect.height() as usize);
            let orig = comp.read_rect(rect);
            let mut hh = orig.clone();
            let weight: Vec<f32> = w.iter().map(|v| v * pw).collect();
            let droplets = (s.hydro_rate * dt * w.iter().filter(|v| **v > 0.0).count() as f32).round() as u32;
            if droplets > 0 && rw_ >= 4 && rh >= 4 {
                let params = crate::erosion::HydraulicParams { seed: (self.dabs as u32) ^ s.noise_seed.wrapping_mul(0x9E37_79B9), droplets: droplets.min(20_000), max_steps: 32, radius: 1, ..Default::default() };
                let (value, cancel) = (std::sync::atomic::AtomicU32::new(0), std::sync::atomic::AtomicBool::new(false));
                let _ = crate::erosion::hydraulic(&mut hh, rw_, rh, spec.spacing, &params, &weight, &crate::erosion::Progress { value: &value, cancel: &cancel });
            }
            // The droplet model already scales erosion and deposits by the per-sample weight.
            return hh.iter().zip(&orig).map(|(a, b)| a - b).collect();
        }
        // Erode: the largest height step between neighbours that still stands (talus).
        let talus = spec.spacing * s.erode_talus_deg.to_radians().tan();
        let (cols, rows) = (spec.columns as i64, spec.rows as i64);
        let neighbour = |i: u32, j: u32, di: i64, dj: i64| comp.get((i as i64 + di).clamp(0, cols - 1) as u32, (j as i64 + dj).clamp(0, rows - 1) as u32);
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
                    // Cliff mode (F13): only slopes at or above the cliff angle are stepped (5° soft ramp below it).
                    let gate = if s.terrace_cliff_deg > 0.0 {
                        let (i, j) = (rect.x0 + (k % rw) as u32, rect.y0 + (k / rw) as u32);
                        let gx = (neighbour(i, j, 1, 0) - neighbour(i, j, -1, 0)) / (2.0 * spec.spacing);
                        let gz = (neighbour(i, j, 0, 1) - neighbour(i, j, 0, -1)) / (2.0 * spec.spacing);
                        ((gx.hypot(gz).atan().to_degrees() - s.terrace_cliff_deg + 5.0) / 5.0).clamp(0.0, 1.0)
                    } else {
                        1.0
                    };
                    let t = terrace_target(hk, s.terrace_step, s.terrace_offset, s.terrace_riser);
                    (t - hk) * (1.0 - (1.0 - s.terrace_rate).powf(dt * wk * gate))
                }
                DabOp::Noise { sign } => {
                    let (i, j) = (rect.x0 + (k % rw) as u32, rect.y0 + (k / rw) as u32);
                    let (x, z) = spec.sample_xz(i, j);
                    sign * s.noise_rate * dt * wk * self.noise.sample(x, z)
                }
                // Pinch (F19): the terrain contracts toward the brush centre by a share f of the way per second, so
                // ridges and creases under the stroke become narrower and sharper. h'(q) = h(c + (q − c)/(1 − f/2)).
                DabOp::Pinch { sign } if sign > 0.0 => {
                    let (i, j) = (rect.x0 + (k % rw) as u32, rect.y0 + (k / rw) as u32);
                    let (x, z) = spec.sample_xz(i, j);
                    let f = 1.0 - (1.0 - s.pinch_rate).powf(dt * wk);
                    let k = 1.0 / (1.0 - 0.5 * f);
                    comp.surface_height(centre.0 + (x - centre.0) * k, centre.1 + (z - centre.1) * k).map_or(0.0, |src| src - hk)
                }
                // Ridge (Ctrl): a sharp crest along the stroke (falloff cubed), rising at the Raise rate.
                DabOp::Pinch { .. } => s.raise_rate * dt * wk * wk * wk,
                DabOp::Hydro => 0.0, // handled above as a whole-area simulation
                // Rounded, flat-topped boulders: the tallest rock over a sample wins (rocks in one dab do not stack).
                DabOp::Rocks { sign } => {
                    let (i, j) = (rect.x0 + (k % rw) as u32, rect.y0 + (k / rw) as u32);
                    let (x, z) = spec.sample_xz(i, j);
                    let bump = rocks.iter().map(|&(rx, rz, rr, rh)| {
                        let t = 1.0 - ((x - rx).powi(2) + (z - rz).powi(2)) / (rr * rr);
                        if t > 0.0 { rh * t.powf(0.6) } else { 0.0 }
                    });
                    sign * bump.fold(0.0, f32::max)
                }
                DabOp::Dunes { sign } => {
                    let (i, j) = (rect.x0 + (k % rw) as u32, rect.y0 + (k / rw) as u32);
                    let (x, z) = spec.sample_xz(i, j);
                    sign * s.dune_rate * dt * wk * dune_profile(x, z, s.dune_wavelength, s.dune_wind_deg, s.noise_seed)
                }
                // Slope (F30): toward the plane through the stroke start at the target angle.
                DabOp::Slope { x0, z0, h0, dx, dz, tan } => {
                    let (i, j) = (rect.x0 + (k % rw) as u32, rect.y0 + (k / rw) as u32);
                    let (x, z) = spec.sample_xz(i, j);
                    let target = h0 - tan * ((x - x0) * dx + (z - z0) * dz);
                    (target - hk) * (1.0 - (1.0 - s.slope_rate).powf(dt * wk))
                }
                DabOp::Sharpen => (hk - smooth_src.as_ref().unwrap()[k]) * (1.0 - (-s.sharpen_rate * dt * wk).exp()),
                DabOp::Erode => {
                    let (i, j) = (rect.x0 + (k % rw) as u32, rect.y0 + (k / rw) as u32);
                    // Material above the talus drop slides down; each neighbour moves at most a fifth of its excess.
                    let flow: f32 = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                        .iter()
                        .map(|&(di, dj)| {
                            let d = neighbour(i, j, di, dj) - hk;
                            d.signum() * (d.abs() - talus).max(0.0)
                        })
                        .sum();
                    0.2 * flow * (1.0 - (-s.erode_rate * dt * wk).exp())
                }
                DabOp::Plateau { target, sign } => {
                    let gap = if sign > 0.0 { (target - hk).max(0.0) } else { (target - hk).min(0.0) };
                    gap * (1.0 - (1.0 - s.plateau_rate).powf(dt * wk))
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
/// Dune pattern (F34) in −1…1 at world (x, z): with u the distance along the wind (toward `wind_deg`, 0 = +X) and v
/// across it, phase φ = u/λ + 0.35·perlin(v/2λ) (sinuous crests). Each wavelength rises over its first 75% (windward)
/// and drops over the last 25% (lee), smoothed.
pub fn dune_profile(x: f32, z: f32, wavelength: f32, wind_deg: f32, seed: u32) -> f32 {
    let (sn, cs) = wind_deg.to_radians().sin_cos();
    let (u, v) = (x * cs + z * sn, -x * sn + z * cs);
    let l = wavelength.max(1.0);
    let phase = u / l + 0.35 * crate::noise::perlin(v / (2.0 * l), 0.37, seed);
    let f = phase - phase.floor();
    let p = if f < 0.75 { f / 0.75 } else { (1.0 - f) / 0.25 };
    let p = p * p * (3.0 - 2.0 * p);
    2.0 * p - 1.0
}

/// Edge-preserving (bilateral) mean over a (2k+1)² window (F14): each neighbour counts with
/// `exp(−(Δh / feature)²)`, so differences well above `feature` studs (ridges, cliff edges) barely move the sample.
fn bilateral_mean(comp: &Heightfield, rect: Rect, k: u32, feature: f32) -> Vec<f32> {
    let s = comp.spec();
    let (k, inv) = (k as i64, 1.0 / (feature * feature).max(1e-6));
    let mut out = Vec::with_capacity(rect.width() as usize * rect.height() as usize);
    for j in rect.y0 as i64..rect.y1 as i64 {
        for i in rect.x0 as i64..rect.x1 as i64 {
            let h0 = comp.get(i as u32, j as u32);
            let (mut sw, mut sh) = (0.0f32, 0.0f32);
            for dj in -k..=k {
                for di in -k..=k {
                    let h = comp.get((i + di).clamp(0, s.columns as i64 - 1) as u32, (j + dj).clamp(0, s.rows as i64 - 1) as u32);
                    let w = (-(h - h0) * (h - h0) * inv).exp();
                    sw += w;
                    sh += w * h;
                }
            }
            out.push(sh / sw);
        }
    }
    out
}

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
            DabOp::Sharpen,
            DabOp::Erode,
            DabOp::Plateau { target: 50.0, sign: 1.0 },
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
    fn new_brushes_do_what_they_say() {
        let (_, base) = setup();
        let changes = |op: DabOp| {
            let after = run(op, 60);
            after.heights().iter().zip(base.heights()).map(|(a, b)| a - b).collect::<Vec<_>>()
        };
        // Plateau raises only, and never past its target; carve lowers only, never below it.
        let up = changes(DabOp::Plateau { target: 50.0, sign: 1.0 });
        assert!(up.iter().all(|d| *d >= 0.0) && up.iter().any(|d| *d > 0.0));
        assert!(base.heights().iter().zip(&up).all(|(b, d)| *d == 0.0 || b + d <= 50.0 + 1e-3));
        let down = changes(DabOp::Plateau { target: 50.0, sign: -1.0 });
        assert!(down.iter().all(|d| *d <= 0.0));
        assert!(base.heights().iter().zip(&down).all(|(b, d)| *d == 0.0 || b + d >= 50.0 - 1e-3));
        // Erode only moves material: the volume it takes from slopes it deposits below them.
        let er = changes(DabOp::Erode);
        let moved: f32 = er.iter().map(|d| d.abs()).sum();
        let net: f32 = er.iter().sum();
        assert!(moved > 1.0 && net.abs() < 0.05 * moved, "erode net {net} of {moved} moved");
        // Sharpen raises relief (the opposite of smooth).
        let spread = |hf: &Heightfield| {
            let hs = hf.heights();
            let m = hs.iter().sum::<f32>() / hs.len() as f32;
            hs.iter().map(|h| (h - m).powi(2)).sum::<f32>()
        };
        assert!(spread(&run(DabOp::Sharpen, 60)) > spread(&base));
        assert!(spread(&run(DabOp::Smooth, 60)) < spread(&base));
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
    fn water_erosion_brush_carves_and_deposits_only_under_the_brush() {
        // A 30° ramp along +X: droplets run downhill, eroding above and depositing below.
        let s = crate::heightfield::TerrainSpec::from_footprint(256.0, 128.0, 4.0).unwrap(); // 64 × 32
        let base = Heightfield::from_raw(s, (0..64 * 32).map(|k| 100.0 - (k % 64) as f32 * 4.0 * 0.577).collect()).unwrap();
        let mut d = Document::from_base(&base);
        let mut c = d.composite();
        let layer = d.active_layer;
        let st = BrushSettings { radius: 40.0, hydro_rate: 40.0, ..Default::default() };
        let mut stroke = Stroke::begin(&d, StrokeKind::Height { op: DabOp::Hydro, layer }, st, 0.0, 0.0, 0.0).unwrap();
        stroke.add_sample(&mut d, &mut c, 0.0, 0.0, 0.5, &[]);
        let ch: Vec<f32> = c.heights().iter().zip(base.heights()).map(|(a, b)| a - b).collect();
        assert!(ch.iter().any(|v| *v < -1e-3), "carves");
        assert!(ch.iter().all(|v| v.is_finite()));
        let far = |i: usize, j: usize| ch[j * 64 + i];
        assert_eq!((far(0, 0), far(63, 31)), (0.0, 0.0), "outside the brush unchanged");
    }

    #[test]
    fn rocks_brush_scatters_bounded_boulders_and_ctrl_presses_pits() {
        let run = |ctrl: bool, seed: u32| {
            let (mut d, mut c) = setup();
            let before = c.clone();
            let layer = d.active_layer;
            let st = BrushSettings { radius: 40.0, rock_rate: 500.0, rock_size: 10.0, noise_seed: seed, ..Default::default() };
            let op = DabOp::resolve(Tool::Rocks, false, ctrl, &st, 0.0);
            let mut stroke = Stroke::begin(&d, StrokeKind::Height { op, layer }, st, 0.0, 0.0, 0.0).unwrap();
            stroke.add_sample(&mut d, &mut c, 0.0, 0.0, MAX_DAB_DT, &[]); // exactly one dab: its rocks do not stack
            assert_eq!(stroke.dab_count(), 1);
            c.heights().iter().zip(before.heights()).map(|(a, b)| a - b).collect::<Vec<f32>>()
        };
        let up = run(false, 1);
        let max = up.iter().cloned().fold(0.0, f32::max);
        assert!(max > 1.0 && max <= 10.0 * 0.5 * 0.9 + 1e-3, "boulders up to radius × 0.9 tall: {max}");
        assert!(up.iter().all(|v| *v >= 0.0), "rocks only add");
        assert_eq!(run(false, 1), up, "deterministic for a seed");
        assert_ne!(run(false, 2), up, "another seed, other rocks");
        assert!(run(true, 1).iter().all(|v| *v <= 0.0), "Ctrl presses pits");
    }

    #[test]
    fn dunes_have_a_gentle_windward_and_a_steep_lee_side() {
        // Along the wind (+X), sample one wavelength away from crest wobble (v = 0, perlin at the seed's origin).
        let l = 40.0;
        let p: Vec<f32> = (0..400).map(|k| dune_profile(k as f32 * 0.1, 0.0, l, 0.0, 1)).collect();
        assert!(p.iter().all(|v| (-1.0..=1.0).contains(v)));
        let steps: Vec<f32> = p.windows(2).map(|w| w[1] - w[0]).collect();
        let (rise, fall) = (steps.iter().cloned().fold(0.0, f32::max), steps.iter().cloned().fold(0.0, f32::min));
        assert!(-fall > 2.0 * rise, "lee steeper than windward: rise {rise}, fall {fall}");
        // Turning the wind by 90° turns the pattern: along +Z it now varies, along +X (v) only by the wobble.
        let along_z: Vec<f32> = (0..40).map(|k| dune_profile(0.0, k as f32, l, 90.0, 1)).collect();
        assert!(along_z.iter().cloned().fold(f32::MIN, f32::max) - along_z.iter().cloned().fold(f32::MAX, f32::min) > 1.0);
    }

    #[test]
    fn slope_brush_builds_the_target_angle_downhill() {
        // Gentle 5° slope falling toward +X; the brush makes it 30° around the start point.
        let s = crate::heightfield::TerrainSpec::from_footprint(128.0, 64.0, 4.0).unwrap();
        let g = 5f32.to_radians().tan();
        let base = Heightfield::from_raw(s, (0..32 * 16).map(|k| { let (x, _) = s.sample_xz(k % 32, k / 32); 50.0 - g * x }).collect()).unwrap();
        let mut d = Document::from_base(&base);
        let mut c = d.composite();
        let layer = d.active_layer;
        let st = BrushSettings { radius: 40.0, falloff: crate::brush::Falloff::Constant, slope_deg: 30.0, slope_rate: 0.999, ..Default::default() };
        let op = DabOp::slope(&st, false, 0.0, 0.0, 50.0, (-g, 0.0));
        let mut stroke = Stroke::begin(&d, StrokeKind::Height { op, layer }, st, 0.0, 0.0, 0.0).unwrap();
        stroke.add_sample(&mut d, &mut c, 0.0, 0.0, 1.0, &[]);
        let (a, b) = (c.surface_height(-8.0, 0.0).unwrap(), c.surface_height(8.0, 0.0).unwrap());
        let angle = ((a - b) / 16.0).atan().to_degrees();
        assert!((angle - 30.0).abs() < 1.5, "slope {angle}° falling downhill (+X)");
        assert!(matches!(DabOp::slope(&st, true, 0.0, 0.0, 0.0, (0.0, 0.0)), DabOp::Slope { tan, dx, .. } if tan < 0.0 && dx == 1.0), "Ctrl rises; flat falls along +X");
    }

    #[test]
    fn pinch_narrows_a_ridge_and_ctrl_raises_a_sharp_one() {
        // A broad ridge: height = 20 − |x| / 2 near x = 0 (32 × 16 samples at 4 studs, x from −64).
        let s = crate::heightfield::TerrainSpec::from_footprint(128.0, 64.0, 4.0).unwrap();
        let base = Heightfield::from_raw(s, (0..32 * 16).map(|k| { let (x, _) = s.sample_xz(k % 32, k / 32); (20.0 - x.abs() * 0.5).max(0.0) }).collect()).unwrap();
        let run = |ctrl: bool| {
            let mut d = Document::from_base(&base);
            let mut c = d.composite();
            let layer = d.active_layer;
            let st = BrushSettings { radius: 40.0, pinch_rate: 0.9, raise_rate: 40.0, ..Default::default() };
            let op = DabOp::resolve(Tool::Pinch, false, ctrl, &st, 0.0);
            let mut stroke = Stroke::begin(&d, StrokeKind::Height { op, layer }, st, 0.0, 0.0, 0.0).unwrap();
            stroke.add_sample(&mut d, &mut c, 0.0, 0.0, 0.3, &[]);
            c
        };
        let (pinched, ridge) = (run(false), run(true));
        let at = |c: &Heightfield, x: f32| c.surface_height(x, 0.0).unwrap();
        assert!(at(&pinched, 18.0) < at(&base, 18.0) - 0.5, "flanks pulled in: {} vs {}", at(&pinched, 18.0), at(&base, 18.0));
        assert!((at(&pinched, 2.0) - at(&base, 2.0)).abs() < 1.5, "crest kept");
        let rise = |x: f32| at(&ridge, x) - at(&base, x);
        assert!(rise(2.0) > 0.0 && rise(2.0) > 4.0 * rise(20.0), "ridge rise is sharp: {} vs {}", rise(2.0), rise(20.0));
        assert_eq!(DabOp::resolve(Tool::Pinch, false, true, &BrushSettings::default(), 0.0).label(), "Ridge");
    }

    #[test]
    fn pressure_curve_shapes_pen_pressure() {
        let (d, _) = setup();
        let layer = d.active_layer;
        let mk = |gamma: f32| Stroke::begin(&d, StrokeKind::Height { op: DabOp::Raise { sign: 1.0 }, layer }, BrushSettings { pressure_gamma: gamma, ..Default::default() }, 0.0, 0.0, 0.0).unwrap();
        let (mut lin, mut soft, mut firm) = (mk(1.0), mk(0.5), mk(2.0));
        for s in [&mut lin, &mut soft, &mut firm] {
            s.set_pressure(0.25);
        }
        assert_eq!((lin.pressure(), soft.pressure(), firm.pressure()), (0.25, 0.5, 0.0625));
        firm.set_pressure(1.0);
        assert_eq!(firm.pressure(), 1.0, "full pressure stays full (mouse)");
    }

    #[test]
    fn smart_smoothing_keeps_a_ridge_and_smooths_small_bumps() {
        // A 30-stud ridge along column 16 with ±0.5-stud bumps everywhere.
        let s = crate::heightfield::TerrainSpec::from_footprint(128.0, 64.0, 4.0).unwrap(); // 32 × 16
        let hs: Vec<f32> = (0..32 * 16).map(|k| if k % 32 == 16 { 30.0 } else { 0.0 } + if k % 2 == 0 { 0.5 } else { -0.5 }).collect();
        let base = Heightfield::from_raw(s, hs).unwrap();
        let run = |feature: f32| {
            let mut d = Document::from_base(&base);
            let mut c = d.composite();
            let layer = d.active_layer;
            let st = BrushSettings { radius: 200.0, falloff: crate::brush::Falloff::Constant, smooth_rate: 50.0, smooth_feature: feature, ..Default::default() };
            let mut stroke = Stroke::begin(&d, StrokeKind::Height { op: DabOp::Smooth, layer }, st, 0.0, 0.0, 0.0).unwrap();
            stroke.add_sample(&mut d, &mut c, 0.0, 0.0, 0.2, &[]);
            c
        };
        let (plain, smart) = (run(0.0), run(2.0));
        let bump = |c: &Heightfield| (c.get(5, 8) - c.get(6, 8)).abs();
        assert!(smart.get(16, 8) > 25.0, "ridge kept: {}", smart.get(16, 8));
        assert!(plain.get(16, 8) < 25.0, "plain smoothing flattens it: {}", plain.get(16, 8));
        assert!(bump(&smart) < 0.5, "small bumps smoothed: {}", bump(&smart));
    }

    #[test]
    fn cliff_mode_terraces_only_steep_ground() {
        // Left half a gentle 10° ramp, right half a steep 50° ramp.
        let s = crate::heightfield::TerrainSpec::from_footprint(128.0, 64.0, 4.0).unwrap(); // 32 × 16
        let hs: Vec<f32> = (0..32 * 16).map(|k| {
            let i = (k % 32) as f32;
            if i < 16.0 { i * 4.0 * 0.176 } else { 16.0 * 4.0 * 0.176 + (i - 16.0) * 4.0 * 1.19 }
        }).collect();
        let base = Heightfield::from_raw(s, hs).unwrap();
        let mut d = Document::from_base(&base);
        let mut c = d.composite();
        let layer = d.active_layer;
        let settings = BrushSettings { radius: 200.0, falloff: crate::brush::Falloff::Constant, terrace_rate: 0.99, terrace_step: 6.0, terrace_cliff_deg: 30.0, ..Default::default() };
        let mut st = Stroke::begin(&d, StrokeKind::Height { op: DabOp::Terrace, layer }, settings, 0.0, 0.0, 0.0).unwrap();
        st.add_sample(&mut d, &mut c, 0.0, 0.0, 0.2, &[]);
        let moved = |i: u32| (c.get(i, 8) - base.get(i, 8)).abs();
        assert!((2..14).all(|i| moved(i) < 1e-4), "gentle ramp untouched");
        assert!((18..30).any(|i| moved(i) > 0.5), "steep ramp stepped");
    }

    #[test]
    fn symmetry_repeats_dabs_and_never_doubles_on_the_axis() {
        assert_eq!(Symmetry::Off.points(3.0, 4.0, [0.0, 0.0], 1.0), vec![[3.0, 4.0]]);
        assert_eq!(Symmetry::MirrorX.points(3.0, 4.0, [1.0, 0.0], 1.0), vec![[3.0, 4.0], [-1.0, 4.0]]);
        assert_eq!(Symmetry::MirrorXZ.points(3.0, 4.0, [0.0, 0.0], 1.0).len(), 4);
        assert_eq!(Symmetry::MirrorX.points(0.2, 4.0, [0.0, 0.0], 1.0).len(), 1, "on the axis: one dab");
        let r = Symmetry::Radial(4).points(10.0, 0.0, [0.0, 0.0], 1.0);
        assert_eq!(r.len(), 4);
        assert!((r[1][0]).abs() < 1e-4 && (r[1][1] - 10.0).abs() < 1e-4, "90° step");
        // A raise stroke at x = 40 with Mirror X about x = 0 raises x = −40 equally.
        let (mut d, mut c) = setup();
        let before = c.clone();
        let layer = d.active_layer;
        let mut st = Stroke::begin(&d, StrokeKind::Height { op: DabOp::Raise { sign: 1.0 }, layer }, BrushSettings::default(), 40.0, 0.0, 0.0).unwrap();
        st.set_symmetry(Symmetry::MirrorX, [0.0, 0.0]);
        st.add_sample(&mut d, &mut c, 40.0, 0.0, 0.1, &[]);
        let rise = |x: f32| c.surface_height(x, 0.0).unwrap() - before.surface_height(x, 0.0).unwrap();
        assert!(rise(40.0) > 0.0 && (rise(40.0) - rise(-40.0)).abs() < 1e-3, "mirrored rise {} vs {}", rise(40.0), rise(-40.0));
    }

    #[test]
    fn material_paint_respects_protection_and_selection() {
        let (mut d, mut c) = setup();
        d.protect.update_rect(Rect { x0: 0, y0: 0, x1: 32, y1: 96 }, |_, _, v| *v = 1.0);
        let paint = |d: &mut Document, c: &mut Heightfield| {
            let mut st = Stroke::begin(d, StrokeKind::Paint { target: PaintTarget::Material(Material::Rock), erase: false, opacity: 1.0 }, BrushSettings { radius: 400.0, ..Default::default() }, 0.0, 0.0, 0.0).unwrap();
            st.add_sample(d, c, 0.0, 0.0, 0.05, &[]);
        };
        paint(&mut d, &mut c);
        assert_eq!(d.material_paint.get(10, 40), NO_OVERRIDE, "protected sample keeps its material");
        assert_eq!(d.material_paint.get(64, 40), Material::Rock.index(), "unprotected sample is painted");
        let (mut d, mut c) = setup();
        d.selection_active = true;
        d.selection.fill(0.0);
        d.selection.update_rect(Rect { x0: 60, y0: 0, x1: 70, y1: 96 }, |_, _, v| *v = 1.0);
        paint(&mut d, &mut c);
        assert_eq!((d.material_paint.get(64, 40), d.material_paint.get(40, 40)), (Material::Rock.index(), NO_OVERRIDE), "selection limits painting");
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
