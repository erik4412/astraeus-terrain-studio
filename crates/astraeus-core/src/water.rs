//! Water (schema 1.2 §8): ocean coverage mask, lakes as one index raster,
//! shoreline material bake and the shared column-surface rule (§8.2).
//!
//! Lakes are defined nondestructively by a seed point and a surface elevation:
//! the lake covers the 4-connected samples below its surface reachable from the
//! seed (optionally limited to `bounds`). The ocean covers the samples below sea
//! level reachable from the footprint edge (`coverage = "mask"`), or the whole
//! footprint (`"footprint"`, 1.1 behaviour).

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::heightfield::{MAX_ABS_COORD, TerrainSpec};
use crate::material::Material;
use crate::spline::SampleF32;

/// `water.bodies` values.
pub const BODY_NONE: u8 = 0;
pub const BODY_OCEAN: u8 = 255;
pub const MAX_LAKES: usize = 254;
pub const MAX_WATERFALLS: usize = 1024;
/// Water exists in a column only where W > S + DRY_EPS (§8.2).
pub const DRY_EPS: f64 = 0.001;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LakeKind {
    #[default]
    Lake,
    Pond,
    Reservoir,
    Custom,
}

impl LakeKind {
    pub const ALL: [LakeKind; 4] = [LakeKind::Lake, LakeKind::Pond, LakeKind::Reservoir, LakeKind::Custom];
    pub fn slug(self) -> &'static str {
        match self {
            LakeKind::Lake => "lake",
            LakeKind::Pond => "pond",
            LakeKind::Reservoir => "reservoir",
            LakeKind::Custom => "custom",
        }
    }
    pub fn from_slug(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.slug() == s)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OceanCoverage {
    /// Every column of the footprint (1.1 behaviour).
    Footprint,
    /// Only samples below sea level connected to the footprint edge.
    #[default]
    Mask,
}

/// Shoreline material rule (§8.1): dry samples within `width` studs (Chebyshev over samples)
/// of the body and at most `above` studs above its surface take `material`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Shoreline {
    pub material: Option<Material>,
    pub width: f32,
    pub above: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Lake {
    /// Editor-internal id (selection, history).
    pub id: u64,
    pub uuid: String,
    pub name: String,
    pub kind: LakeKind,
    pub enabled: bool,
    /// World x/z of the flood-fill seed.
    pub seed: [f32; 2],
    /// Surface elevation relative to the datum.
    pub surface: f32,
    /// Optional inclusive sample rectangle [i0, j0, i1, j1] limiting the fill.
    #[serde(default)]
    pub limit: Option<[u32; 4]>,
    #[serde(default)]
    pub shoreline: Shoreline,
    #[serde(default)]
    pub color: Option<[f32; 3]>,
    #[serde(default)]
    pub metadata: Map<String, Value>,
    /// Assigned at export/bake: 1–254. Not stored.
    #[serde(skip)]
    pub index: u8,
}

impl Lake {
    pub fn new(id: u64, name: impl Into<String>, seed: [f32; 2], surface: f32) -> Self {
        Self {
            id,
            uuid: crate::spline::new_uuid(),
            name: name.into(),
            kind: LakeKind::Lake,
            enabled: true,
            seed,
            surface,
            limit: None,
            shoreline: Shoreline { material: Some(Material::Sand), width: 8.0, above: 2.0 },
            color: None,
            metadata: Map::new(),
            index: 0,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        let ok = |v: f32| v.is_finite() && v.abs() <= MAX_ABS_COORD;
        if self.uuid.is_empty() || self.uuid.len() > 64 {
            return Err("lake identity must be 1–64 characters".into());
        }
        if !(ok(self.seed[0]) && ok(self.seed[1]) && ok(self.surface)) {
            return Err("lake seed and surface must be finite and within ±1,000,000".into());
        }
        let r = |v: f32| v.is_finite() && (0.0..=64.0).contains(&v);
        if !r(self.shoreline.width) || !r(self.shoreline.above) {
            return Err("shoreline width and height above the surface must be 0–64 studs".into());
        }
        if self.color.is_some_and(|c| c.iter().any(|v| !v.is_finite() || !(0.0..=1.0).contains(v))) {
            return Err("lake colour components must be 0–1".into());
        }
        Ok(())
    }
}

/// Global water: ocean level, coverage, waterfalls and the Roblox water appearance live in
/// [`crate::document::Document`]; this is the ocean part.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ocean {
    pub surface: f32,
    pub coverage: OceanCoverage,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Waterfall {
    pub id: u64,
    pub uuid: String,
    pub name: String,
    /// World x/z, y relative to the datum.
    pub position: [f32; 3],
    pub top: f32,
    pub bottom: f32,
    pub width: f32,
    #[serde(default)]
    pub spline: Option<String>,
    #[serde(default)]
    pub metadata: Map<String, Value>,
}

impl Waterfall {
    pub fn validate(&self) -> Result<(), String> {
        let ok = |v: f32| v.is_finite() && v.abs() <= MAX_ABS_COORD;
        if self.uuid.is_empty() || self.uuid.len() > 64 {
            return Err("waterfall identity must be 1–64 characters".into());
        }
        if !self.position.iter().chain([self.top, self.bottom].iter()).all(|v| ok(*v)) || !(self.width.is_finite() && (0.0..=4096.0).contains(&self.width)) {
            return Err("waterfall position, elevations and width must be finite (width 0–4096)".into());
        }
        Ok(())
    }
}

/// `roblox.terrain_settings` v1 (§11): global Roblox water appearance and grass decoration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RobloxSettings {
    pub water_color: [f32; 3],
    pub water_transparency: f32,
    pub water_reflectance: f32,
    pub wave_size: f32,
    pub wave_speed: f32,
    pub decoration: bool,
    pub grass_length: f32,
    /// Roblox Enum.Material name → colour.
    #[serde(default)]
    pub material_colors: std::collections::BTreeMap<String, [f32; 3]>,
    /// Custom material slots (F65, Pro); their colours override `material_colors` on export and in the view.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub material_slots: Vec<crate::material::MaterialSlot>,
}

