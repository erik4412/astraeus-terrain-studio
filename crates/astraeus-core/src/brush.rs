//! Sculpt brush definitions: tools, falloff curves, settings and per-dab operations.
//!
//! All strengths are time based (per second at the brush centre, scaled by
//! falloff and pressure) so results do not depend on frame or event rate.
//!
//! | Tool | Operation per dab (Δ = composite change) | Units | Ctrl |
//! |---|---|---|---|
//! | Raise/Lower | Δ = ±rate·dt·w | studs/s | lowers |
//! | Smooth | Δ = (box mean − h)·(1 − e^(−rate·dt·w)) | relaxation passes/s | — |
//! | Flatten | Δ = (T − h)·(1 − (1−p)^(dt·w)) | % of gap/s | — (Ctrl+click samples T) |
//! | Clay | builds toward plane P = mean + depth: Δ = min(rate·dt·w, max(0, P − h)) | studs/s, depth studs | digs toward mean − depth |
//! | Scrape | lowers toward plane P = mean: Δ = −min(rate·dt·w, max(0, h − P)) | studs/s | fills toward P |
//! | Terrace | Δ = (terrace(h) − h)·(1 − (1−p)^(dt·w)) | % of gap/s, step studs | — |
//! | Noise | Δ = ±rate·dt·w·fbm(x, z) | studs/s, feature size studs | inverts |
//! | Sharpen | Δ = (h − box mean)·(1 − e^(−rate·dt·w)) | passes/s | — |
//! | Erode | Δ = (1 − e^(−rate·dt·w))·0.2·Σ₄ excess(hₙ − h), excess beyond the talus drop | passes/s, talus ° | — |
//! | Plateau | Δ = max(0, T − h)·(1 − (1−p)^(dt·w)): raises to T, never cuts | % of gap/s | carves down to T, never fills |
//!
//! Shift at stroke start always selects Smooth. Edges: samples outside the
//! terrain are never written; the smoothing kernel replicates edge samples.

use serde::{Deserialize, Serialize};

use crate::noise::NoiseParams;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Tool {
    RaiseLower,
    Smooth,
    Flatten,
    Clay,
    Scrape,
    Terrace,
    Noise,
    Sharpen,
    Erode,
    Plateau,
    /// Pinch (F19): pulls terrain toward the brush centre; Ctrl raises a sharp ridge.
    Pinch,
    /// Slope (F30): pulls terrain toward a plane at the target angle through the stroke start.
    Slope,
    /// Dunes (F34, Pro): asymmetric wind ripples with a gentle windward and a steep lee side.
    Dunes,
    /// Rocks (F35): scatters rounded boulders under the brush.
    Rocks,
    /// Water erosion (F51, Pro): hydraulic droplets under the brush.
    Hydro,
}

