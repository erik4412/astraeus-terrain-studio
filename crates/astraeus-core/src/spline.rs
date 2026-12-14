//! Editable splines (road, path, river, stream, ridge, valley, custom), evaluated as
//! terrain modifiers on top of the layer stack (document order). The geometry
//! and cross-sections are specified in `docs/wfgworld-schema.md` §4–§5 (schema 1.2),
//! and the Luau port in WorldForger must match them.
//!
//! Curve (§5.1): each point has a `mode` (smooth, linear, corner) and a `tangent`
//! (auto, manual, or absent = 1.1 legacy). Each segment end gets a facing control
//! (AUTO, EXPLICIT(v), LEGACY(v)) and a fixed table picks a straight line, a cubic
//! Bézier or uniform Catmull-Rom (end neighbours clamped when open, wrapped when
//! closed). 1.1 data reproduces 1.1 geometry bit for bit. Steps per segment:
//! `clamp(ceil(chord/2), 1, 4000)`; elevation, width, depth and height are linear in t.
//! Math is done in f64; samples are stored as f32 (the §5.4 f32 polyline).
//!
//! Effect at distance d from the nearest polyline point (y, hw = width/2, e = edge width,
//! dp = depth, ht = height there):
//!   w(d) = 1 for d ≤ hw + e, then smooth `1 − smoothstep(t)` or linear `max(0, 1 − t)`
//!   with t = (d − hw − e) / max(falloff, 0.001).
//!   road, path:  h' = h + (y − h)·w          river, stream: target = y − dp·(1 − (d/hw)²) for d ≤ hw,
//!   ridge:       h' = h + ht·w                        else y;  h' = h + min(0, target − h)·w
//!   valley:      h' = h − dp·w               custom: raise / lower / flatten as above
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

/// One polyline sample: x, z, y (relative to the datum), width, depth, height.
pub type Sample = [f32; 6];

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

/// Point mode (§4, §5.1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PointMode {
    #[default]
    Smooth,
    Linear,
    Corner,
}

impl PointMode {
    pub const ALL: [PointMode; 3] = [PointMode::Smooth, PointMode::Linear, PointMode::Corner];
    pub fn label(self) -> &'static str {
        match self {
            PointMode::Smooth => "Smooth",
            PointMode::Linear => "Linear",
            PointMode::Corner => "Corner",
        }
    }
    pub fn slug(self) -> &'static str {
        match self {
            PointMode::Smooth => "smooth",
            PointMode::Linear => "linear",
            PointMode::Corner => "corner",
        }
    }
    pub fn from_slug(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.slug() == s)
    }
}

/// Tangent source. `None` on a point means 1.1 legacy data (handles used only when both facing
/// handles of a segment exist).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tangent {
    Auto,
    Manual,
}