impl Default for RobloxSettings {
    /// Roblox's defaults (WaterColor 12, 84, 92).
    fn default() -> Self {
        Self {
            water_color: [12.0 / 255.0, 84.0 / 255.0, 92.0 / 255.0],
            water_transparency: 0.3,
            water_reflectance: 1.0,
            wave_size: 0.15,
            wave_speed: 10.0,
            decoration: true,
            grass_length: 0.7,
            material_colors: Default::default(),
            material_slots: Vec::new(),
        }
    }
}

impl RobloxSettings {
    /// Material colours as Roblox gets them: `material_colors`, then each slot's colour on its base (later slots win).
    pub fn effective_colors(&self) -> std::collections::BTreeMap<String, [f32; 3]> {
        let mut c = self.material_colors.clone();
        for s in &self.material_slots {
            c.insert(s.base.enum_name().to_string(), s.color);
        }
        c
    }

    /// Out-of-range values, by name (they are clamped by the importer and reported).
    pub fn out_of_range(&self) -> Vec<&'static str> {
        let mut v = Vec::new();
        let unit = |x: f32| x.is_finite() && (0.0..=1.0).contains(&x);
        if !self.water_color.iter().all(|c| unit(*c)) || !self.effective_colors().values().flatten().all(|c| unit(*c)) {
            v.push("colours");
        }
        for (name, x) in [("WaterTransparency", self.water_transparency), ("WaterReflectance", self.water_reflectance), ("WaterWaveSize", self.wave_size)] {
            if !unit(x) {
                v.push(name);
            }
        }
        if !(self.wave_speed.is_finite() && (0.0..=100.0).contains(&self.wave_speed)) {
            v.push("WaterWaveSpeed");
        }
        if !(self.grass_length.is_finite() && (0.1..=1.0).contains(&self.grass_length)) {
            v.push("GrassLength");
        }
        v
    }
}

fn idx(spec: &TerrainSpec, i: u32, j: u32) -> usize {
    (j * spec.columns + i) as usize
}

/// Nearest-sample index (§2.1): `i = clamp(floor((x − ox)/spacing), 0, cols − 1)`.
pub fn nearest_sample(spec: &TerrainSpec, x: f64, z: f64) -> (u32, u32) {
    let s = spec.spacing as f64;
    let i = ((x - spec.origin[0] as f64) / s).floor().clamp(0.0, spec.columns as f64 - 1.0) as u32;
    let j = ((z - spec.origin[2] as f64) / s).floor().clamp(0.0, spec.rows as f64 - 1.0) as u32;
    (i, j)
}

/// 4-neighbour flood fill over samples with `h < surface` from `starts`, writing `value` into
/// `bodies` where it is still `BODY_NONE` or `overwrite` is set. Returns the filled bounds.
fn flood(spec: &TerrainSpec, heights: &[f32], bodies: &mut [u8], starts: &[(u32, u32)], surface: f32, value: u8, limit: Option<[u32; 4]>) -> Option<[u32; 4]> {
    let (c, r) = (spec.columns, spec.rows);
    let [li0, lj0, li1, lj1] = limit.unwrap_or([0, 0, c - 1, r - 1]);
    let inside = |i: u32, j: u32| i >= li0 && i <= li1 && j >= lj0 && j <= lj1;
    let mut seen = vec![false; heights.len()];
    let mut stack: Vec<(u32, u32)> = Vec::new();
    for &(i, j) in starts {
        let k = idx(spec, i, j);
        if inside(i, j) && heights[k] < surface && !seen[k] {
            seen[k] = true;
            stack.push((i, j));
        }
    }
    let mut b: Option<[u32; 4]> = None;
    while let Some((i, j)) = stack.pop() {
        bodies[idx(spec, i, j)] = value;
        let e = b.get_or_insert([i, j, i, j]);
        *e = [e[0].min(i), e[1].min(j), e[2].max(i), e[3].max(j)];
        let mut push = |ni: u32, nj: u32| {
            let k = idx(spec, ni, nj);
            if inside(ni, nj) && !seen[k] && heights[k] < surface {
                seen[k] = true;
                stack.push((ni, nj));
            }
        };
        if i > 0 {
            push(i - 1, j);
        }
        if i + 1 < c {
            push(i + 1, j);
        }
        if j > 0 {
            push(i, j - 1);
        }
        if j + 1 < r {
            push(i, j + 1);
        }
    }
    b
}

