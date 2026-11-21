//! Brush settings, falloff curves and the per-dab operations.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    RaiseLower,
    Smooth,
    Flatten,
}

impl Tool {
    pub const ALL: [Tool; 3] = [Tool::RaiseLower, Tool::Smooth, Tool::Flatten];
    pub fn label(self) -> &'static str {
        match self {
            Tool::RaiseLower => "Raise / Lower",
            Tool::Smooth => "Smooth",
            Tool::Flatten => "Flatten",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Falloff {
    /// Smoothstep: soft centre and soft edge.
    Smooth,
    Linear,
    /// Hemispherical: full near the centre, steep edge.
    Sphere,
    /// Full strength across the whole radius.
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
    /// Use `flatten_elevation` (typed or sampled with Ctrl+click).
    Fixed,
    /// Capture the surface height under the cursor when the stroke starts.
    StrokeStart,
}

/// Parameter ranges. Strength units:
/// - Raise/Lower: studs per second at the brush centre.
/// - Smooth: relaxation passes per second at the centre (each pass blends a
///   sample toward its 3×3 neighbourhood mean).
/// - Flatten: fraction of the remaining height difference removed per second
///   at the centre (0.5 = halves the gap every second).
pub mod limits {
    pub const RADIUS: (f32, f32) = (0.5, 1024.0);
    pub const RAISE_RATE: (f32, f32) = (0.1, 1000.0);
    pub const SMOOTH_RATE: (f32, f32) = (0.5, 500.0);
    pub const FLATTEN_RATE: (f32, f32) = (0.01, 0.999);
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BrushSettings {
    pub radius: f32,
    pub raise_rate: f32,
    pub smooth_rate: f32,
    pub flatten_rate: f32,
    pub falloff: Falloff,
    pub flatten_mode: FlattenTarget,
    /// Elevation relative to the terrain datum, in studs.
    pub flatten_elevation: f32,
}

impl Default for BrushSettings {
    fn default() -> Self {
        Self {
            radius: 24.0,
            raise_rate: 20.0,
            smooth_rate: 30.0,
            flatten_rate: 0.9,
            falloff: Falloff::Smooth,
            flatten_mode: FlattenTarget::StrokeStart,
            flatten_elevation: 0.0,
        }
    }
}

impl BrushSettings {
    /// Clamps every field into its valid range; nonfinite input falls back to the default.
    pub fn sanitized(mut self) -> Self {
        let d = Self::default();
        let fix = |v: f32, (lo, hi): (f32, f32), def: f32| if v.is_finite() { v.clamp(lo, hi) } else { def };
        self.radius = fix(self.radius, limits::RADIUS, d.radius);
        self.raise_rate = fix(self.raise_rate, limits::RAISE_RATE, d.raise_rate);
        self.smooth_rate = fix(self.smooth_rate, limits::SMOOTH_RATE, d.smooth_rate);
        self.flatten_rate = fix(self.flatten_rate, limits::FLATTEN_RATE, d.flatten_rate);
        let lim = crate::heightfield::MAX_ABS_COORD;
        self.flatten_elevation = fix(self.flatten_elevation, (-lim, lim), 0.0);
        self
    }
}

/// What a single dab does, resolved once when the stroke starts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DabOp {
    Raise { sign: f32 },
    Smooth,
    Flatten { target: f32 },
}

impl DabOp {
    /// Applies the temporary modifiers: Shift → Smooth; Ctrl inverts Raise/Lower.
    /// `surface_height` is the height under the cursor at stroke start.
    pub fn resolve(tool: Tool, shift: bool, ctrl: bool, s: &BrushSettings, surface_height: f32) -> DabOp {
        if shift {
            return DabOp::Smooth;
        }
        match tool {
            Tool::RaiseLower => DabOp::Raise { sign: if ctrl { -1.0 } else { 1.0 } },
            Tool::Smooth => DabOp::Smooth,
            Tool::Flatten => DabOp::Flatten {
                target: match s.flatten_mode {
                    FlattenTarget::Fixed => s.flatten_elevation,
                    FlattenTarget::StrokeStart => surface_height,
                },
            },
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            DabOp::Raise { sign } if sign < 0.0 => "Lower",
            DabOp::Raise { .. } => "Raise",
            DabOp::Smooth => "Smooth",
            DabOp::Flatten { .. } => "Flatten",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn falloff_bounds() {
        for f in Falloff::ALL {
            assert_eq!(f.weight(1.0), 0.0);
            assert_eq!(f.weight(1.5), 0.0);
            assert!((f.weight(0.0) - 1.0).abs() < 1e-6);
            assert!(f.weight(0.5) > 0.0 && f.weight(0.5) <= 1.0);
        }
    }

    #[test]
    fn modifiers() {
        let s = BrushSettings::default();
        assert_eq!(DabOp::resolve(Tool::RaiseLower, false, true, &s, 0.0), DabOp::Raise { sign: -1.0 });
        assert_eq!(DabOp::resolve(Tool::Flatten, true, false, &s, 0.0), DabOp::Smooth);
        assert_eq!(DabOp::resolve(Tool::Flatten, false, false, &s, 7.0), DabOp::Flatten { target: 7.0 });
        let fixed = BrushSettings { flatten_mode: FlattenTarget::Fixed, flatten_elevation: 3.0, ..s };
        assert_eq!(DabOp::resolve(Tool::Flatten, false, true, &fixed, 7.0), DabOp::Flatten { target: 3.0 });
    }

    #[test]
    fn sanitize_rejects_nonfinite() {
        let s = BrushSettings { radius: f32::NAN, raise_rate: 1e9, ..Default::default() }.sanitized();
        assert_eq!(s.radius, BrushSettings::default().radius);
        assert_eq!(s.raise_rate, limits::RAISE_RATE.1);
    }
}
