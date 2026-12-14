//! Seeded, deterministic 2D gradient noise and fractal sums.
//! Same seed and parameters give bit-identical results on every run.

use serde::{Deserialize, Serialize};

#[inline]
fn hash(x: i32, y: i32, seed: u32) -> u32 {
    let mut h = seed ^ 0x9E37_79B9;
    h = (h ^ x as u32).wrapping_mul(0x85EB_CA6B);
    h = (h ^ y as u32).wrapping_mul(0xC2B2_AE35);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^ (h >> 13)
}

#[inline]
fn grad(h: u32, dx: f32, dy: f32) -> f32 {
    // 8 unit-ish directions.
    match h & 7 {
        0 => dx + dy,
        1 => dx - dy,
        2 => -dx + dy,
        3 => -dx - dy,
        4 => dx * std::f32::consts::SQRT_2,
        5 => -dx * std::f32::consts::SQRT_2,
        6 => dy * std::f32::consts::SQRT_2,
        _ => -dy * std::f32::consts::SQRT_2,
    }
}

#[inline]
fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// Gradient noise in roughly [-1, 1].
// The 0.7071 scale is part of the recorded noise definition; changing it would alter regenerated layers.
#[allow(clippy::approx_constant)]
pub fn perlin(x: f32, y: f32, seed: u32) -> f32 {
    let (xi, yi) = (x.floor(), y.floor());
    let (fx, fy) = (x - xi, y - yi);
    let (xi, yi) = (xi as i32, yi as i32);
    let n00 = grad(hash(xi, yi, seed), fx, fy);
    let n10 = grad(hash(xi + 1, yi, seed), fx - 1.0, fy);
    let n01 = grad(hash(xi, yi + 1, seed), fx, fy - 1.0);
    let n11 = grad(hash(xi + 1, yi + 1, seed), fx - 1.0, fy - 1.0);
    let (u, v) = (fade(fx), fade(fy));
    let a = n00 + u * (n10 - n00);
    let b = n01 + u * (n11 - n01);
    ((a + v * (b - a)) * 0.7071).clamp(-1.0, 1.0)
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct NoiseParams {
    pub seed: u32,
    /// Size of the largest features, studs.
    pub feature_size: f32,
    /// Peak height contribution, studs.
    pub amplitude: f32,
    pub octaves: u32,
    /// Amplitude multiplier per octave.
    pub persistence: f32,
    /// Frequency multiplier per octave.
    pub lacunarity: f32,
    /// Ridged (1 - |n|) instead of plain fractal noise.
    pub ridged: bool,
    /// Tileable (F54): `[origin x, origin z, width, length]` of the footprint; the noise repeats with that period,
    /// so opposite edges match. None = ordinary noise.
    #[serde(default)]
    pub tile: Option<[f32; 4]>,
}

impl Default for NoiseParams {
    fn default() -> Self {
        Self { seed: 1, feature_size: 400.0, amplitude: 60.0, octaves: 5, persistence: 0.5, lacunarity: 2.0, ridged: false, tile: None }
    }
}

impl NoiseParams {
    pub fn validate(&self) -> Result<(), String> {
        if !(self.feature_size.is_finite() && self.feature_size >= 1.0) {
            return Err("feature size must be at least 1 stud".into());
        }
        if !(self.amplitude.is_finite() && self.amplitude.abs() <= 1.0e5) {
            return Err("amplitude must be finite and within ±100000 studs".into());
        }
        if !(1..=12).contains(&self.octaves) {
            return Err("octaves must be 1–12".into());
        }
        if !(0.0..=1.0).contains(&self.persistence) || !(1.0..=4.0).contains(&self.lacunarity) {
            return Err("persistence must be 0–1 and lacunarity 1–4".into());
        }
        Ok(())
    }

    /// Normalised fractal value in [-1, 1] at world (x, z). Tileable noise blends the value with copies shifted by
    /// one period: `F = Σ wᵢ·n(x − a·W, z − b·H)` with bilinear weights in the footprint, so F(x0) = F(x0 + W).
    pub fn sample(&self, x: f32, z: f32) -> f32 {
        let Some([x0, z0, w, h]) = self.tile.filter(|t| t[2] > 0.0 && t[3] > 0.0) else { return self.fractal(x, z) };
        let u = ((x - x0) / w).clamp(0.0, 1.0);
        let v = ((z - z0) / h).clamp(0.0, 1.0);
        let (a, b, c, d) = (self.fractal(x, z), self.fractal(x - w, z), self.fractal(x, z - h), self.fractal(x - w, z - h));
        let top = a * (1.0 - u) + b * u;
        let bottom = c * (1.0 - u) + d * u;
        // Blending lowers the contrast in the middle; rescale by the RMS of the bilinear weights to keep amplitude.
        let rms = (((1.0 - u).powi(2) + u * u) * ((1.0 - v).powi(2) + v * v)).sqrt().max(0.5);
        (top * (1.0 - v) + bottom * v) / rms
    }

    fn fractal(&self, x: f32, z: f32) -> f32 {
        let mut f = 1.0 / self.feature_size;
        let mut a = 1.0;
        let (mut sum, mut norm) = (0.0, 0.0);
        for o in 0..self.octaves {
            let s = self.seed.wrapping_add(o.wrapping_mul(0x632B_E5AB));
            let n = perlin(x * f, z * f, s);
            sum += a * if self.ridged { 1.0 - 2.0 * n.abs() } else { n };
            norm += a;
            a *= self.persistence;
            f *= self.lacunarity;
        }
        if norm > 0.0 { sum / norm } else { 0.0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tileable_noise_matches_across_opposite_edges() {
        let p = NoiseParams { feature_size: 64.0, tile: Some([-128.0, -64.0, 256.0, 128.0]), ..Default::default() };
        for t in [0.0f32, 13.0, 77.0, 120.0] {
            assert!((p.sample(-128.0, -64.0 + t) - p.sample(128.0, -64.0 + t)).abs() < 1e-4, "left = right at z {t}");
            assert!((p.sample(-128.0 + t, -64.0) - p.sample(-128.0 + t, 64.0)).abs() < 1e-4, "front = back at x {t}");
        }
        let plain = NoiseParams { tile: None, ..p };
        // Off the lattice (Perlin is 0 on lattice points), one period apart.
        assert!((plain.sample(-100.3, 7.7) - plain.sample(155.7, 7.7)).abs() > 1e-3, "ordinary noise does not repeat");
    }

    #[test]
    fn deterministic_and_bounded() {
        let p = NoiseParams::default();
        let a: Vec<f32> = (0..500).map(|k| p.sample(k as f32 * 7.3, k as f32 * -3.1)).collect();
        let b: Vec<f32> = (0..500).map(|k| p.sample(k as f32 * 7.3, k as f32 * -3.1)).collect();
        assert_eq!(a, b);
        assert!(a.iter().all(|v| (-1.0..=1.0).contains(v)));
        let other = NoiseParams { seed: 2, ..p };
        assert_ne!(a[10], other.sample(73.0, -31.0));
        let spread = a.iter().cloned().fold(f32::MIN, f32::max) - a.iter().cloned().fold(f32::MAX, f32::min);
        assert!(spread > 0.3, "noise has variation ({spread})");
    }
}