/// Builds the `water.bodies` raster (§8.1): ocean (mask coverage) first, then lakes in order
/// (the later lake wins). Assigns `index` 1..=254 to the enabled lakes in order and returns the
/// filled bounds per lake (None when a lake covers no sample, e.g. its seed is above the surface).
pub fn bodies_raster(spec: &TerrainSpec, heights: &[f32], ocean: Option<Ocean>, lakes: &mut [Lake]) -> (Vec<u8>, Vec<Option<[u32; 4]>>) {
    let mut bodies = vec![BODY_NONE; heights.len()];
    if let Some(o) = ocean.filter(|o| o.coverage == OceanCoverage::Mask) {
        let (c, r) = (spec.columns, spec.rows);
        let mut edge = Vec::with_capacity(2 * (c + r) as usize);
        for i in 0..c {
            edge.push((i, 0));
            edge.push((i, r - 1));
        }
        for j in 0..r {
            edge.push((0, j));
            edge.push((c - 1, j));
        }
        flood(spec, heights, &mut bodies, &edge, o.surface, BODY_OCEAN, None);
    }
    let mut bounds = Vec::with_capacity(lakes.len());
    let mut next = 1u8;
    for l in lakes.iter_mut() {
        l.index = 0;
        if !l.enabled || next as usize > MAX_LAKES {
            bounds.push(None);
            continue;
        }
        l.index = next;
        next += 1;
        let seed = nearest_sample(spec, l.seed[0] as f64, l.seed[1] as f64);
        bounds.push(flood(spec, heights, &mut bodies, &[seed], l.surface, l.index, l.limit));
    }
    (bodies, bounds)
}

/// Shoreline bake (§8.1): dry samples within each lake's `shoreline.width` studs (Chebyshev over
/// samples) of that lake and at most `shoreline.above` studs above its surface take the shoreline
/// material. Later lakes win. Returns the number of samples changed.
pub fn bake_shorelines(spec: &TerrainSpec, heights: &[f32], bodies: &[u8], lakes: &[Lake], materials: &mut [u8]) -> usize {
    let (c, r) = (spec.columns as i64, spec.rows as i64);
    let mut changed = 0;
    for l in lakes.iter().filter(|l| l.index > 0) {
        let Some(m) = l.shoreline.material else { continue };
        let rad = (l.shoreline.width / spec.spacing).ceil() as i64;
        if rad <= 0 {
            continue;
        }
        for j in 0..r {
            for i in 0..c {
                let k = (j * c + i) as usize;
                if bodies[k] != BODY_NONE {
                    continue;
                }
                let above = heights[k] - l.surface;
                if !(0.0..=l.shoreline.above).contains(&above) {
                    continue;
                }
                let near = (j - rad).max(0)..=(j + rad).min(r - 1);
                let hit = near.into_iter().any(|nj| ((i - rad).max(0)..=(i + rad).min(c - 1)).any(|ni| bodies[(nj * c + ni) as usize] == l.index));
                if hit && materials[k] != m.index() {
                    materials[k] = m.index();
                    changed += 1;
                }
            }
        }
    }
    changed
}

/// Nearest point on an f32 polyline (§5.5): (distance, y, half-width), first strictly smaller wins.
pub fn nearest_on_polyline(pl: &[SampleF32], x: f64, z: f64) -> Option<(f64, f64, f64)> {
    let mut best: Option<(f64, f64, f64)> = None;
    if pl.len() == 1 {
        let p = pl[0];
        let d = ((x - p.x as f64) * (x - p.x as f64) + (z - p.z as f64) * (z - p.z as f64)).sqrt();
        return Some((d, p.y as f64, p.w as f64 * 0.5));
    }
    for s in pl.windows(2) {
        let (a, b) = (s[0], s[1]);
        let (ax, az, bx, bz) = (a.x as f64, a.z as f64, b.x as f64, b.z as f64);
        let (ex, ez) = (bx - ax, bz - az);
        let l2 = ex * ex + ez * ez;
        let t = if l2 > 0.0 { (((x - ax) * ex + (z - az) * ez) / l2).clamp(0.0, 1.0) } else { 0.0 };
        let (px, pz) = (x - (ax + ex * t), z - (az + ez * t));
        let d = (px * px + pz * pz).sqrt();
        if best.is_none_or(|bst| d < bst.0) {
            let y = a.y as f64 + (b.y as f64 - a.y as f64) * t;
            let w = a.w as f64 + (b.w as f64 - a.w as f64) * t;
            best = Some((d, y, w * 0.5));
        }
    }
    best
}

