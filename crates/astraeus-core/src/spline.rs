//! Editable splines (road, path, river, ridge, valley, custom), evaluated as
//! terrain modifiers on top of the layer stack (document order). The geometry
//! and cross-sections are specified in `docs/wfgworld-schema.md` §4–§5, and the
//! Luau port in WorldForger must match them.
//!
//! Curve: each segment is a cubic Bézier when both its end points carry the
//! facing handle, otherwise uniform Catmull-Rom (end neighbours clamped when
//! open, wrapped when closed). Steps per segment: `clamp(ceil(chord/2), 1, 4000)`;
//! elevation and width are linear in t. Math is done in f64; samples are stored as f32.
//!
//! Effect at distance d from the nearest polyline point (y, hw = width/2 there):
//!   w(d) = 1 for d ≤ hw, then smooth `1 − smoothstep(t)` or linear `max(0, 1 − t)`
//!   with t = (d − hw) / max(falloff, 0.001).
//!   road, path:  h' = h + (y − h)·w          river: target = y − depth·(1 − (d/hw)²) for d ≤ hw,
//!   ridge:       h' = h + height·w                    else y;  h' = h + min(0, target − h)·w
//!   valley:      h' = h − depth·w            custom: raise / lower / flatten as above
//!   Editor protection scales the change by (1 − protection).

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::heightfield::{MAX_ABS_COORD, Rect, TerrainSpec};
use crate::material::{Material, NO_OVERRIDE};

pub const MAX_SPLINE_POINTS: usize = 4096;
pub const MAX_SPLINES: usize = 2048;
pub const SAMPLE_STEP: f32 = 2.0;
/// Affected voxel columns × vertical layers above this are flagged.
pub const VOXEL_BUDGET: u64 = 64_000_000;
/// Self-intersection is only checked up to this many polyline segments (O(n²)).
const SELF_INTERSECT_MAX_SEGMENTS: usize = 4000;

/// One polyline sample: x, z, y (relative to the datum), width.
pub type Sample = [f32; 4];

/// One f32 polyline sample (§5.4): position, profile elevation, width, depth and height, each
/// rounded to f32 from the f64 evaluation. Consumers that must match WorldForger bit for bit
/// (water columns, vegetation) use this.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SampleF32 {
    pub x: f32,
    pub z: f32,
    pub y: f32,
    pub w: f32,
    pub depth: f32,
    pub height: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ControlPoint {
    pub x: f32,
    pub z: f32,
    pub y: f32,
    /// Overrides the spline width at this point; interpolated linearly along the curve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
    /// Offsets (x, y, z) from the point. Both facing handles make a segment a cubic Bézier in x/z.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handle_in: Option<[f32; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handle_out: Option<[f32; 3]>,
}

impl ControlPoint {
    pub fn new(x: f32, z: f32, y: f32) -> Self {
        Self { x, z, y, width: None, handle_in: None, handle_out: None }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SplineKind {
    Road,
    Path,
    River,
    Ridge,
    Valley,
    Custom,
}

impl SplineKind {
    pub const ALL: [SplineKind; 6] = [SplineKind::Road, SplineKind::Path, SplineKind::River, SplineKind::Ridge, SplineKind::Valley, SplineKind::Custom];

    pub fn label(self) -> &'static str {
        match self {
            SplineKind::Road => "Road",
            SplineKind::Path => "Path",
            SplineKind::River => "River",
            SplineKind::Ridge => "Ridge",
            SplineKind::Valley => "Valley",
            SplineKind::Custom => "Custom",
        }
    }

    /// Lowercase name used in the package's `kind` field.
    pub fn slug(self) -> &'static str {
        match self {
            SplineKind::Road => "road",
            SplineKind::Path => "path",
            SplineKind::River => "river",
            SplineKind::Ridge => "ridge",
            SplineKind::Valley => "valley",
            SplineKind::Custom => "custom",
        }
    }

    pub fn from_slug(s: &str) -> Option<SplineKind> {
        Self::ALL.into_iter().find(|k| k.slug() == s)
    }

    /// Package component type and schema version (schema §4).
    pub fn component(self) -> (&'static str, u32) {
        match self {
            SplineKind::Road => ("path.road", 2),
            SplineKind::Path => ("path.trail", 1),
            SplineKind::River => ("water.river", 2),
            SplineKind::Ridge => ("terrain.ridge", 1),
            SplineKind::Valley => ("terrain.valley", 1),
            SplineKind::Custom => ("terrain.modifier", 1),
        }
    }

    /// Roads and paths grade the terrain to their profile and are checked for grade and bends.
    pub fn grades(self) -> bool {
        matches!(self, SplineKind::Road | SplineKind::Path)
    }