impl Tool {
    pub const ALL: [Tool; 15] = [
        Tool::RaiseLower,
        Tool::Smooth,
        Tool::Flatten,
        Tool::Clay,
        Tool::Scrape,
        Tool::Terrace,
        Tool::Noise,
        Tool::Sharpen,
        Tool::Erode,
        Tool::Plateau,
        Tool::Pinch,
        Tool::Slope,
        Tool::Dunes,
        Tool::Rocks,
        Tool::Hydro,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Tool::RaiseLower => "Raise / Lower",
            Tool::Smooth => "Smooth",
            Tool::Flatten => "Flatten",
            Tool::Clay => "Clay",
            Tool::Scrape => "Scrape",
            Tool::Terrace => "Terrace",
            Tool::Noise => "Noise",
            Tool::Sharpen => "Sharpen",
            Tool::Erode => "Erode",
            Tool::Plateau => "Plateau",
            Tool::Pinch => "Pinch / Ridge",
            Tool::Slope => "Slope",
            Tool::Dunes => "Dunes",
            Tool::Rocks => "Rocks",
            Tool::Hydro => "Water erosion",
        }
    }
    pub fn strength_unit(self) -> &'static str {
        match self {
            Tool::RaiseLower | Tool::Clay | Tool::Scrape | Tool::Noise | Tool::Dunes => " studs/s",
            Tool::Rocks => " rocks/s",
            Tool::Hydro => " droplets/s per sample",
            Tool::Smooth | Tool::Sharpen | Tool::Erode => " passes/s",
            Tool::Flatten | Tool::Terrace | Tool::Plateau | Tool::Pinch | Tool::Slope => " %/s",
        }
    }
    pub fn ctrl_meaning(self) -> Option<&'static str> {
        match self {
            Tool::RaiseLower => Some("lower"),
            Tool::Clay => Some("dig"),
            Tool::Scrape => Some("fill"),
            Tool::Noise => Some("invert noise"),
            Tool::Flatten => Some("sample target elevation (click)"),
            Tool::Plateau => Some("carve down to the level"),
            Tool::Pinch => Some("raise a sharp ridge"),
            Tool::Slope => Some("slope upward instead of downhill"),
            Tool::Dunes => Some("erode the dune pattern"),
            Tool::Rocks => Some("press pits instead"),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Falloff {
    Smooth,
    Linear,
    Sphere,
    Constant,
}

impl Falloff {
    pub const ALL: [Falloff; 4] = [Falloff::Smooth, Falloff::Linear, Falloff::Sphere, Falloff::Constant];
    pub fn label(self) -> &'static str {
        match self {
            Falloff::Smooth => "Smooth",
            Falloff::Linear => "Linear",
            Falloff::Sphere => "Sphere",
            Falloff::Constant => "Constant",
        }
    }
    /// Weight for normalised distance `t = d / radius`; 0 at and beyond the radius.
    pub fn weight(self, t: f32) -> f32 {
        if !(0.0..1.0).contains(&t) {
            return 0.0;
        }
        match self {
            Falloff::Smooth => 1.0 - t * t * (3.0 - 2.0 * t),
            Falloff::Linear => 1.0 - t,
            Falloff::Sphere => (1.0 - t * t).sqrt(),
            Falloff::Constant => 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FlattenTarget {
    Fixed,
    StrokeStart,
}

pub mod limits {
    pub const RADIUS: (f32, f32) = (0.5, 2048.0);
    pub const RATE: (f32, f32) = (0.05, 2000.0);
    pub const SMOOTH_RATE: (f32, f32) = (0.5, 500.0);
    pub const FRACTION: (f32, f32) = (0.01, 0.999);
    pub const DEPTH: (f32, f32) = (0.0, 500.0);
    pub const STEP: (f32, f32) = (0.5, 1000.0);
    pub const SPACING_PCT: (f32, f32) = (2.0, 50.0);
    pub const STABILIZE: (f32, f32) = (0.0, 500.0);
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BrushSettings {
    pub radius: f32,
    pub falloff: Falloff,
    pub raise_rate: f32,
    pub smooth_rate: f32,
    pub flatten_rate: f32,
    pub flatten_mode: FlattenTarget,
    pub flatten_elevation: f32,
    pub clay_rate: f32,
    pub clay_depth: f32,
    pub scrape_rate: f32,
    pub terrace_rate: f32,
    pub terrace_step: f32,
    pub terrace_offset: f32,
    /// Fraction of each step occupied by the sloped riser (0 = vertical, 1 = no flats).
    pub terrace_riser: f32,
    /// Pressure curve (F17): applied pressure = pen pressure ^ gamma. 1 = linear, < 1 soft (light touches count more),
    /// > 1 firm.
    pub pressure_gamma: f32,
    /// Smart smoothing (F14): feature threshold in studs; 0 = plain smoothing. Height differences well above it
    /// (ridges, cliff edges) are preserved.
    pub smooth_feature: f32,
    /// Cliff mode (F13): terrace only where the slope is at least this many degrees (0 = everywhere).
    pub terrace_cliff_deg: f32,
    pub noise_rate: f32,
    pub noise_size: f32,
    pub noise_seed: u32,
    pub sharpen_rate: f32,
    pub erode_rate: f32,
    /// Steepest slope Erode leaves standing, in degrees.
    pub erode_talus_deg: f32,
    /// Plateau shares Flatten's target (mode and elevation).
    pub plateau_rate: f32,
    /// Pinch (F19): share of the way toward the centre per second; Ctrl ridge rises at the Raise rate.
    pub pinch_rate: f32,
    /// Slope brush (F30): target angle in degrees and share of the gap closed per second.
    pub slope_deg: f32,
    pub slope_rate: f32,
    /// Dunes (F34): build rate (studs/s), crest spacing (studs) and the direction the wind blows toward (degrees, 0 = +X).
    pub dune_rate: f32,
    pub dune_wavelength: f32,
    pub dune_wind_deg: f32,
    /// Rocks (F35): boulders per second and the largest boulder diameter (studs).
    pub rock_rate: f32,
    pub rock_size: f32,
    /// Water erosion brush (F51): droplets per second per sample under the brush.
    pub hydro_rate: f32,
    /// Dab spacing as a percentage of the radius.
    pub spacing_pct: f32,
    /// Lazy-mouse distance in studs; 0 disables stabilisation.
    pub stabilize: f32,
    pub pressure_strength: bool,
    pub pressure_radius: bool,
}

impl Default for BrushSettings {
    fn default() -> Self {
        Self {
            radius: 24.0,
            falloff: Falloff::Smooth,
            raise_rate: 20.0,
            smooth_rate: 20.0,
            flatten_rate: 0.9,
            flatten_mode: FlattenTarget::StrokeStart,
            flatten_elevation: 0.0,
            clay_rate: 15.0,
            clay_depth: 2.0,
            scrape_rate: 15.0,
            terrace_rate: 0.8,
            terrace_step: 8.0,
            terrace_offset: 0.0,
            terrace_riser: 0.3,
            terrace_cliff_deg: 0.0,
            smooth_feature: 0.0,
            pressure_gamma: 1.0,
            noise_rate: 10.0,
            noise_size: 24.0,
            noise_seed: 1,
            sharpen_rate: 4.0,
            erode_rate: 20.0,
            erode_talus_deg: 32.0,
            plateau_rate: 0.9,
            pinch_rate: 0.5,
            slope_deg: 30.0,
            slope_rate: 0.8,
            dune_rate: 6.0,
            dune_wavelength: 48.0,
            dune_wind_deg: 0.0,
            rock_rate: 20.0,
            rock_size: 8.0,
            hydro_rate: 4.0,
            spacing_pct: 10.0,
            stabilize: 0.0,
            pressure_strength: true,
            pressure_radius: false,
        }
    }
}

/// `format` of a brush preset file (`.astbrush`, F11).
pub const PRESET_FORMAT: &str = "astraeus-brush-preset";

/// A named sculpt tool + its settings, saved and shared as a small JSON file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BrushPreset {
    pub format: String,
    pub version: u32,
    pub name: String,
    pub tool: Tool,
    pub settings: BrushSettings,
}

impl BrushPreset {
    pub fn new(name: impl Into<String>, tool: Tool, settings: BrushSettings) -> Self {
        Self { format: PRESET_FORMAT.into(), version: 1, name: name.into(), tool, settings: settings.sanitized() }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("preset serialises")
    }

    /// Reads a preset someone may have shared: checks format and version, cuts the name to 80 characters and
    /// clamps every setting to the editor's limits. Unknown or missing settings take their defaults.
    pub fn from_json(text: &str) -> Result<Self, String> {
        if text.len() > 64 * 1024 {
            return Err("not a brush preset (file too large)".into());
        }
        let mut p: BrushPreset = serde_json::from_str(text).map_err(|e| format!("not a brush preset: {e}"))?;
        if p.format != PRESET_FORMAT || p.version != 1 {
            return Err("not an Astraeus brush preset (version 1)".into());
        }
        p.name = p.name.chars().filter(|c| !c.is_control()).take(80).collect();
        if p.name.trim().is_empty() {
            p.name = "Preset".into();
        }
        p.settings = p.settings.sanitized();
        Ok(p)
    }
}

/// Built-in presets (F11).
pub fn builtin_presets() -> Vec<BrushPreset> {
    let d = BrushSettings::default();
    vec![
        BrushPreset::new("Rocky detail", Tool::Noise, BrushSettings { radius: 20.0, falloff: Falloff::Linear, noise_rate: 18.0, noise_size: 6.0, noise_seed: 7, ..d }),
        BrushPreset::new("Rolling hills", Tool::RaiseLower, BrushSettings { radius: 160.0, falloff: Falloff::Smooth, raise_rate: 8.0, ..d }),
        BrushPreset::new("Dunes", Tool::Clay, BrushSettings { radius: 60.0, falloff: Falloff::Smooth, clay_rate: 6.0, clay_depth: 1.0, ..d }),
        BrushPreset::new("Cliffs", Tool::Terrace, BrushSettings { radius: 40.0, falloff: Falloff::Sphere, terrace_rate: 0.6, terrace_step: 16.0, terrace_riser: 0.08, ..d }),
        BrushPreset::new("Scree slopes", Tool::Erode, BrushSettings { radius: 48.0, erode_rate: 30.0, erode_talus_deg: 35.0, ..d }),
        BrushPreset::new("Soft blend", Tool::Smooth, BrushSettings { radius: 64.0, falloff: Falloff::Smooth, smooth_rate: 8.0, ..d }),
    ]
}

impl BrushSettings {
    pub fn sanitized(mut self) -> Self {
        let d = Self::default();
        let fix = |v: f32, (lo, hi): (f32, f32), def: f32| if v.is_finite() { v.clamp(lo, hi) } else { def };
        self.radius = fix(self.radius, limits::RADIUS, d.radius);
        self.raise_rate = fix(self.raise_rate, limits::RATE, d.raise_rate);
        self.smooth_rate = fix(self.smooth_rate, limits::SMOOTH_RATE, d.smooth_rate);
        self.flatten_rate = fix(self.flatten_rate, limits::FRACTION, d.flatten_rate);
        self.clay_rate = fix(self.clay_rate, limits::RATE, d.clay_rate);
        self.clay_depth = fix(self.clay_depth, limits::DEPTH, d.clay_depth);
        self.scrape_rate = fix(self.scrape_rate, limits::RATE, d.scrape_rate);
        self.terrace_rate = fix(self.terrace_rate, limits::FRACTION, d.terrace_rate);
        self.terrace_step = fix(self.terrace_step, limits::STEP, d.terrace_step);
        self.terrace_riser = fix(self.terrace_riser, (0.0, 1.0), d.terrace_riser);
        self.terrace_cliff_deg = fix(self.terrace_cliff_deg, (0.0, 85.0), 0.0);
        self.smooth_feature = fix(self.smooth_feature, (0.0, 500.0), 0.0);
        self.pressure_gamma = fix(self.pressure_gamma, (0.2, 5.0), 1.0);
        self.noise_rate = fix(self.noise_rate, limits::RATE, d.noise_rate);
        self.noise_size = fix(self.noise_size, limits::STEP, d.noise_size);
        self.sharpen_rate = fix(self.sharpen_rate, limits::SMOOTH_RATE, d.sharpen_rate);
        self.erode_rate = fix(self.erode_rate, limits::SMOOTH_RATE, d.erode_rate);
        self.erode_talus_deg = fix(self.erode_talus_deg, (1.0, 85.0), d.erode_talus_deg);
        self.plateau_rate = fix(self.plateau_rate, limits::FRACTION, d.plateau_rate);
        self.pinch_rate = fix(self.pinch_rate, limits::FRACTION, d.pinch_rate);
        self.slope_deg = fix(self.slope_deg, (0.0, 80.0), d.slope_deg);
        self.slope_rate = fix(self.slope_rate, limits::FRACTION, d.slope_rate);
        self.dune_rate = fix(self.dune_rate, limits::RATE, d.dune_rate);
        self.dune_wavelength = fix(self.dune_wavelength, (4.0, 2000.0), d.dune_wavelength);
        self.dune_wind_deg = fix(self.dune_wind_deg, (-360.0, 360.0), 0.0);
        self.rock_rate = fix(self.rock_rate, (0.5, 500.0), d.rock_rate);
        self.rock_size = fix(self.rock_size, (1.0, 200.0), d.rock_size);
        self.hydro_rate = fix(self.hydro_rate, (0.1, 100.0), d.hydro_rate);
        self.spacing_pct = fix(self.spacing_pct, limits::SPACING_PCT, d.spacing_pct);
        self.stabilize = fix(self.stabilize, limits::STABILIZE, 0.0);
        let lim = crate::heightfield::MAX_ABS_COORD;
        self.flatten_elevation = fix(self.flatten_elevation, (-lim, lim), 0.0);
        self.terrace_offset = fix(self.terrace_offset, (-lim, lim), 0.0);
        self
    }

    /// Strength shown for `tool` (fractions as percent).
    pub fn strength(&self, tool: Tool) -> f32 {
        match tool {
            Tool::RaiseLower => self.raise_rate,
            Tool::Smooth => self.smooth_rate,
            Tool::Flatten => self.flatten_rate * 100.0,
            Tool::Clay => self.clay_rate,
            Tool::Scrape => self.scrape_rate,
            Tool::Terrace => self.terrace_rate * 100.0,
            Tool::Noise => self.noise_rate,
            Tool::Sharpen => self.sharpen_rate,
            Tool::Erode => self.erode_rate,
            Tool::Plateau => self.plateau_rate * 100.0,
            Tool::Pinch => self.pinch_rate * 100.0,
            Tool::Slope => self.slope_rate * 100.0,
            Tool::Dunes => self.dune_rate,
            Tool::Rocks => self.rock_rate,
            Tool::Hydro => self.hydro_rate,
        }
    }
    pub fn set_strength(&mut self, tool: Tool, v: f32) {
        match tool {
            Tool::RaiseLower => self.raise_rate = v,
            Tool::Smooth => self.smooth_rate = v,
            Tool::Flatten => self.flatten_rate = v / 100.0,
            Tool::Clay => self.clay_rate = v,
            Tool::Scrape => self.scrape_rate = v,
            Tool::Terrace => self.terrace_rate = v / 100.0,
            Tool::Noise => self.noise_rate = v,
            Tool::Sharpen => self.sharpen_rate = v,
            Tool::Erode => self.erode_rate = v,
            Tool::Plateau => self.plateau_rate = v / 100.0,
            Tool::Pinch => self.pinch_rate = v / 100.0,
            Tool::Slope => self.slope_rate = v / 100.0,
            Tool::Dunes => self.dune_rate = v,
            Tool::Rocks => self.rock_rate = v,
            Tool::Hydro => self.hydro_rate = v,
        }
        *self = self.sanitized();
    }
    pub fn strength_range(tool: Tool) -> (f32, f32) {
        match tool {
            Tool::Smooth | Tool::Sharpen | Tool::Erode => limits::SMOOTH_RATE,
            Tool::Flatten | Tool::Terrace | Tool::Plateau | Tool::Pinch | Tool::Slope => (limits::FRACTION.0 * 100.0, limits::FRACTION.1 * 100.0),
            _ => limits::RATE,
        }
    }
    /// Multiplies strength by `f`; fractional strengths scale the remaining gap instead.
    pub fn scale_strength(&mut self, tool: Tool, f: f32) {
        match tool {
            Tool::Flatten => self.flatten_rate = 1.0 - (1.0 - self.flatten_rate) / f,
            Tool::Terrace => self.terrace_rate = 1.0 - (1.0 - self.terrace_rate) / f,
            Tool::Plateau => self.plateau_rate = 1.0 - (1.0 - self.plateau_rate) / f,
            Tool::Pinch => self.pinch_rate = 1.0 - (1.0 - self.pinch_rate) / f,
            Tool::Slope => self.slope_rate = 1.0 - (1.0 - self.slope_rate) / f,
            t => self.set_strength(t, self.strength(t) * f),
        }
        *self = self.sanitized();
    }
}

/// What a dab does, resolved once at stroke start.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DabOp {
    Raise { sign: f32 },
    Smooth,
    Flatten { target: f32 },
    Clay { sign: f32 },
    Scrape { sign: f32 },
    Terrace,
    Noise { sign: f32 },
    Sharpen,
    Erode,
    /// sign > 0 raises toward `target` only; sign < 0 lowers toward it only.
    Plateau { target: f32, sign: f32 },
    /// sign > 0 pinches toward the brush centre; sign < 0 raises a sharp ridge.
    Pinch { sign: f32 },
    /// Target plane through (x0, z0, h0) falling by `tan` studs per stud along the unit direction (dx, dz).
    Slope { x0: f32, z0: f32, h0: f32, dx: f32, dz: f32, tan: f32 },
    /// sign < 0 erodes the pattern.
    Dunes { sign: f32 },
    /// sign < 0 presses pits.
    Rocks { sign: f32 },
    Hydro,
}

impl DabOp {
    /// The slope brush's target plane (F30) anchored at the stroke start (x0, z0, h0). `grad` is the terrain gradient
    /// there; the plane falls along −grad (downhill), or rises when `ctrl`. Flat ground falls along +X.
    pub fn slope(s: &BrushSettings, ctrl: bool, x0: f32, z0: f32, h0: f32, grad: (f32, f32)) -> DabOp {
        let len = grad.0.hypot(grad.1);
        let (dx, dz) = if len > 1e-4 { (-grad.0 / len, -grad.1 / len) } else { (1.0, 0.0) };
        let tan = s.slope_deg.to_radians().tan() * if ctrl { -1.0 } else { 1.0 };
        DabOp::Slope { x0, z0, h0, dx, dz, tan }
    }

    pub fn resolve(tool: Tool, shift: bool, ctrl: bool, s: &BrushSettings, surface_height: f32) -> DabOp {
        if shift {
            return DabOp::Smooth;
        }
        let sign = if ctrl { -1.0 } else { 1.0 };
        match tool {
            Tool::RaiseLower => DabOp::Raise { sign },
            Tool::Smooth => DabOp::Smooth,
            Tool::Flatten => DabOp::Flatten { target: flatten_target(s, surface_height) },
            Tool::Plateau => DabOp::Plateau { target: flatten_target(s, surface_height), sign },
            Tool::Sharpen => DabOp::Sharpen,
            Tool::Erode => DabOp::Erode,
            Tool::Clay => DabOp::Clay { sign },
            Tool::Scrape => DabOp::Scrape { sign },
            Tool::Terrace => DabOp::Terrace,
            Tool::Noise => DabOp::Noise { sign },
            Tool::Pinch => DabOp::Pinch { sign },
            // Anchored by the caller with DabOp::slope (needs the start point and the downhill direction).
            Tool::Slope => DabOp::slope(s, ctrl, 0.0, 0.0, surface_height, (0.0, 0.0)),
            Tool::Dunes => DabOp::Dunes { sign },
            Tool::Rocks => DabOp::Rocks { sign },
            Tool::Hydro => DabOp::Hydro,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            DabOp::Raise { sign } if sign < 0.0 => "Lower",
            DabOp::Raise { .. } => "Raise",
            DabOp::Smooth => "Smooth",
            DabOp::Flatten { .. } => "Flatten",
            DabOp::Clay { sign } if sign < 0.0 => "Clay (dig)",
            DabOp::Clay { .. } => "Clay",
            DabOp::Scrape { sign } if sign < 0.0 => "Fill",
            DabOp::Scrape { .. } => "Scrape",
            DabOp::Terrace => "Terrace",
            DabOp::Noise { sign } if sign < 0.0 => "Noise (inverted)",
            DabOp::Noise { .. } => "Noise",
            DabOp::Sharpen => "Sharpen",
            DabOp::Erode => "Erode",
            DabOp::Plateau { sign, .. } if sign < 0.0 => "Plateau (carve)",
            DabOp::Plateau { .. } => "Plateau",
            DabOp::Pinch { sign } if sign < 0.0 => "Ridge",
            DabOp::Pinch { .. } => "Pinch",
            DabOp::Slope { .. } => "Slope",
            DabOp::Dunes { .. } => "Dunes",
            DabOp::Rocks { sign } if sign < 0.0 => "Pits",
            DabOp::Rocks { .. } => "Rocks",
            DabOp::Hydro => "Water erosion",
        }
    }
    /// Needs the falloff-weighted mean height under the brush.
    pub fn needs_mean(self) -> bool {
        matches!(self, DabOp::Clay { .. } | DabOp::Scrape { .. })
    }
}

fn flatten_target(s: &BrushSettings, surface_height: f32) -> f32 {
    match s.flatten_mode {
        FlattenTarget::Fixed => s.flatten_elevation,
        FlattenTarget::StrokeStart => surface_height,
    }
}

/// Continuous terrace profile: flats of (1 − riser)·step joined by sloped risers.
pub fn terrace_target(h: f32, step: f32, offset: f32, riser: f32) -> f32 {
    let q = (h - offset) / step;
    let base = q.floor();
    let f = q - base;
    let flat = 1.0 - riser.clamp(0.0, 1.0);
    let rise = if riser <= 0.0 || f <= flat {
        0.0
    } else {
        let t = (f - flat) / riser;
        t * t * (3.0 - 2.0 * t)
    };
    offset + (base + rise) * step
}

pub fn noise_params(s: &BrushSettings) -> NoiseParams {
    NoiseParams { seed: s.noise_seed, feature_size: s.noise_size, amplitude: 1.0, octaves: 3, persistence: 0.5, lacunarity: 2.0, ridged: false, tile: None }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_round_trip_and_hostile_files_are_tamed() {
        for p in builtin_presets() {
            assert_eq!(BrushPreset::from_json(&p.to_json()).unwrap(), p, "{}", p.name);
        }
        let evil = r#"{"format":"astraeus-brush-preset","version":1,"name":"x\u0007y","tool":"Noise","settings":{"radius":1e30,"noise_rate":-5}}"#;
        let p = BrushPreset::from_json(evil).unwrap();
        assert_eq!((p.name.as_str(), p.settings.radius, p.settings.noise_rate), ("xy", limits::RADIUS.1, limits::RATE.0), "clamped, defaults for the rest");
        assert_eq!(p.settings.falloff, BrushSettings::default().falloff);
        assert!(BrushPreset::from_json(r#"{"format":"other","version":1,"name":"a","tool":"Smooth","settings":{}}"#).is_err());
        assert!(BrushPreset::from_json("not json").is_err());
    }

    #[test]
    fn falloff_bounds() {
        for f in Falloff::ALL {
            assert_eq!(f.weight(1.0), 0.0);
            assert!((f.weight(0.0) - 1.0).abs() < 1e-6);
        }
    }

    #[test]
    fn modifiers() {
        let s = BrushSettings::default();
        assert_eq!(DabOp::resolve(Tool::RaiseLower, false, true, &s, 0.0), DabOp::Raise { sign: -1.0 });
        assert_eq!(DabOp::resolve(Tool::Clay, true, false, &s, 0.0), DabOp::Smooth);
        assert_eq!(DabOp::resolve(Tool::Scrape, false, true, &s, 0.0), DabOp::Scrape { sign: -1.0 });
        assert_eq!(DabOp::resolve(Tool::Flatten, false, false, &s, 7.0), DabOp::Flatten { target: 7.0 });
        assert_eq!(DabOp::resolve(Tool::Plateau, false, true, &s, 7.0), DabOp::Plateau { target: 7.0, sign: -1.0 });
        assert_eq!(DabOp::resolve(Tool::Sharpen, true, false, &s, 0.0), DabOp::Smooth);
    }

    #[test]
    fn terrace_is_continuous_and_flat() {
        let mut prev = terrace_target(0.0, 10.0, 0.0, 0.3);
        for k in 1..2000 {
            let h = k as f32 * 0.01;
            let t = terrace_target(h, 10.0, 0.0, 0.3);
            assert!(t >= prev - 1e-4 && (t - prev).abs() < 0.2, "monotonic, no jumps at h={h}");
            prev = t;
        }
        assert_eq!(terrace_target(3.0, 10.0, 0.0, 0.3), 0.0);
        assert_eq!(terrace_target(13.0, 10.0, 0.0, 0.3), 10.0);
    }

    #[test]
    fn sanitize_rejects_nonfinite() {
        let s = BrushSettings { radius: f32::NAN, raise_rate: 1e9, ..Default::default() }.sanitized();
        assert_eq!(s.radius, BrushSettings::default().radius);
        assert_eq!(s.raise_rate, limits::RATE.1);
    }
}