/// Column water surface W (§8.2), relative to `origin.y`, at package coordinates (x, z).
/// `ocean` = (surface_elevation, coverage is "mask"); `rivers` = filling river/stream f32 polylines
/// already filtered by the caller (enabled, `fill_water != false`). Does not apply the dry test.
pub fn column_surface_pl(spec: &TerrainSpec, bodies: Option<&[u8]>, ocean: Option<(f32, bool)>, lakes: &[Lake], rivers: &[&[SampleF32]], x: f64, z: f64) -> Option<f64> {
    let mut w: Option<f64> = None;
    let mut cand = |v: f64| w = Some(w.map_or(v, |c: f64| c.max(v)));
    let body = bodies.map(|b| {
        let (i, j) = nearest_sample(spec, x, z);
        b[idx(spec, i, j)]
    });
    if let Some((s, mask)) = ocean
        && (!mask || body == Some(BODY_OCEAN))
    {
        cand(s as f64);
    }
    if let Some(v) = body.filter(|v| *v != BODY_NONE && *v != BODY_OCEAN)
        && let Some(l) = lakes.iter().find(|l| l.index == v)
    {
        cand(l.surface as f64);
    }
    for pl in rivers {
        if let Some((d, y, hw)) = nearest_on_polyline(pl, x, z)
            && d <= hw
        {
            cand(y);
        }
    }
    w
}

/// [`column_surface_pl`] taking river splines (computes their f32 polylines; prefer the `_pl`
/// form in loops). Splines are used as given: the caller passes only enabled filling rivers/streams.
pub fn column_surface(spec: &TerrainSpec, bodies: Option<&[u8]>, ocean: Option<(f32, bool)>, lakes: &[Lake], rivers: &[&crate::spline::Spline], x: f64, z: f64) -> Option<f64> {
    let pls: Vec<Vec<SampleF32>> = rivers.iter().map(|s| s.polyline_f32()).collect();
    let refs: Vec<&[SampleF32]> = pls.iter().map(|p| p.as_slice()).collect();
    column_surface_pl(spec, bodies, ocean, lakes, &refs, x, z)
}

/// Whether a spline fills water (§8.1): enabled river or stream with `metadata.fill_water != false`.
pub fn fills_water(s: &crate::spline::Spline) -> bool {
    s.enabled && s.kind.is_water() && s.metadata.get("fill_water").and_then(Value::as_bool) != Some(false)
}

