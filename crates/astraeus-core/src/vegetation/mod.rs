//! Nondestructive vegetation scatter layers (schema 1.2 §10, `vegetation.scatter` v1).
//!
//! A layer stores rules and a seed, never plants: [`place`] regenerates placements
//! deterministically, identically to WorldForger's `AstraeusVegetation`. The serde form of
//! [`VegetationLayer`] is exactly the component's `params` object (§10.1).

pub mod hash;
pub mod place;
pub mod presets;
pub mod sample;

use serde::{Deserialize, Serialize};

use crate::material::Material;

pub const CELL: f64 = 64.0;
pub const MAX_LAYERS: usize = 64;
pub const MAX_SPECIES: usize = 32;
pub const MAX_MANUAL: usize = 10_000;
pub const MAX_LOCKED: usize = 4096;
pub const MAX_BUDGET_LAYER: u32 = 200_000;
pub const MAX_BUDGET_PACKAGE: u64 = 500_000;
pub const MAX_MASKS: usize = 32;
pub const MAX_MASK_REFS: usize = 8;
pub const MAX_DISTANCE_RULES: usize = 16;
pub const MAX_RULE_SPLINES: usize = 64;
/// `k` offset of manual instances in placement records (rule candidates stay below 2^31).
pub const MANUAL_K0: u32 = 4_000_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    /// Large, sparse, casts shadows (trees, rocks, hero flowers near paths).
    Hero,
    /// Small dense cover (grass clumps, flowers, reeds); no shadows.
    Clump,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    Uniform,
    Poisson,
    Clusters,
    Patches,
    AlongSpline,
    Riverbank,
    Shoreline,
    Material,
    Mask,
    Painted,
    Manual,
}

