//! Walkable-route check (F8, Free): A* over the sample grid (8 neighbours) where every step's slope
//! (rise over horizontal run) is at most `tan(max_slope_deg)`. Cost = 3D step length, so the route found is the
//! shortest walkable one on the grid. Read-only: never changes terrain.

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use crate::heightfield::TerrainSpec;

#[derive(Clone, Copy, PartialEq)]
struct Open {
    f: f32,
    node: u32,
}

impl Eq for Open {}
impl Ord for Open {
    fn cmp(&self, o: &Self) -> Ordering {
        o.f.total_cmp(&self.f).then_with(|| o.node.cmp(&self.node)) // min-heap on f
    }
}
impl PartialOrd for Open {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

/// The route from sample `from` to sample `to` (both included), or `None` when no walkable route exists.
/// `heights` are row-major `columns × rows`.
pub fn find_route(spec: &TerrainSpec, heights: &[f32], from: (u32, u32), to: (u32, u32), max_slope_deg: f32) -> Option<Vec<(u32, u32)>> {
    let (c, r) = (spec.columns as i64, spec.rows as i64);
    if heights.len() != (c * r) as usize || from.0 as i64 >= c || from.1 as i64 >= r || to.0 as i64 >= c || to.1 as i64 >= r {
        return None;
    }
    let max_tan = max_slope_deg.clamp(0.0, 89.9).to_radians().tan();
    let sp = spec.spacing;
    let idx = |i: i64, j: i64| (j * c + i) as usize;
    let goal = idx(to.0 as i64, to.1 as i64);
    let (gi, gj) = (to.0 as f32, to.1 as f32);
    let h = |n: usize| {
        let (i, j) = ((n as i64 % c) as f32, (n as i64 / c) as f32);
        let (dx, dz) = ((i - gi).abs(), (j - gj).abs());
        (dx.max(dz) + (std::f32::consts::SQRT_2 - 1.0) * dx.min(dz)) * sp // octile distance: admissible
    };
    let mut g = vec![f32::INFINITY; heights.len()];
    let mut parent = vec![u32::MAX; heights.len()];
    let start = idx(from.0 as i64, from.1 as i64);
    g[start] = 0.0;
    let mut open = BinaryHeap::new();
    open.push(Open { f: h(start), node: start as u32 });
    while let Some(Open { f, node }) = open.pop() {
        let n = node as usize;
        if n == goal {
            let mut path = vec![(to.0, to.1)];
            let mut k = n;
            while k != start {
                k = parent[k] as usize;
                path.push(((k as i64 % c) as u32, (k as i64 / c) as u32));
            }
            path.reverse();
            return Some(path);
        }
        if f > g[n] + h(n) + 1e-3 {
            continue; // stale heap entry
        }
        let (i, j) = (n as i64 % c, n as i64 / c);
        for (di, dj) in [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)] {
            let (ni, nj) = (i + di, j + dj);
            if ni < 0 || nj < 0 || ni >= c || nj >= r {
                continue;
            }
            let m = idx(ni, nj);
            let run = if di != 0 && dj != 0 { std::f32::consts::SQRT_2 * sp } else { sp };
            let rise = heights[m] - heights[n];
            if rise.abs() > max_tan * run {
                continue;
            }
            let ng = g[n] + run.hypot(rise);
            if ng < g[m] {
                g[m] = ng;
                parent[m] = n as u32;
                open.push(Open { f: ng + h(m), node: m as u32 });
            }
        }
    }
    None
}

/// Length in studs (3D) of a route on the grid.
pub fn route_length(spec: &TerrainSpec, heights: &[f32], route: &[(u32, u32)]) -> f32 {
    let at = |p: (u32, u32)| heights[(p.1 * spec.columns + p.0) as usize];
    route
        .windows(2)
        .map(|w| {
            let run = (((w[1].0 as f32 - w[0].0 as f32).powi(2) + (w[1].1 as f32 - w[0].1 as f32).powi(2)).sqrt()) * spec.spacing;
            run.hypot(at(w[1]) - at(w[0]))
        })
        .sum()
}

/// Elevation profile (F92): `n` evenly spaced (distance, surface height) samples from `a` to `b` (world x, z),
/// skipping points off the terrain.
pub fn elevation_profile(comp: &crate::heightfield::Heightfield, a: [f32; 2], b: [f32; 2], n: usize) -> Vec<[f32; 2]> {
    let len = (b[0] - a[0]).hypot(b[1] - a[1]);
    let n = n.max(2);
    (0..n)
        .filter_map(|k| {
            let t = k as f32 / (n - 1) as f32;
            comp.surface_height(a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t).map(|h| [len * t, h])
        })
        .collect()
}

/// Total climb, total descent and the steepest grade (percent) of a profile.
pub fn profile_stats(p: &[[f32; 2]]) -> (f32, f32, f32) {
    p.windows(2).fold((0.0, 0.0, 0.0), |(up, down, g), w| {
        let (run, rise) = (w[1][0] - w[0][0], w[1][1] - w[0][1]);
        let grade = if run > 1e-4 { rise.abs() / run * 100.0 } else { 0.0 };
        (up + rise.max(0.0), down + (-rise).max(0.0), f32::max(g, grade))
    })
}

