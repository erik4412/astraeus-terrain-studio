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
//!
//! Shift at stroke start always selects Smooth. Edges: samples outside the
//! terrain are never written; the smoothing kernel replicates edge samples.

use crate::noise::NoiseParams;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tool {
    RaiseLower,
    Smooth,
    Flatten,
    Clay,
    Scrape,
    Terrace,
    Noise,
}

impl Tool {
    pub const ALL: [Tool; 7] = [Tool::RaiseLower, Tool::Smooth, Tool::Flatten, Tool::Clay, Tool::Scrape, Tool::Terrace, Tool::Noise];
    pub fn label(self) -> &'static str {
        match self {
            Tool::RaiseLower => "Raise / Lower",
            Tool::Smooth => "Smooth",
            Tool::Flatten => "Flatten",
            Tool::Clay => "Clay",
            Tool::Scrape => "Scrape",
            Tool::Terrace => "Terrace",
            Tool::Noise => "Noise",
        }
    }
    pub fn strength_unit(self) -> &'static str {
        match self {
            Tool::RaiseLower | Tool::Clay | Tool::Scrape | Tool::Noise => " studs/s",
            Tool::Smooth => " passes/s",
            Tool::Flatten | Tool::Terrace => " %/s",
        }
    }
    pub fn ctrl_meaning(self) -> Option<&'static str> {
        match self {
            Tool::RaiseLower => Some("lower"),
            Tool::Clay => Some("dig"),
            Tool::Scrape => Some("fill"),
            Tool::Noise => Some("invert noise"),
            Tool::Flatten => Some("sample target elevation (click)"),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

#[derive(Clone, Copy, Debug, PartialEq)]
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
    pub noise_rate: f32,
    pub noise_size: f32,
    pub noise_seed: u32,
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
            noise_rate: 10.0,
            noise_size: 24.0,
            noise_seed: 1,
            spacing_pct: 10.0,
            stabilize: 0.0,
            pressure_strength: true,
            pressure_radius: false,
        }
    }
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
        self.noise_rate = fix(self.noise_rate, limits::RATE, d.noise_rate);
        self.noise_size = fix(self.noise_size, limits::STEP, d.noise_size);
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
        }
        *self = self.sanitized();
    }
    pub fn strength_range(tool: Tool) -> (f32, f32) {
        match tool {
            Tool::Smooth => limits::SMOOTH_RATE,
            Tool::Flatten | Tool::Terrace => (limits::FRACTION.0 * 100.0, limits::FRACTION.1 * 100.0),
            _ => limits::RATE,
        }
    }
    /// Multiplies strength by `f`; fractional strengths scale the remaining gap instead.
    pub fn scale_strength(&mut self, tool: Tool, f: f32) {
        match tool {
            Tool::Flatten => self.flatten_rate = 1.0 - (1.0 - self.flatten_rate) / f,
            Tool::Terrace => self.terrace_rate = 1.0 - (1.0 - self.terrace_rate) / f,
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
}

impl DabOp {
    pub fn resolve(tool: Tool, shift: bool, ctrl: bool, s: &BrushSettings, surface_height: f32) -> DabOp {
        if shift {
            return DabOp::Smooth;
        }
        let sign = if ctrl { -1.0 } else { 1.0 };
        match tool {
            Tool::RaiseLower => DabOp::Raise { sign },
            Tool::Smooth => DabOp::Smooth,
            Tool::Flatten => DabOp::Flatten {
                target: match s.flatten_mode {
                    FlattenTarget::Fixed => s.flatten_elevation,
                    FlattenTarget::StrokeStart => surface_height,
                },
            },
            Tool::Clay => DabOp::Clay { sign },
            Tool::Scrape => DabOp::Scrape { sign },
            Tool::Terrace => DabOp::Terrace,
            Tool::Noise => DabOp::Noise { sign },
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
        }
    }
    /// Needs the falloff-weighted mean height under the brush.
    pub fn needs_mean(self) -> bool {
        matches!(self, DabOp::Clay { .. } | DabOp::Scrape { .. })
    }
}

/// Continuous terrace profile: flats of (1 − riser)·step joined by sloped risers.
pub fn terrace_target(h: f32, step: f32, offset: f32, riser: f32) -> f32 {
    let q = (h - offset) / step;
    let base = q.floor();
    let f = q - base;
    let flat = 1.0 - riser.clamp(0.0, 1.0);
    let rise = if riser <= 0.0 {
        0.0
    } else if f <= flat {
        0.0
    } else {
        let t = (f - flat) / riser;
        t * t * (3.0 - 2.0 * t)
    };
    offset + (base + rise) * step
}

pub fn noise_params(s: &BrushSettings) -> NoiseParams {
    NoiseParams { seed: s.noise_seed, feature_size: s.noise_size, amplitude: 1.0, octaves: 3, persistence: 0.5, lacunarity: 2.0, ridged: false }
}

#[cfg(test)]
mod tests {
    use super::*;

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
