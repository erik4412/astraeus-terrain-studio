//! Editable road and river splines, evaluated as terrain modifiers on top of
//! the layer stack (document order). Control points carry world X/Z and an
//! elevation Y relative to the terrain datum.
//!
//! Curve: Catmull-Rom through the control points, sampled every ~2 studs.
//!
//! Road cross-section at distance d from the centreline, with profile
//! elevation y (interpolated along the curve):
//!   w = 1 for d ≤ width/2; w = 1 − smoothstep((d − width/2) / shoulder) across the shoulder.
//!   h' = h + (y − h) · w · (1 − protection)        (cut and fill to the road grade)
//!
//! River (points ordered upstream → downstream, y = water surface):
//!   bed(d) = y − depth · (1 − (d / (width/2))²) inside the channel;
//!   banks fade the target from y to the terrain across `bank`.
//!   h' = h + min(0, target − h) · w · (1 − protection)   (rivers only carve)
//!   The water surface is preview geometry only; it never changes heights.

use serde::{Deserialize, Serialize};

use crate::heightfield::{Rect, TerrainSpec};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ControlPoint {
    pub x: f32,
    pub z: f32,
    pub y: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoadParams {
    pub width: f32,
    pub shoulder: f32,
    /// Grades above this are flagged, percent.
    pub max_grade_pct: f32,
    /// Bends tighter than this radius are flagged, studs.
    pub min_radius: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RiverParams {
    pub width: f32,
    pub depth: f32,
    pub bank: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum SplineKind {
    Road(RoadParams),
    River(RiverParams),
}

impl SplineKind {
    pub fn default_road() -> Self {
        SplineKind::Road(RoadParams { width: 16.0, shoulder: 12.0, max_grade_pct: 12.0, min_radius: 40.0 })
    }
    pub fn default_river() -> Self {
        SplineKind::River(RiverParams { width: 24.0, depth: 6.0, bank: 16.0 })
    }
    pub fn label(&self) -> &'static str {
        match self {
            SplineKind::Road(_) => "Road",
            SplineKind::River(_) => "River",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Spline {
    pub id: u64,
    pub name: String,
    pub kind: SplineKind,
    pub points: Vec<ControlPoint>,
    pub enabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum IssueKind {
    SteepGrade,
    TightBend,
    Uphill,
}

#[derive(Clone, Debug, Default)]
pub struct Diagnostics {
    /// Polyline segment indices with an issue.
    pub issues: Vec<(usize, IssueKind)>,
    pub max_grade_pct: f32,
    pub min_radius: f32,
    pub length: f32,
}

pub const SAMPLE_STEP: f32 = 2.0;

impl Spline {
    pub fn validate(&self) -> Result<(), String> {
        let ok = |v: f32| v.is_finite() && v.abs() <= crate::heightfield::MAX_ABS_COORD;
        if self.points.iter().any(|p| !ok(p.x) || !ok(p.y) || !ok(p.z)) {
            return Err("control point coordinates must be finite".into());
        }
        let (a, b) = match self.kind {
            SplineKind::Road(r) => (r.width, r.shoulder),
            SplineKind::River(r) => (r.width, r.bank),
        };
        if !(a.is_finite() && a > 0.0 && a <= 4096.0 && b.is_finite() && (0.0..=4096.0).contains(&b)) {
            return Err("width must be 0–4096 studs and falloff 0–4096 studs".into());
        }
        if let SplineKind::River(r) = self.kind {
            if !(r.depth.is_finite() && (0.0..=1000.0).contains(&r.depth)) {
                return Err("river depth must be 0–1000 studs".into());
            }
        }
        Ok(())
    }

    /// Distance from the centreline beyond which the spline has no effect.
    pub fn influence_radius(&self) -> f32 {
        match self.kind {
            SplineKind::Road(r) => r.width * 0.5 + r.shoulder,
            SplineKind::River(r) => r.width * 0.5 + r.bank,
        }
    }

    /// Sampled centreline (x, z, y).
    pub fn polyline(&self) -> Vec<[f32; 3]> {
        let p = &self.points;
        match p.len() {
            0 => return vec![],
            1 => return vec![[p[0].x, p[0].z, p[0].y]],
            _ => {}
        }
        let v = |k: isize| {
            let q = p[k.clamp(0, p.len() as isize - 1) as usize];
            [q.x, q.z, q.y]
        };
        let mut out = vec![v(0)];
        for s in 0..p.len() - 1 {
            let (p0, p1, p2, p3) = (v(s as isize - 1), v(s as isize), v(s as isize + 1), v(s as isize + 2));
            let len = ((p2[0] - p1[0]).powi(2) + (p2[1] - p1[1]).powi(2)).sqrt();
            let n = ((len / SAMPLE_STEP).ceil() as usize).clamp(1, 4000);
            for k in 1..=n {
                let t = k as f32 / n as f32;
                let (t2, t3) = (t * t, t * t * t);
                let mut q = [0.0; 3];
                for a in 0..3 {
                    q[a] = 0.5
                        * (2.0 * p1[a]
                            + (-p0[a] + p2[a]) * t
                            + (2.0 * p0[a] - 5.0 * p1[a] + 4.0 * p2[a] - p3[a]) * t2
                            + (-p0[a] + 3.0 * p1[a] - 3.0 * p2[a] + p3[a]) * t3);
                }
                // The elevation profile is linear between control points, so it never overshoots.
                q[2] = p1[2] + (p2[2] - p1[2]) * t;
                out.push(q);
            }
        }
        out
    }

    /// Affected sample rectangle (None if the spline has fewer than 2 points).
    pub fn bounds(&self, spec: &TerrainSpec) -> Option<Rect> {
        if self.points.len() < 2 {
            return None;
        }
        let pl = self.polyline();
        let r = self.influence_radius() + spec.spacing;
        let (mut x0, mut z0, mut x1, mut z1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for q in &pl {
            x0 = x0.min(q[0]);
            x1 = x1.max(q[0]);
            z0 = z0.min(q[1]);
            z1 = z1.max(q[1]);
        }
        Some(world_rect(spec, x0 - r, z0 - r, x1 + r, z1 + r))
    }

    /// Applies the modifier to `heights` (row-major over `rect`); `protect` covers the same rect.
    pub fn apply(&self, spec: &TerrainSpec, rect: Rect, heights: &mut [f32], protect: &[f32], polyline: &[[f32; 3]]) {
        if polyline.len() < 2 || rect.is_empty() {
            return;
        }
        let w = rect.width() as usize;
        let n = w * rect.height() as usize;
        let mut best_d = vec![f32::INFINITY; n];
        let mut best_y = vec![0.0f32; n];
        let reach = self.influence_radius();
        for s in polyline.windows(2) {
            let (a, b) = (s[0], s[1]);
            let sr = world_rect(
                spec,
                a[0].min(b[0]) - reach,
                a[1].min(b[1]) - reach,
                a[0].max(b[0]) + reach,
                a[1].max(b[1]) + reach,
            )
            .intersect(rect);
            if sr.is_empty() {
                continue;
            }
            let (ex, ez) = (b[0] - a[0], b[1] - a[1]);
            let l2 = ex * ex + ez * ez;
            for j in sr.y0..sr.y1 {
                for i in sr.x0..sr.x1 {
                    let (x, z) = spec.sample_xz(i, j);
                    let t = if l2 > 0.0 { (((x - a[0]) * ex + (z - a[1]) * ez) / l2).clamp(0.0, 1.0) } else { 0.0 };
                    let (px, pz) = (a[0] + ex * t, a[1] + ez * t);
                    let d = ((x - px).powi(2) + (z - pz).powi(2)).sqrt();
                    let k = (j - rect.y0) as usize * w + (i - rect.x0) as usize;
                    if d < best_d[k] {
                        best_d[k] = d;
                        best_y[k] = a[2] + (b[2] - a[2]) * t;
                    }
                }
            }
        }
        for k in 0..n {
            let d = best_d[k];
            if d > reach {
                continue;
            }
            let keep = 1.0 - protect[k].clamp(0.0, 1.0);
            let h = heights[k];
            let y = best_y[k];
            match self.kind {
                SplineKind::Road(r) => {
                    let hw = r.width * 0.5;
                    let wgt = if d <= hw { 1.0 } else { 1.0 - smoothstep((d - hw) / r.shoulder.max(1e-3)) };
                    heights[k] = h + (y - h) * wgt * keep;
                }
                SplineKind::River(r) => {
                    let hw = r.width * 0.5;
                    let (target, wgt) = if d <= hw {
                        (y - r.depth * (1.0 - (d / hw).powi(2)), 1.0)
                    } else {
                        (y, 1.0 - smoothstep((d - hw) / r.bank.max(1e-3)))
                    };
                    heights[k] = h + (target - h).min(0.0) * wgt * keep;
                }
            }
        }
    }

    pub fn diagnostics(&self) -> Diagnostics {
        let pl = self.polyline();
        let mut d = Diagnostics { min_radius: f32::INFINITY, ..Default::default() };
        for (s, w) in pl.windows(2).enumerate() {
            let run = ((w[1][0] - w[0][0]).powi(2) + (w[1][1] - w[0][1]).powi(2)).sqrt();
            d.length += run;
            let rise = w[1][2] - w[0][2];
            if run > 1e-3 {
                let g = rise.abs() / run * 100.0;
                d.max_grade_pct = d.max_grade_pct.max(g);
                if let SplineKind::Road(r) = self.kind {
                    if g > r.max_grade_pct {
                        d.issues.push((s, IssueKind::SteepGrade));
                    }
                }
            }
            if matches!(self.kind, SplineKind::River(_)) && rise > 1e-3 {
                d.issues.push((s, IssueKind::Uphill));
            }
        }
        // Turning radius from the circumcircle of points ~4 samples apart.
        let gap = 4;
        if pl.len() > 2 * gap {
            for k in gap..pl.len() - gap {
                let (a, b, c) = (pl[k - gap], pl[k], pl[k + gap]);
                let r = circumradius([a[0], a[1]], [b[0], b[1]], [c[0], c[1]]);
                d.min_radius = d.min_radius.min(r);
                if let SplineKind::Road(rp) = self.kind {
                    if r < rp.min_radius {
                        d.issues.push((k, IssueKind::TightBend));
                    }
                }
            }
        }
        d
    }
}

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn circumradius(a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> f32 {
    let ab = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
    let bc = ((c[0] - b[0]).powi(2) + (c[1] - b[1]).powi(2)).sqrt();
    let ca = ((a[0] - c[0]).powi(2) + (a[1] - c[1]).powi(2)).sqrt();
    let area2 = ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).abs();
    if area2 < 1e-6 { f32::INFINITY } else { ab * bc * ca / (2.0 * area2) }
}

/// Sample rectangle covering world [x0, x1] × [z0, z1], clamped to the terrain.
pub fn world_rect(spec: &TerrainSpec, x0: f32, z0: f32, x1: f32, z1: f32) -> Rect {
    let (gx0, gz0) = spec.world_to_grid(x0, z0);
    let (gx1, gz1) = spec.world_to_grid(x1, z1);
    let c = |g: f32, n: u32| g.clamp(0.0, n as f32) as u32;
    Rect {
        x0: c(gx0.floor(), spec.columns),
        y0: c(gz0.floor(), spec.rows),
        x1: c(gx1.ceil() + 1.0, spec.columns),
        y1: c(gz1.ceil() + 1.0, spec.rows),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> TerrainSpec {
        TerrainSpec::from_footprint(256.0, 256.0, 4.0).unwrap()
    }

    #[test]
    fn road_grades_to_profile_and_respects_protection() {
        let s = spec();
        let road = Spline {
            id: 1,
            name: "r".into(),
            kind: SplineKind::Road(RoadParams { width: 16.0, shoulder: 8.0, max_grade_pct: 5.0, min_radius: 20.0 }),
            points: vec![ControlPoint { x: -100.0, z: 0.0, y: 10.0 }, ControlPoint { x: 100.0, z: 0.0, y: 30.0 }],
            enabled: true,
        };
        let rect = s.full_rect();
        let n = (s.columns * s.rows) as usize;
        let mut h = vec![0.0f32; n];
        let mut protect = vec![0.0f32; n];
        // Protect the samples around x≈60.
        for j in 0..s.rows {
            for i in 0..s.columns {
                if (s.sample_xz(i, j).0 - 60.0).abs() < 3.0 {
                    protect[(j * s.columns + i) as usize] = 1.0;
                }
            }
        }
        road.apply(&s, rect, &mut h, &protect, &road.polyline());
        let at = |x: f32, z: f32| {
            let (gx, gz) = s.world_to_grid(x, z);
            h[(gz.round() as u32 * s.columns + gx.round() as u32) as usize]
        };
        assert!((at(-2.0, 2.0) - 20.0).abs() < 0.6, "mid-road elevation {}", at(-2.0, 2.0));
        assert_eq!(at(-2.0, 50.0), 0.0, "outside influence unchanged");
        assert_eq!(at(62.0, 2.0), 0.0, "protected sample unchanged");
        let d = road.diagnostics();
        assert!(d.max_grade_pct > 9.0 && d.issues.iter().any(|i| i.1 == IssueKind::SteepGrade));
        assert!((d.length - 200.0).abs() < 1.0);
    }

    #[test]
    fn river_carves_only_and_flags_uphill() {
        let s = spec();
        let river = Spline {
            id: 2,
            name: "w".into(),
            kind: SplineKind::River(RiverParams { width: 20.0, depth: 5.0, bank: 8.0 }),
            points: vec![ControlPoint { x: 0.0, z: -100.0, y: 20.0 }, ControlPoint { x: 0.0, z: 100.0, y: 25.0 }],
            enabled: true,
        };
        let n = (s.columns * s.rows) as usize;
        let mut h = vec![5.0f32; n];
        river.apply(&s, s.full_rect(), &mut h, &vec![0.0; n], &river.polyline());
        assert!(h.iter().all(|v| *v <= 5.0), "river never raises terrain");
        assert!(river.diagnostics().issues.iter().any(|i| i.1 == IssueKind::Uphill));
        let mut h2 = vec![40.0f32; n];
        river.apply(&s, s.full_rect(), &mut h2, &vec![0.0; n], &river.polyline());
        assert!(h2.iter().cloned().fold(f32::MAX, f32::min) < 20.0, "channel carved below water surface");
    }
}
