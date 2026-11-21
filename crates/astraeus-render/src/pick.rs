//! CPU ray picking against the triangulated heightfield surface.

use astraeus_core::Heightfield;
use glam::Vec3;

/// Conservative height bounds (relative to the datum) used to clip picking rays.
#[derive(Clone, Copy, Debug)]
pub struct HeightBounds {
    pub lo: f32,
    pub hi: f32,
}

impl HeightBounds {
    pub fn of(field: &Heightfield) -> Self {
        let (lo, hi) = field.min_max();
        Self { lo, hi }
    }
    /// Widens the bounds to include every sample in `rect`.
    pub fn include(&mut self, field: &Heightfield, rect: astraeus_core::Rect) {
        for h in field.read_rect(rect) {
            self.lo = self.lo.min(h);
            self.hi = self.hi.max(h);
        }
    }
}

/// First point where the ray enters the surface from above, in world space.
pub fn pick(field: &Heightfield, bounds: HeightBounds, origin: Vec3, dir: Vec3) -> Option<Vec3> {
    let s = field.spec();
    let half = s.spacing * 0.5;
    let (fw, fl) = s.footprint();
    let oy = s.origin[1];
    let min = Vec3::new(s.origin[0] + half, oy + bounds.lo - 1.0, s.origin[2] + half);
    let max = Vec3::new(s.origin[0] + fw - half, oy + bounds.hi + 1.0, s.origin[2] + fl - half);
    // Slab clip.
    let (mut t0, mut t1) = (0.0f32, f32::INFINITY);
    for a in 0..3 {
        if dir[a].abs() < 1e-12 {
            if origin[a] < min[a] || origin[a] > max[a] {
                return None;
            }
        } else {
            let (ta, tb) = ((min[a] - origin[a]) / dir[a], (max[a] - origin[a]) / dir[a]);
            t0 = t0.max(ta.min(tb));
            t1 = t1.min(ta.max(tb));
        }
    }
    if t0 > t1 {
        return None;
    }
    let f = |t: f32| {
        let p = origin + dir * t;
        field.surface_height(p.x, p.z).map(|h| p.y - (oy + h))
    };
    let step_len = s.spacing * 0.35;
    let steps = (((t1 - t0) / step_len).ceil() as usize).clamp(1, 200_000);
    let dt = (t1 - t0) / steps as f32;
    let mut prev_t = t0;
    let mut prev = f(t0);
    for k in 1..=steps {
        let t = t0 + dt * k as f32;
        let cur = f(t);
        if let (Some(a), Some(b)) = (prev, cur)
            && a >= 0.0 && b <= 0.0 {
                let (mut lo, mut hi) = (prev_t, t);
                for _ in 0..30 {
                    let mid = 0.5 * (lo + hi);
                    match f(mid) {
                        Some(v) if v > 0.0 => lo = mid,
                        _ => hi = mid,
                    }
                }
                return Some(origin + dir * hi);
            }
        prev_t = t;
        prev = cur;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use astraeus_core::{TerrainSpec, heightfield::asymmetric_fixture};

    #[test]
    fn picks_surface_accurately() {
        let f = asymmetric_fixture(TerrainSpec::from_footprint(512.0, 256.0, 4.0).unwrap()).unwrap();
        let b = HeightBounds::of(&f);
        for (x, z) in [(-200.0, -100.0), (13.3, 7.7), (240.0, 120.0)] {
            let eye = Vec3::new(x + 300.0, 900.0, z + 250.0);
            let target = Vec3::new(x, f.surface_height(x, z).unwrap(), z);
            let hit = pick(&f, b, eye, (target - eye).normalize()).expect("hit");
            assert!((hit - target).length() < 0.01, "{hit} vs {target}");
        }
        assert!(pick(&f, b, Vec3::new(0.0, 500.0, 0.0), Vec3::Y).is_none(), "looking up misses");
        assert!(pick(&f, b, Vec3::new(5000.0, 500.0, 0.0), Vec3::NEG_Y).is_none(), "outside footprint");
    }
}