/// §8.2 W (relative) at every sample centre, f32::NAN where there is no candidate. Same result as
/// [`column_surface_pl`] per sample, with river candidates found by per-segment culling (fast
/// enough for 2048 × 1536 previews).
pub fn surface_grid(spec: &TerrainSpec, bodies: Option<&[u8]>, ocean: Option<(f32, bool)>, lakes: &[Lake], rivers: &[&[SampleF32]]) -> Vec<f32> {
    let n = spec.sample_count();
    let mut w = vec![f32::NAN; n];
    let mut put = |k: usize, v: f64| {
        let v = v as f32;
        if w[k].is_nan() || v > w[k] {
            w[k] = v;
        }
    };
    for k in 0..n {
        let body = bodies.map(|b| b[k]);
        if let Some((s, mask)) = ocean
            && (!mask || body == Some(BODY_OCEAN))
        {
            put(k, s as f64);
        }
        if let Some(v) = body.filter(|v| *v != BODY_NONE && *v != BODY_OCEAN)
            && let Some(l) = lakes.iter().find(|l| l.index == v)
        {
            put(k, l.surface as f64);
        }
    }
    for pl in rivers {
        if pl.len() < 2 {
            continue;
        }
        let reach = pl.iter().map(|q| q.w).fold(0.0f32, f32::max) * 0.5 + spec.spacing;
        let (mut x0, mut z0, mut x1, mut z1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for q in pl.iter() {
            (x0, z0, x1, z1) = (x0.min(q.x), z0.min(q.z), x1.max(q.x), z1.max(q.z));
        }
        let rect = crate::spline::world_rect(spec, x0 - reach, z0 - reach, x1 + reach, z1 + reach);
        if rect.is_empty() {
            continue;
        }
        let rw = rect.width() as usize;
        // (d, y, hw) of the nearest point so far, first strictly smaller wins (§5.5).
        let mut best = vec![(f64::INFINITY, 0.0f64, 0.0f64); rw * rect.height() as usize];
        for s in pl.windows(2) {
            let (a, b) = (s[0], s[1]);
            let sr = crate::spline::world_rect(spec, a.x.min(b.x) - reach, a.z.min(b.z) - reach, a.x.max(b.x) + reach, a.z.max(b.z) + reach).intersect(rect);
            let (ax, az, bx, bz) = (a.x as f64, a.z as f64, b.x as f64, b.z as f64);
            let (ex, ez) = (bx - ax, bz - az);
            let l2 = ex * ex + ez * ez;
            for j in sr.y0..sr.y1 {
                for i in sr.x0..sr.x1 {
                    let (x, z) = spec.sample_xz(i, j);
                    let (x, z) = (x as f64, z as f64);
                    let t = if l2 > 0.0 { (((x - ax) * ex + (z - az) * ez) / l2).clamp(0.0, 1.0) } else { 0.0 };
                    let (px, pz) = (x - (ax + ex * t), z - (az + ez * t));
                    let d = (px * px + pz * pz).sqrt();
                    let e = &mut best[(j - rect.y0) as usize * rw + (i - rect.x0) as usize];
                    if d < e.0 {
                        *e = (d, a.y as f64 + (b.y as f64 - a.y as f64) * t, (a.w as f64 + (b.w as f64 - a.w as f64) * t) * 0.5);
                    }
                }
            }
        }
        // Samples beyond the culled reach of every segment keep d = ∞ (never wet), as in the exact rule.
        for j in rect.y0..rect.y1 {
            for i in rect.x0..rect.x1 {
                let (d, y, hw) = best[(j - rect.y0) as usize * rw + (i - rect.x0) as usize];
                if d <= hw {
                    put((j * spec.columns + i) as usize, y);
                }
            }
        }
    }
    w
}

/// Whether a column with terrain surface `s` (relative) and water surface `w` holds water (§8.2).
pub fn is_wet(s: f64, w: Option<f64>) -> bool {
    w.is_some_and(|w| w > s + DRY_EPS)
}

/// §8.2 voxel occupancies for a voxel with bottom `vy`, terrain surface `s`, water surface `w`
/// (all the same datum): (solid, liquid).
pub fn voxel_occupancy(s: f64, w: f64, vy: f64) -> (f64, f64) {
    let mut solid = ((s - vy) / 4.0).clamp(0.0, 1.0);
    if solid < 0.002 {
        solid = 0.0;
    }
    let liquid = if solid >= 1.0 { 0.0 } else { ((w - vy) / 4.0).clamp(0.0, 1.0) };
    (solid, liquid)
}

/// Season palettes (F62): one click recolours the vegetated ground materials through Roblox material colours
/// (`roblox.terrain_settings.material_colors`). Summer restores Roblox's own colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Season {
    Spring,
    Summer,
    Autumn,
    Winter,
}

impl Season {
    pub const ALL: [Season; 4] = [Season::Spring, Season::Summer, Season::Autumn, Season::Winter];
    /// Materials a season recolours.
    pub const MATERIALS: [&'static str; 3] = ["Grass", "LeafyGrass", "Ground"];

    pub fn label(self) -> &'static str {
        match self {
            Season::Spring => "Spring",
            Season::Summer => "Summer",
            Season::Autumn => "Autumn",
            Season::Winter => "Winter",
        }
    }

    /// Colours (0–1) for Grass, LeafyGrass, Ground; None = Roblox defaults.
    fn colors(self) -> Option<[[u8; 3]; 3]> {
        match self {
            Season::Spring => Some([[126, 178, 74], [104, 162, 72], [112, 92, 62]]),
            Season::Summer => None,
            Season::Autumn => Some([[172, 140, 62], [156, 96, 42], [118, 80, 46]]),
            Season::Winter => Some([[206, 214, 210], [188, 198, 194], [150, 146, 142]]),
        }
    }

    /// Sets (or, for Summer, removes) the colours of [`Season::MATERIALS`]; other material colours are kept.
    pub fn apply(self, settings: &mut RobloxSettings) {
        for (k, name) in Self::MATERIALS.iter().enumerate() {
            match self.colors() {
                Some(c) => {
                    settings.material_colors.insert(name.to_string(), c[k].map(|v| v as f32 / 255.0));
                }
                None => {
                    settings.material_colors.remove(*name);
                }
            }
        }
    }
}

/// A waterfall found along a river (F43): world x/z of the lip, top and bottom elevation (relative), width.
#[derive(Clone, Debug, PartialEq)]
pub struct FallCandidate {
    pub position: [f32; 3],
    pub top: f32,
    pub bottom: f32,
    pub width: f32,
    pub spline: String,
}