    /// Default (width, falloff, depth, height) for a new spline of this kind.
    pub fn defaults(self) -> (f32, f32, f32, f32) {
        match self {
            SplineKind::Road => (16.0, 12.0, 0.0, 0.0),
            SplineKind::Path => (4.0, 6.0, 0.0, 0.0),
            SplineKind::River => (24.0, 16.0, 6.0, 0.0),
            SplineKind::Ridge => (24.0, 40.0, 0.0, 20.0),
            SplineKind::Valley => (24.0, 40.0, 15.0, 0.0),
            SplineKind::Custom => (24.0, 24.0, 10.0, 10.0),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SplineProfile {
    #[default]
    Smooth,
    Linear,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SplineMode {
    #[default]
    Raise,
    Lower,
    Flatten,
}

impl SplineMode {
    pub const ALL: [SplineMode; 3] = [SplineMode::Raise, SplineMode::Lower, SplineMode::Flatten];
    pub fn label(self) -> &'static str {
        match self {
            SplineMode::Raise => "Raise",
            SplineMode::Lower => "Lower",
            SplineMode::Flatten => "Flatten to profile",
        }
    }
}

fn d_grade() -> f32 {
    12.0
}
fn d_radius() -> f32 {
    40.0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SplineSettings {
    #[serde(default = "d_grade")]
    pub max_grade_pct: f32,
    #[serde(default = "d_radius")]
    pub min_radius: f32,
    #[serde(default)]
    pub mode: SplineMode,
    /// Unknown keys, preserved verbatim.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl Default for SplineSettings {
    fn default() -> Self {
        Self { max_grade_pct: 12.0, min_radius: 40.0, mode: SplineMode::Raise, extra: BTreeMap::new() }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Spline {
    /// Editor-internal numeric id (history, selection). Not exported.
    pub id: u64,
    /// Stable identity across edits and exports (`spline:<uuid>` in packages).
    pub uuid: String,
    pub name: String,
    pub kind: SplineKind,
    pub closed: bool,
    pub enabled: bool,
    pub points: Vec<ControlPoint>,
    pub width: f32,
    pub falloff: f32,
    pub depth: f32,
    pub height: f32,
    pub profile: SplineProfile,
    pub material: Option<Material>,
    pub seed: u64,
    pub settings: SplineSettings,
    pub metadata: Map<String, Value>,
}

/// Project-file representation: accepts the current format and the pre-0.4 one, where
/// `kind` was `{"Road": {width, shoulder, max_grade_pct, min_radius}}` or `{"River": {width, depth, bank}}`.
#[derive(Deserialize)]
struct SplineRepr {
    id: u64,
    name: String,
    kind: Value,
    points: Vec<ControlPoint>,
    enabled: bool,
    #[serde(default)]
    uuid: Option<String>,
    #[serde(default)]
    closed: bool,
    #[serde(default)]
    width: Option<f32>,
    #[serde(default)]
    falloff: Option<f32>,
    #[serde(default)]
    depth: Option<f32>,
    #[serde(default)]
    height: Option<f32>,
    #[serde(default)]
    profile: Option<SplineProfile>,
    #[serde(default)]
    material: Option<Material>,
    #[serde(default)]
    seed: u64,
    #[serde(default)]
    settings: Option<SplineSettings>,
    #[serde(default)]
    metadata: Map<String, Value>,
}

impl<'de> Deserialize<'de> for Spline {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let r = SplineRepr::deserialize(d)?;
        let bad = |m: &str| serde::de::Error::custom(m.to_string());
        let num = |o: &Map<String, Value>, k: &str| o.get(k).and_then(Value::as_f64).map(|v| v as f32);
        let mut sp = Spline {
            id: r.id,
            uuid: String::new(),
            name: r.name,
            kind: SplineKind::Road,
            closed: r.closed,
            enabled: r.enabled,
            points: r.points,
            width: 0.0,
            falloff: 0.0,
            depth: 0.0,
            height: 0.0,
            profile: r.profile.unwrap_or_default(),
            material: r.material,
            seed: r.seed,
            settings: r.settings.unwrap_or_default(),
            metadata: r.metadata,
        };
        match &r.kind {
            Value::String(s) => sp.kind = SplineKind::from_slug(&s.to_lowercase()).ok_or_else(|| bad("unknown spline kind"))?,
            Value::Object(o) => {
                if let Some(Value::Object(p)) = o.get("Road") {
                    sp.kind = SplineKind::Road;
                    sp.width = num(p, "width").ok_or_else(|| bad("road width"))?;
                    sp.falloff = num(p, "shoulder").ok_or_else(|| bad("road shoulder"))?;
                    sp.settings.max_grade_pct = num(p, "max_grade_pct").unwrap_or(12.0);
                    sp.settings.min_radius = num(p, "min_radius").unwrap_or(40.0);
                } else if let Some(Value::Object(p)) = o.get("River") {
                    sp.kind = SplineKind::River;
                    sp.width = num(p, "width").ok_or_else(|| bad("river width"))?;
                    sp.depth = num(p, "depth").ok_or_else(|| bad("river depth"))?;
                    sp.falloff = num(p, "bank").ok_or_else(|| bad("river bank"))?;
                } else {
                    return Err(bad("unknown legacy spline kind"));
                }
                // Legacy splines keep the identity they were exported under (`spline:<id>`).
                sp.uuid = r.uuid.clone().filter(|u| !u.is_empty()).unwrap_or_else(|| sp.id.to_string());
                return Ok(sp);
            }
            _ => return Err(bad("spline kind")),
        }
        let (w, f, dp, h) = sp.kind.defaults();
        sp.width = r.width.unwrap_or(w);
        sp.falloff = r.falloff.unwrap_or(f);
        sp.depth = r.depth.unwrap_or(dp);
        sp.height = r.height.unwrap_or(h);
        sp.uuid = r.uuid.filter(|u| !u.is_empty()).unwrap_or_else(|| sp.id.to_string());
        Ok(sp)
    }
}

/// A random version-4 style UUID (hex 8-4-4-4-12) from the OS-seeded hasher, the clock and a counter.
pub fn new_uuid() -> String {
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let mut a = std::collections::hash_map::RandomState::new().build_hasher();
    a.write_u128(nanos);
    a.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
    let mut b = std::collections::hash_map::RandomState::new().build_hasher();
    b.write_u64(a.finish());
    let (x, y) = (a.finish(), b.finish());
    format!(
        "{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}",
        (x >> 32) as u32,
        (x >> 16) as u16,
        x as u16 & 0x0fff,
        (y >> 48) as u16 & 0x3fff | 0x8000,
        y & 0xffff_ffff_ffff
    )
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum IssueKind {
    SteepGrade,
    TightBend,
    Uphill,
    SelfIntersection,
}

#[derive(Clone, Debug, Default)]
pub struct Diagnostics {
    /// Polyline segment (or sample, for bends) indices with an issue.
    pub issues: Vec<(usize, IssueKind)>,
    pub max_grade_pct: f32,
    pub min_radius: f32,
    pub length: f32,
    /// Control points outside the terrain footprint.
    pub outside: Vec<usize>,
    pub voxel_columns: u64,
    pub voxel_layers: u64,
    pub voxel_budget_exceeded: bool,
    /// Self-intersection was not checked because the polyline is too long.
    pub self_intersection_skipped: bool,
}

impl Diagnostics {
    pub fn count(&self, k: IssueKind) -> usize {
        self.issues.iter().filter(|i| i.1 == k).count()
    }
}

fn smoothstep(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Spline {
    /// A new spline with kind defaults, a fresh uuid and one point.
    pub fn new(id: u64, kind: SplineKind, name: impl Into<String>, first: ControlPoint) -> Self {
        let (width, falloff, depth, height) = kind.defaults();
        Self {
            id,
            uuid: new_uuid(),
            name: name.into(),
            kind,
            closed: false,
            enabled: true,
            points: vec![first],
            width,
            falloff,
            depth,
            height,
            profile: SplineProfile::Smooth,
            material: None,
            seed: 0,
            settings: SplineSettings::default(),
            metadata: Map::new(),
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        let ok = |v: f32| v.is_finite() && v.abs() <= MAX_ABS_COORD;
        if self.points.len() > MAX_SPLINE_POINTS {
            return Err(format!("more than {MAX_SPLINE_POINTS} control points"));
        }
        if self.uuid.is_empty() || self.uuid.len() > 64 {
            return Err("spline identity must be 1–64 characters".into());
        }
        for p in &self.points {
            let h = p.handle_in.iter().chain(p.handle_out.iter()).flatten();
            if ![p.x, p.y, p.z].into_iter().chain(h.copied()).all(ok) || p.width.is_some_and(|w| !(w.is_finite() && (0.0..=4096.0).contains(&w))) {
                return Err("control point values must be finite, within ±1,000,000, and widths 0–4096".into());
            }
        }
        let range = |v: f32, hi: f32| v.is_finite() && (0.0..=hi).contains(&v);
        if !(self.width.is_finite() && self.width > 0.0 && self.width <= 4096.0 && range(self.falloff, 4096.0)) {
            return Err("width must be 0–4096 studs and falloff 0–4096 studs".into());
        }
        if !range(self.depth, 1000.0) || !range(self.height, 1000.0) {
            return Err("depth and height must be 0–1000 studs".into());
        }
        if !self.settings.max_grade_pct.is_finite() || !self.settings.min_radius.is_finite() {
            return Err("grade and radius limits must be finite".into());
        }
        Ok(())
    }

    /// Closed curves wrap the Catmull-Rom neighbours; rivers are never closed and a closed curve needs 3 points.
    pub fn is_closed(&self) -> bool {
        self.closed && self.kind != SplineKind::River && self.points.len() >= 3
    }

    pub fn point_width(&self, p: &ControlPoint) -> f32 {
        p.width.unwrap_or(self.width)
    }

    /// Distance from the centreline beyond which the spline has no effect.
    pub fn influence_radius(&self) -> f32 {
        let w = self.points.iter().map(|p| self.point_width(p)).fold(self.width, f32::max);
        w * 0.5 + self.falloff
    }

    /// Sampled centreline (x, z, y, width). See the module docs for the exact rules.
    pub fn polyline(&self) -> Vec<Sample> {
        self.polyline_segments().0
    }

    /// The §5.4 f32 polyline: same sampling as [`Spline::polyline`], with depth and height.
    pub fn polyline_f32(&self) -> Vec<SampleF32> {
        self.polyline().into_iter().map(|q| SampleF32 { x: q[0], z: q[1], y: q[2], w: q[3], depth: self.depth, height: self.height }).collect()
    }

    /// The polyline plus, for each polyline segment, the control segment (index of its first point) it lies on.
    pub fn polyline_segments(&self) -> (Vec<Sample>, Vec<usize>) {
        let p = &self.points;
        let n = p.len();
        match n {
            0 => return (vec![], vec![]),
            1 => return (vec![[p[0].x, p[0].z, p[0].y, self.point_width(&p[0])]], vec![]),
            _ => {}
        }
        let closed = self.is_closed();
        let segs = if closed { n } else { n - 1 };
        let at = |k: isize| -> usize { if closed { k.rem_euclid(n as isize) as usize } else { k.clamp(0, n as isize - 1) as usize } };
        let mut out: Vec<Sample> = Vec::new();
        let mut seg: Vec<usize> = Vec::new();
        out.push([p[0].x, p[0].z, p[0].y, self.point_width(&p[0])]);
        for k in 0..segs as isize {
            let (q0, a, b, q3) = (&p[at(k - 1)], &p[at(k)], &p[at(k + 1)], &p[at(k + 2)]);
            let (ax, az, bx, bz) = (a.x as f64, a.z as f64, b.x as f64, b.z as f64);
            let chord = ((bx - ax).powi(2) + (bz - az).powi(2)).sqrt();
            let steps = ((chord / 2.0).ceil() as usize).clamp(1, 4000);
            let bez = match (a.handle_out, b.handle_in) {
                (Some(o), Some(i)) => Some(([ax + o[0] as f64, az + o[2] as f64], [bx + i[0] as f64, bz + i[2] as f64])),
                _ => None,
            };
            let (wa, wb) = (self.point_width(a) as f64, self.point_width(b) as f64);
            for s in 1..=steps {
                seg.push(k as usize);
                if s == steps {
                    out.push([b.x, b.z, b.y, wb as f32]);
                    break;
                }
                let t = s as f64 / steps as f64;
                let (x, z) = match bez {
                    Some((c1, c2)) => {
                        let u = 1.0 - t;
                        let (k0, k1, k2, k3) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                        (k0 * ax + k1 * c1[0] + k2 * c2[0] + k3 * bx, k0 * az + k1 * c1[1] + k2 * c2[1] + k3 * bz)
                    }
                    None => {
                        let cr = |p0: f64, p1: f64, p2: f64, p3: f64| {
                            0.5 * (2.0 * p1 + (-p0 + p2) * t + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t * t + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t * t * t)
                        };
                        (cr(q0.x as f64, ax, bx, q3.x as f64), cr(q0.z as f64, az, bz, q3.z as f64))
                    }
                };
                let y = a.y as f64 + (b.y as f64 - a.y as f64) * t;
                out.push([x as f32, z as f32, y as f32, (wa + (wb - wa) * t) as f32]);
            }
        }
        (out, seg)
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

    /// Nearest polyline point per sample of `rect`: (distance, y, width). Distance is infinite out of reach.
    fn nearest(&self, spec: &TerrainSpec, rect: Rect, samples: &[Sample]) -> (Vec<f32>, Vec<f32>, Vec<f32>) {
        let w = rect.width() as usize;
        let n = w * rect.height() as usize;
        let (mut bd, mut by, mut bw) = (vec![f32::INFINITY; n], vec![0.0f32; n], vec![0.0f32; n]);
        let reach = self.influence_radius();
        for s in samples.windows(2) {
            let (a, b) = (s[0], s[1]);
            let sr = world_rect(spec, a[0].min(b[0]) - reach, a[1].min(b[1]) - reach, a[0].max(b[0]) + reach, a[1].max(b[1]) + reach).intersect(rect);
            if sr.is_empty() {
                continue;
            }
            let (ax, az, bx, bz) = (a[0] as f64, a[1] as f64, b[0] as f64, b[1] as f64);
            let (ex, ez) = (bx - ax, bz - az);
            let l2 = ex * ex + ez * ez;
            for j in sr.y0..sr.y1 {
                for i in sr.x0..sr.x1 {
                    let (x, z) = spec.sample_xz(i, j);
                    let (x, z) = (x as f64, z as f64);
                    let t = if l2 > 0.0 { (((x - ax) * ex + (z - az) * ez) / l2).clamp(0.0, 1.0) } else { 0.0 };
                    let d = ((x - (ax + ex * t)).powi(2) + (z - (az + ez * t)).powi(2)).sqrt() as f32;
                    let k = (j - rect.y0) as usize * w + (i - rect.x0) as usize;
                    if d < bd[k] {
                        bd[k] = d;
                        by[k] = (a[2] as f64 + (b[2] as f64 - a[2] as f64) * t) as f32;
                        bw[k] = (a[3] as f64 + (b[3] as f64 - a[3] as f64) * t) as f32;
                    }
                }
            }
        }
        (bd, by, bw)
    }

    fn weight(&self, d: f64, hw: f64) -> f64 {
        if d <= hw {
            return 1.0;
        }
        let t = (d - hw) / (self.falloff as f64).max(0.001);
        match self.profile {
            SplineProfile::Smooth => 1.0 - smoothstep(t),
            SplineProfile::Linear => (1.0 - t).max(0.0),
        }
    }

    /// New height for current height `h`, profile elevation `y`, distance `d` and half-width `hw`.
    fn effect(&self, h: f64, y: f64, d: f64, hw: f64) -> f64 {
        let w = self.weight(d, hw);
        let (depth, height) = (self.depth as f64, self.height as f64);
        match self.kind {
            SplineKind::Road | SplineKind::Path => h + (y - h) * w,
            SplineKind::River => {
                let target = if d <= hw && hw > 0.0 { y - depth * (1.0 - (d / hw).powi(2)) } else { y };
                h + (target - h).min(0.0) * w
            }
            SplineKind::Ridge => h + height * w,
            SplineKind::Valley => h - depth * w,
            SplineKind::Custom => match self.settings.mode {
                SplineMode::Raise => h + height * w,
                SplineMode::Lower => h - depth * w,
                SplineMode::Flatten => h + (y - h) * w,
            },
        }
    }

    /// Applies the modifier to `heights` (row-major over `rect`); `protect` covers the same rect.
    pub fn apply(&self, spec: &TerrainSpec, rect: Rect, heights: &mut [f32], protect: &[f32], samples: &[Sample]) {
        if samples.len() < 2 || rect.is_empty() {
            return;
        }
        let (bd, by, bw) = self.nearest(spec, rect, samples);
        let reach = self.influence_radius();
        for k in 0..bd.len() {
            if bd[k] > reach {
                continue;
            }
            let keep = 1.0 - protect[k].clamp(0.0, 1.0) as f64;
            let h = heights[k] as f64;
            let new = self.effect(h, by[k] as f64, bd[k] as f64, bw[k] as f64 * 0.5);
            heights[k] = (h + (new - h) * keep) as f32;
        }
    }

    /// Sets `out` (material indices over `rect`) to this spline's material where d ≤ width/2.
    pub fn paint_material(&self, spec: &TerrainSpec, rect: Rect, out: &mut [u8], samples: &[Sample]) {
        let Some(m) = self.material else { return };
        if samples.len() < 2 || rect.is_empty() {
            return;
        }
        let (bd, _, bw) = self.nearest(spec, rect, samples);
        for k in 0..bd.len() {
            if bd[k] <= bw[k] * 0.5 {
                out[k] = m.index();
            }
        }
    }

    pub fn diagnostics(&self, spec: Option<&TerrainSpec>) -> Diagnostics {
        self.diagnostics_for(&self.polyline(), spec)
    }

    /// Diagnostics (schema §5.5) from an already sampled polyline.
    pub fn diagnostics_for(&self, pl: &[Sample], spec: Option<&TerrainSpec>) -> Diagnostics {
        let mut d = Diagnostics { min_radius: f32::INFINITY, ..Default::default() };
        let grades = self.kind.grades();
        for (s, w) in pl.windows(2).enumerate() {
            let run = ((w[1][0] - w[0][0]).powi(2) + (w[1][1] - w[0][1]).powi(2)).sqrt();
            d.length += run;
            let rise = w[1][2] - w[0][2];
            if run > 1e-3 {
                let g = rise.abs() / run * 100.0;
                d.max_grade_pct = d.max_grade_pct.max(g);
                if grades && g > self.settings.max_grade_pct {
                    d.issues.push((s, IssueKind::SteepGrade));
                }
            }
            if self.kind == SplineKind::River && rise > 1e-3 {
                d.issues.push((s, IssueKind::Uphill));
            }
        }
        // Turning radius from the circumcircle of samples 4 apart (road and path).
        let gap = 4;
        if pl.len() > 2 * gap {
            for k in gap..pl.len() - gap {
                let (a, b, c) = (pl[k - gap], pl[k], pl[k + gap]);
                let r = circumradius([a[0], a[1]], [b[0], b[1]], [c[0], c[1]]);
                d.min_radius = d.min_radius.min(r);
                if grades && r < self.settings.min_radius {
                    d.issues.push((k, IssueKind::TightBend));
                }
            }
        }
        // Non-adjacent polyline segments that cross in XZ.
        let m = pl.len().saturating_sub(1);
        if m > SELF_INTERSECT_MAX_SEGMENTS {
            d.self_intersection_skipped = true;
        } else {
            let closed = self.is_closed();
            let mut hit = vec![false; m];
            for i in 0..m {
                for j in i + 2..m {
                    if closed && i == 0 && j == m - 1 {
                        continue;
                    }
                    if segments_cross(pl[i], pl[i + 1], pl[j], pl[j + 1]) {
                        hit[i] = true;
                        hit[j] = true;
                    }
                }
            }
            d.issues.extend(hit.iter().enumerate().filter(|(_, h)| **h).map(|(i, _)| (i, IssueKind::SelfIntersection)));
        }
        if let Some(s) = spec {
            let (fw, fl) = s.footprint();
            d.outside = self
                .points
                .iter()
                .enumerate()
                .filter(|(_, p)| p.x < s.origin[0] || p.x > s.origin[0] + fw || p.z < s.origin[2] || p.z > s.origin[2] + fl)
                .map(|(i, _)| i)
                .collect();
        }
        // Voxel budget: 4-stud columns under the influence capsule × vertical layers spanned.
        let r = self.influence_radius() as f64;
        let mut area = d.length as f64 * 2.0 * r + std::f64::consts::PI * r * r;
        if let Some(s) = spec {
            let (fw, fl) = s.footprint();
            area = area.min(fw as f64 * fl as f64);
        }
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        for p in &self.points {
            lo = lo.min(p.y);
            hi = hi.max(p.y);
        }
        let span = if self.points.is_empty() { 0.0 } else { (hi - lo) as f64 } + self.depth as f64 + self.height as f64;
        d.voxel_columns = (area / 16.0).ceil() as u64;
        d.voxel_layers = ((span / 4.0).ceil() as u64).max(1);
        d.voxel_budget_exceeded = d.voxel_columns.saturating_mul(d.voxel_layers) > VOXEL_BUDGET;
        d
    }

    /// Reverses the direction of travel (swapping each point's handles).
    pub fn reverse(&mut self) {
        self.points.reverse();
        for p in &mut self.points {
            std::mem::swap(&mut p.handle_in, &mut p.handle_out);
        }
    }

    /// Lowers each point to at most the previous elevation.
    pub fn make_downhill(&mut self) {
        for k in 1..self.points.len() {
            self.points[k].y = self.points[k].y.min(self.points[k - 1].y);
        }
    }
}

fn segments_cross(a: Sample, b: Sample, c: Sample, d: Sample) -> bool {
    let o = |p: Sample, q: Sample, r: Sample| (q[0] as f64 - p[0] as f64) * (r[1] as f64 - p[1] as f64) - (q[1] as f64 - p[1] as f64) * (r[0] as f64 - p[0] as f64);
    let (d1, d2, d3, d4) = (o(c, d, a), o(c, d, b), o(a, b, c), o(a, b, d));
    d1 * d2 < 0.0 && d3 * d4 < 0.0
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

/// Material index meaning "none" for [`Spline::paint_material`] buffers.
pub const NO_MATERIAL: u8 = NO_OVERRIDE;

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> TerrainSpec {
        TerrainSpec::from_footprint(256.0, 256.0, 4.0).unwrap()
    }

    fn sp(kind: SplineKind, pts: &[(f32, f32, f32)]) -> Spline {
        let mut s = Spline::new(1, kind, "t", ControlPoint::new(pts[0].0, pts[0].1, pts[0].2));
        s.points = pts.iter().map(|p| ControlPoint::new(p.0, p.1, p.2)).collect();
        s
    }

    fn run(s: &Spline, base: f32, protect: Option<&dyn Fn(f32, f32) -> f32>) -> (TerrainSpec, Vec<f32>) {
        let sp = spec();
        let n = sp.sample_count();
        let mut h = vec![base; n];
        let mut p = vec![0.0f32; n];
        if let Some(f) = protect {
            for j in 0..sp.rows {
                for i in 0..sp.columns {
                    let (x, z) = sp.sample_xz(i, j);
                    p[(j * sp.columns + i) as usize] = f(x, z);
                }
            }
        }
        s.apply(&sp, sp.full_rect(), &mut h, &p, &s.polyline());
        (sp, h)
    }

    fn at(sp: &TerrainSpec, h: &[f32], x: f32, z: f32) -> f32 {
        let (gx, gz) = sp.world_to_grid(x, z);
        h[(gz.round() as u32 * sp.columns + gx.round() as u32) as usize]
    }

    #[test]
    fn road_grades_to_profile_and_respects_protection() {
        let mut road = sp(SplineKind::Road, &[(-100.0, 0.0, 10.0), (100.0, 0.0, 30.0)]);
        road.width = 16.0;
        road.falloff = 8.0;
        road.settings.max_grade_pct = 5.0;
        let (s, h) = run(&road, 0.0, Some(&|x, _| if (x - 60.0).abs() < 3.0 { 1.0 } else { 0.0 }));
        assert!((at(&s, &h, -2.0, 2.0) - 20.0).abs() < 0.6, "mid-road elevation {}", at(&s, &h, -2.0, 2.0));
        assert_eq!(at(&s, &h, -2.0, 50.0), 0.0, "outside influence unchanged");
        assert_eq!(at(&s, &h, 62.0, 2.0), 0.0, "protected sample unchanged");
        let d = road.diagnostics(None);
        assert!(d.max_grade_pct > 9.0 && d.count(IssueKind::SteepGrade) > 0);
        assert!((d.length - 200.0).abs() < 1.0);
    }

    #[test]
    fn path_is_a_narrow_grading_spline() {
        let path = sp(SplineKind::Path, &[(-100.0, 0.0, 10.0), (100.0, 0.0, 10.0)]);
        let (s, h) = run(&path, 3.0, None);
        assert!((at(&s, &h, 0.0, 2.0) - 10.0).abs() < 1e-3);
        assert_eq!(at(&s, &h, 0.0, 40.0), 3.0);
    }

    #[test]
    fn river_carves_only_and_flags_uphill() {
        let mut river = sp(SplineKind::River, &[(0.0, -100.0, 20.0), (0.0, 100.0, 25.0)]);
        river.width = 20.0;
        river.depth = 5.0;
        river.falloff = 8.0;
        let (_, h) = run(&river, 5.0, None);
        assert!(h.iter().all(|v| *v <= 5.0), "river never raises terrain");
        assert!(river.diagnostics(None).count(IssueKind::Uphill) > 0);
        let (_, h2) = run(&river, 40.0, None);
        assert!(h2.iter().cloned().fold(f32::MAX, f32::min) < 20.0, "channel carved below water surface");
        river.closed = true;
        assert!(!river.is_closed(), "rivers are never closed");
    }

    #[test]
    fn ridge_raises_valley_lowers_and_custom_modes() {
        let pts = [(-100.0, 0.0, 0.0), (100.0, 0.0, 0.0)];
        let mut ridge = sp(SplineKind::Ridge, &pts);
        ridge.height = 12.0;
        let (s, h) = run(&ridge, 5.0, None);
        assert!((at(&s, &h, 0.0, 0.0) - 17.0).abs() < 1e-4);
        assert!(h.iter().all(|v| *v >= 5.0));
        let mut valley = sp(SplineKind::Valley, &pts);
        valley.depth = 9.0;
        let (s, h) = run(&valley, 5.0, None);
        assert!((at(&s, &h, 0.0, 0.0) + 4.0).abs() < 1e-4);
        let mut c = sp(SplineKind::Custom, &[(-100.0, 0.0, 33.0), (100.0, 0.0, 33.0)]);
        c.settings.mode = SplineMode::Raise;
        c.height = 4.0;
        assert!((at(&run(&c, 5.0, None).0, &run(&c, 5.0, None).1, 0.0, 0.0) - 9.0).abs() < 1e-4);
        c.settings.mode = SplineMode::Lower;
        c.depth = 2.0;
        assert!((at(&run(&c, 5.0, None).0, &run(&c, 5.0, None).1, 0.0, 0.0) - 3.0).abs() < 1e-4);
        c.settings.mode = SplineMode::Flatten;
        assert!((at(&run(&c, 5.0, None).0, &run(&c, 5.0, None).1, 0.0, 0.0) - 33.0).abs() < 1e-4);
    }

    #[test]
    fn weight_profiles_and_falloff() {
        let mut s = sp(SplineKind::Ridge, &[(-100.0, 0.0, 0.0), (100.0, 0.0, 0.0)]);
        s.width = 10.0;
        s.falloff = 20.0;
        s.height = 10.0;
        assert_eq!(s.weight(5.0, 5.0), 1.0);
        assert!((s.weight(15.0, 5.0) - 0.5).abs() < 1e-12, "smoothstep(0.5) = 0.5");
        s.profile = SplineProfile::Linear;
        assert!((s.weight(10.0, 5.0) - 0.75).abs() < 1e-12);
        assert_eq!(s.weight(26.0, 5.0), 0.0);
        assert_eq!(s.influence_radius(), 25.0);
    }

    #[test]
    fn step_count_and_per_point_width() {
        let mut s = sp(SplineKind::Road, &[(0.0, 0.0, 0.0), (11.0, 0.0, 4.0)]);
        s.points[0].width = Some(10.0);
        s.points[1].width = Some(20.0);
        let pl = s.polyline();
        assert_eq!(pl.len(), 1 + 6, "ceil(11 / 2) = 6 steps");
        assert_eq!(pl[0][3], 10.0);
        assert!((pl[3][3] - 15.0).abs() < 1e-5 && (pl[3][2] - 2.0).abs() < 1e-5, "y and width are linear in t");
        assert_eq!(pl[6], [11.0, 0.0, 4.0, 20.0]);
        assert_eq!(sp(SplineKind::Road, &[(0.0, 0.0, 0.0), (0.0, 0.0, 1.0)]).polyline().len(), 2, "zero chord still yields one step");
        assert_eq!(sp(SplineKind::Road, &[(0.0, 0.0, 0.0), (20000.0, 0.0, 1.0)]).polyline().len(), 1 + 4000);
        assert_eq!(s.influence_radius(), 10.0 + 12.0);
    }

    #[test]
    fn catmull_rom_is_clamped_open_and_wrapped_closed() {
        let pts = [(0.0, 0.0, 0.0), (20.0, 0.0, 0.0), (20.0, 20.0, 0.0), (0.0, 20.0, 0.0)];
        let open = sp(SplineKind::Road, &pts);
        let po = open.polyline();
        assert_eq!(po[0], [0.0, 0.0, 0.0, 16.0]);
        assert_eq!(*po.last().unwrap(), [0.0, 20.0, 0.0, 16.0]);
        // Midpoint of the first open segment uses the clamped neighbour P0 twice.
        let seg = 10; // 20 studs / 2
        let mid = po[seg / 2];
        let expect = 0.5 * (2.0 * 0.0 + (-0.0 + 20.0) * 0.5 + (2.0 * 0.0 - 5.0 * 0.0 + 4.0 * 20.0 - 20.0) * 0.25 + (-0.0 + 3.0 * 0.0 - 3.0 * 20.0 + 20.0) * 0.125);
        assert!((mid[0] - expect).abs() < 1e-4, "{} vs {expect}", mid[0]);
        let mut closed = open.clone();
        closed.closed = true;
        let pc = closed.polyline();
        assert_eq!(pc.len(), 1 + 4 * 10 + 0, "four 20-stud segments including the closing one");
        assert_eq!(pc.last().unwrap()[..2], [0.0, 0.0], "closing segment returns to the first point");
        // Wrapped neighbours make the closed curve differ from the clamped one at the first segment.
        assert_ne!(pc[5], po[5]);
        // A closed curve of three or fewer points than needed falls back to open.
        let mut two = sp(SplineKind::Road, &pts[..2]);
        two.closed = true;
        assert!(!two.is_closed());
    }

    #[test]
    fn bezier_segments_use_handles_only_when_both_exist() {
        let mut s = sp(SplineKind::Road, &[(0.0, 0.0, 0.0), (40.0, 0.0, 0.0)]);
        s.points[0].handle_out = Some([0.0, 0.0, 30.0]);
        s.points[1].handle_in = Some([0.0, 0.0, 30.0]);
        let pl = s.polyline();
        let mid = pl[pl.len() / 2];
        // B(0.5) = (P0 + 3·C1 + 3·C2 + P1)/8 with C1 = (0,30), C2 = (40,30).
        assert!((mid[0] - 20.0).abs() < 1e-4 && (mid[1] - 22.5).abs() < 1e-4, "{mid:?}");
        s.points[1].handle_in = None;
        let straight = s.polyline();
        assert!(straight.iter().all(|q| q[1].abs() < 1e-4), "one handle alone leaves the segment Catmull-Rom");
        s.points[1].handle_in = Some([0.0, 0.0, 30.0]);
        s.reverse();
        assert_eq!(s.points[0].handle_out, Some([0.0, 0.0, 30.0]), "reverse swaps handles");
    }

    #[test]
    fn diagnostics_cover_bend_intersection_outside_and_voxels() {
        let road = sp(SplineKind::Road, &[(0.0, 0.0, 0.0), (10.0, 10.0, 0.0), (0.0, 20.0, 0.0), (-10.0, 10.0, 0.0), (0.0, 0.0, 0.0)]);
        assert!(road.diagnostics(None).count(IssueKind::TightBend) > 0);
        let cross = sp(SplineKind::Ridge, &[(-50.0, -50.0, 0.0), (50.0, 50.0, 0.0), (50.0, -50.0, 0.0), (-50.0, 50.0, 0.0)]);
        assert!(cross.diagnostics(None).count(IssueKind::SelfIntersection) >= 2);
        let straight = sp(SplineKind::Ridge, &[(-50.0, 0.0, 0.0), (50.0, 0.0, 0.0)]);
        assert_eq!(straight.diagnostics(None).count(IssueKind::SelfIntersection), 0);
        let out = sp(SplineKind::Ridge, &[(-50.0, 0.0, 0.0), (500.0, 0.0, 0.0)]);
        assert_eq!(out.diagnostics(Some(&spec())).outside, vec![1]);
        let mut huge = sp(SplineKind::Valley, &[(-900000.0, 0.0, 0.0), (900000.0, 0.0, 900.0)]);
        huge.depth = 900.0;
        assert!(huge.diagnostics(None).voxel_budget_exceeded);
        assert!(!straight.diagnostics(None).voxel_budget_exceeded);
        let mut closed = cross.clone();
        closed.closed = true;
        assert!(closed.diagnostics(None).count(IssueKind::SelfIntersection) > 0);
    }

    #[test]
    fn material_covers_only_the_half_width() {
        let mut road = sp(SplineKind::Road, &[(-100.0, 0.0, 10.0), (100.0, 0.0, 10.0)]);
        road.material = Some(Material::Asphalt);
        let s = spec();
        let mut out = vec![NO_MATERIAL; s.sample_count()];
        road.paint_material(&s, s.full_rect(), &mut out, &road.polyline());
        let at = |x: f32, z: f32| {
            let (gx, gz) = s.world_to_grid(x, z);
            out[(gz.round() as u32 * s.columns + gx.round() as u32) as usize]
        };
        assert_eq!(at(0.0, 2.0), Material::Asphalt.index());
        assert_eq!(at(0.0, 12.0), NO_MATERIAL, "outside half-width 8");
    }

    #[test]
    fn legacy_project_json_deserialises() {
        let old = r#"{"id":7,"name":"Road 1","kind":{"Road":{"width":16.0,"shoulder":12.0,"max_grade_pct":9.0,"min_radius":30.0}},
            "points":[{"x":0.0,"z":0.0,"y":1.0},{"x":50.0,"z":0.0,"y":2.0}],"enabled":true}"#;
        let s: Spline = serde_json::from_str(old).unwrap();
        assert_eq!((s.kind, s.width, s.falloff, s.uuid.as_str()), (SplineKind::Road, 16.0, 12.0, "7"));
        assert_eq!((s.settings.max_grade_pct, s.settings.min_radius), (9.0, 30.0));
        let old = r#"{"id":8,"name":"River 1","kind":{"River":{"width":24.0,"depth":6.0,"bank":16.0}},"points":[],"enabled":false}"#;
        let r: Spline = serde_json::from_str(old).unwrap();
        assert_eq!((r.kind, r.depth, r.falloff, r.enabled), (SplineKind::River, 6.0, 16.0, false));
        // The current format round-trips exactly, including unknown settings and metadata.
        let mut n = sp(SplineKind::Custom, &[(0.0, 0.0, 1.0), (9.0, 0.0, 2.0)]);
        n.material = Some(Material::Sand);
        n.settings.extra.insert("future".into(), serde_json::json!({"a": 1}));
        n.metadata.insert("note".into(), "hi".into());
        n.points[0].handle_out = Some([1.0, 0.0, 2.0]);
        n.points[1].width = Some(3.0);
        let back: Spline = serde_json::from_str(&serde_json::to_string(&n).unwrap()).unwrap();
        assert_eq!(back, n);
        n.validate().unwrap();
        assert!(new_uuid() != new_uuid() && new_uuid().len() == 36);
    }
}