/// Line of sight (F91): the first point where the terrain rises above the straight line from `a` to `b` (world x,
/// height relative to the datum, z), checked every quarter sample spacing, or `None` when `b` is visible from `a`.
/// The surface is the composite's bilinear surface; points off the terrain do not block.
pub fn line_of_sight(comp: &crate::heightfield::Heightfield, a: [f32; 3], b: [f32; 3]) -> Option<[f32; 3]> {
    let len = (b[0] - a[0]).hypot(b[2] - a[2]);
    let n = ((len / (comp.spec().spacing * 0.25)).ceil() as usize).clamp(1, 1 << 20);
    (1..n).map(|k| k as f32 / n as f32).find_map(|t| {
        let p = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t];
        comp.surface_height(p[0], p[2]).filter(|h| *h > p[1] + 1e-3).map(|h| [p[0], h, p[2]])
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(n: u32) -> TerrainSpec {
        TerrainSpec::from_footprint(n as f32 * 4.0, n as f32 * 4.0, 4.0).unwrap()
    }

    #[test]
    fn flat_route_is_the_straight_diagonal() {
        let s = spec(20);
        let h = vec![0.0; 400];
        let r = find_route(&s, &h, (0, 0), (19, 19), 30.0).unwrap();
        assert_eq!(r.len(), 20, "19 diagonal steps");
        assert!((route_length(&s, &h, &r) - 19.0 * 4.0 * std::f32::consts::SQRT_2).abs() < 1e-3);
    }

    #[test]
    fn a_wall_blocks_and_a_gap_lets_the_route_through() {
        let s = spec(20);
        // A 40-stud cliff along column 10 (one sample wide): every step onto it is far steeper than 45°.
        let mut h: Vec<f32> = (0..400).map(|k| if k % 20 == 10 { 40.0 } else { 0.0 }).collect();
        assert_eq!(find_route(&s, &h, (2, 10), (17, 10), 45.0), None);
        assert!(find_route(&s, &h, (2, 10), (17, 10), 89.0).is_some(), "almost vertical slopes allowed");
        h[15 * 20 + 10] = 0.0; // a gap at row 15
        let r = find_route(&s, &h, (2, 10), (17, 10), 45.0).unwrap();
        assert!(r.contains(&(10, 15)), "goes through the gap");
        assert!(r.windows(2).all(|w| (h[(w[1].1 * 20 + w[1].0) as usize] - h[(w[0].1 * 20 + w[0].0) as usize]).abs() <= 4.0 + 1e-3));
    }

    #[test]
    fn gentle_ramp_is_walkable_only_under_a_steep_enough_limit() {
        let s = spec(10);
        let h: Vec<f32> = (0..100).map(|k| (k % 10) as f32 * 2.0).collect(); // 2 studs per 4: 26.6°
        assert!(find_route(&s, &h, (0, 5), (9, 5), 30.0).is_some());
        // Diagonal steps climb 2 studs over 5.66 (19.5°): a switchback under 20° exists, none under 15°.
        assert!(find_route(&s, &h, (0, 5), (9, 5), 20.0).is_some_and(|r| r.len() > 10), "zig-zags");
        assert_eq!(find_route(&s, &h, (0, 5), (9, 5), 15.0), None);
        assert_eq!(find_route(&s, &h, (0, 0), (10, 0), 30.0), None, "out of bounds");
    }
}

#[cfg(test)]
mod sight_tests {
    use super::*;
    use crate::heightfield::Heightfield;

    #[test]
    fn a_ridge_blocks_the_view_and_height_clears_it() {
        let s = TerrainSpec::from_footprint(256.0, 16.0, 4.0).unwrap(); // 64 × 4, x from −128 to 128
        let h = Heightfield::from_raw(s, (0..256u32).map(|k| if (30..34).contains(&(k % 64)) { 20.0 } else { 0.0 }).collect()).unwrap();
        let (a, b) = ([-100.0, 2.0, 0.0], [100.0, 2.0, 0.0]);
        let hit = line_of_sight(&h, a, b).expect("the 20-stud ridge blocks a 2-stud eye line");
        assert!(hit[0] > -16.0 && hit[0] < 0.0 && hit[1] > 2.0, "blocked at the ridge's near face: {hit:?}");
        assert!(line_of_sight(&h, [-100.0, 30.0, 0.0], [100.0, 30.0, 0.0]).is_none(), "above the ridge it is visible");
        assert!(line_of_sight(&h, [-100.0, 2.0, 0.0], [-60.0, 2.0, 0.0]).is_none(), "flat ground in front is visible");
    }

    #[test]
    fn profile_follows_the_ground_and_sums_climb() {
        let s = TerrainSpec::from_footprint(256.0, 16.0, 4.0).unwrap();
        let h = Heightfield::from_raw(s, (0..256u32).map(|k| (k % 64) as f32 * 0.5).collect()).unwrap(); // 1-in-8 ramp along x
        let p = elevation_profile(&h, [-100.0, 0.0], [100.0, 0.0], 101);
        assert_eq!(p.len(), 101);
        assert!((p[100][0] - 200.0).abs() < 1e-3 && p.windows(2).all(|w| w[1][1] >= w[0][1] - 1e-4));
        let (up, down, g) = profile_stats(&p);
        assert!((up - 25.0).abs() < 0.5 && down < 1e-3 && (g - 12.5).abs() < 0.5, "{up} {down} {g}");
    }
}
