//! Roblox limit checker (F3): warnings with a suggested fix, shown before export. Never blocks.
//!
//! Every threshold comes from a limit the project already relies on: Studio's heightmap importer
//! (4096 px at 4 studs/px, `export::ROBLOX_MAX_PIXELS`), Roblox's 4-stud voxels and global voxel grid
//! (`docs/wfgworld-schema.md` §2), the Luau package readers' 256 MiB file limit (§1) and the voxel count
//! above which the generated Luau warns that Studio may pause.

use astraeus_core::TerrainSpec;

use crate::export::{ROBLOX_MAX_PIXELS, ROBLOX_STUDS_PER_PIXEL};

/// The Luau readers (Astraeus Link, WorldForger) refuse packages above this size.
pub const LUAU_MAX_PACKAGE_BYTES: u64 = 256 << 20;
/// Above this many voxels a single import can pause Studio for a long time.
pub const LARGE_VOXEL_COUNT: u64 = 16_000_000;
/// Slope (rise per run) above which a 4-stud voxel surface turns into stepped cliffs: one voxel up per voxel across.
pub const CLIFF_GRADIENT: f32 = 1.0;
/// Share of the terrain that must exceed the cliff gradient before it is reported.
pub const CLIFF_SHARE_WARN: f64 = 0.02;
/// A sample above (below) all four neighbours by more than this many studs meshes as a needle (pit) in Roblox.
pub const SPIKE_STUDS: f32 = 8.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Warning {
    pub title: String,
    pub fix: String,
}

fn w(title: String, fix: &str) -> Warning {
    Warning { title, fix: fix.into() }
}

/// Checks the terrain as it would be exported. `package_bytes` is the size of the package about to be written.
pub fn roblox_warnings(spec: &TerrainSpec, heights: &[f32], package_bytes: u64) -> Vec<Warning> {
    let mut out = Vec::new();
    let (fw, fl) = spec.footprint();
    let max_studs = ROBLOX_MAX_PIXELS as f32 * ROBLOX_STUDS_PER_PIXEL;
    if fw.max(fl) > max_studs {
        out.push(w(
            format!("{fw} × {fl} studs is larger than Studio's heightmap import ({max_studs} × {max_studs} studs)."),
            "Use the Link or Worldforger package, which have no such limit, or export tiles.",
        ));
    }
    if spec.spacing != 4.0 {
        let what = if spec.spacing < 4.0 { "detail finer than one voxel is averaged away" } else { "Roblox interpolates between samples" };
        out.push(w(
            format!("Sample spacing is {} studs; Roblox terrain is 4-stud voxels, so {what}.", spec.spacing),
            "For a sample-exact import, create the terrain at 4-stud spacing.",
        ));
    }
    if spec.origin[0] % 4.0 != 0.0 || spec.origin[2] % 4.0 != 0.0 {
        out.push(w(
            format!("The footprint corner ({}, {}) is not on Roblox's 4-stud voxel grid; edges shift by less than one voxel.", spec.origin[0], spec.origin[2]),
            "Use an even number of samples per axis (centred footprints are then on the grid).",
        ));
    }
    let (c, r) = (spec.columns as usize, spec.rows as usize);
    if heights.len() == c * r && c >= 3 && r >= 3 {
        let (mut steep, mut spikes, mut pits) = (0usize, 0usize, 0usize);
        let s2 = 2.0 * spec.spacing;
        for j in 1..r - 1 {
            for i in 1..c - 1 {
                let k = j * c + i;
                let h = heights[k];
                let (e, wv, n, sv) = (heights[k + 1], heights[k - 1], heights[k + c], heights[k - c]);
                let (gx, gz) = ((e - wv) / s2, (n - sv) / s2);
                if gx * gx + gz * gz > CLIFF_GRADIENT * CLIFF_GRADIENT {
                    steep += 1;
                }
                let (lo, hi) = (e.min(wv).min(n).min(sv), e.max(wv).max(n).max(sv));
                if h - hi > SPIKE_STUDS {
                    spikes += 1;
                } else if lo - h > SPIKE_STUDS {
                    pits += 1;
                }
            }
        }
        let share = steep as f64 / ((c - 2) * (r - 2)) as f64;
        if share > CLIFF_SHARE_WARN {
            out.push(w(
                format!("{:.1}% of the terrain is steeper than 45°; at 4-stud voxels it becomes stepped cliffs and is hard to walk on.", share * 100.0),
                "Soften slopes with Smooth or thermal erosion, or keep them as deliberate cliffs.",
            ));
        }
        if spikes + pits > 0 {
            out.push(w(
                format!("{spikes} spike(s) and {pits} pit(s) are single samples more than {SPIKE_STUDS} studs from all neighbours; they mesh as needles and holes."),
                "Run Smooth over them.",
            ));
        }
        let (lo, hi) = heights.iter().fold((f32::MAX, f32::MIN), |(a, b), &h| (a.min(h), b.max(h)));
        let columns = (fw / 4.0).ceil() as u64 * (fl / 4.0).ceil() as u64;
        let voxels = columns * (((hi - lo) / 4.0).ceil() as u64 + 4);
        if voxels > LARGE_VOXEL_COUNT {
            out.push(w(
                format!("About {} million voxels: the Studio import will take a while.", voxels / 1_000_000),
                "Expected for large worlds; the Link plugin shows progress and can be cancelled.",
            ));
        }
    }
    if package_bytes > LUAU_MAX_PACKAGE_BYTES {
        out.push(w(
            format!("The package is about {} MB; the Studio plugins read at most {} MB.", package_bytes >> 20, LUAU_MAX_PACKAGE_BYTES >> 20),
            "Export a smaller area or tiles.",
        ));
    }
    out
}

