//! Heightmap stamps: normalised height patterns placed with rotation, scale and intensity.
//!
//! A stamp is an n×n grid of values in [-1, 1] (0 = no change). Placement maps
//! the stamp square onto a world square of side `2 × radius` centred on the
//! cursor and rotated by `rotation_deg` about +Y. Samples outside the square
//! are unaffected. Change = sign × intensity × bilinear(stamp).

#[derive(Clone, Debug, PartialEq)]
pub struct Stamp {
    pub name: String,
    pub size: u32,
    pub data: Vec<f32>,
    /// Part of the Pro stamp library (F12).
    pub pro: bool,
}

/// How a stamp combines with the terrain (F12). `Add` adds sign × intensity × value. `RaiseTo` / `LowerTo` build the
/// stamp's shape on the height under its centre and only raise (lower) terrain toward it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum StampBlend {
    #[default]
    Add,
    RaiseTo,
    LowerTo,
}

impl StampBlend {
    pub const ALL: [StampBlend; 3] = [StampBlend::Add, StampBlend::RaiseTo, StampBlend::LowerTo];
    pub fn label(self) -> &'static str {
        match self {
            StampBlend::Add => "Add",
            StampBlend::RaiseTo => "Raise to shape",
            StampBlend::LowerTo => "Lower to shape",
        }
    }
    /// Change at a sample with current height `h`, centre height `hc` and signed stamp height `s` (studs).
    pub fn change(self, h: f32, hc: f32, s: f32) -> f32 {
        match self {
            StampBlend::Add => s,
            StampBlend::RaiseTo => (hc + s - h).max(0.0),
            StampBlend::LowerTo => (hc + s - h).min(0.0),
        }
    }
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Stamp {
    fn generate(name: &str, f: impl Fn(f32, f32) -> f32) -> Self {
        let n = 128u32;
        let mut data = Vec::with_capacity((n * n) as usize);
        for j in 0..n {
            for i in 0..n {
                let (u, v) = ((i as f32 + 0.5) / n as f32 * 2.0 - 1.0, (j as f32 + 0.5) / n as f32 * 2.0 - 1.0);
                data.push(f(u, v).clamp(-1.0, 1.0));
            }
        }
        Self { name: name.into(), size: n, data, pro: false }
    }

    fn generate_pro(name: &str, f: impl Fn(f32, f32) -> f32) -> Self {
        Self { pro: true, ..Self::generate(name, f) }
    }

    pub fn builtins() -> Vec<Stamp> {
        vec![
            Self::generate("Dome", |u, v| {
                let r = (u * u + v * v).sqrt();
                if r < 1.0 { (0.5 + 0.5 * (r * std::f32::consts::PI).cos()).powf(1.2) } else { 0.0 }
            }),
            Self::generate("Mesa", |u, v| {
                let r = (u * u + v * v).sqrt();
                1.0 - smooth((r - 0.55) / 0.3)
            }),
            Self::generate("Crater", |u, v| {
                let r = (u * u + v * v).sqrt();
                let rim = (-((r - 0.6) / 0.15).powi(2)).exp();
                let bowl = -0.6 * (1.0 - smooth(r / 0.6));
                (rim + bowl) * (1.0 - smooth((r - 0.85) / 0.15))
            }),
            Self::generate("Ridge", |u, v| {
                let along = 1.0 - smooth((u.abs() - 0.6) / 0.4);
                let across = (-(v / 0.25).powi(2)).exp();
                along * across
            }),
            // Pro library (F12): a craggy peak with radial ridges, and a cone with a summit caldera.
            Self::generate_pro("Mountain", |u, v| {
                let r = (u * u + v * v).sqrt();
                let a = v.atan2(u);
                let cone = (1.0 - r).max(0.0).powf(1.6);
                let ridges = 0.18 * (a * 5.0).cos().abs() * (1.0 - r).max(0.0) + 0.06 * (a * 13.0 + r * 9.0).sin();
                ((cone + ridges * cone) * (1.0 - smooth((r - 0.85) / 0.15))).max(0.0)
            }),
            Self::generate_pro("Volcano", |u, v| {
                let r = (u * u + v * v).sqrt();
                let cone = (1.0 - r).max(0.0).powf(1.3);
                let caldera = 0.55 * (1.0 - smooth((r - 0.12) / 0.1));
                (cone - caldera * cone.max(0.6)).max(0.0) * (1.0 - smooth((r - 0.85) / 0.15))
            }),
        ]
    }

    /// Loads an 8- or 16-bit grayscale (or RGB, luminance from R) PNG; mid-grey is not special: 0 = black, 1 = white.
    pub fn from_gray(name: &str, width: u32, height: u32, values: &[f32]) -> Result<Self, String> {
        if width < 2 || height < 2 || width > 2048 || height > 2048 {
            return Err("stamp images must be 2–2048 pixels on each side".into());
        }
        if values.len() != (width * height) as usize || values.iter().any(|v| !v.is_finite()) {
            return Err("stamp data is invalid".into());
        }
        // Resample to a square 128 grid (nearest/bilinear) for consistent placement.
        let n = 128u32;
        let mut data = Vec::with_capacity((n * n) as usize);
        for j in 0..n {
            for i in 0..n {
                let x = (i as f32 + 0.5) / n as f32 * width as f32 - 0.5;
                let y = (j as f32 + 0.5) / n as f32 * height as f32 - 0.5;
                data.push(bilinear(values, width, height, x, y).clamp(0.0, 1.0));
            }
        }
        Ok(Self { name: name.into(), size: n, data, pro: false })
    }

    /// Value at normalised stamp coordinates (u, v) in [-1, 1]; 0 outside.
    pub fn sample(&self, u: f32, v: f32) -> f32 {
        if !(-1.0..=1.0).contains(&u) || !(-1.0..=1.0).contains(&v) {
            return 0.0;
        }
        let n = self.size as f32;
        bilinear(&self.data, self.size, self.size, (u + 1.0) * 0.5 * n - 0.5, (v + 1.0) * 0.5 * n - 0.5)
    }
}

