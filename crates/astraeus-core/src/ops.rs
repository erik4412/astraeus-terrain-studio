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
}

/// Runs a procedural operation and returns the layer delta (full raster).
pub fn run(spec: &OperationSpec, input: &OpInput, progress: &AtomicU32, cancel: &AtomicBool) -> Result<Vec<f32>, OpError> {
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

/// Requested composite change for one stamp placement; `sign` −1 subtracts.
pub fn stamp_change(doc: &Document, stamp: &Stamp, at: &StampPlacement, sign: f32) -> (Rect, Vec<f32>) {
    let reach = at.radius * std::f32::consts::SQRT_2;
    let rect = world_rect(&doc.spec, at.x - reach, at.z - reach, at.x + reach, at.z + reach);
    let mut change = Vec::with_capacity(rect.width() as usize * rect.height() as usize);
    for j in rect.y0..rect.y1 {
        for i in rect.x0..rect.x1 {
            let (x, z) = doc.spec.sample_xz(i, j);
            let (u, v) = at.to_stamp(x, z);
            change.push(sign * at.intensity * stamp.sample(u, v));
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
    fn noise_operation_respects_protection_and_scope() {
        let mut d = Document::from_base(&asymmetric_fixture(TerrainSpec::from_footprint(256.0, 256.0, 4.0).unwrap()).unwrap());
        d.protect.update_rect(Rect { x0: 0, y0: 0, x1: 64, y1: 10 }, |_, _, v| *v = 1.0);
        let comp = d.composite();
        let spec = OperationSpec::Noise { params: NoiseParams { feature_size: 40.0, ..Default::default() }, scope: Scope::WholeTerrain };
        spec.validate(&d).unwrap();
        let (p, c) = (AtomicU32::new(0), AtomicBool::new(false));
        let delta = run(&spec, &OpInput::capture(&d, &comp, Scope::WholeTerrain), &p, &c).ok().unwrap();
        assert!(delta[..640].iter().all(|v| *v == 0.0), "protected rows untouched");
        assert!(delta.iter().any(|v| *v != 0.0));
        let sel = OperationSpec::Noise { params: NoiseParams::default(), scope: Scope::Selection };
        assert!(sel.validate(&d).is_err(), "selection scope without a selection is rejected");
        let json = serde_json_like(&spec);
        assert!(json.contains("Noise"));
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