/// Performance rating of one aspect (F94).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Load {
    Light,
    Moderate,
    Heavy,
}

impl Load {
    pub fn label(self) -> &'static str {
        match self {
            Load::Light => "Light",
            Load::Moderate => "Moderate",
            Load::Heavy => "Heavy",
        }
    }
    fn of(v: u64, moderate: u64, heavy: u64) -> Load {
        if v >= heavy { Load::Heavy } else if v >= moderate { Load::Moderate } else { Load::Light }
    }
}

/// Roblox performance estimate (F94). Thresholds are judgement values, not Roblox-published limits.
#[derive(Clone, Debug, PartialEq)]
pub struct PerfEstimate {
    /// 4-stud voxels filled from the lowest point up to the surface, and water voxels below `water`.
    pub solid_voxels: u64,
    pub water_voxels: u64,
    pub instances: u64,
    pub triangles: u64,
    pub terrain: Load,
    pub parts: Load,
    pub geometry: Load,
    pub tips: Vec<String>,
}

impl PerfEstimate {
    pub fn overall(&self) -> Load {
        self.terrain.max(self.parts).max(self.geometry)
    }
}

/// Estimates the Roblox cost of the terrain (relative `heights`, optional relative sea `water`) plus `instances`
/// parts/models and `triangles` of plant geometry.
pub fn performance_estimate(spec: &TerrainSpec, heights: &[f32], water: Option<f32>, instances: u64, triangles: u64) -> PerfEstimate {
    let lo = heights.iter().copied().fold(f32::MAX, f32::min);
    let cells_per_sample = ((spec.spacing / 4.0) as f64).powi(2);
    let (mut solid, mut wet) = (0.0f64, 0.0f64);
    for &h in heights {
        solid += (((h - lo) / 4.0).floor() as f64 + 1.0) * cells_per_sample;
        if let Some(w) = water.filter(|w| *w > h) {
            wet += ((w - h) / 4.0).ceil() as f64 * cells_per_sample;
        }
    }
    let (solid_voxels, water_voxels) = (solid as u64, wet as u64);
    let terrain = Load::of(solid_voxels + water_voxels, 60_000_000, 250_000_000);
    let parts = Load::of(instances, 20_000, 100_000);
    let geometry = Load::of(triangles, 2_000_000, 10_000_000);
    let (fw, fl) = spec.footprint();
    let mut tips = Vec::new();
    if fw.max(fl) > 2048.0 || terrain >= Load::Moderate || parts >= Load::Moderate {
        tips.push("Turn on Workspace.StreamingEnabled so players only load the terrain and parts near them.".to_string());
    }
    if terrain == Load::Heavy {
        tips.push("Raise the lowest point of the terrain or crop it: every stud of depth below the surface is stored as voxels.".to_string());
    }
    if parts >= Load::Moderate {
        tips.push("Lower the plant quality tier or density, or merge decorations into fewer models.".to_string());
    }
    if geometry >= Load::Moderate {
        tips.push("Use lower-poly plant models, or fewer hero plants (they carry most triangles).".to_string());
    }
    PerfEstimate { solid_voxels, water_voxels, instances, triangles, terrain, parts, geometry, tips }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(c: u32, r: u32, spacing: f32) -> TerrainSpec {
        TerrainSpec::from_footprint(c as f32 * spacing, r as f32 * spacing, spacing).unwrap()
    }

    #[test]
    fn clean_terrain_has_no_warnings() {
        let s = spec(64, 48, 4.0);
        assert!(roblox_warnings(&s, &vec![10.0; 64 * 48], 1000).is_empty());
    }

    #[test]
    fn each_limit_is_reported_once() {
        let s = spec(64, 48, 2.0);
        let r = roblox_warnings(&s, &vec![0.0; 64 * 48], 0);
        assert_eq!(r.len(), 1, "{r:?}");
        assert!(r[0].title.contains("spacing is 2"));

        let mut s = spec(64, 48, 4.0);
        s.origin[0] += 2.0;
        assert!(roblox_warnings(&s, &vec![0.0; 64 * 48], 0)[0].title.contains("voxel grid"));

        let big = spec(1100, 2, 16.0); // 17 600 studs wide
        assert!(roblox_warnings(&big, &vec![0.0; 2200], 0).iter().any(|w| w.title.contains("heightmap import")));

        let s = spec(32, 32, 4.0);
        let ramp: Vec<f32> = (0..32 * 32).map(|k| (k % 32) as f32 * 6.0).collect(); // 1.5 rise per run
        assert!(roblox_warnings(&s, &ramp, 0).iter().any(|w| w.title.contains("steeper than 45")));

        let mut spike = vec![0.0; 32 * 32];
        spike[10 * 32 + 10] = 20.0;
        spike[20 * 32 + 20] = -20.0;
        let r = roblox_warnings(&s, &spike, 0);
        assert!(r.iter().any(|w| w.title.starts_with("1 spike(s) and 1 pit(s)")), "{r:?}");

        assert!(roblox_warnings(&s, &vec![0.0; 1024], LUAU_MAX_PACKAGE_BYTES + 1).iter().any(|w| w.title.contains("read at most 256 MB")));
    }
}

#[cfg(test)]
mod perf_tests {
    use super::*;

    #[test]
    fn estimate_counts_voxels_and_rates_load() {
        let s = TerrainSpec::from_footprint(64.0, 64.0, 4.0).unwrap(); // 16 × 16 samples, one voxel column each
        let h: Vec<f32> = (0..256).map(|k| if k < 128 { 0.0 } else { 8.0 }).collect();
        let e = performance_estimate(&s, &h, Some(4.0), 10, 1000);
        assert_eq!(e.solid_voxels, 128 + 128 * 3, "1 voxel at the lowest point, 3 for 8 studs above it");
        assert_eq!(e.water_voxels, 128, "4 studs of sea over the low half");
        assert_eq!((e.overall(), e.tips.len()), (Load::Light, 0));
        let heavy = performance_estimate(&s, &h, None, 150_000, 0);
        assert_eq!((heavy.parts, heavy.overall()), (Load::Heavy, Load::Heavy));
        assert!(heavy.tips.iter().any(|t| t.contains("StreamingEnabled")));
    }
}