/// Waterfall detector (F43): along every enabled river or stream, a drop of at least `min_drop` studs within
/// `max_run` studs of horizontal travel is a waterfall (one per drop; the search resumes after its foot).
pub fn detect_waterfalls(splines: &[crate::spline::Spline], min_drop: f32, max_run: f32) -> Vec<FallCandidate> {
    let mut out = Vec::new();
    for s in splines.iter().filter(|s| s.enabled && s.kind.is_water()) {
        let pl = s.polyline();
        let mut i = 0;
        while i + 1 < pl.len() {
            let (mut run, mut best) = (0.0f32, None);
            for j in i + 1..pl.len() {
                run += (pl[j][0] - pl[j - 1][0]).hypot(pl[j][1] - pl[j - 1][1]);
                if run > max_run {
                    break;
                }
                if pl[i][2] - pl[j][2] >= min_drop {
                    best = Some(j);
                }
            }
            match best {
                Some(j) => {
                    let (a, b) = (pl[i], pl[j]);
                    // A drop spread over several windows continues the previous fall instead of starting a new one.
                    match out.last_mut().filter(|c: &&mut FallCandidate| c.spline == s.uuid && c.bottom == a[2]) {
                        Some(prev) => prev.bottom = b[2],
                        None => out.push(FallCandidate { position: [a[0], a[2], a[1]], top: a[2], bottom: b[2], width: a[3].max(1.0), spline: s.uuid.clone() }),
                    }
                    i = j;
                }
                None => i += 1,
            }
        }
    }
    out
}