fn is_smooth(m: &PointMode) -> bool {
    *m == PointMode::Smooth
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ControlPoint {
    pub x: f32,
    pub z: f32,
    pub y: f32,
    /// Overrides the spline width at this point; interpolated linearly along the curve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
    /// Override of the spline depth / height at this point (interpolated like width).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f32>,
    /// Offsets (x, y, z) from the point; only x and z affect geometry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handle_in: Option<[f32; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handle_out: Option<[f32; 3]>,
    #[serde(default, skip_serializing_if = "is_smooth")]
    pub mode: PointMode,
    /// None = 1.1 legacy point (project files before format 5 and 1.1 packages).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tangent: Option<Tangent>,
}

impl ControlPoint {
    /// A smooth point with automatic tangent (schema 1.2).
    pub fn new(x: f32, z: f32, y: f32) -> Self {
        Self { x, z, y, width: None, depth: None, height: None, handle_in: None, handle_out: None, mode: PointMode::Smooth, tangent: Some(Tangent::Auto) }
    }

    /// A 1.1 legacy point (tangent absent).
    pub fn legacy(x: f32, z: f32, y: f32) -> Self {
        Self { tangent: None, ..Self::new(x, z, y) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SplineKind {
    Road,
    Path,
    River,
    Stream,
    Ridge,
    Valley,
    Custom,
}

impl SplineKind {
    pub const ALL: [SplineKind; 7] = [SplineKind::Road, SplineKind::Path, SplineKind::River, SplineKind::Stream, SplineKind::Ridge, SplineKind::Valley, SplineKind::Custom];

    pub fn label(self) -> &'static str {
        match self {
            SplineKind::Road => "Road",
            SplineKind::Path => "Path",
            SplineKind::River => "River",
            SplineKind::Stream => "Stream",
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
            SplineKind::Stream => "stream",
            SplineKind::Ridge => "ridge",
            SplineKind::Valley => "valley",
            SplineKind::Custom => "custom",
        }
    }

    pub fn from_slug(s: &str) -> Option<SplineKind> {
        Self::ALL.into_iter().find(|k| k.slug() == s)
    }

    /// Package component type and its 1.1-compatible version (schema §4). A spline that uses
    /// 1.2 geometry is written one version higher ([`Spline::component_version`]).
    pub fn component(self) -> (&'static str, u32) {
        match self {
            SplineKind::Road => ("path.road", 2),
            SplineKind::Path => ("path.trail", 1),
            SplineKind::River => ("water.river", 2),
            SplineKind::Stream => ("water.stream", 1),
            SplineKind::Ridge => ("terrain.ridge", 1),
            SplineKind::Valley => ("terrain.valley", 1),
            SplineKind::Custom => ("terrain.modifier", 1),
        }
    }

    /// Newest component version of this kind (banked road/path: one above the 1.2 geometry version, §5.5a).
    pub fn max_version(self) -> u32 {
        match self {
            SplineKind::Stream => 1,
            k if k.grades() => k.component().1 + 2,
            k => k.component().1 + 1,
        }
    }

    /// Roads and paths grade the terrain to their profile and are checked for grade and bends.
    pub fn grades(self) -> bool {
        matches!(self, SplineKind::Road | SplineKind::Path)
    }

    /// Rivers and streams: carve-only beds, flow from first to last point, never closed, fill water.
    pub fn is_water(self) -> bool {
        matches!(self, SplineKind::River | SplineKind::Stream)
    }

    /// Whether the kind has an edge width (`shoulder` for road/path, `bank` for river/stream).
    pub fn has_edge(self) -> bool {
        self.grades() || self.is_water()
    }

    /// Default (width, falloff, depth, height) for a new spline of this kind.
    pub fn defaults(self) -> (f32, f32, f32, f32) {
        match self {
            SplineKind::Road => (16.0, 12.0, 0.0, 0.0),
            SplineKind::Path => (4.0, 6.0, 0.0, 0.0),
            SplineKind::River => (24.0, 16.0, 6.0, 0.0),
            SplineKind::Stream => (6.0, 4.0, 1.5, 0.0),
            SplineKind::Ridge => (24.0, 40.0, 0.0, 20.0),
            SplineKind::Valley => (24.0, 40.0, 15.0, 0.0),
            SplineKind::Custom => (24.0, 24.0, 10.0, 10.0),
        }
    }

    /// Default edge width (shoulder / bank) for a new spline.
    pub fn default_edge(self) -> f32 {
        if self == SplineKind::Stream { 2.0 } else { 0.0 }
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
    /// Road/path banking (F80, schema §5.5a): cross-slope in percent at the minimum bend radius or
    /// tighter, outer edge up. 0 = off.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub bank_pct: f32,
    /// Unknown keys, preserved verbatim.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

fn is_zero(v: &f32) -> bool {
    *v == 0.0
}

/// Largest banking cross-slope (§5.5a), in percent.
pub const MAX_BANK_PCT: f32 = 30.0;

impl Default for SplineSettings {
    fn default() -> Self {
        Self { max_grade_pct: 12.0, min_radius: 40.0, mode: SplineMode::Raise, bank_pct: 0.0, extra: BTreeMap::new() }
    }
}

/// The export revision that last wrote a spline's content, and the content hash it had then
/// (keeps `ownership.source_revision`, and so the fingerprint, stable across unchanged exports).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceRevision {
    pub revision: u64,
    pub content_crc: u32,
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
    /// Edge width: `shoulder` (road, path) or `bank` (river, stream); ignored for other kinds.
    pub edge: f32,
    pub profile: SplineProfile,
    pub material: Option<Material>,
    /// Material of the shoulder / bank zone (hw < d ≤ hw + edge).
    pub edge_material: Option<Material>,
    pub seed: u64,
    pub settings: SplineSettings,
    pub metadata: Map<String, Value>,
    pub source: SourceRevision,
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
    edge: f32,
    #[serde(default)]
    profile: Option<SplineProfile>,
    #[serde(default)]
    material: Option<Material>,
    #[serde(default)]
    edge_material: Option<Material>,
    #[serde(default)]
    seed: u64,
    #[serde(default)]
    settings: Option<SplineSettings>,
    #[serde(default)]
    metadata: Map<String, Value>,
    #[serde(default)]
    source: SourceRevision,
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
            edge: r.edge,
            profile: r.profile.unwrap_or_default(),
            material: r.material,
            edge_material: r.edge_material,
            seed: r.seed,
            settings: r.settings.unwrap_or_default(),
            metadata: r.metadata,
            source: r.source,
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
    /// Mean absolute grade over the length (roads/paths: the ride; rivers: the fall).
    pub mean_grade_pct: f32,
    pub min_radius: f32,
    pub length: f32,
    /// Total drop from the first to the last sample (positive = downhill).
    pub drop: f32,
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

/// Facing control of a segment end (§5.1).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Facing {
    Auto,
    Explicit(f64, f64),
    Legacy(f64, f64),
}

fn facing(p: &ControlPoint, h: Option<[f32; 3]>) -> Facing {
    let v = |h: Option<[f32; 3]>| h.map_or((0.0, 0.0), |h| (h[0] as f64, h[2] as f64));
    match (p.mode, p.tangent) {
        (PointMode::Linear, _) => Facing::Explicit(0.0, 0.0),
        (_, Some(Tangent::Manual)) => {
            let (x, z) = v(h);
            Facing::Explicit(x, z)
        }
        (PointMode::Corner, _) => Facing::Explicit(0.0, 0.0),
        (PointMode::Smooth, Some(Tangent::Auto)) => Facing::Auto,
        (PointMode::Smooth, None) => match h {
            Some(_) => {
                let (x, z) = v(h);
                Facing::Legacy(x, z)
            }
            None => Facing::Auto,
        },
    }
}

/// Per-segment curve.
enum Curve {
    Line,
    Bezier([f64; 2], [f64; 2]),
    CatmullRom,
}

/// One cross-section query result: distance and interpolated y, width, depth, height.
#[derive(Clone, Copy)]
struct Near {
    d: f32,
    y: f32,
    w: f32,
    dp: f32,
    ht: f32,
    /// Banking: interpolated cross-slope and signed lateral distance (+ = left), 0 without banking.
    bank: f32,
    lat: f32,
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
            edge: kind.default_edge(),
            profile: SplineProfile::Smooth,
            material: None,
            edge_material: None,
            seed: 0,
            settings: SplineSettings::default(),
            metadata: Map::new(),
            source: SourceRevision::default(),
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
        if self.name.chars().count() > 80 {
            return Err("names are at most 80 characters".into());
        }
        let range = |v: f32, hi: f32| v.is_finite() && (0.0..=hi).contains(&v);
        for p in &self.points {
            let h = p.handle_in.iter().chain(p.handle_out.iter()).flatten();
            if ![p.x, p.y, p.z].into_iter().chain(h.copied()).all(ok) || p.width.is_some_and(|w| !range(w, 4096.0)) {
                return Err("control point values must be finite, within ±1,000,000, and widths 0–4096".into());
            }
            if p.depth.is_some_and(|v| !range(v, 1000.0)) || p.height.is_some_and(|v| !range(v, 1000.0)) {
                return Err("point depth and height must be 0–1000 studs".into());
            }
        }
        if !(self.width.is_finite() && self.width > 0.0 && self.width <= 4096.0 && range(self.falloff, 4096.0)) {
            return Err("width must be 0–4096 studs and falloff 0–4096 studs".into());
        }
        if !range(self.edge, 4096.0) {
            return Err("shoulder / bank width must be 0–4096 studs".into());
        }
        if !range(self.depth, 1000.0) || !range(self.height, 1000.0) {
            return Err("depth and height must be 0–1000 studs".into());
        }
        if !self.settings.max_grade_pct.is_finite() || !self.settings.min_radius.is_finite() {
            return Err("grade and radius limits must be finite".into());
        }
        if !range(self.settings.bank_pct, MAX_BANK_PCT) {
            return Err(format!("banking must be 0–{MAX_BANK_PCT}%"));
        }
        Ok(())
    }

    /// Whether the road/path banks on curves (§5.5a).
    pub fn banks(&self) -> bool {
        self.kind.grades() && self.settings.bank_pct > 0.0 && self.settings.min_radius > 0.0
    }

    /// Banking cross-slope per polyline sample (§5.5a); empty when the spline does not bank. Positive tilts the
    /// left side (+normal) down: signed curvature κ from samples k−4, k, k+4 (as the tight-bend check), 0 within
    /// 4 samples of either end; slope = sign(κ) · bank_pct/100 · clamp(min_radius·|κ|, 0, 1).
    pub fn bank_slopes(&self, pl: &[Sample]) -> Vec<f32> {
        if !self.banks() {
            return Vec::new();
        }
        let gap = 4;
        let mut out = vec![0.0f32; pl.len()];
        let (b, r) = (self.settings.bank_pct as f64 / 100.0, self.settings.min_radius as f64);
        for k in gap..pl.len().saturating_sub(gap) {
            let (p, q, s) = (pl[k - gap], pl[k], pl[k + gap]);
            let (ax, az, bx, bz, cx, cz) = (p[0] as f64, p[1] as f64, q[0] as f64, q[1] as f64, s[0] as f64, s[1] as f64);
            let area2 = (bx - ax) * (cz - az) - (bz - az) * (cx - ax);
            if area2.abs() < 1e-6 {
                continue;
            }
            let lens = ((bx - ax).hypot(bz - az)) * ((cx - bx).hypot(cz - bz)) * ((ax - cx).hypot(az - cz));
            let kappa = 2.0 * area2 / lens;
            out[k] = (kappa.signum() * b * (r * kappa.abs()).min(1.0)) as f32;
        }
        out
    }

    /// Closed curves wrap the Catmull-Rom neighbours; rivers and streams are never closed and a closed curve needs 3 points.
    pub fn is_closed(&self) -> bool {
        self.closed && !self.kind.is_water() && self.points.len() >= 3
    }

    pub fn point_width(&self, p: &ControlPoint) -> f32 {
        p.width.unwrap_or(self.width)
    }

    /// Effective edge width: shoulder/bank for road, path, river, stream; 0 otherwise.
    pub fn edge_width(&self) -> f32 {
        if self.kind.has_edge() { self.edge } else { 0.0 }
    }

    /// Distance from the centreline beyond which the spline has no effect.
    pub fn influence_radius(&self) -> f32 {
        let w = self.points.iter().map(|p| self.point_width(p)).fold(self.width, f32::max);
        w * 0.5 + self.edge_width() + self.falloff
    }

    /// Whether the spline uses a geometry-affecting 1.2 field (§3 minimum-version rule): a point
    /// mode other than smooth, a manual tangent without both handles, a per-point depth/height,
    /// or an edge width > 0. Also true when the 1.2 curve differs from what a 1.1 reader draws
    /// from the same points (for example a manual handle next to an automatic point).
    pub fn uses_12_geometry(&self) -> bool {
        let textual = self.edge_width() > 0.0
            || self.points.iter().any(|p| {
                p.mode != PointMode::Smooth || (p.tangent == Some(Tangent::Manual) && (p.handle_in.is_none() || p.handle_out.is_none())) || p.depth.is_some() || p.height.is_some()
            });
        textual || {
            let mut legacy = self.clone();
            for p in &mut legacy.points {
                p.mode = PointMode::Smooth;
                p.tangent = None;
            }
            legacy.polyline() != self.polyline()
        }
    }

    /// Component type and version this spline is written at (§3 minimum-version rule).
    pub fn component_version(&self) -> (&'static str, u32) {
        let (t, v) = self.kind.component();
        if self.banks() {
            // Banking is newer than 1.2 geometry: readers without it preserve the spline instead of drawing it flat.
            (t, v + 2)
        } else if self.kind != SplineKind::Stream && self.uses_12_geometry() {
            (t, v + 1)
        } else {
            (t, v)
        }
    }

    /// Sampled centreline (x, z, y, width, depth, height). See the module docs for the exact rules.
    pub fn polyline(&self) -> Vec<Sample> {
        self.polyline_segments().0
    }

    /// The §5.4 f32 polyline: identical to [`Spline::polyline`] (control points are stored as f32).
    pub fn polyline_f32(&self) -> Vec<SampleF32> {
        self.polyline().into_iter().map(|q| SampleF32 { x: q[0], z: q[1], y: q[2], w: q[3], depth: q[4], height: q[5] }).collect()
    }

    /// The polyline plus, for each polyline segment, the control segment (index of its first point) it lies on.
    pub fn polyline_segments(&self) -> (Vec<Sample>, Vec<usize>) {
        let p = &self.points;
        let n = p.len();
        let vals = |q: &ControlPoint| [q.y as f64, self.point_width(q) as f64, q.depth.unwrap_or(self.depth) as f64, q.height.unwrap_or(self.height) as f64];
        let emit = |q: &ControlPoint| {
            let v = vals(q);
            [q.x, q.z, v[0] as f32, v[1] as f32, v[2] as f32, v[3] as f32]
        };
        match n {
            0 => return (vec![], vec![]),
            1 => return (vec![emit(&p[0])], vec![]),
            _ => {}
        }
        let closed = self.is_closed();
        let segs = if closed { n } else { n - 1 };
        let at = |k: isize| -> usize { if closed { k.rem_euclid(n as isize) as usize } else { k.clamp(0, n as isize - 1) as usize } };
        let mut out: Vec<Sample> = Vec::new();
        let mut seg: Vec<usize> = Vec::new();
        out.push(emit(&p[0]));
        for k in 0..segs as isize {
            let (q0, a, b, q3) = (&p[at(k - 1)], &p[at(k)], &p[at(k + 1)], &p[at(k + 2)]);
            let (ax, az, bx, bz) = (a.x as f64, a.z as f64, b.x as f64, b.z as f64);
            let (p0x, p0z, p3x, p3z) = (q0.x as f64, q0.z as f64, q3.x as f64, q3.z as f64);
            let chord = ((bx - ax).powi(2) + (bz - az).powi(2)).sqrt();
            let steps = ((chord / 2.0).ceil() as usize).clamp(1, 4000);
            let (fo, fi) = (facing(a, a.handle_out), facing(b, b.handle_in));
            let fixed = |f: Facing| match f {
                Facing::Explicit(x, z) | Facing::Legacy(x, z) => Some((x, z)),
                Facing::Auto => None,
            };
            let curve = if a.mode == PointMode::Linear && b.mode == PointMode::Linear {
                Curve::Line
            } else {
                match (fo, fi) {
                    (Facing::Auto, Facing::Auto) | (Facing::Auto, Facing::Legacy(..)) | (Facing::Legacy(..), Facing::Auto) => Curve::CatmullRom,
                    _ => {
                        // Both fixed, or one EXPLICIT and the other AUTO (replaced by its Catmull-Rom control).
                        let (ox, oz) = fixed(fo).unwrap_or(((bx - p0x) / 6.0, (bz - p0z) / 6.0));
                        let (ix, iz) = fixed(fi).unwrap_or((-(p3x - ax) / 6.0, -(p3z - az) / 6.0));
                        Curve::Bezier([ax + ox, az + oz], [bx + ix, bz + iz])
                    }
                }
            };
            let (va, vb) = (vals(a), vals(b));
            for s in 1..=steps {
                seg.push(k as usize);
                if s == steps {
                    out.push(emit(b));
                    break;
                }
                let t = s as f64 / steps as f64;
                let (x, z) = match curve {
                    Curve::Line => (ax + (bx - ax) * t, az + (bz - az) * t),
                    Curve::Bezier(c1, c2) => {
                        let u = 1.0 - t;
                        let (k0, k1, k2, k3) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                        (k0 * ax + k1 * c1[0] + k2 * c2[0] + k3 * bx, k0 * az + k1 * c1[1] + k2 * c2[1] + k3 * bz)
                    }
                    Curve::CatmullRom => {
                        let cr = |p0: f64, p1: f64, p2: f64, p3: f64| {
                            0.5 * (2.0 * p1 + (-p0 + p2) * t + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t * t + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t * t * t)
                        };
                        (cr(p0x, ax, bx, p3x), cr(p0z, az, bz, p3z))
                    }
                };
                let l = |i: usize| (va[i] + (vb[i] - va[i]) * t) as f32;
                out.push([x as f32, z as f32, l(0), l(1), l(2), l(3)]);
            }
        }
        (out, seg)
    }

    /// Affected sample rectangle (None if the spline has fewer than 2 points).
    pub fn bounds(&self, spec: &TerrainSpec) -> Option<Rect> {
        if self.points.len() < 2 {
            return None;
        }
        self.bounds_of(spec, &self.polyline())
    }

    /// [`Spline::bounds`] from an already sampled polyline.
    pub fn bounds_of(&self, spec: &TerrainSpec, pl: &[Sample]) -> Option<Rect> {
        if pl.len() < 2 {
            return None;
        }
        let r = self.influence_radius() + spec.spacing;
        let (mut x0, mut z0, mut x1, mut z1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for q in pl {
            x0 = x0.min(q[0]);
            x1 = x1.max(q[0]);
            z0 = z0.min(q[1]);
            z1 = z1.max(q[1]);
        }
        Some(world_rect(spec, x0 - r, z0 - r, x1 + r, z1 + r))
    }

    /// Nearest polyline point per sample of `rect`. Distance is infinite out of reach.
    fn nearest(&self, spec: &TerrainSpec, rect: Rect, samples: &[Sample]) -> Vec<Near> {
        let w = rect.width() as usize;
        let n = w * rect.height() as usize;
        let mut best = vec![Near { d: f32::INFINITY, y: 0.0, w: 0.0, dp: 0.0, ht: 0.0, bank: 0.0, lat: 0.0 }; n];
        let reach = self.influence_radius();
        let slopes = self.bank_slopes(samples);
        for (si, s) in samples.windows(2).enumerate() {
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
                    if d < best[k].d {
                        let l = |c: usize| (a[c] as f64 + (b[c] as f64 - a[c] as f64) * t) as f32;
                        let (bank, lat) = match slopes.get(si..si + 2) {
                            Some(&[c0, c1]) => {
                                let side = ex * (z - az) - ez * (x - ax);
                                ((c0 as f64 + (c1 as f64 - c0 as f64) * t) as f32, if side > 0.0 { d } else if side < 0.0 { -d } else { 0.0 })
                            }
                            _ => (0.0, 0.0),
                        };
                        best[k] = Near { d, y: l(2), w: l(3), dp: l(4), ht: l(5), bank, lat };
                    }
                }
            }
        }
        best
    }

    fn weight(&self, d: f64, hw: f64) -> f64 {
        let full = hw + self.edge_width() as f64;
        if d <= full {
            return 1.0;
        }
        let t = (d - full) / (self.falloff as f64).max(0.001);
        match self.profile {
            SplineProfile::Smooth => 1.0 - smoothstep(t),
            SplineProfile::Linear => (1.0 - t).max(0.0),
        }
    }

    /// New height for current height `h`, profile elevation `y`, distance `d`, half-width `hw`,
    /// depth `depth` and height `height` at the nearest point.
    fn effect(&self, h: f64, y: f64, d: f64, hw: f64, depth: f64, height: f64) -> f64 {
        let w = self.weight(d, hw);
        match self.kind {
            SplineKind::Road | SplineKind::Path => h + (y - h) * w,
            SplineKind::River | SplineKind::Stream => {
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

    /// Auto-flatten profile (F80): control-point elevations that follow `ground` (the terrain without this spline at each
    /// point), averaged over `smooth` neighbours on each side, then limited to the maximum grade between consecutive
    /// points by chord length. Elevation is linear in the curve parameter, so a strongly uneven segment can still
    /// exceed the limit locally; the grade check reports that. Closed splines are not limited across the seam.
    pub fn fit_profile(&self, ground: impl Fn(&ControlPoint) -> f32, smooth: usize) -> Vec<f32> {
        let p = &self.points;
        let n = p.len();
        let raw: Vec<f32> = p.iter().map(ground).collect();
        let mut y: Vec<f32> = (0..n)
            .map(|k| {
                let (a, b) = (k.saturating_sub(smooth), (k + smooth).min(n - 1));
                raw[a..=b].iter().sum::<f32>() / (b - a + 1) as f32
            })
            .collect();
        let g = (self.settings.max_grade_pct / 100.0).max(0.0);
        let lim = |a: usize, b: usize| g * ((p[b].x - p[a].x).powi(2) + (p[b].z - p[a].z).powi(2)).sqrt();
        for k in 1..n {
            let l = lim(k - 1, k);
            y[k] = y[k].clamp(y[k - 1] - l, y[k - 1] + l);
        }
        for k in (0..n.saturating_sub(1)).rev() {
            let l = lim(k, k + 1);
            y[k] = y[k].clamp(y[k + 1] - l, y[k + 1] + l);
        }
        y
    }

    /// Applies the modifier to `heights` (row-major over `rect`); `protect` covers the same rect.
    pub fn apply(&self, spec: &TerrainSpec, rect: Rect, heights: &mut [f32], protect: &[f32], samples: &[Sample]) {
        if samples.len() < 2 || rect.is_empty() {
            return;
        }
        let near = self.nearest(spec, rect, samples);
        let reach = self.influence_radius();
        for (k, q) in near.iter().enumerate() {
            if q.d > reach {
                continue;
            }
            let keep = 1.0 - protect[k].clamp(0.0, 1.0) as f64;
            let h = heights[k] as f64;
            let hw = q.w as f64 * 0.5;
            // §5.5a: the banked surface tilts across the full-strength zone and stays level beyond it.
            let full = hw + self.edge_width() as f64;
            let y = q.y as f64 - q.bank as f64 * (q.lat as f64).clamp(-full, full);
            let new = self.effect(h, y, q.d as f64, hw, q.dp as f64, q.ht as f64);
            heights[k] = (h + (new - h) * keep) as f32;
        }
    }

    /// Writes this spline's materials into `out` (material indices over `rect`): `material` where
    /// d ≤ width/2, `edge_material` where width/2 < d ≤ width/2 + edge.
    pub fn paint_material(&self, spec: &TerrainSpec, rect: Rect, out: &mut [u8], samples: &[Sample]) {
        let edge = self.edge_width();
        let edge_m = self.edge_material.filter(|_| edge > 0.0);
        if (self.material.is_none() && edge_m.is_none()) || samples.len() < 2 || rect.is_empty() {
            return;
        }
        for (k, q) in self.nearest(spec, rect, samples).iter().enumerate() {
            let hw = q.w * 0.5;
            if q.d <= hw {
                if let Some(m) = self.material {
                    out[k] = m.index();
                }
            } else if q.d <= hw + edge
                && let Some(m) = edge_m
            {
                out[k] = m.index();
            }
        }
    }

    /// Whether the spline paints any material.
    pub fn paints(&self) -> bool {
        self.material.is_some() || (self.edge_material.is_some() && self.edge_width() > 0.0)
    }

    pub fn diagnostics(&self, spec: Option<&TerrainSpec>) -> Diagnostics {
        self.diagnostics_for(&self.polyline(), spec)
    }

    /// Diagnostics (schema §5.7) from an already sampled polyline.
    pub fn diagnostics_for(&self, pl: &[Sample], spec: Option<&TerrainSpec>) -> Diagnostics {
        let mut d = Diagnostics { min_radius: f32::INFINITY, ..Default::default() };
        let grades = self.kind.grades();
        let mut climb = 0.0f32;
        for (s, w) in pl.windows(2).enumerate() {
            let run = ((w[1][0] - w[0][0]).powi(2) + (w[1][1] - w[0][1]).powi(2)).sqrt();
            d.length += run;
            let rise = w[1][2] - w[0][2];
            climb += rise.abs();
            if run > 1e-3 {
                let g = rise.abs() / run * 100.0;
                d.max_grade_pct = d.max_grade_pct.max(g);
                if grades && g > self.settings.max_grade_pct {
                    d.issues.push((s, IssueKind::SteepGrade));
                }
            }
            if self.kind.is_water() && rise > 1e-3 {
                d.issues.push((s, IssueKind::Uphill));
            }
        }
        if let (Some(a), Some(b)) = (pl.first(), pl.last()) {
            d.drop = a[2] - b[2];
        }
        d.mean_grade_pct = if d.length > 1e-3 { climb / d.length * 100.0 } else { 0.0 };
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
        let deepest = self.points.iter().filter_map(|p| p.depth).fold(self.depth, f32::max);
        let highest = self.points.iter().filter_map(|p| p.height).fold(self.height, f32::max);
        let span = if self.points.is_empty() { 0.0 } else { (hi - lo) as f64 } + deepest as f64 + highest as f64;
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

    /// River meanders (F42): replaces the control points with the centreline resampled every quarter `wavelength`
    /// and offset sideways by `amplitude · sin(2π·s/wavelength)` (s = distance from the source), fading in over the
    /// first and out over the last wavelength so source and mouth stay put. Elevation and width follow the old
    /// profile; the points use automatic tangents, so the river stays an editable spline. Refuses (returns false)
    /// a closed spline, one with fewer than 2 points, or a result above [`MAX_SPLINE_POINTS`].
    pub fn meander(&mut self, amplitude: f32, wavelength: f32) -> bool {
        if self.closed || self.points.len() < 2 || wavelength.is_nan() || wavelength <= 1.0 || !amplitude.is_finite() {
            return false;
        }
        let pl = self.polyline();
        let mut acc = vec![0.0f32; pl.len()];
        for k in 1..pl.len() {
            acc[k] = acc[k - 1] + (pl[k][0] - pl[k - 1][0]).hypot(pl[k][1] - pl[k - 1][1]);
        }
        let total = *acc.last().unwrap_or(&0.0);
        let step = wavelength * 0.25;
        let n = (total / step).ceil() as usize + 1;
        if total <= 0.0 || n > MAX_SPLINE_POINTS {
            return false;
        }
        let mut j = 0;
        let mut pts = Vec::with_capacity(n);
        for q in 0..n {
            let s = (q as f32 * step).min(total);
            while j + 2 < pl.len() && acc[j + 1] < s {
                j += 1;
            }
            let (a, b) = (pl[j], pl[(j + 1).min(pl.len() - 1)]);
            let seg = (acc[(j + 1).min(pl.len() - 1)] - acc[j]).max(1e-6);
            let t = ((s - acc[j]) / seg).clamp(0.0, 1.0);
            let lerp = |u: usize| a[u] + (b[u] - a[u]) * t;
            let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
            let len = dx.hypot(dz).max(1e-6);
            let fade = (s / wavelength).min((total - s) / wavelength).clamp(0.0, 1.0);
            let off = amplitude * (std::f32::consts::TAU * s / wavelength).sin() * fade;
            let mut p = ControlPoint::new(lerp(0) - dz / len * off, lerp(1) + dx / len * off, lerp(2));
            p.width = Some(lerp(3));
            pts.push(p);
        }
        self.points = pts;
        true
    }

    /// Lowers each point to at most the previous elevation.
    pub fn make_downhill(&mut self) {
        for k in 1..self.points.len() {
            self.points[k].y = self.points[k].y.min(self.points[k - 1].y);
        }
    }

    /// Downhill correction for rivers and streams: make the profile monotone (as
    /// [`Spline::make_downhill`]) and then enforce at least `min_fall` studs of drop per
    /// control segment where the total fall allows it, never raising any point.
    pub fn correct_downhill(&mut self, min_fall: f32) {
        self.make_downhill();
        for k in 1..self.points.len() {
            let cap = self.points[k - 1].y - min_fall.max(0.0);
            if self.points[k].y > cap {
                self.points[k].y = cap;
            }
        }
    }

    /// Sets a point's handle on one side, keeping the opposite handle collinear (its own length)
    /// for smooth points (§5.1 editor constraint). Makes the tangent manual and fills a missing
    /// opposite handle with a mirrored copy.
    pub fn set_handle(&mut self, k: usize, out_side: bool, h: [f32; 3]) {
        let Some(p) = self.points.get_mut(k) else { return };
        p.tangent = Some(Tangent::Manual);
        if out_side {
            p.handle_out = Some(h);
        } else {
            p.handle_in = Some(h);
        }
        if p.mode == PointMode::Smooth {
            let other = if out_side { &mut p.handle_in } else { &mut p.handle_out };
            let len = other.map_or((h[0] * h[0] + h[2] * h[2]).sqrt(), |o| (o[0] * o[0] + o[2] * o[2]).sqrt());
            let hl = (h[0] * h[0] + h[2] * h[2]).sqrt();
            if hl > 1e-6 {
                let y = other.map_or(-h[1], |o| o[1]);
                *other = Some([-h[0] / hl * len, y, -h[2] / hl * len]);
            }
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

    #[test]
    fn fitted_profile_follows_the_ground_within_the_grade() {
        let mut r = Spline::new(1, SplineKind::Road, "r", ControlPoint::new(0.0, 0.0, 0.0));
        for k in 1..6 {
            r.points.push(ControlPoint::new(k as f32 * 20.0, 0.0, 0.0));
        }
        r.settings.max_grade_pct = 10.0;
        let ground = |p: &ControlPoint| if p.x >= 60.0 { 30.0 } else { 0.0 }; // a 30-stud cliff
        let y = r.fit_profile(ground, 0);
        assert!(y.windows(2).all(|w| (w[1] - w[0]).abs() <= 2.0 + 1e-4), "≤ 10 % over 20-stud chords: {y:?}");
        assert!(y[0] < y[5] && y[0] >= 0.0 && y[5] <= 30.0, "climbs toward the top");
        let flat = r.fit_profile(|_| 7.0, 2);
        assert!(flat.iter().all(|v| (*v - 7.0).abs() < 1e-5));
    }

    #[test]
    fn banked_road_tilts_inward_on_curves_only() {
        // Counter-clockwise arc of radius 60 (a left turn): the inside (toward the centre) is the left side.
        let pts: Vec<(f32, f32, f32)> = (0..=6).map(|k| (k as f32 * 30.0).to_radians()).map(|a| (60.0 * a.cos(), 60.0 * a.sin(), 10.0)).collect();
        let mut road = sp(SplineKind::Road, &pts);
        road.falloff = 8.0;
        road.settings.min_radius = 100.0; // tighter than the minimum radius → full bank
        assert_eq!(road.component_version(), ("path.road", 2));
        road.settings.bank_pct = 10.0;
        assert!(road.banks() && road.validate().is_ok());
        assert_eq!(road.component_version(), ("path.road", 4), "banked roads are written above the 1.2 geometry version");
        let (s, h) = run(&road, 0.0, None);
        let (inside, centre, outside) = (at(&s, &h, 0.0, 54.0), at(&s, &h, 0.0, 60.0), at(&s, &h, 0.0, 66.0));
        assert!((centre - 10.0).abs() < 0.25, "centre {centre}");
        assert!(inside < 9.7 && inside > 9.0, "inside lower by ≈ 10 % × 6 studs: {inside}");
        assert!(outside > 10.3 && outside < 11.0, "outside higher: {outside}");
        let sl = road.bank_slopes(&road.polyline());
        assert!(sl[..4].iter().chain(&sl[sl.len() - 4..]).all(|v| *v == 0.0), "no bank within 4 samples of the ends");
        // Clamped Catmull-Rom end segments curve slightly the other way, so only the interior is checked for sign.
        assert!(sl.iter().all(|v| v.abs() <= 0.1 + 1e-6) && sl[10..sl.len() - 10].iter().all(|v| (*v - 0.1).abs() < 1e-6), "{sl:?}");
        // Straight roads never tilt; path banks too; rivers and invalid values do not.
        let mut straight = sp(SplineKind::Road, &[(-100.0, 0.0, 10.0), (100.0, 0.0, 10.0)]);
        straight.settings.bank_pct = 10.0;
        assert!(straight.bank_slopes(&straight.polyline()).iter().all(|v| *v == 0.0));
        let mut path = sp(SplineKind::Path, &pts);
        path.settings.bank_pct = 5.0;
        assert_eq!(path.component_version(), ("path.trail", 3));
        let mut river = sp(SplineKind::River, &pts);
        river.settings.bank_pct = 5.0;
        assert!(!river.banks() && river.bank_slopes(&river.polyline()).is_empty());
        road.settings.bank_pct = MAX_BANK_PCT + 1.0;
        assert!(road.validate().is_err());
    }

    #[test]
    fn meander_keeps_the_ends_and_swings_in_between() {
        let mut r = Spline::new(1, SplineKind::River, "r", ControlPoint::new(-200.0, 0.0, 20.0));
        r.points.push(ControlPoint::new(200.0, 0.0, 0.0));
        assert!(r.meander(16.0, 80.0));
        let (a, b) = (r.points.first().unwrap(), r.points.last().unwrap());
        assert!((a.x + 200.0).abs() < 1e-3 && a.z.abs() < 1e-3 && (b.x - 200.0).abs() < 1.0 && b.z.abs() < 1e-3, "ends stay");
        let swing = r.points.iter().map(|p| p.z.abs()).fold(0.0, f32::max);
        assert!((swing - 16.0).abs() < 1.0, "amplitude reached mid-river: {swing}");
        assert!(r.points.windows(2).all(|w| w[1].y <= w[0].y + 1e-3), "still flows downhill");
        assert!(r.validate().is_ok());
        let mut closed = Spline::new(2, SplineKind::Path, "p", ControlPoint::new(0.0, 0.0, 0.0));
        closed.closed = true;
        assert!(!closed.meander(8.0, 40.0));
    }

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
        assert_eq!(pl[6], [11.0, 0.0, 4.0, 20.0, 0.0, 0.0]);
        assert_eq!(sp(SplineKind::Road, &[(0.0, 0.0, 0.0), (0.0, 0.0, 1.0)]).polyline().len(), 2, "zero chord still yields one step");
        assert_eq!(sp(SplineKind::Road, &[(0.0, 0.0, 0.0), (20000.0, 0.0, 1.0)]).polyline().len(), 1 + 4000);
        assert_eq!(s.influence_radius(), 10.0 + 12.0);
    }

    #[test]
    fn catmull_rom_is_clamped_open_and_wrapped_closed() {
        let pts = [(0.0, 0.0, 0.0), (20.0, 0.0, 0.0), (20.0, 20.0, 0.0), (0.0, 20.0, 0.0)];
        let open = sp(SplineKind::Road, &pts);
        let po = open.polyline();
        assert_eq!(po[0], [0.0, 0.0, 0.0, 16.0, 0.0, 0.0]);
        assert_eq!(*po.last().unwrap(), [0.0, 20.0, 0.0, 16.0, 0.0, 0.0]);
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
        for p in &mut s.points {
            p.tangent = None; // 1.1 legacy points
        }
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
    fn bez(t: f64, a: f64, c1: f64, c2: f64, b: f64) -> f64 {
        let u = 1.0 - t;
        let (k0, k1, k2, k3) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
        k0 * a + k1 * c1 + k2 * c2 + k3 * b
    }

    #[test]
    fn legacy_and_auto_points_reproduce_1_1_geometry() {
        let pts = [(0.0, 0.0, 5.0), (30.0, 10.0, 4.0), (60.0, -5.0, 3.0), (90.0, 0.0, 2.0)];
        let auto = sp(SplineKind::Road, &pts);
        let mut legacy = auto.clone();
        for p in &mut legacy.points {
            p.tangent = None;
        }
        assert_eq!(auto.polyline(), legacy.polyline(), "smooth/auto equals 1.1 Catmull-Rom bit for bit");
        assert!(!auto.uses_12_geometry() && !legacy.uses_12_geometry());
        assert_eq!(auto.component_version(), ("path.road", 2));
        // Legacy handles on both facing ends: Bézier, still 1.1 geometry.
        legacy.points[1].handle_out = Some([5.0, 0.0, 5.0]);
        legacy.points[2].handle_in = Some([-5.0, 0.0, 5.0]);
        assert!(!legacy.uses_12_geometry());
        // One legacy handle next to an AUTO end stays Catmull-Rom.
        legacy.points[2].handle_in = None;
        let mut plain = legacy.clone();
        plain.points[1].handle_out = None;
        assert_eq!(legacy.polyline(), plain.polyline());
        // Manual tangent with both handles but an automatic neighbour: mixed Bézier, not 1.1 → version bump.
        let mut m = auto.clone();
        m.points[1].tangent = Some(Tangent::Manual);
        m.points[1].handle_in = Some([-5.0, 0.0, 0.0]);
        m.points[1].handle_out = Some([5.0, 0.0, 0.0]);
        assert!(m.uses_12_geometry());
        assert_eq!(m.component_version(), ("path.road", 3));
        // Segment 1 → 2: explicit out at A, Catmull-Rom control in at B.
        let (pl, seg) = m.polyline_segments();
        let first = seg.iter().position(|k| *k == 1).unwrap();
        let steps = seg.iter().filter(|k| **k == 1).count();
        let s1 = 3;
        let q = pl[first + s1];
        let t = s1 as f64 / steps as f64;
        let (a, b, p3) = ((30.0, 10.0), (60.0, -5.0), (90.0, 0.0));
        let c2x = b.0 + -(p3.0 - a.0) / 6.0;
        let c2z = b.1 + -(p3.1 - a.1) / 6.0;
        assert_eq!(q[0], bez(t, a.0, a.0 + 5.0, c2x, b.0) as f32);
        assert_eq!(q[1], bez(t, a.1, a.1 + 0.0, c2z, b.1) as f32);
    }

    #[test]
    fn linear_and_corner_points() {
        let mut s = sp(SplineKind::Path, &[(0.0, 0.0, 0.0), (20.0, 0.0, 0.0), (20.0, 20.0, 0.0), (40.0, 20.0, 0.0)]);
        for p in &mut s.points {
            p.mode = PointMode::Linear;
        }
        let pl = s.polyline();
        assert_eq!(pl.len(), 1 + 3 * 10);
        for q in &pl[..11] {
            assert_eq!(q[1], 0.0, "first segment is straight");
        }
        assert_eq!(pl[5][0], (0.0f64 + (20.0 - 0.0) * 0.5) as f32, "straight line parametrisation");
        assert!(s.uses_12_geometry());
        assert_eq!(s.component_version(), ("path.trail", 2));
        // A linear point next to a curved segment straightens only its own facing side.
        let mut one = sp(SplineKind::Path, &[(0.0, 0.0, 0.0), (20.0, 0.0, 0.0), (20.0, 20.0, 0.0), (40.0, 20.0, 0.0)]);
        one.points[1].mode = PointMode::Linear;
        let (pl, seg) = one.polyline_segments();
        let i = seg.iter().position(|k| *k == 1).unwrap() + 4; // index of s = 5 (t = 0.5) of segment 1
        let (a, b, p3) = ((20.0, 0.0), (20.0, 20.0), (40.0, 20.0));
        let c2 = (b.0 + -(p3.0 - a.0) / 6.0, b.1 + -(p3.1 - a.1) / 6.0);
        assert_eq!(pl[i + 1][0], bez(0.5, a.0, a.0, c2.0, b.0) as f32);
        assert_eq!(pl[i + 1][1], bez(0.5, a.1, a.1, c2.1, b.1) as f32);
        // Corner with automatic tangent: zero controls on both sides of a corner-corner segment.
        let mut c = sp(SplineKind::Ridge, &[(0.0, 0.0, 0.0), (20.0, 0.0, 0.0), (20.0, 20.0, 0.0)]);
        c.points[1].mode = PointMode::Corner;
        c.points[2].mode = PointMode::Corner;
        let (pl, seg) = c.polyline_segments();
        let i = seg.iter().position(|k| *k == 1).unwrap() + 5;
        assert_eq!(pl[i][0], 20.0);
        assert_eq!(pl[i][1], bez(0.5, 0.0, 0.0, 20.0, 20.0) as f32);
        // Manual tangent without handles is EXPLICIT(0).
        let mut m = sp(SplineKind::Ridge, &[(0.0, 0.0, 0.0), (20.0, 0.0, 0.0)]);
        m.points[0].tangent = Some(Tangent::Manual);
        m.points[1].tangent = Some(Tangent::Manual);
        assert!(m.uses_12_geometry(), "manual without both handles");
    }

    #[test]
    fn per_point_depth_height_and_f32_polyline() {
        let mut r = sp(SplineKind::Valley, &[(-100.0, 0.0, 0.0), (100.0, 0.0, 0.0)]);
        r.depth = 10.0;
        r.points[0].depth = Some(0.0);
        r.points[1].depth = Some(20.0);
        let f = r.polyline_f32();
        assert_eq!((f[0].depth, f.last().unwrap().depth), (0.0, 20.0));
        assert_eq!(f[50].depth, (0.0f64 + (20.0 - 0.0) * 0.5) as f32);
        assert_eq!(f[50].height, 0.0);
        let (s, h) = run(&r, 50.0, None);
        assert!((at(&s, &h, 2.0, 2.0) - 40.0).abs() < 0.3, "depth 10 mid-way: {}", at(&s, &h, 2.0, 2.0));
        assert!(r.uses_12_geometry());
        assert_eq!(r.component_version(), ("terrain.valley", 2));
        assert_eq!(f.len(), r.polyline().len());
    }

    #[test]
    fn edge_widens_full_weight_and_takes_edge_material() {
        let mut road = sp(SplineKind::Road, &[(-100.0, 0.0, 10.0), (100.0, 0.0, 10.0)]);
        road.width = 8.0;
        road.falloff = 8.0;
        assert_eq!(road.weight(6.0, 4.0), 1.0 - smoothstep(0.25));
        road.edge = 4.0;
        assert_eq!(road.weight(8.0, 4.0), 1.0, "hw + e is full weight");
        assert_eq!(road.weight(12.0, 4.0), 0.5);
        assert_eq!(road.influence_radius(), 4.0 + 4.0 + 8.0);
        road.material = Some(Material::Asphalt);
        road.edge_material = Some(Material::Ground);
        let s = spec();
        let mut out = vec![NO_MATERIAL; s.sample_count()];
        road.paint_material(&s, s.full_rect(), &mut out, &road.polyline());
        let at = |x: f32, z: f32| {
            let (gx, gz) = s.world_to_grid(x, z);
            out[(gz.round() as u32 * s.columns + gx.round() as u32) as usize]
        };
        assert_eq!(at(0.0, 2.0), Material::Asphalt.index());
        assert_eq!(at(0.0, 6.0), Material::Ground.index());
        assert_eq!(at(0.0, 10.0), NO_MATERIAL);
        assert_eq!(road.component_version(), ("path.road", 3));
        // Edge is ignored for kinds without one.
        let mut ridge = sp(SplineKind::Ridge, &[(-100.0, 0.0, 0.0), (100.0, 0.0, 0.0)]);
        ridge.edge = 9.0;
        assert_eq!(ridge.edge_width(), 0.0);
        assert!(!ridge.uses_12_geometry());
    }

    #[test]
    fn streams_are_water_splines() {
        let mut st = sp(SplineKind::Stream, &[(0.0, -100.0, 20.0), (0.0, 100.0, 25.0)]);
        assert_eq!((st.width, st.falloff, st.depth, st.edge), (6.0, 4.0, 1.5, 2.0));
        assert_eq!(st.component_version(), ("water.stream", 1), "stream v1 even with a bank");
        st.closed = true;
        assert!(!st.is_closed());
        assert!(st.diagnostics(None).count(IssueKind::Uphill) > 0);
        let (_, h) = run(&st, 30.0, None);
        assert!(h.iter().all(|v| *v <= 30.0));
        st.correct_downhill(1.0);
        assert_eq!(st.points[1].y, 19.0);
        assert_eq!(st.diagnostics(None).count(IssueKind::Uphill), 0);
        assert_eq!(SplineKind::from_slug("stream"), Some(SplineKind::Stream));
    }

    #[test]
    fn smooth_handles_stay_collinear_corner_handles_independent() {
        let mut s = sp(SplineKind::Road, &[(0.0, 0.0, 0.0), (20.0, 0.0, 0.0), (40.0, 0.0, 0.0)]);
        s.set_handle(1, true, [6.0, 0.0, 8.0]);
        assert_eq!(s.points[1].tangent, Some(Tangent::Manual));
        let i = s.points[1].handle_in.unwrap();
        assert!((i[0] + 6.0).abs() < 1e-5 && (i[2] + 8.0).abs() < 1e-5, "mirrored when missing: {i:?}");
        s.set_handle(1, false, [-3.0, 0.0, 0.0]);
        let o = s.points[1].handle_out.unwrap();
        assert!((o[0] - 10.0).abs() < 1e-5 && o[2].abs() < 1e-5, "opposite keeps its length 10: {o:?}");
        s.points[1].mode = PointMode::Corner;
        s.set_handle(1, true, [0.0, 0.0, 5.0]);
        assert_eq!(s.points[1].handle_in, Some([-3.0, 0.0, 0.0]), "corner: independent");
    }

    #[test]
    fn point_fields_round_trip_in_project_json() {
        let mut s = sp(SplineKind::River, &[(0.0, 0.0, 1.0), (9.0, 0.0, 0.0)]);
        s.points[0].mode = PointMode::Corner;
        s.points[0].depth = Some(3.0);
        s.points[1].height = Some(2.0);
        s.points[1].tangent = None;
        s.edge = 3.0;
        s.edge_material = Some(Material::Mud);
        s.source = SourceRevision { revision: 4, content_crc: 77 };
        let back: Spline = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back, s);
        let mut bad = s.clone();
        bad.points[0].depth = Some(1001.0);
        assert!(bad.validate().is_err());
        bad.points[0].depth = None;
        bad.edge = -1.0;
        assert!(bad.validate().is_err());
    }
}