fn bilinear(d: &[f32], w: u32, h: u32, x: f32, y: f32) -> f32 {
    let x = x.clamp(0.0, (w - 1) as f32);
    let y = y.clamp(0.0, (h - 1) as f32);
    let (x0, y0) = (x.floor() as u32, y.floor() as u32);
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let g = |i: u32, j: u32| d[(j * w + i) as usize];
    let a = g(x0, y0) + (g(x1, y0) - g(x0, y0)) * fx;
    let b = g(x0, y1) + (g(x1, y1) - g(x0, y1)) * fx;
    a + (b - a) * fy
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StampPlacement {
    pub x: f32,
    pub z: f32,
    pub radius: f32,
    pub rotation_deg: f32,
    /// Height in studs at stamp value 1.
    pub intensity: f32,
}

impl StampPlacement {
    /// Stamp-space coordinates of world (x, z).
    pub fn to_stamp(&self, x: f32, z: f32) -> (f32, f32) {
        let (s, c) = self.rotation_deg.to_radians().sin_cos();
        let (dx, dz) = ((x - self.x) / self.radius, (z - self.z) / self.radius);
        (dx * c + dz * s, -dx * s + dz * c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtins_are_finite_and_vanish_at_edges() {
        for s in Stamp::builtins() {
            assert!(s.data.iter().all(|v| v.is_finite()), "{}", s.name);
            assert!(s.sample(0.99, 0.99).abs() < 0.05, "{} edge", s.name);
            assert_eq!(s.sample(1.5, 0.0), 0.0);
        }
        let dome = &Stamp::builtins()[0];
        assert!(dome.sample(0.0, 0.0) > 0.9);
        let b = Stamp::builtins();
        let (mountain, volcano) = (b.iter().find(|s| s.name == "Mountain").unwrap(), b.iter().find(|s| s.name == "Volcano").unwrap());
        assert!(mountain.pro && volcano.pro && !b[0].pro);
        assert!(mountain.sample(0.0, 0.0) > 0.8, "mountain peaks at the centre");
        assert!(volcano.sample(0.0, 0.0) < volcano.sample(0.3, 0.0), "volcano has a caldera");
    }

    #[test]
    fn blend_modes() {
        assert_eq!(StampBlend::Add.change(5.0, 0.0, 3.0), 3.0);
        assert_eq!(StampBlend::RaiseTo.change(5.0, 0.0, 3.0), 0.0, "already above the shape");
        assert_eq!(StampBlend::RaiseTo.change(1.0, 0.0, 3.0), 2.0);
        assert_eq!(StampBlend::LowerTo.change(5.0, 0.0, 3.0), -2.0);
        assert_eq!(StampBlend::LowerTo.change(1.0, 0.0, 3.0), 0.0);
    }

    #[test]
    fn rotation_maps_axes() {
        let p = StampPlacement { x: 10.0, z: 0.0, radius: 5.0, rotation_deg: 90.0, intensity: 1.0 };
        let (u, v) = p.to_stamp(10.0, 5.0);
        assert!((u - 1.0).abs() < 1e-5 && v.abs() < 1e-5, "{u} {v}");
    }
}