/// Lake filler (F44): the level at which the basin holding sample `seed` overflows. A priority flood grows from the
/// seed through the lowest neighbour first, raising the water level to each sample it takes; the first sample lower
/// than the level reached (water would run out there), or the terrain edge, ends it. Returns the level relative to the
/// datum, or `None` when the seed is not in a basin (the water would run off at once).
pub fn spill_level(spec: &TerrainSpec, heights: &[f32], seed: (u32, u32)) -> Option<f32> {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;
    let (c, r) = (spec.columns as usize, spec.rows as usize);
    if heights.len() != c * r || seed.0 as usize >= c || seed.1 as usize >= r {
        return None;
    }
    // Total order on floats as i32 (the f32::total_cmp transform), so negative heights sort correctly.
    let key = |h: f32| {
        let b = h.to_bits() as i32;
        Reverse(b ^ ((((b >> 31) as u32) >> 1) as i32))
    };
    let mut seen = vec![false; c * r];
    let mut heap = BinaryHeap::new();
    let s = seed.1 as usize * c + seed.0 as usize;
    seen[s] = true;
    heap.push((key(heights[s]), s));
    let mut level = f32::MIN;
    while let Some((_, k)) = heap.pop() {
        let h = heights[k];
        if h < level - 1e-4 {
            return (level > heights[s] + 1e-4).then_some(level);
        }
        level = level.max(h);
        let (i, j) = (k % c, k / c);
        if i == 0 || j == 0 || i == c - 1 || j == r - 1 {
            return (level > heights[s] + 1e-4).then_some(level); // water reaches the edge and drains off the map
        }
        for n in [k - 1, k + 1, k - c, k + c] {
            if !seen[n] {
                seen[n] = true;
                heap.push((key(heights[n]), n));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spline::{ControlPoint, Spline, SplineKind};

    #[test]
    fn seasons_recolour_ground_and_summer_restores() {
        let mut s = RobloxSettings::default();
        s.material_colors.insert("Rock".into(), [0.5, 0.5, 0.5]);
        Season::Winter.apply(&mut s);
        assert_eq!(s.material_colors.len(), 4);
        assert!(s.material_colors["Grass"][0] > 0.7, "snowy grass");
        Season::Summer.apply(&mut s);
        assert_eq!(s.material_colors.keys().collect::<Vec<_>>(), ["Rock"], "other colours kept");
        // F65: slot colours override the base material's colour; the stored colours are untouched.
        let slot = |b, c| crate::material::MaterialSlot::new("x", b, c);
        s.material_slots = vec![slot(crate::Material::Rock, [0.1; 3]), slot(crate::Material::Rock, [0.9; 3])];
        let e = s.effective_colors();
        assert_eq!((e["Rock"], s.material_colors["Rock"]), ([0.9; 3], [0.5; 3]), "last slot wins");
    }

    #[test]
    fn waterfalls_are_found_at_steep_drops_only() {
        let mut r = Spline::new(1, SplineKind::River, "r", ControlPoint::new(-100.0, 0.0, 40.0));
        r.points.push(ControlPoint::new(-2.0, 0.0, 38.0));
        r.points.push(ControlPoint::new(2.0, 0.0, 10.0)); // 28-stud drop over 4 studs
        r.points.push(ControlPoint::new(100.0, 0.0, 8.0));
        let found = detect_waterfalls(std::slice::from_ref(&r), 10.0, 16.0);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].top - found[0].bottom >= 10.0 && found[0].position[0].abs() < 16.0);
        assert!(detect_waterfalls(&[r.clone()], 40.0, 16.0).is_empty(), "drop too small");
        r.enabled = false;
        assert!(detect_waterfalls(&[r], 10.0, 16.0).is_empty(), "disabled rivers are skipped");
    }

    #[test]
    fn spill_level_finds_the_lowest_rim() {
        let s = spec(); // 16 × 12
        // A bowl: floor 0 inside columns 4..12 × rows 3..9, rim 10 around it except a notch at 6, ground 2 outside.
        let h: Vec<f32> = (0..16 * 12)
            .map(|k| {
                let (i, j) = (k % 16, k / 16);
                let inside = (4..12).contains(&i) && (3..9).contains(&j);
                let rim = (3..13).contains(&i) && (2..10).contains(&j) && !inside;
                if inside { 0.0 } else if rim { if (i, j) == (7, 2) { 6.0 } else { 10.0 } } else { 2.0 }
            })
            .collect();
        assert_eq!(spill_level(&s, &h, (6, 5)), Some(6.0), "overflows through the notch");
        let below: Vec<f32> = h.iter().map(|v| v - 50.0).collect();
        assert_eq!(spill_level(&s, &below, (6, 5)), Some(-44.0), "negative heights order correctly");
        assert_eq!(spill_level(&s, &h, (0, 0)), None, "outside the bowl: no basin");
        let flat = vec![5.0; 16 * 12];
        assert_eq!(spill_level(&s, &flat, (8, 6)), None);
    }

    fn spec() -> TerrainSpec {
        TerrainSpec::from_footprint(64.0, 48.0, 4.0).unwrap() // 16 × 12
    }

    /// Bowl: edge high (20) except a low channel to the min-X edge on row 0; a pit in the middle.
    fn terrain(s: &TerrainSpec) -> Vec<f32> {
        let mut h = vec![20.0f32; s.sample_count()];
        for j in 0..s.rows {
            for i in 0..s.columns {
                let k = (j * s.columns + i) as usize;
                if (5..=9).contains(&i) && (4..=7).contains(&j) {
                    h[k] = 2.0; // inland pit
                }
                if j <= 1 && i <= 3 {
                    h[k] = 0.0; // coastal strip
                }
            }
        }
        h
    }

    #[test]
    fn ocean_mask_floods_from_the_edge_and_leaves_inland_pits_dry() {
        let s = spec();
        let h = terrain(&s);
        let (b, _) = bodies_raster(&s, &h, Some(Ocean { surface: 5.0, coverage: OceanCoverage::Mask }), &mut []);
        assert_eq!(b[0], BODY_OCEAN);
        assert_eq!(b[(6 * s.columns + 7) as usize], BODY_NONE, "inland pit stays dry");
        assert_eq!(b.iter().filter(|v| **v == BODY_OCEAN).count(), 8);
        let (b, _) = bodies_raster(&s, &h, Some(Ocean { surface: 5.0, coverage: OceanCoverage::Footprint }), &mut []);
        assert!(b.iter().all(|v| *v == BODY_NONE), "footprint coverage writes no raster values");
    }

    #[test]
    fn lakes_fill_from_seed_later_wins_and_get_indices() {
        let s = spec();
        let h = terrain(&s);
        let (x, z) = s.sample_xz(7, 6);
        let (xb, zb) = s.sample_xz(5, 6);
        let mut lakes = vec![Lake::new(1, "A", [x, z], 6.0), Lake::new(2, "B", [xb, zb], 4.0), Lake::new(3, "Dry", [x, z], 1.0)];
        lakes[1].limit = Some([5, 4, 6, 7]);
        let (b, bounds) = bodies_raster(&s, &h, None, &mut lakes);
        assert_eq!(lakes.iter().map(|l| l.index).collect::<Vec<_>>(), [1, 2, 3]);
        assert_eq!(bounds[0], Some([5, 4, 9, 7]));
        assert_eq!(bounds[1], Some([5, 4, 6, 7]), "fill stays inside the limit");
        assert_eq!(bounds[2], None, "seed above the surface covers nothing");
        assert_eq!(b[(6 * s.columns + 5) as usize], 2, "later lake wins");
        assert_eq!(b[(6 * s.columns + 8) as usize], 1);
        assert_eq!(column_surface_pl(&s, Some(&b), None, &lakes, &[], x as f64 + 4.0, z as f64), Some(6.0));
    }

    #[test]
    fn column_surface_takes_the_maximum_and_respects_coverage() {
        let s = spec();
        let h = terrain(&s);
        let (x, z) = s.sample_xz(7, 6);
        let mut lakes = vec![Lake::new(1, "A", [x, z], 6.0)];
        let (b, _) = bodies_raster(&s, &h, Some(Ocean { surface: 5.0, coverage: OceanCoverage::Mask }), &mut lakes);
        let (x0, z0) = s.sample_xz(0, 0);
        assert_eq!(column_surface_pl(&s, Some(&b), Some((5.0, true)), &lakes, &[], x0 as f64, z0 as f64), Some(5.0));
        assert_eq!(column_surface_pl(&s, Some(&b), Some((5.0, true)), &lakes, &[], x as f64, z as f64), Some(6.0));
        let (xd, zd) = s.sample_xz(12, 10);
        assert_eq!(column_surface_pl(&s, Some(&b), Some((5.0, true)), &lakes, &[], xd as f64, zd as f64), None);
        assert_eq!(column_surface_pl(&s, Some(&b), Some((5.0, false)), &lakes, &[], xd as f64, zd as f64), Some(5.0), "footprint coverage");
        // A river channel through (12, *) at y = 9 beats the ocean.
        let (rx, _) = s.sample_xz(12, 0);
        let mut river = Spline::new(9, SplineKind::River, "R", ControlPoint::new(rx, s.origin[2], 9.0));
        river.points.push(ControlPoint::new(rx, s.origin[2] + 48.0, 9.0));
        river.width = 6.0;
        assert_eq!(column_surface(&s, Some(&b), Some((5.0, false)), &lakes, &[&river], xd as f64, zd as f64), Some(9.0));
        assert_eq!(column_surface(&s, Some(&b), Some((5.0, false)), &lakes, &[&river], xd as f64 + 3.1, zd as f64), Some(5.0), "d > hw");
        assert!(is_wet(4.998, Some(5.0)) && !is_wet(4.9995, Some(5.0)) && !is_wet(0.0, None));
    }

    #[test]
    fn surface_grid_equals_the_per_column_rule() {
        let s = TerrainSpec::from_footprint(128.0, 96.0, 4.0).unwrap();
        let h: Vec<f32> = (0..s.sample_count()).map(|k| ((k % 32) as f32 * 0.7 + (k / 32) as f32 * 0.4) - 4.0).collect();
        let mut lakes = vec![Lake::new(1, "L", s.sample_xz(20, 12).into(), 12.0)];
        let (b, _) = bodies_raster(&s, &h, Some(Ocean { surface: 2.0, coverage: OceanCoverage::Mask }), &mut lakes);
        let mut r = Spline::new(2, SplineKind::Stream, "S", ControlPoint::new(-60.0, -40.0, 9.0));
        r.points.push(ControlPoint::new(0.0, 10.0, 7.0));
        r.points.push(ControlPoint { width: Some(14.0), ..ControlPoint::new(60.0, 30.0, 5.0) });
        let pl = r.polyline_f32();
        let g = surface_grid(&s, Some(&b), Some((2.0, true)), &lakes, &[&pl]);
        let mut wet = 0;
        for j in 0..s.rows {
            for i in 0..s.columns {
                let (x, z) = s.sample_xz(i, j);
                let e = column_surface_pl(&s, Some(&b), Some((2.0, true)), &lakes, &[&pl], x as f64, z as f64);
                let got = g[(j * s.columns + i) as usize];
                assert_eq!(e.map(|v| v as f32), (!got.is_nan()).then_some(got), "sample ({i}, {j})");
                wet += usize::from(is_wet(h[(j * s.columns + i) as usize] as f64, e));
            }
        }
        assert!(wet > 50, "{wet}");
        assert!(fills_water(&r));
        r.metadata.insert("fill_water".into(), Value::Bool(false));
        assert!(!fills_water(&r));
    }

    #[test]
    fn voxel_rule_matches_the_contract() {
        assert_eq!(voxel_occupancy(10.0, 12.0, 4.0), (1.0, 0.0), "full solid has no liquid");
        assert_eq!(voxel_occupancy(10.0, 12.0, 8.0), (0.5, 1.0));
        assert_eq!(voxel_occupancy(10.0, 12.0, 12.0), (0.0, 0.0));
        assert_eq!(voxel_occupancy(8.004, 12.0, 8.0), (0.0, 1.0), "solid below 0.002 is cleared");
        assert_eq!(voxel_occupancy(0.0, 2.0, 0.0), (0.0, 0.5));
    }

    #[test]
    fn shoreline_bake_marks_dry_samples_near_the_lake() {
        let s = spec();
        let mut h = terrain(&s);
        h[(6 * s.columns + 10) as usize] = 7.0; // just above surface 6, next to the pit
        h[(6 * s.columns + 11) as usize] = 7.0; // 2 samples away
        let (x, z) = s.sample_xz(7, 6);
        let mut lakes = vec![Lake::new(1, "A", [x, z], 6.0)];
        lakes[0].shoreline = Shoreline { material: Some(Material::Sand), width: 4.0, above: 2.0 };
        let (b, _) = bodies_raster(&s, &h, None, &mut lakes);
        let mut m = vec![Material::Grass.index(); h.len()];
        let n = bake_shorelines(&s, &h, &b, &lakes, &mut m);
        assert_eq!(n, 1, "only the adjacent low sample (others are 14 above)");
        assert_eq!(m[(6 * s.columns + 10) as usize], Material::Sand.index());
        assert_eq!(m[(6 * s.columns + 11) as usize], Material::Grass.index(), "outside 1-sample radius");
    }
}
