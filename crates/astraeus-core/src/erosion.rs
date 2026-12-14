//! Thermal and hydraulic erosion on a contiguous height raster.
//!
//! Both work on a copy of the composite heights and leave the caller to turn
//! the difference into a layer. `weight` (0..1 per sample) scales every
//! transfer touching a sample, so a weight of 0 (fully protected or outside
//! the selection) leaves that sample bit-identical.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThermalParams {
    pub iterations: u32,
    /// Slopes steeper than this angle shed material, degrees.
    pub talus_deg: f32,
    /// Fraction of the excess moved per iteration (0..0.5).
    pub strength: f32,
}

impl Default for ThermalParams {
    fn default() -> Self {
        Self { iterations: 60, talus_deg: 35.0, strength: 0.4 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct HydraulicParams {
    pub seed: u32,
    pub droplets: u32,
    pub inertia: f32,
    pub capacity: f32,
    pub erode_rate: f32,
    pub deposit_rate: f32,
    pub evaporation: f32,
    pub max_steps: u32,
    /// Erosion brush radius, samples.
    pub radius: u32,
}

impl Default for HydraulicParams {
    fn default() -> Self {
        Self {
            seed: 7,
            droplets: 60_000,
            inertia: 0.05,
            capacity: 4.0,
            erode_rate: 0.3,
            deposit_rate: 0.3,
            evaporation: 0.02,
            max_steps: 48,
            radius: 2,
        }
    }
}

pub struct Cancelled;

/// Progress is reported in thousandths (0..=1000).
pub struct Progress<'a> {
    pub value: &'a AtomicU32,
    pub cancel: &'a AtomicBool,
}

impl Progress<'_> {
    fn set(&self, done: u64, total: u64) -> Result<(), Cancelled> {
        self.value.store(((done * 1000) / total.max(1)) as u32, Ordering::Relaxed);
        if self.cancel.load(Ordering::Relaxed) { Err(Cancelled) } else { Ok(()) }
    }
}

pub fn thermal(
    h: &mut [f32],
    cols: usize,
    rows: usize,
    spacing: f32,
    p: &ThermalParams,
    weight: &[f32],
    progress: &Progress,
) -> Result<(), Cancelled> {
    let talus = p.talus_deg.to_radians().tan() * spacing;
    let strength = p.strength.clamp(0.0, 0.5);
    let mut delta = vec![0.0f32; h.len()];
    const N: [(i32, i32); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];
    for it in 0..p.iterations {
        delta.iter_mut().for_each(|d| *d = 0.0);
        for j in 0..rows {
            for i in 0..cols {
                let k = j * cols + i;
                if weight[k] <= 0.0 {
                    continue;
                }
                let mut excess = [0.0f32; 4];
                let mut total = 0.0;
                let mut maxe = 0.0f32;
                for (n, (di, dj)) in N.iter().enumerate() {
                    let (ni, nj) = (i as i32 + di, j as i32 + dj);
                    if ni < 0 || nj < 0 || ni >= cols as i32 || nj >= rows as i32 {
                        continue;
                    }
                    let nk = nj as usize * cols + ni as usize;
                    let e = h[k] - h[nk] - talus;
                    if e > 0.0 && weight[nk] > 0.0 {
                        excess[n] = e * weight[nk];
                        total += excess[n];
                        maxe = maxe.max(e);
                    }
                }
                if total <= 0.0 {
                    continue;
                }
                let moved = strength * maxe * 0.5 * weight[k];
                delta[k] -= moved;
                for (n, (di, dj)) in N.iter().enumerate() {
                    if excess[n] > 0.0 {
                        let nk = (j as i32 + dj) as usize * cols + (i as i32 + di) as usize;
                        delta[nk] += moved * excess[n] / total;
                    }
                }
            }
        }
        for (v, d) in h.iter_mut().zip(&delta) {
            *v += d;
        }
        progress.set(it as u64 + 1, p.iterations as u64)?;
    }
    Ok(())
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// Particle (droplet) hydraulic erosion, after Beyer (2015). Heights are
/// processed in sample units (height / spacing) so results scale with resolution.
pub fn hydraulic(
    h: &mut [f32],
    cols: usize,
    rows: usize,
    spacing: f32,
    p: &HydraulicParams,
    weight: &[f32],
    progress: &Progress,
) -> Result<(), Cancelled> {
    if cols < 4 || rows < 4 {
        return Ok(());
    }
    let inv = 1.0 / spacing;
    for v in h.iter_mut() {
        *v *= inv;
    }
    // Erosion brush offsets and weights.
    let r = p.radius.max(1) as i32;
    let mut brush: Vec<(i32, i32, f32)> = Vec::new();
    for dj in -r..=r {
        for di in -r..=r {
            let d = ((di * di + dj * dj) as f32).sqrt();
            if d <= r as f32 {
                brush.push((di, dj, 1.0 - d / r as f32 + 1e-3));
            }
        }
    }
    let bsum: f32 = brush.iter().map(|b| b.2).sum();
    for b in &mut brush {
        b.2 /= bsum;
    }
    let mut rng = Rng((p.seed as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15).wrapping_add(1));
    let gradient = |h: &[f32], x: f32, y: f32| -> (f32, f32, f32) {
        let (ix, iy) = (x as usize, y as usize);
        let (u, v) = (x - ix as f32, y - iy as f32);
        let k = iy * cols + ix;
        let (a, b, c, d) = (h[k], h[k + 1], h[k + cols], h[k + cols + 1]);
        let gx = (b - a) * (1.0 - v) + (d - c) * v;
        let gy = (c - a) * (1.0 - u) + (d - b) * u;
        (a * (1.0 - u) * (1.0 - v) + b * u * (1.0 - v) + c * (1.0 - u) * v + d * u * v, gx, gy)
    };
    let chunk = (p.droplets / 100).max(1);
    for n in 0..p.droplets {
        let (mut x, mut y) = (rng.next() * (cols - 2) as f32, rng.next() * (rows - 2) as f32);
        let (mut dx, mut dy, mut speed, mut water, mut sediment) = (0.0f32, 0.0f32, 1.0f32, 1.0f32, 0.0f32);
        for _ in 0..p.max_steps {
            let (ix, iy) = (x as usize, y as usize);
            let (u, v) = (x - ix as f32, y - iy as f32);
            let (hh, gx, gy) = gradient(h, x, y);
            dx = dx * p.inertia - gx * (1.0 - p.inertia);
            dy = dy * p.inertia - gy * (1.0 - p.inertia);
            let len = (dx * dx + dy * dy).sqrt();
            if len < 1e-6 {
                break;
            }
            dx /= len;
            dy /= len;
            let (nx, ny) = (x + dx, y + dy);
            if nx < 0.0 || ny < 0.0 || nx >= (cols - 1) as f32 || ny >= (rows - 1) as f32 {
                break;
            }
            let (nh, _, _) = gradient(h, nx, ny);
            let dh = nh - hh;
            let cap = (-dh).max(0.01) * speed * water * p.capacity;
            let k = iy * cols + ix;
            if sediment > cap || dh > 0.0 {
                let amount = if dh > 0.0 { dh.min(sediment) } else { (sediment - cap) * p.deposit_rate };
                sediment -= amount;
                let cells = [(k, (1.0 - u) * (1.0 - v)), (k + 1, u * (1.0 - v)), (k + cols, (1.0 - u) * v), (k + cols + 1, u * v)];
                for (c, w) in cells {
                    h[c] += amount * w * weight[c];
                }
            } else {
                let amount = ((cap - sediment) * p.erode_rate).min(-dh);
                for &(bi, bj, w) in &brush {
                    let (ci, cj) = (ix as i32 + bi, iy as i32 + bj);
                    if ci < 0 || cj < 0 || ci >= cols as i32 || cj >= rows as i32 {
                        continue;
                    }
                    let c = cj as usize * cols + ci as usize;
                    // Never below where the water goes next: heights here have no floor, so without this
                    // limit every hollow deepened without bound (−6900 studs on 260-stud hills).
                    let take = (amount * w * weight[c]).min((h[c] - nh).max(0.0));
                    h[c] -= take;
                    sediment += take;
                }
            }
            // Downhill gains speed, uphill loses it (Beyer 2015). With |dh| a droplet trapped in a hollow sped up
            // on every bounce and dug the hollow deeper without bound.
            speed = (speed * speed - dh).max(0.0).sqrt();
            water *= 1.0 - p.evaporation;
            x = nx;
            y = ny;
        }
        if n % chunk == 0 {
            progress.set(n as u64, p.droplets as u64)?;
        }
    }
    for v in h.iter_mut() {
        *v *= spacing;
    }
    progress.set(1, 1)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cone(n: usize) -> Vec<f32> {
        (0..n * n)
            .map(|k| {
                let (i, j) = ((k % n) as f32 - n as f32 / 2.0, (k / n) as f32 - n as f32 / 2.0);
                (60.0 - (i * i + j * j).sqrt() * 4.0).max(0.0) * 4.0
            })
            .collect()
    }

    #[test]
    fn thermal_reduces_steep_slopes_and_respects_protection() {
        let n = 48;
        let mut h = cone(n);
        let orig = h.clone();
        let mut w = vec![1.0; n * n];
        for j in 0..10 {
            for i in 0..n {
                w[j * n + i] = 0.0;
            }
        }
        let (v, c) = (AtomicU32::new(0), AtomicBool::new(false));
        thermal(&mut h, n, n, 4.0, &ThermalParams::default(), &w, &Progress { value: &v, cancel: &c }).ok().unwrap();
        let steep = |h: &[f32]| (0..n - 1).map(|i| (h[24 * n + i + 1] - h[24 * n + i]).abs()).fold(0.0, f32::max);
        assert!(steep(&h) < steep(&orig), "{} vs {}", steep(&h), steep(&orig));
        for k in 0..10 * n {
            assert_eq!(h[k].to_bits(), orig[k].to_bits(), "protected sample {k} changed");
        }
        let total = |h: &[f32]| h.iter().map(|v| *v as f64).sum::<f64>();
        assert!((total(&h) - total(&orig)).abs() < 1e-2 * total(&orig), "mass approximately conserved");
        assert_eq!(v.load(Ordering::Relaxed), 1000);
    }

    #[test]
    fn hydraulic_is_deterministic_and_cancellable() {
        let n = 48;
        let w = vec![1.0; n * n];
        let run = |cancel: bool| {
            let mut h = cone(n);
            let (v, c) = (AtomicU32::new(0), AtomicBool::new(cancel));
            let p = HydraulicParams { droplets: 3000, ..Default::default() };
            let r = hydraulic(&mut h, n, n, 4.0, &p, &w, &Progress { value: &v, cancel: &c });
            (h, r.is_ok())
        };
        let (a, ok) = run(false);
        let (b, _) = run(false);
        assert!(ok);
        assert_eq!(a, b);
        assert_ne!(a, cone(n), "erosion changed the terrain");
        assert!(a.iter().all(|v| v.is_finite()));
        assert!(!run(true).1, "cancel stops the run");
    }

    #[test]
    fn hydraulic_never_digs_runaway_pits() {
        // A droplet trapped in a hollow used to gain speed both ways and deepen it without bound (−6900 studs on 260-stud hills).
        let (n, s) = (256usize, 4.0f32);
        let np = crate::noise::NoiseParams { seed: 11, feature_size: 1100.0, amplitude: 260.0, octaves: 7, persistence: 0.48, ..Default::default() };
        let orig: Vec<f32> = (0..n * n).map(|k| np.amplitude * np.sample((k % n) as f32 * s, (k / n) as f32 * s)).collect();
        let (lo, hi) = orig.iter().fold((f32::MAX, f32::MIN), |(a, b), &v| (a.min(v), b.max(v)));
        let mut h = orig.clone();
        let (v, c) = (AtomicU32::new(0), AtomicBool::new(false));
        let p = HydraulicParams { droplets: 120_000, ..Default::default() };
        hydraulic(&mut h, n, n, s, &p, &vec![1.0; n * n], &Progress { value: &v, cancel: &c }).ok().unwrap();
        let deepest = orig.iter().zip(&h).map(|(a, b)| a - b).fold(0.0f32, f32::max);
        assert!(h.iter().all(|v| v.is_finite()));
        assert!(deepest < 0.25 * (hi - lo), "deepest cut {deepest} studs on a {lo}..{hi} terrain");
        assert!(deepest > 0.1, "erosion did something");
    }
}