impl Method {
    pub const ALL: [Method; 11] = [
        Method::Uniform,
        Method::Poisson,
        Method::Clusters,
        Method::Patches,
        Method::AlongSpline,
        Method::Riverbank,
        Method::Shoreline,
        Method::Material,
        Method::Mask,
        Method::Painted,
        Method::Manual,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Method::Uniform => "Uniform random",
            Method::Poisson => "Blue noise (jittered grid)",
            Method::Clusters => "Clusters",
            Method::Patches => "Patches",
            Method::AlongSpline => "Along splines / beside roads",
            Method::Riverbank => "Riverbanks",
            Method::Shoreline => "Shoreline",
            Method::Material => "By material",
            Method::Mask => "By mask / biome",
            Method::Painted => "Painted density",
            Method::Manual => "Manual only",
        }
    }
    /// The candidate generator (§10.1 method table).
    pub fn generator(self) -> Generator {
        match self {
            Method::Uniform => Generator::Uniform,
            Method::Clusters => Generator::Clusters,
            Method::AlongSpline | Method::Riverbank => Generator::AlongSpline,
            Method::Manual => Generator::None,
            _ => Generator::Poisson,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Generator {
    Uniform,
    Poisson,
    Clusters,
    AlongSpline,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sides {
    Both,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Measure {
    Edge,
    Centre,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CastShadow {
    /// Clumps off, heroes on (§10.9).
    Auto,
    On,
    Off,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Species {
    pub name: String,
    pub weight: f64,
    /// `None` inherits the layer's category.
    #[serde(default)]
    pub category: Option<Category>,
    /// Near (Roblox) variant.
    #[serde(default)]
    pub roblox_asset_id: Option<String>,
    /// Far variant; kept in the record, not used by Roblox (no per-instance LOD).
    #[serde(default)]
    pub far_asset_id: Option<String>,
    #[serde(default)]
    pub source_file: Option<String>,
    pub scale: [f64; 2],
    pub placeholder_size: [f64; 3],
    pub color: [f64; 3],
}

impl Species {
    pub fn new(name: &str, weight: f64, scale: [f64; 2], size: [f64; 3], color: [f64; 3]) -> Self {
        Self { name: name.into(), weight, category: None, roblox_asset_id: None, far_asset_id: None, source_file: None, scale, placeholder_size: size, color }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clusters {
    pub radius: f64,
    pub size: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Patches {
    pub size: f64,
    pub coverage: f64,
    pub softness: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AlongSpline {
    pub kinds: Vec<String>,
    pub splines: Option<Vec<String>>,
    pub offset: [f64; 2],
    pub sides: Sides,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shoreline {
    pub band: f64,
    pub max_above: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlacementParams {
    pub method: Method,
    /// Instances per 1000 stud² at tier factor 1.
    pub density: f64,
    pub min_spacing: f64,
    pub jitter: f64,
    pub clusters: Clusters,
    pub patches: Patches,
    pub along_spline: AlongSpline,
    pub shoreline: Shoreline,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TransformRanges {
    pub yaw: [f64; 2],
    pub lean_deg: [f64; 2],
    pub sink: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ColorVariation {
    pub variation: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MaterialFilter {
    pub allow: Vec<String>,
    pub deny: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaskRef {
    /// Payload id, `mask.<id>`.
    pub payload: String,
    pub threshold: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MaskRules {
    pub require: Vec<MaskRef>,
    pub exclude: Vec<MaskRef>,
    /// Painted density mask payload id (value/255 multiplies density).
    pub density: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DistanceRule {
    /// Spline kind slug ("road", "path", "river", "stream", ...).
    pub target: String,
    pub splines: Option<Vec<String>>,
    pub measure: Measure,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub fade: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AvoidLayer {
    pub layer: String,
    pub distance: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rules {
    pub elevation: [Option<f64>; 2],
    pub slope_deg: [Option<f64>; 2],
    /// Derived from `slope_deg` by [`VegetationLayer::normalize`]; the only slope readers use.
    pub slope_tan: [Option<f64>; 2],
    pub materials: MaterialFilter,
    pub underwater: bool,
    pub masks: MaskRules,
    pub distance: Vec<DistanceRule>,
    pub avoid_layers: Vec<AvoidLayer>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TierFactors {
    #[serde(rename = "LOW")]
    pub low: f64,
    #[serde(rename = "MEDIUM")]
    pub medium: f64,
    #[serde(rename = "HIGH")]
    pub high: f64,
}

impl Default for TierFactors {
    fn default() -> Self {
        Self { low: 0.25, medium: 0.5, high: 1.0 }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExportOpts {
    pub cast_shadow: CastShadow,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ManualInstance {
    pub cell: String,
    pub x: f64,
    pub z: f64,
    /// 1-based species index.
    pub species: u32,
    pub yaw: f64,
    pub scale: f64,
    pub lean_deg: f64,
    pub lean_dir: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VegetationLayer {
    pub uuid: String,
    pub name: String,
    pub enabled: bool,
    pub seed: u32,
    pub cell_size: u32,
    pub priority: i32,
    pub category: Category,
    pub species: Vec<Species>,
    pub placement: PlacementParams,
    pub transform: TransformRanges,
    pub color: ColorVariation,
    pub rules: Rules,
    #[serde(default)]
    pub tiers: TierFactors,
    /// A missing budget reads as the per-layer maximum.
    #[serde(default = "max_budget")]
    pub budget: u32,
    pub export: ExportOpts,
    pub locked_cells: Vec<String>,
    pub manual_instances: Vec<ManualInstance>,
}

fn max_budget() -> u32 {
    MAX_BUDGET_LAYER
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tier {
    Low,
    Medium,
    High,
    /// User factor 0–1, used unchanged.
    Custom(f64),
}

impl Tier {
    pub fn label(self) -> &'static str {
        match self {
            Tier::Low => "LOW",
            Tier::Medium => "MEDIUM",
            Tier::High => "HIGH",
            Tier::Custom(_) => "CUSTOM",
        }
    }
}

/// `"c<cx>_<cz>"` (§10.3).
pub fn cell_id(cx: u32, cz: u32) -> String {
    format!("c{cx}_{cz}")
}

pub fn parse_cell_id(s: &str) -> Option<(u32, u32)> {
    let (a, b) = s.strip_prefix('c')?.split_once('_')?;
    let ok = |t: &str| !t.is_empty() && t.bytes().all(|c| c.is_ascii_digit()) && (t == "0" || !t.starts_with('0'));
    (ok(a) && ok(b)).then(|| Some((a.parse().ok()?, b.parse().ok()?)))?
}

/// `tan(deg·π/180)`, written by the writer so readers need no trigonometry.
pub fn slope_tan(deg: f64) -> f64 {
    (deg * std::f64::consts::PI / 180.0).tan()
}

pub fn valid_asset_id(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty() && b.len() <= 16 && b[0] != b'0' && b.iter().all(u8::is_ascii_digit)
}

/// `mask.<id>`, id ≤ 48 chars of `[a-z0-9_-]`.
pub fn valid_mask_payload(s: &str) -> bool {
    s.strip_prefix("mask.").is_some_and(|id| !id.is_empty() && id.len() <= 48 && id.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_' || c == b'-'))
}

/// Names: control characters become spaces, at most 80 characters.
pub fn clean_name(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).take(80).collect()
}

impl VegetationLayer {
    /// A new poisson layer with one placeholder species and neutral rules.
    pub fn new(name: &str, seed: u32) -> Self {
        Self {
            uuid: crate::spline::new_uuid(),
            name: name.into(),
            enabled: true,
            seed,
            cell_size: 64,
            priority: 0,
            category: Category::Clump,
            species: vec![Species::new("Plant", 1.0, [0.8, 1.2], [1.0, 2.0, 1.0], [0.3, 0.55, 0.2])],
            placement: PlacementParams {
                method: Method::Poisson,
                density: 4.0,
                min_spacing: 2.0,
                jitter: 0.8,
                clusters: Clusters { radius: 8.0, size: 6.0 },
                patches: Patches { size: 96.0, coverage: 0.5, softness: 0.2 },
                along_spline: AlongSpline { kinds: vec!["road".into()], splines: None, offset: [2.0, 8.0], sides: Sides::Both },
                shoreline: Shoreline { band: 12.0, max_above: 4.0 },
            },
            transform: TransformRanges { yaw: [0.0, 360.0], lean_deg: [0.0, 6.0], sink: 0.2 },
            color: ColorVariation { variation: 0.1 },
            rules: Rules {
                elevation: [None, None],
                slope_deg: [Some(0.0), Some(35.0)],
                slope_tan: [Some(0.0), Some(slope_tan(35.0))],
                materials: MaterialFilter::default(),
                underwater: false,
                masks: MaskRules::default(),
                distance: vec![],
                avoid_layers: vec![],
            },
            tiers: TierFactors::default(),
            budget: 20_000,
            export: ExportOpts { cast_shadow: CastShadow::Auto },
            locked_cells: vec![],
            manual_instances: vec![],
        }
    }

    pub fn tier_factor(&self, t: Tier) -> f64 {
        match t {
            Tier::Low => self.tiers.low,
            Tier::Medium => self.tiers.medium,
            Tier::High => self.tiers.high,
            Tier::Custom(f) => f.clamp(0.0, 1.0),
        }
    }

    /// Recomputes derived fields (writer side): `slope_tan`, riverbank kinds, cleaned name.
    pub fn normalize(&mut self) {
        self.rules.slope_tan = self.rules.slope_deg.map(|d| d.map(slope_tan));
        if self.placement.method == Method::Riverbank {
            self.placement.along_spline.kinds = vec!["river".into(), "stream".into()];
        }
        self.name = clean_name(&self.name);
    }

    /// Mask payload ids this layer references, in first-use order.
    pub fn mask_refs(&self) -> Vec<String> {
        let m = &self.rules.masks;
        let mut out: Vec<String> = vec![];
        for p in m.require.iter().chain(&m.exclude).map(|r| &r.payload).chain(m.density.iter()) {
            if !out.contains(p) {
                out.push(p.clone());
            }
        }
        out
    }

    /// Per-component limits and field rules of §10.1. `Err` = the component is `invalid`.
    pub fn validate(&self) -> Result<(), String> {
        let range = |v: f64, lo: f64, hi: f64, what: &str| -> Result<(), String> {
            if v.is_finite() && (lo..=hi).contains(&v) { Ok(()) } else { Err(format!("{what} = {v} is outside {lo}–{hi}")) }
        };
        let pair = |v: [f64; 2], lo: f64, hi: f64, what: &str| -> Result<(), String> {
            range(v[0], lo, hi, what)?;
            range(v[1], lo, hi, what)?;
            if v[0] > v[1] { Err(format!("{what} min is above max")) } else { Ok(()) }
        };
        if self.uuid.is_empty() || self.uuid.chars().count() > 64 {
            return Err("uuid must be 1–64 characters".into());
        }
        if self.name.chars().count() > 80 {
            return Err("name is longer than 80 characters".into());
        }
        if self.cell_size != 64 {
            return Err(format!("cell_size {} is not supported (must be 64)", self.cell_size));
        }
        range(self.priority as f64, -1000.0, 1000.0, "priority")?;
        if self.species.is_empty() && self.placement.method != Method::Manual {
            return Err("a layer needs at least one species".into());
        }
        if self.species.len() > MAX_SPECIES {
            return Err(format!("{} species (limit {MAX_SPECIES})", self.species.len()));
        }
        for s in &self.species {
            if s.name.chars().count() > 80 {
                return Err("species name is longer than 80 characters".into());
            }
            if !(s.weight > 0.0 && s.weight <= 1000.0) {
                return Err(format!("species '{}' weight {} must be in (0, 1000]", s.name, s.weight));
            }
            pair(s.scale, 0.05, 20.0, "species scale")?;
            for v in s.placeholder_size {
                range(v, 0.05, 2048.0, "placeholder size")?;
            }
            for v in s.color {
                range(v, 0.0, 1.0, "species colour")?;
            }
            for id in [&s.roblox_asset_id, &s.far_asset_id].into_iter().flatten() {
                if !valid_asset_id(id) {
                    return Err(format!("species '{}' asset id '{id}' is not a Roblox asset id", s.name));
                }
            }
            if s.source_file.as_ref().is_some_and(|f| f.len() > 255 || f.contains(['/', '\\'])) {
                return Err("source_file must be a file name of at most 255 characters".into());
            }
        }
        let p = &self.placement;
        range(p.density, 0.0, 1000.0, "density")?;
        range(p.min_spacing, 0.0, 32.0, "min_spacing")?;
        range(p.jitter, 0.0, 1.0, "jitter")?;
        range(p.clusters.radius, 1.0, 32.0, "clusters.radius")?;
        range(p.clusters.size, 1.0, 64.0, "clusters.size")?;
        range(p.patches.size, 8.0, 1024.0, "patches.size")?;
        range(p.patches.coverage, 0.0, 1.0, "patches.coverage")?;
        range(p.patches.softness, 0.0, 1.0, "patches.softness")?;
        pair(p.along_spline.offset, 0.0, 64.0, "along_spline.offset")?;
        if p.along_spline.splines.as_ref().is_some_and(|s| s.len() > MAX_RULE_SPLINES) {
            return Err(format!("along_spline lists more than {MAX_RULE_SPLINES} splines"));
        }
        range(p.shoreline.band, 0.0, 256.0, "shoreline.band")?;
        range(p.shoreline.max_above, 0.0, 256.0, "shoreline.max_above")?;
        let t = &self.transform;
        pair(t.yaw, 0.0, 360.0, "yaw")?;
        pair(t.lean_deg, 0.0, 45.0, "lean_deg")?;
        range(t.sink, 0.0, 4.0, "sink")?;
        range(self.color.variation, 0.0, 1.0, "color.variation")?;
        let r = &self.rules;
        for (b, what) in [(r.elevation, "elevation"), (r.slope_deg, "slope_deg"), (r.slope_tan, "slope_tan")] {
            for v in b.iter().flatten() {
                range(*v, -1_000_000.0, 1_000_000.0, what)?;
            }
            if let [Some(a), Some(c)] = b
                && a > c
            {
                return Err(format!("{what} min is above max"));
            }
        }
        let refs = self.mask_refs();
        if refs.len() > MAX_MASK_REFS {
            return Err(format!("{} masks referenced (limit {MAX_MASK_REFS})", refs.len()));
        }
        if let Some(bad) = refs.iter().find(|p| !valid_mask_payload(p)) {
            return Err(format!("'{bad}' is not a mask payload id"));
        }
        for m in r.masks.require.iter().chain(&r.masks.exclude) {
            range(m.threshold, 0.0, 1.0, "mask threshold")?;
        }
        if r.distance.len() > MAX_DISTANCE_RULES {
            return Err(format!("{} distance rules (limit {MAX_DISTANCE_RULES})", r.distance.len()));
        }
        for d in &r.distance {
            for v in [d.min, d.max].into_iter().flatten() {
                range(v, 0.0, 4096.0, "distance min/max")?;
            }
            range(d.fade, 0.0, 256.0, "distance fade")?;
            if d.splines.as_ref().is_some_and(|s| s.len() > MAX_RULE_SPLINES) {
                return Err(format!("a distance rule lists more than {MAX_RULE_SPLINES} splines"));
            }
        }
        for a in &r.avoid_layers {
            range(a.distance, 0.0, 32.0, "avoid_layers distance")?;
        }
        for (f, what) in [(self.tiers.low, "tiers.LOW"), (self.tiers.medium, "tiers.MEDIUM"), (self.tiers.high, "tiers.HIGH")] {
            range(f, 0.0, 1.0, what)?;
        }
        if self.budget > MAX_BUDGET_LAYER {
            return Err(format!("budget {} exceeds {MAX_BUDGET_LAYER}", self.budget));
        }
        if self.locked_cells.len() > MAX_LOCKED {
            return Err(format!("{} locked cells (limit {MAX_LOCKED})", self.locked_cells.len()));
        }
        if let Some(c) = self.locked_cells.iter().find(|c| parse_cell_id(c).is_none()) {
            return Err(format!("locked cell '{c}' is not a cell id"));
        }
        if self.manual_instances.len() > MAX_MANUAL {
            return Err(format!("{} manual instances (limit {MAX_MANUAL})", self.manual_instances.len()));
        }
        for m in &self.manual_instances {
            if parse_cell_id(&m.cell).is_none() {
                return Err(format!("manual instance cell '{}' is not a cell id", m.cell));
            }
            if m.species == 0 || m.species as usize > self.species.len() {
                return Err(format!("manual instance species {} is out of range", m.species));
            }
            range(m.x, -1_000_000.0, 1_000_000.0, "manual x")?;
            range(m.z, -1_000_000.0, 1_000_000.0, "manual z")?;
            range(m.yaw, 0.0, 360.0, "manual yaw")?;
            range(m.scale, 0.05, 20.0, "manual scale")?;
            range(m.lean_deg, 0.0, 45.0, "manual lean")?;
            range(m.lean_dir, 0.0, 360.0, "manual lean_dir")?;
        }
        match p.method {
            Method::Material if r.materials.allow.is_empty() => return Err("method 'material' needs materials.allow".into()),
            Method::Mask if r.masks.require.is_empty() => return Err("method 'mask' needs masks.require".into()),
            Method::Painted if r.masks.density.is_none() => return Err("method 'painted' needs masks.density".into()),
            _ => {}
        }
        Ok(())
    }

    /// Category of species `i` (0-based), inheriting the layer's.
    pub fn species_category(&self, i: usize) -> Category {
        self.species.get(i).and_then(|s| s.category).unwrap_or(self.category)
    }
}

/// Roblox enum names matched by `materials.allow` / `deny`, as a lookup by material index.
pub fn material_table(names: &[String]) -> [bool; 256] {
    let mut t = [false; 256];
    for m in Material::ALL {
        if names.iter().any(|n| n == m.enum_name()) {
            t[m.index() as usize] = true;
        }
    }
    t
}

/// `format` of a prop set file (`.astprops`, F102).
pub const PROP_SET_FORMAT: &str = "astraeus-prop-set";
/// Most layers in one prop set file.
pub const MAX_PROP_SET_LAYERS: usize = 16;

/// A shareable prop set (F102, Pro): plant/prop layers (species, Roblox asset ids, rules, placement) as JSON.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PropSet {
    pub format: String,
    pub version: u32,
    pub name: String,
    pub layers: Vec<VegetationLayer>,
}

impl PropSet {
    pub fn new(name: &str, layers: Vec<VegetationLayer>) -> Self {
        Self { format: PROP_SET_FORMAT.into(), version: 1, name: clean_name(name), layers }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("prop set serialises")
    }

    /// Parses and checks a prop set: format/version, at most [`MAX_PROP_SET_LAYERS`] layers, each normalised,
    /// given a fresh uuid (so loading twice never clashes) and valid per §10.1. Anything else is refused.
    pub fn from_json(s: &str) -> Result<PropSet, String> {
        if s.len() > 4 << 20 {
            return Err("file is larger than 4 MiB".into());
        }
        let mut p: PropSet = serde_json::from_str(s).map_err(|e| format!("not a prop set: {e}"))?;
        if p.format != PROP_SET_FORMAT || p.version != 1 {
            return Err(format!("unsupported prop set (format {:?} version {})", p.format, p.version));
        }
        if p.layers.is_empty() || p.layers.len() > MAX_PROP_SET_LAYERS {
            return Err(format!("a prop set holds 1–{MAX_PROP_SET_LAYERS} layers, this one {}", p.layers.len()));
        }
        p.name = clean_name(&p.name);
        for l in &mut p.layers {
            l.uuid = crate::spline::new_uuid();
            l.normalize();
            l.validate().map_err(|e| format!("layer {:?}: {e}", l.name))?;
        }
        Ok(p)
    }
}

/// Layers in generation order (§10.8): priority ascending, then uuid (byte order).
pub fn sort_order(layers: &[VegetationLayer]) -> Vec<usize> {
    let mut o: Vec<usize> = (0..layers.len()).collect();
    o.sort_by(|&a, &b| (layers[a].priority, layers[a].uuid.as_bytes()).cmp(&(layers[b].priority, layers[b].uuid.as_bytes())));
    o
}

/// Package-wide limits (§1): layer count and summed budget.
pub fn validate_package(layers: &[VegetationLayer]) -> Result<(), String> {
    if layers.len() > MAX_LAYERS {
        return Err(format!("{} vegetation layers (limit {MAX_LAYERS})", layers.len()));
    }
    let total: u64 = layers.iter().map(|l| l.budget as u64).sum();
    if total > MAX_BUDGET_PACKAGE {
        return Err(format!("vegetation budgets sum to {total} (limit {MAX_BUDGET_PACKAGE})"));
    }
    Ok(())
}

#[cfg(test)]
mod prop_set_tests {
    use super::*;

    #[test]
    fn prop_sets_round_trip_with_fresh_ids_and_refuse_bad_files() {
        let (layers, _) = presets::scene(presets::Scene::Meadow, 7);
        let set = PropSet::new("Meadow props", layers.clone());
        let back = PropSet::from_json(&set.to_json()).unwrap();
        assert_eq!(back.layers.len(), layers.len());
        assert!(back.layers.iter().zip(&layers).all(|(a, b)| a.uuid != b.uuid && a.species == b.species && a.rules.slope_deg == b.rules.slope_deg));
        assert!(PropSet::from_json("{}").is_err());
        assert!(PropSet::from_json(&set.to_json().replace(PROP_SET_FORMAT, "other")).is_err());
        let mut bad = set.clone();
        bad.layers[0].placement.jitter = 3.0; // outside 0–1
        assert!(PropSet::from_json(&bad.to_json()).is_err(), "invalid layers are refused");
        assert!(PropSet::from_json(&PropSet::new("x", vec![]).to_json()).is_err());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slope_tan_matches_contract_example() {
        assert_eq!(slope_tan(35.0), 0.7002075382097097);
    }

    #[test]
    fn cell_ids() {
        assert_eq!(cell_id(3, 12), "c3_12");
        assert_eq!(parse_cell_id("c3_12"), Some((3, 12)));
        for bad in ["c-1_2", "c01_2", "3_12", "c3", "c3_", "c3_x"] {
            assert_eq!(parse_cell_id(bad), None, "{bad}");
        }
    }

    #[test]
    fn validation_and_round_trip() {
        let mut l = VegetationLayer::new("Test", 7);
        l.validate().unwrap();
        let v = serde_json::to_value(&l).unwrap();
        assert_eq!(v["tiers"]["MEDIUM"], 0.5);
        assert_eq!(v["placement"]["method"], "poisson");
        assert_eq!(serde_json::from_value::<VegetationLayer>(v).unwrap(), l);
        l.cell_size = 32;
        assert!(l.validate().is_err());
        l.cell_size = 64;
        l.placement.method = Method::Material;
        assert!(l.validate().is_err());
        l.rules.materials.allow.push("Grass".into());
        l.validate().unwrap();
        l.species[0].roblox_asset_id = Some("0123".into());
        assert!(l.validate().is_err());
        l.species[0].roblox_asset_id = Some("1234567".into());
        l.validate().unwrap();
        l.rules.masks.density = Some("mask.Bad".into());
        assert!(l.validate().is_err());
    }
}
