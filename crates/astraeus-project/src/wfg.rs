//! Worldforger world package (`.wfgworld`), container version 1, schema 1.1 (reads 1.0 and 1.1).
//! The contract is `docs/wfgworld-schema.md`.
//!
//! ```text
//! offset 0   8 bytes  magic "WFGWORLD"
//!        8   u32 LE   container version (1)
//!       12   u32 LE   header size (32)
//!       16   u64 LE   manifest length N (≤ 16 MiB)
//!       24   u32 LE   CRC-32 of the manifest bytes
//!       28   u32 LE   flags (0)
//!       32   N bytes  manifest, UTF-8 JSON
//!   32 + N   payload area; each payload's offset is relative to this point
//! ```
//! Every payload is listed in the manifest with offset, length, encoding,
//! dimensions and CRC-32. Payloads may not overlap or extend past the file, and
//! the file must end exactly at the last payload. Readers validate all sizes
//! before reading or allocating.
//!
//! The package describes a world: the height and material rasters are payloads;
//! everything else is a typed component. Each component carries a stable ID,
//! type, per-type schema version, `required` flag, optional transform,
//! editable parameters, payload/asset references, dependencies, import
//! behaviour, reimport ownership and compatibility status. Readers decide per
//! component (type + version) whether they import, convert, preserve or skip it;
//! unknown optional components are preserved and reported, unknown required
//! components block the import, and nothing unknown is ever reinterpreted.

use std::collections::BTreeMap;
use std::path::Path;

use astraeus_core::document::Document;
use astraeus_core::material::Material;
use astraeus_core::spline::{ControlPoint, MAX_SPLINE_POINTS, MAX_SPLINES, Spline, SplineKind, SplineMode, SplineProfile};
use astraeus_core::{Heightfield, Rect, TerrainSpec};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::format::{ProjectError, save_bytes_atomically};

pub const MAGIC: &[u8; 8] = b"WFGWORLD";
pub const CONTAINER_VERSION: u32 = 1;
pub const HEADER_SIZE: usize = 32;
pub const SCHEMA_MAJOR: u32 = 1;
pub const SCHEMA_MINOR: u32 = 1;
pub const MAX_MANIFEST: u64 = 16 << 20;
pub const MAX_PACKAGE: u64 = 1 << 30;
pub const MAX_PAYLOADS: usize = 256;
pub const MAX_COMPONENTS: usize = 100_000;

/// Component families the schema reserves. Astraeus emits only the types marked `emitted`.
pub struct ComponentTypeInfo {
    pub name: &'static str,
    pub family: &'static str,
    pub version: u32,
    pub emitted_by_astraeus: bool,
    pub description: &'static str,
}

pub const COMPONENT_TYPES: &[ComponentTypeInfo] = &[
    ComponentTypeInfo { name: "water.level", family: "Water", version: 1, emitted_by_astraeus: true, description: "Global water surface over the terrain footprint" },
    ComponentTypeInfo { name: "water.ocean", family: "Water", version: 1, emitted_by_astraeus: false, description: "Ocean body with shoreline region" },
    ComponentTypeInfo { name: "water.lake", family: "Water", version: 1, emitted_by_astraeus: false, description: "Lake body with surface and mask" },
    ComponentTypeInfo { name: "water.river", family: "Water", version: 2, emitted_by_astraeus: true, description: "River spline (common spline block): channel and water surface profile" },
    ComponentTypeInfo { name: "water.waterfall", family: "Water", version: 1, emitted_by_astraeus: false, description: "Waterfall effect between two elevations" },
    ComponentTypeInfo { name: "path.road", family: "Paths", version: 2, emitted_by_astraeus: true, description: "Road spline (common spline block) with grade profile and cross-section" },
    ComponentTypeInfo { name: "path.trail", family: "Paths", version: 1, emitted_by_astraeus: true, description: "Footpath spline (common spline block)" },
    ComponentTypeInfo { name: "terrain.ridge", family: "Terrain", version: 1, emitted_by_astraeus: true, description: "Ridge spline: raises terrain along a curve" },
    ComponentTypeInfo { name: "terrain.valley", family: "Terrain", version: 1, emitted_by_astraeus: true, description: "Valley spline: lowers terrain along a curve" },
    ComponentTypeInfo { name: "terrain.modifier", family: "Terrain", version: 1, emitted_by_astraeus: true, description: "Custom spline modifier: raise, lower or flatten" },
    ComponentTypeInfo { name: "path.railway", family: "Paths", version: 1, emitted_by_astraeus: false, description: "Railway" },
    ComponentTypeInfo { name: "path.drainage", family: "Paths", version: 1, emitted_by_astraeus: false, description: "Drainage channel" },
    ComponentTypeInfo { name: "path.wall", family: "Paths", version: 1, emitted_by_astraeus: false, description: "Wall along a spline" },
    ComponentTypeInfo { name: "path.fence", family: "Paths", version: 1, emitted_by_astraeus: false, description: "Fence along a spline" },
    ComponentTypeInfo { name: "geometry.mesh", family: "Geometry", version: 1, emitted_by_astraeus: true, description: "Placed mesh with transform and asset reference" },
    ComponentTypeInfo { name: "geometry.rock", family: "Geometry", version: 1, emitted_by_astraeus: false, description: "Rock" },
    ComponentTypeInfo { name: "geometry.cave", family: "Geometry", version: 1, emitted_by_astraeus: false, description: "Cave volume" },
    ComponentTypeInfo { name: "geometry.cliff", family: "Geometry", version: 1, emitted_by_astraeus: false, description: "Cliff mesh" },
    ComponentTypeInfo { name: "geometry.bridge", family: "Geometry", version: 1, emitted_by_astraeus: false, description: "Bridge" },
    ComponentTypeInfo { name: "geometry.building", family: "Geometry", version: 1, emitted_by_astraeus: false, description: "Building" },
    ComponentTypeInfo { name: "terrain.material_rules", family: "Terrain", version: 1, emitted_by_astraeus: true, description: "Ordered material rules (already applied to the material payload)" },
    ComponentTypeInfo { name: "distribution.trees", family: "Distribution", version: 1, emitted_by_astraeus: false, description: "Tree scatter rule" },
    ComponentTypeInfo { name: "distribution.vegetation", family: "Distribution", version: 1, emitted_by_astraeus: false, description: "Vegetation scatter rule" },
    ComponentTypeInfo { name: "distribution.scatter", family: "Distribution", version: 1, emitted_by_astraeus: false, description: "Generic procedural scatter" },
    ComponentTypeInfo { name: "structure.biome", family: "World structure", version: 1, emitted_by_astraeus: false, description: "Biome region" },
    ComponentTypeInfo { name: "structure.tile", family: "World structure", version: 1, emitted_by_astraeus: false, description: "Streaming tile" },
    ComponentTypeInfo { name: "structure.region", family: "World structure", version: 1, emitted_by_astraeus: false, description: "Named region" },
    ComponentTypeInfo { name: "structure.location", family: "World structure", version: 1, emitted_by_astraeus: false, description: "Named location" },
    ComponentTypeInfo { name: "gameplay.spawn", family: "Gameplay", version: 1, emitted_by_astraeus: false, description: "Spawn point" },
    ComponentTypeInfo { name: "gameplay.checkpoint", family: "Gameplay", version: 1, emitted_by_astraeus: false, description: "Checkpoint" },
    ComponentTypeInfo { name: "gameplay.trigger", family: "Gameplay", version: 1, emitted_by_astraeus: false, description: "Trigger volume" },
    ComponentTypeInfo { name: "gameplay.nav_hint", family: "Gameplay", version: 1, emitted_by_astraeus: false, description: "Navigation hint" },
    ComponentTypeInfo { name: "environment.lighting", family: "Environment", version: 1, emitted_by_astraeus: false, description: "Lighting" },
    ComponentTypeInfo { name: "environment.atmosphere", family: "Environment", version: 1, emitted_by_astraeus: false, description: "Atmosphere" },
    ComponentTypeInfo { name: "environment.sky", family: "Environment", version: 1, emitted_by_astraeus: false, description: "Sky" },
    ComponentTypeInfo { name: "environment.fog", family: "Environment", version: 1, emitted_by_astraeus: false, description: "Fog" },
    ComponentTypeInfo { name: "environment.post", family: "Environment", version: 1, emitted_by_astraeus: false, description: "Post-processing" },
    ComponentTypeInfo { name: "reference.texture", family: "References", version: 1, emitted_by_astraeus: false, description: "Texture asset" },
    ComponentTypeInfo { name: "reference.decal", family: "References", version: 1, emitted_by_astraeus: false, description: "Decal asset" },
    ComponentTypeInfo { name: "reference.sound", family: "References", version: 1, emitted_by_astraeus: false, description: "Sound asset" },
    ComponentTypeInfo { name: "reference.asset_id", family: "References", version: 1, emitted_by_astraeus: false, description: "Roblox asset ID" },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Compatibility {
    Native,
    Converted,
    Baked,
    ReferenceOnly,
    MissingAsset,
    Unsupported,
}

impl Compatibility {
    pub fn label(self) -> &'static str {
        match self {
            Compatibility::Native => "Native",
            Compatibility::Converted => "Converted",
            Compatibility::Baked => "Baked into terrain",
            Compatibility::ReferenceOnly => "Reference only",
            Compatibility::MissingAsset => "Missing asset",
            Compatibility::Unsupported => "Unsupported",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transform {
    pub position: [f32; 3],
    pub rotation_deg: [f32; 3],
    pub scale: [f32; 3],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AssetRef {
    pub kind: String,
    /// File name only; local directories are never written into packages.
    pub file_name: Option<String>,
    pub file_crc32: Option<u32>,
    pub roblox_asset_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Component {
    pub id: String,
    #[serde(rename = "type")]
    pub type_: String,
    pub version: u32,
    pub required: bool,
    pub name: String,
    pub transform: Option<Transform>,
    pub params: Value,
    pub payloads: Vec<String>,
    pub assets: Vec<AssetRef>,
    pub dependencies: Vec<String>,
    /// "create", "bake_into_terrain" or "metadata_only".
    pub import: String,
    /// Reimport ownership: "package" (replaced on reimport) or "user".
    pub ownership: String,
    pub status: Compatibility,
    /// CRC-32 (8 lowercase hex) of the writer's compact JSON of this component without this key;
    /// "unknown" for 1.0 packages. Compare only against fingerprints from the same writer.
    #[serde(default = "unknown_fingerprint")]
    pub fingerprint: String,
}

fn unknown_fingerprint() -> String {
    "unknown".into()
}

/// Fingerprint of a component as serialised: CRC-32 of `serde_json::to_vec` of the value with the
/// `fingerprint` key removed. serde_json maps are ordered (no `preserve_order`), so keys are sorted.
pub fn fingerprint_value(v: &Value) -> String {
    let mut v = v.clone();
    if let Some(o) = v.as_object_mut() {
        o.remove("fingerprint");
    }
    format!("{:08x}", crc32fast::hash(&serde_json::to_vec(&v).expect("json serialises")))
}

impl Component {
    fn seal(mut self) -> Self {
        self.fingerprint.clear();
        self.fingerprint = fingerprint_value(&serde_json::to_value(&self).expect("component serialises"));
        self
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PayloadEntry {
    pub id: String,
    pub kind: String,
    pub encoding: String,
    pub dims: [u32; 2],
    pub offset: u64,
    pub length: u64,
    pub crc32: u32,
    pub required: bool,
    #[serde(default)]
    pub extra: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Capability {
    #[serde(rename = "type")]
    pub type_: String,
    pub version: u32,
    pub count: u32,
    pub required: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ExportSummary {
    pub native: Vec<String>,
    pub converted: Vec<String>,
    pub baked: Vec<String>,
    pub reference_only: Vec<String>,
    pub missing_assets: Vec<String>,
    pub unsupported: Vec<String>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub format: String,
    pub schema: [u32; 2],
    pub project: Value,
    pub generator: Value,
    pub world: World,
    pub roblox: Value,
    pub payloads: Vec<PayloadEntry>,
    pub capabilities: Vec<Capability>,
    /// Kept as raw JSON so unknown component types survive untouched.
    pub components: Vec<Value>,
    pub report: ExportSummary,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct World {
    pub units: String,
    pub origin: [f32; 3],
    pub footprint: [f32; 2],
    pub samples: [u32; 2],
    pub sample_spacing: f32,
    pub sample_convention: String,
    pub axes: Value,
    pub elevation_range: [f32; 2],
}

/// Everything shown in the export preview, and what the writer serialises.
pub struct PackagePlan {
    pub manifest: Manifest,
    pub heights: Vec<u8>,
    pub materials: Vec<u8>,
    /// `terrain.height_base`: the composite before spline modifiers. Present whenever the document has a spline.
    pub height_base: Option<Vec<u8>>,
    /// Further payloads (`water.bodies`, `mask.*`), laid out after `terrain.height_base`, in order.
    pub extra: Vec<ExtraPayload>,
    pub estimated_bytes: u64,
}

/// A payload contributed by a component exporter (water, vegetation). `extra` is the manifest
/// entry's `extra` object. The writer assigns offset, length and CRC.
#[derive(Clone, Debug, PartialEq)]
pub struct ExtraPayload {
    pub id: String,
    pub kind: String,
    pub encoding: String,
    pub dims: [u32; 2],
    pub bytes: Vec<u8>,
    pub extra: Value,
}

/// What component exporters see of the export: the terrain as written (heights relative to the
/// datum, resolved materials after the shoreline bake), the `water.bodies` raster when one is
/// written, the splines in package order, and the project identity and the revision being written.
pub struct ExportCtx<'a> {
    pub spec: TerrainSpec,
    pub heights: &'a [f32],
    pub materials: &'a [u8],
    pub bodies: Option<&'a [u8]>,
    pub splines: &'a [Spline],
    pub project_id: &'a str,
    pub revision: u64,
}

fn handle(h: Option<[f32; 3]>) -> Value {
    h.map_or(Value::Null, |h| json!({ "x": h[0], "y": h[1], "z": h[2] }))
}

/// The common spline block (`params.spline`, schema §4). `oy` is the datum, for `world_y`.
pub fn spline_block(s: &Spline, oy: f32) -> Value {
    let points: Vec<Value> = s
        .points
        .iter()
        .map(|p| json!({ "x": p.x, "z": p.z, "y": p.y, "world_y": p.y + oy, "width": p.width, "handle_in": handle(p.handle_in), "handle_out": handle(p.handle_out) }))
        .collect();
    let mut settings = serde_json::Map::new();
    for (k, v) in &s.settings.extra {
        settings.insert(k.clone(), v.clone());
    }
    settings.insert("max_grade_pct".into(), json!(s.settings.max_grade_pct));
    settings.insert("min_radius".into(), json!(s.settings.min_radius));
    settings.insert("mode".into(), serde_json::to_value(s.settings.mode).expect("mode serialises"));
    json!({
        "uuid": s.uuid, "kind": s.kind.slug(), "closed": s.closed && s.kind != SplineKind::River, "enabled": s.enabled, "curve": "catmull-rom",
        "points": points, "width": s.width, "falloff": s.falloff, "depth": s.depth, "height": s.height,
        "profile": serde_json::to_value(s.profile).expect("profile serialises"),
        "material": s.material.map(|m| m.enum_name()), "seed": s.seed,
        "settings": settings, "metadata": s.metadata,
    })
}

fn spline_component(s: &Spline, oy: f32) -> Component {
    let (type_, version) = s.kind.component();
    Component {
        id: format!("spline:{}", s.uuid),
        type_: type_.into(),
        version,
        required: false,
        name: s.name.clone(),
        transform: None,
        params: json!({ "spline": spline_block(s, oy) }),
        payloads: vec![],
        assets: vec![],
        dependencies: vec!["terrain.height".into()],
        import: "bake_into_terrain".into(),
        ownership: "package".into(),
        status: Compatibility::Baked,
        fingerprint: String::new(),
    }
    .seal()
}

fn is_spline_type(t: &str) -> bool {
    SplineKind::ALL.iter().any(|k| k.component().0 == t)
}

fn num(v: &Value, k: &str) -> Option<f32> {
    v.get(k).and_then(Value::as_f64).map(|x| x as f32)
}

/// The common spline block of a spline component. 1.0 `path.road` / `water.river` v1 components
/// are migrated (schema §3): uuid = id without `spline:`, closed = false, profile smooth,
/// material null, `elevation` becomes `y`, road `shoulder` / river `bank` become `falloff`.
pub fn spline_block_of(c: &Component) -> Result<Value, String> {
    if let Some(b) = c.params.get("spline").filter(|b| b.is_object()) {
        return Ok(b.clone());
    }
    let kind = match (c.type_.as_str(), c.version) {
        ("path.road", 1) => SplineKind::Road,
        ("water.river", 1) => SplineKind::River,
        _ => return Err(format!("{} v{} has no params.spline block", c.type_, c.version)),
    };
    let p = &c.params;
    let points: Vec<Value> = p
        .get("points")
        .and_then(Value::as_array)
        .ok_or("missing points")?
        .iter()
        .map(|q| {
            let y = q.get("elevation").or_else(|| q.get("y")).cloned().unwrap_or(Value::Null);
            json!({ "x": q.get("x"), "z": q.get("z"), "y": y, "world_y": q.get("world_y"), "width": null, "handle_in": null, "handle_out": null })
        })
        .collect();
    let (depth, falloff) = match kind {
        SplineKind::River => (p.get("depth").cloned().unwrap_or(json!(0)), p.get("bank").cloned()),
        _ => (json!(0), p.get("shoulder").cloned()),
    };
    Ok(json!({
        "uuid": c.id.strip_prefix("spline:").unwrap_or(&c.id), "kind": kind.slug(), "closed": false,
        "enabled": p.get("enabled").and_then(Value::as_bool).unwrap_or(true), "curve": "catmull-rom",
        "points": points, "width": p.get("width"), "falloff": falloff, "depth": depth, "height": 0, "profile": "smooth", "material": null, "seed": 0,
        "settings": { "max_grade_pct": p.get("max_grade_pct").cloned().unwrap_or(json!(12)), "min_radius": p.get("min_radius").cloned().unwrap_or(json!(40)), "mode": "raise" },
        "metadata": {},
    }))
}

/// Parses and validates a common spline block (limits: at most 4096 points, finite coordinates within 1e6).
/// The editor-internal `id` is 0. Unknown materials are dropped.
pub fn spline_from_block(b: &Value, name: &str) -> Result<Spline, String> {
    let kind = b.get("kind").and_then(Value::as_str).and_then(SplineKind::from_slug).ok_or("unknown spline kind")?;
    let pts = b.get("points").and_then(Value::as_array).ok_or("missing points")?;
    if pts.len() > MAX_SPLINE_POINTS {
        return Err(format!("{} points; at most {MAX_SPLINE_POINTS}", pts.len()));
    }
    let h = |v: Option<&Value>| -> Result<Option<[f32; 3]>, String> {
        match v {
            None | Some(Value::Null) => Ok(None),
            Some(o) => Ok(Some([num(o, "x").ok_or("bad handle")?, num(o, "y").unwrap_or(0.0), num(o, "z").ok_or("bad handle")?])),
        }
    };
    let mut points = Vec::with_capacity(pts.len());
    for q in pts {
        let (x, z) = (num(q, "x").ok_or("point without x")?, num(q, "z").ok_or("point without z")?);
        let y = num(q, "y").or_else(|| num(q, "elevation")).ok_or("point without y")?;
        points.push(ControlPoint { x, z, y, width: num(q, "width"), handle_in: h(q.get("handle_in"))?, handle_out: h(q.get("handle_out"))? });
    }
    let mut s = Spline::new(0, kind, name, ControlPoint::new(0.0, 0.0, 0.0));
    s.points = points;
    s.uuid = b.get("uuid").and_then(Value::as_str).ok_or("missing uuid")?.to_string();
    s.closed = b.get("closed").and_then(Value::as_bool).unwrap_or(false);
    s.enabled = b.get("enabled").and_then(Value::as_bool).unwrap_or(true);
    s.width = num(b, "width").unwrap_or(s.width);
    s.falloff = num(b, "falloff").unwrap_or(s.falloff);
    s.depth = num(b, "depth").unwrap_or(s.depth);
    s.height = num(b, "height").unwrap_or(s.height);
    s.profile = match b.get("profile").and_then(Value::as_str) {
        Some("linear") => SplineProfile::Linear,
        _ => SplineProfile::Smooth,
    };
    s.material = b.get("material").and_then(Value::as_str).and_then(Material::from_enum_name);
    s.seed = b.get("seed").and_then(Value::as_u64).unwrap_or(0);
    if let Some(Value::Object(o)) = b.get("settings") {
        for (k, v) in o {
            match k.as_str() {
                "max_grade_pct" => s.settings.max_grade_pct = v.as_f64().ok_or("bad max_grade_pct")? as f32,
                "min_radius" => s.settings.min_radius = v.as_f64().ok_or("bad min_radius")? as f32,
                "mode" => s.settings.mode = serde_json::from_value::<SplineMode>(v.clone()).map_err(|_| "bad mode")?,
                _ => {
                    s.settings.extra.insert(k.clone(), v.clone());
                }
            }
        }
    }
    if let Some(Value::Object(m)) = b.get("metadata") {
        s.metadata = m.clone();
    }
    s.validate()?;
    Ok(s)
}

/// Every spline component this reader understands, parsed (1.0 road and river migrated).
pub fn splines(p: &Package) -> Vec<Result<Spline, String>> {
    p.known
        .iter()
        .filter(|c| is_spline_type(&c.type_))
        .map(|c| spline_block_of(c).and_then(|b| spline_from_block(&b, &c.name)))
        .collect()
}

/// Builds the package contents from the editor state (`composite` and resolved `materials` cover the full terrain).
pub fn plan(doc: &Document, project_name: &str, composite: &Heightfield, materials: &[u8]) -> PackagePlan {
    let s = doc.spec;
    let (fw, fl) = s.footprint();
    let (lo, hi) = composite.min_max();
    let mut heights = Vec::with_capacity(composite.heights().len() * 4);
    for h in composite.heights() {
        heights.extend_from_slice(&h.to_le_bytes());
    }
    let mats = materials.to_vec();
    let height_base = (!doc.splines.is_empty()).then(|| {
        let mut b = Vec::with_capacity(heights.len());
        for h in doc.composite_base().heights() {
            b.extend_from_slice(&h.to_le_bytes());
        }
        b
    });
    let mut comps: Vec<Component> = Vec::new();
    let mut summary = ExportSummary::default();
    if let Some(w) = doc.water_level {
        comps.push(Component {
            id: "water:level".into(),
            type_: "water.level".into(),
            version: 1,
            required: false,
            name: "Water level".into(),
            transform: None,
            params: json!({ "surface_elevation": w, "world_y": w + s.origin[1], "region": "terrain footprint", "fill": "air below the surface becomes water" }),
            payloads: vec![],
            assets: vec![],
            dependencies: vec!["terrain.height".into()],
            import: "create".into(),
            ownership: "package".into(),
            status: Compatibility::Native,
            fingerprint: String::new(),
        }
        .seal());
    }
    for sp in &doc.splines {
        comps.push(spline_component(sp, s.origin[1]));
    }
    for m in &doc.meshes {
        let name = Path::new(&m.path).file_name().map(|n| n.to_string_lossy().into_owned());
        comps.push(Component {
            id: format!("mesh:{}", m.id),
            type_: "geometry.mesh".into(),
            version: 1,
            required: false,
            name: m.name.clone(),
            transform: Some(Transform { position: m.position, rotation_deg: m.rotation_deg, scale: m.scale }),
            params: json!({ "visible": m.visible, "rotation_order": "YXZ", "units": "studs" }),
            payloads: vec![],
            assets: vec![AssetRef { kind: "mesh/obj".into(), file_name: name, file_crc32: None, roblox_asset_id: None }],
            dependencies: vec![],
            import: "create".into(),
            ownership: "package".into(),
            status: Compatibility::MissingAsset,
            fingerprint: String::new(),
        }
        .seal());
    }
    if !doc.material_rules.is_empty() {
        comps.push(Component {
            id: "terrain:material_rules".into(),
            type_: "terrain.material_rules".into(),
            version: 1,
            required: false,
            name: "Material rules".into(),
            transform: None,
            params: json!({ "default": doc.default_material.enum_name(), "rules": doc.material_rules.iter().map(|r| json!({
                "enabled": r.enabled, "material": r.material.enum_name(), "min_elevation": r.min_elevation, "max_elevation": r.max_elevation,
                "min_slope_deg": r.min_slope_deg, "max_slope_deg": r.max_slope_deg, "mask": format!("{:?}", r.mask) })).collect::<Vec<_>>() }),
            payloads: vec!["terrain.materials".into()],
            assets: vec![],
            dependencies: vec!["terrain.materials".into()],
            import: "metadata_only".into(),
            ownership: "package".into(),
            status: Compatibility::Baked,
            fingerprint: String::new(),
        }
        .seal());
    }
    #[allow(unused_mut)] // filled by component exporters below
    let mut extra: Vec<ExtraPayload> = Vec::new();
    {
        let ctx = ExportCtx { spec: s, heights: composite.heights(), materials: &mats, bodies: None, splines: &doc.splines, project_id: &doc.project_id, revision: doc.export_revision + 1 };
        // Component exporters that add payloads hook in here (agent B: vegetation, see docs/wave2-module-boundaries.md).
        let _ = &ctx;
        // [wave2:B] begin vegetation exporter
        let (veg_comps, veg_payloads) = crate::wfg_vegetation::export_components(doc, &ctx);
        comps.extend(veg_comps);
        extra.extend(veg_payloads);
        summary.warnings.extend(crate::wfg_vegetation::export_warnings(doc));
        // [wave2:B] end
    }
    for c in &comps {
        let line = format!("{} ({})", c.name, c.type_);
        match c.status {
            Compatibility::Native => summary.native.push(line),
            Compatibility::Converted => summary.converted.push(line),
            Compatibility::Baked => summary.baked.push(line),
            Compatibility::ReferenceOnly => summary.reference_only.push(line),
            Compatibility::MissingAsset => summary.missing_assets.push(format!("{} - no Roblox asset ID; the OBJ is not embedded", c.name)),
            Compatibility::Unsupported => summary.unsupported.push(line),
        }
    }
    summary.baked.push(format!("{} terrain layer(s) composited into terrain.height", doc.layers.len()));
    if height_base.is_some() {
        summary.baked.push(format!("{} spline(s) applied to terrain.height; terrain.height_base holds the terrain before splines", doc.splines.len()));
    }
    summary.unsupported.push("Editor-only data not exported: protection and selection masks, layer stack structure, undo history".into());
    if s.spacing != 4.0 {
        summary.warnings.push(format!("Sample spacing is {} studs; Roblox voxels are 4 studs, so the importer resamples.", s.spacing));
    }
    let mut caps: BTreeMap<String, Capability> = BTreeMap::new();
    for c in &comps {
        let e = caps.entry(c.type_.clone()).or_insert(Capability { type_: c.type_.clone(), version: c.version, count: 0, required: false });
        e.count += 1;
        e.required |= c.required;
    }
    let palette: Vec<&str> = Material::ALL.iter().map(|m| m.enum_name()).collect();
    let mut payloads = vec![
        PayloadEntry {
            id: "terrain.height".into(),
            kind: "terrain.heightfield".into(),
            encoding: "f32-le row-major; row 0 = min Z; column 0 = min X; values relative to world.origin[1]".into(),
            dims: [s.columns, s.rows],
            offset: 0,
            length: heights.len() as u64,
            crc32: crc32fast::hash(&heights),
            required: true,
            extra: json!({}),
        },
        PayloadEntry {
            id: "terrain.materials".into(),
            kind: "terrain.materials".into(),
            encoding: "u8 row-major; index into extra.palette (Roblox Enum.Material names)".into(),
            dims: [s.columns, s.rows],
            offset: heights.len() as u64,
            length: mats.len() as u64,
            crc32: crc32fast::hash(&mats),
            required: true,
            extra: json!({ "palette": palette }),
        },
    ];
    if let Some(b) = &height_base {
        payloads.push(PayloadEntry {
            id: "terrain.height_base".into(),
            kind: "terrain.heightfield".into(),
            encoding: "f32-le row-major; terrain before spline modifiers; values relative to world.origin[1]".into(),
            dims: [s.columns, s.rows],
            offset: (heights.len() + mats.len()) as u64,
            length: b.len() as u64,
            crc32: crc32fast::hash(b),
            required: false,
            extra: json!({}),
        });
    }
    let mut offset = (heights.len() + mats.len() + height_base.as_ref().map_or(0, Vec::len)) as u64;
    for e in &extra {
        payloads.push(PayloadEntry {
            id: e.id.clone(),
            kind: e.kind.clone(),
            encoding: e.encoding.clone(),
            dims: e.dims,
            offset,
            length: e.bytes.len() as u64,
            crc32: crc32fast::hash(&e.bytes),
            required: false,
            extra: e.extra.clone(),
        });
        offset += e.bytes.len() as u64;
    }
    let manifest = Manifest {
        format: "worldforger-world-package".into(),
        schema: [SCHEMA_MAJOR, SCHEMA_MINOR],
        project: json!({ "id": doc.project_id, "name": project_name, "export_revision": doc.export_revision + 1,
            "revision_parent": (doc.export_revision > 0).then_some(doc.export_revision),
            "exported_unix": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) }),
        generator: json!({ "name": "Astraeus Terrain Studio", "version": env!("CARGO_PKG_VERSION") }),
        world: World {
            units: "studs".into(),
            origin: s.origin,
            footprint: [fw, fl],
            samples: [s.columns, s.rows],
            sample_spacing: s.spacing,
            sample_convention: "cell-centre: sample (i, j) at origin + ((i + 0.5)·spacing, (j + 0.5)·spacing)".into(),
            axes: json!({ "up": "+Y", "columns": "+X", "rows": "+Z", "handedness": "right", "image_row_0": "min Z" }),
            elevation_range: [lo, hi],
        },
        roblox: json!({ "voxel_size_studs": 4, "heightmap_pixel_studs": 4, "max_heightmap_pixels": 4096,
            "notes": ["Terrain is voxelized at 4 studs; caves and overhangs are not representable in terrain.height."] }),
        payloads,
        capabilities: caps.into_values().collect(),
        components: comps.iter().map(|c| serde_json::to_value(c).expect("component serialises")).collect(),
        report: summary,
    };
    let json_len = serde_json::to_vec(&manifest).map(|v| v.len()).unwrap_or(0) as u64;
    let estimated_bytes = HEADER_SIZE as u64 + json_len + offset;
    PackagePlan { manifest, heights, materials: mats, height_base, extra, estimated_bytes }
}

pub fn encode(p: &PackagePlan) -> Vec<u8> {
    let json = serde_json::to_vec_pretty(&p.manifest).expect("manifest serialises");
    let mut out = Vec::with_capacity(HEADER_SIZE + json.len() + p.heights.len() + p.materials.len() + p.height_base.as_ref().map_or(0, Vec::len));
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&CONTAINER_VERSION.to_le_bytes());
    out.extend_from_slice(&(HEADER_SIZE as u32).to_le_bytes());
    out.extend_from_slice(&(json.len() as u64).to_le_bytes());
    out.extend_from_slice(&crc32fast::hash(&json).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&json);
    out.extend_from_slice(&p.heights);
    out.extend_from_slice(&p.materials);
    if let Some(b) = &p.height_base {
        out.extend_from_slice(b);
    }
    for e in &p.extra {
        out.extend_from_slice(&e.bytes);
    }
    out
}

/// Writes the package atomically; the temporary file is fully parsed and verified before it replaces `path`.
pub fn write(path: &Path, p: &PackagePlan) -> Result<u64, ProjectError> {
    let bytes = encode(p);
    save_bytes_atomically(path, &bytes, |b| read(b).map(|_| ()).map_err(|e| ProjectError::Corrupt(e.to_string())))?;
    Ok(bytes.len() as u64)
}

#[derive(Debug, Clone, PartialEq)]
pub enum PackageError {
    Malformed(String),
    Checksum(String),
    Version(String),
    TooLarge(String),
    UnsupportedRequired(Vec<String>),
}

impl std::fmt::Display for PackageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PackageError::Malformed(m) => write!(f, "malformed package: {m}"),
            PackageError::Checksum(m) => write!(f, "checksum mismatch: {m}"),
            PackageError::Version(m) => write!(f, "unsupported version: {m}"),
            PackageError::TooLarge(m) => write!(f, "package exceeds limits: {m}"),
            PackageError::UnsupportedRequired(v) => write!(f, "required components cannot be imported: {}", v.join(", ")),
        }
    }
}

/// A parsed, integrity-checked package.
#[derive(Debug)]
pub struct Package<'a> {
    pub manifest: Manifest,
    pub known: Vec<Component>,
    /// Components whose type or version this reader does not know: (id, type, version, required, raw JSON).
    pub unknown: Vec<(String, String, u32, bool, Value)>,
    payload_base: usize,
    bytes: &'a [u8],
}

impl<'a> Package<'a> {
    pub fn payload(&self, id: &str) -> Option<&'a [u8]> {
        let e = self.manifest.payloads.iter().find(|p| p.id == id)?;
        let a = self.payload_base + e.offset as usize;
        let b: &'a [u8] = self.bytes;
        Some(&b[a..a + e.length as usize])
    }
}

fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}

/// Parses and validates a package. `known_types` maps component types this reader understands to the
/// newest version it supports. Unknown or too-new optional components are kept in `unknown`; required ones fail.
pub fn read_with<'a>(bytes: &'a [u8], known_types: &BTreeMap<&str, u32>) -> Result<Package<'a>, PackageError> {
    let mal = |m: &str| PackageError::Malformed(m.into());
    if bytes.len() as u64 > MAX_PACKAGE {
        return Err(PackageError::TooLarge(format!("{} bytes", bytes.len())));
    }
    if bytes.len() < HEADER_SIZE || &bytes[..8] != MAGIC {
        return Err(mal("not a Worldforger package (bad magic)"));
    }
    let cv = u32_at(bytes, 8);
    if cv != CONTAINER_VERSION {
        return Err(PackageError::Version(format!("container version {cv}; this reader supports {CONTAINER_VERSION}")));
    }
    if u32_at(bytes, 12) as usize != HEADER_SIZE {
        return Err(mal("unexpected header size"));
    }
    let mlen = u64::from_le_bytes(bytes[16..24].try_into().unwrap());
    if mlen > MAX_MANIFEST {
        return Err(PackageError::TooLarge(format!("manifest {mlen} bytes")));
    }
    let mend = HEADER_SIZE.checked_add(mlen as usize).ok_or_else(|| mal("manifest length overflow"))?;
    if mend > bytes.len() {
        return Err(mal("truncated manifest"));
    }
    let json = &bytes[HEADER_SIZE..mend];
    if crc32fast::hash(json) != u32_at(bytes, 24) {
        return Err(PackageError::Checksum("manifest".into()));
    }
    let manifest: Manifest = serde_json::from_slice(json).map_err(|e| PackageError::Malformed(format!("manifest: {e}")))?;
    if manifest.format != "worldforger-world-package" {
        return Err(mal("manifest format identifier"));
    }
    if manifest.schema[0] != SCHEMA_MAJOR || manifest.schema[1] > SCHEMA_MINOR {
        return Err(PackageError::Version(format!("schema {}.{}; this reader supports {SCHEMA_MAJOR}.0 to {SCHEMA_MAJOR}.{SCHEMA_MINOR}", manifest.schema[0], manifest.schema[1])));
    }
    if manifest.payloads.len() > MAX_PAYLOADS || manifest.components.len() > MAX_COMPONENTS {
        return Err(PackageError::TooLarge("too many payloads or components".into()));
    }
    let area = bytes.len() - mend;
    let mut ranges: Vec<(u64, u64, &str)> = Vec::new();
    for p in &manifest.payloads {
        let end = p.offset.checked_add(p.length).ok_or_else(|| mal("payload range overflow"))?;
        if end > area as u64 {
            return Err(PackageError::Malformed(format!("payload {} extends past the file", p.id)));
        }
        let cells = p.dims[0] as u64 * p.dims[1] as u64;
        let elem = match p.kind.as_str() {
            "terrain.heightfield" => Some(4),
            "terrain.materials" => Some(1),
            _ => None,
        };
        if let Some(e) = elem {
            if cells * e != p.length {
                return Err(PackageError::Malformed(format!("payload {} length does not match its dimensions", p.id)));
            }
        }
        ranges.push((p.offset, end, &p.id));
    }
    if let (Some(h), Some(b)) = (manifest.payloads.iter().find(|p| p.id == "terrain.height"), manifest.payloads.iter().find(|p| p.id == "terrain.height_base"))
        && (h.dims != b.dims || b.kind != "terrain.heightfield")
    {
        return Err(mal("terrain.height_base does not match terrain.height"));
    }
    ranges.sort();
    for w in ranges.windows(2) {
        if w[1].0 < w[0].1 {
            return Err(PackageError::Malformed(format!("payloads {} and {} overlap", w[0].2, w[1].2)));
        }
    }
    if ranges.last().map_or(0, |r| r.1) != area as u64 {
        return Err(mal("unexpected trailing or missing payload data"));
    }
    for p in &manifest.payloads {
        let a = mend + p.offset as usize;
        if crc32fast::hash(&bytes[a..a + p.length as usize]) != p.crc32 {
            return Err(PackageError::Checksum(format!("payload {}", p.id)));
        }
    }
    let mut known = Vec::new();
    let mut unknown = Vec::new();
    let mut blocked = Vec::new();
    for raw in &manifest.components {
        let id = raw.get("id").and_then(Value::as_str).unwrap_or("?").to_string();
        let ty = raw.get("type").and_then(Value::as_str).unwrap_or("?").to_string();
        let ver = raw.get("version").and_then(Value::as_u64).unwrap_or(0) as u32;
        let required = raw.get("required").and_then(Value::as_bool).unwrap_or(true);
        let supported = known_types.get(ty.as_str()).is_some_and(|max| ver >= 1 && ver <= *max);
        match (supported, serde_json::from_value::<Component>(raw.clone())) {
            (true, Ok(c)) => known.push(c),
            _ if required => blocked.push(format!("{id} ({ty} v{ver})")),
            _ => unknown.push((id, ty, ver, required, raw.clone())),
        }
    }
    if !blocked.is_empty() {
        return Err(PackageError::UnsupportedRequired(blocked));
    }
    let spline_count = known.iter().map(|c| c.type_.as_str()).chain(unknown.iter().map(|u| u.1.as_str())).filter(|t| is_spline_type(t)).count();
    if spline_count > MAX_SPLINES {
        return Err(PackageError::TooLarge(format!("{spline_count} splines; at most {MAX_SPLINES}")));
    }
    for c in known.iter().filter(|c| is_spline_type(&c.type_)) {
        spline_block_of(c).and_then(|b| spline_from_block(&b, &c.name)).map_err(|e| PackageError::Malformed(format!("spline {}: {e}", c.id)))?;
    }
    Ok(Package { manifest, known, unknown, payload_base: mend, bytes })
}

/// Reader capabilities of this build: every type Astraeus emits, at its current version.
pub fn astraeus_types() -> BTreeMap<&'static str, u32> {
    COMPONENT_TYPES.iter().filter(|t| t.emitted_by_astraeus).map(|t| (t.name, t.version)).collect()
}

pub fn read(bytes: &[u8]) -> Result<Package<'_>, PackageError> {
    read_with(bytes, &astraeus_types())
}

/// Heights from the package (validated length).
pub fn heights(p: &Package) -> Option<Vec<f32>> {
    Some(p.payload("terrain.height")?.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect())
}

/// `terrain.height_base` (terrain before splines), when the package has splines.
pub fn height_base(p: &Package) -> Option<Vec<f32>> {
    Some(p.payload("terrain.height_base")?.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect())
}

pub fn materials<'a>(p: &Package<'a>) -> Option<&'a [u8]> {
    p.payload("terrain.materials")
}

pub fn full_rect(p: &Package) -> Rect {
    Rect { x0: 0, y0: 0, x1: p.manifest.world.samples[0], y1: p.manifest.world.samples[1] }
}

#[cfg(test)]
mod tests {
    use super::*;
    use astraeus_core::heightfield::{FIXTURE_CORNERS, asymmetric_fixture};
    use astraeus_core::{MeshObject, TerrainSpec};

    fn plan_fixture() -> (PackagePlan, Document) {
        let mut d = Document::from_base(&asymmetric_fixture(TerrainSpec::from_footprint(256.0, 192.0, 4.0).unwrap()).unwrap());
        d.water_level = Some(42.0);
        let id = d.alloc_id();
        let mut road = Spline::new(id, SplineKind::Road, "Road 1", ControlPoint::new(-50.0, 0.0, 20.0));
        road.points.push(ControlPoint::new(50.0, 0.0, 30.0));
        d.splines.push(road);
        let id = d.alloc_id();
        d.meshes.push(MeshObject { id, name: "Rock".into(), path: "C:/Users/someone/private/rock.obj".into(), position: [1.0, 2.0, 3.0], rotation_deg: [0.0, 45.0, 0.0], scale: [1.0; 3], visible: true });
        let comp = d.composite();
        let mut m = Vec::new();
        d.resolve_materials(&comp, d.spec.full_rect(), &mut m);
        let (c0, c1) = (0usize, 63usize);
        m[c0] = Material::Snow.index();
        m[c1] = Material::Rock.index();
        (plan(&d, "Fixture", &comp, &m), d)
    }

    #[test]
    fn manifest_round_trip_and_payloads() {
        let (p, d) = plan_fixture();
        let bytes = encode(&p);
        let pkg = read(&bytes).unwrap();
        let h = heights(&pkg).unwrap();
        assert_eq!(pkg.manifest, p.manifest);
        assert_eq!(pkg.manifest.schema, [1, 1]);
        assert_eq!(pkg.known.len(), 3, "water level, road, mesh");
        assert!(pkg.unknown.is_empty());
        assert_eq!(height_base(&pkg).expect("terrain.height_base is written when a spline exists").len(), h.len());
        assert_eq!(pkg.manifest.project["revision_parent"], Value::Null);
        let road = pkg.known.iter().find(|c| c.type_ == "path.road").unwrap();
        assert_eq!((road.version, road.id.starts_with("spline:"), road.required, road.import.as_str()), (2, true, false, "bake_into_terrain"));
        assert_eq!(road.params["spline"]["uuid"], d.splines[0].uuid.as_str());
        assert_eq!(h[0], FIXTURE_CORNERS[0]);
        assert_eq!(h[63], FIXTURE_CORNERS[1]);
        assert_eq!(h[(47 * 64) as usize], FIXTURE_CORNERS[2]);
        assert_eq!(materials(&pkg).unwrap()[0], Material::Snow.index());
        assert_eq!(pkg.manifest.project["id"], d.project_id.as_str());
        let mesh = pkg.known.iter().find(|c| c.type_ == "geometry.mesh").unwrap();
        assert_eq!(mesh.assets[0].file_name.as_deref(), Some("rock.obj"));
        let text = String::from_utf8_lossy(&bytes[HEADER_SIZE..HEADER_SIZE + 20000.min(bytes.len() - HEADER_SIZE)]);
        assert!(!text.contains("private"), "no local directories in the package");
        assert_eq!(mesh.status, Compatibility::MissingAsset);
    }

    #[test]
    fn checksums_and_bounds_are_enforced() {
        let (p, _) = plan_fixture();
        let good = encode(&p);
        let mlen = u64::from_le_bytes(good[16..24].try_into().unwrap()) as usize;
        let flip = |at: usize| {
            let mut b = good.clone();
            b[at] ^= 0x10;
            b
        };
        assert!(matches!(read(&flip(HEADER_SIZE + 40)), Err(PackageError::Checksum(_))), "manifest byte");
        assert!(matches!(read(&flip(good.len() - 1)), Err(PackageError::Checksum(_))), "material payload byte");
        assert!(matches!(read(&flip(HEADER_SIZE + mlen + 5)), Err(PackageError::Checksum(_))), "height payload byte");
        assert!(read(&good[..good.len() - 1]).is_err(), "truncated");
        assert!(read(&[good.clone(), vec![0]].concat()).is_err(), "trailing");
        let mut b = good.clone();
        b[16..24].copy_from_slice(&(u64::MAX).to_le_bytes());
        assert!(matches!(read(&b), Err(PackageError::TooLarge(_))), "absurd manifest length");
        let mut b = good.clone();
        b[8] = 9;
        assert!(matches!(read(&b), Err(PackageError::Version(_))));
        assert!(read(b"WFGWORL").is_err());
    }

    fn with_extra_component(c: Value) -> Vec<u8> {
        let (mut p, _) = plan_fixture();
        p.manifest.components.push(c);
        encode(&p)
    }

    #[test]
    fn unknown_components_are_preserved_or_block() {
        let optional = json!({ "id": "future:1", "type": "environment.aurora", "version": 3, "required": false, "name": "Aurora", "params": { "intensity": 0.7 } });
        let bytes = with_extra_component(optional.clone());
        let pkg = read(&bytes).unwrap();
        assert_eq!(pkg.unknown.len(), 1);
        assert_eq!(pkg.unknown[0].4, optional, "unknown component kept verbatim");
        assert_eq!(pkg.known.len(), 3, "known components unaffected");
        // Too-new version of a known type is treated as unknown.
        let newer = json!({ "id": "w2", "type": "water.level", "version": 9, "required": false });
        assert_eq!(read(&with_extra_component(newer)).unwrap().unknown.len(), 1);
        let required = json!({ "id": "future:2", "type": "gameplay.portal", "version": 1, "required": true });
        assert!(matches!(read(&with_extra_component(required)), Err(PackageError::UnsupportedRequired(v)) if v[0].contains("gameplay.portal")));
    }

    fn every_kind_doc() -> Document {
        let (_, mut d) = plan_fixture();
        d.splines.clear();
        for (k, kind) in SplineKind::ALL.into_iter().enumerate() {
            let id = d.alloc_id();
            let z = -80.0 + 30.0 * k as f32;
            let mut s = Spline::new(id, kind, format!("{} 1", kind.label()), ControlPoint::new(-60.0, z, 40.0));
            s.points.push(ControlPoint { width: Some(30.0), handle_out: Some([5.0, 0.0, 5.0]), ..ControlPoint::new(0.0, z + 8.0, 36.0) });
            s.points.push(ControlPoint { handle_in: Some([-5.0, 0.0, 5.0]), ..ControlPoint::new(60.0, z, 30.0) });
            s.closed = kind == SplineKind::Path;
            s.material = Some(Material::Asphalt);
            s.metadata.insert("note".into(), json!({ "k": [1, 2] }));
            d.splines.push(s);
        }
        d
    }

    fn package_of(d: &Document) -> Vec<u8> {
        let comp = d.composite();
        let mut m = Vec::new();
        d.resolve_materials(&comp, d.spec.full_rect(), &mut m);
        encode(&plan(d, "Fixture", &comp, &m))
    }

    #[test]
    fn all_spline_kinds_round_trip_through_the_package() {
        let d = every_kind_doc();
        let bytes = package_of(&d);
        let pkg = read(&bytes).unwrap();
        let got: Vec<Spline> = splines(&pkg).into_iter().map(|s| s.unwrap()).collect();
        assert_eq!(got.len(), 6);
        for (a, b) in d.splines.iter().zip(&got) {
            let mut b = b.clone();
            b.id = a.id;
            assert_eq!(&b, a, "{} survives the 1.1 block", a.name);
        }
        let types: Vec<&str> = pkg.known.iter().filter(|c| c.id.starts_with("spline:")).map(|c| c.type_.as_str()).collect();
        assert_eq!(types, ["path.road", "path.trail", "water.river", "terrain.ridge", "terrain.valley", "terrain.modifier"]);
        let river = pkg.known.iter().find(|c| c.type_ == "water.river").unwrap();
        assert_eq!(river.params["spline"]["closed"], false);
        assert_eq!(river.params["spline"]["points"][1]["handle_out"], json!({ "x": 5.0, "y": 0.0, "z": 5.0 }));
        assert_eq!(river.params["spline"]["material"], "Asphalt");
        assert_eq!(river.params["spline"]["points"][1]["world_y"], 36.0 + d.spec.origin[1]);
    }

    #[test]
    fn fingerprints_are_stable_and_change_only_for_the_edited_spline() {
        let d = every_kind_doc();
        let fps = |d: &Document| -> Vec<(String, String)> {
            let bytes = package_of(d);
            let pkg = read(&bytes).unwrap();
            pkg.manifest.components.iter().map(|c| (c["id"].as_str().unwrap().to_string(), c["fingerprint"].as_str().unwrap().to_string())).collect()
        };
        let a = fps(&d);
        assert_eq!(a, fps(&d), "same document, same fingerprints");
        assert!(a.iter().all(|(_, f)| f.len() == 8 && f.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'))));
        let mut e = d.clone();
        e.splines[2].points[1].x += 3.0;
        let b = fps(&e);
        let changed: Vec<&String> = a.iter().zip(&b).filter(|(x, y)| x.1 != y.1).map(|(x, _)| &x.0).collect();
        assert_eq!(changed, [&format!("spline:{}", d.splines[2].uuid)], "only the moved spline changes");
        // Independent recomputation from the manifest as parsed back.
        let bytes = package_of(&d);
        for c in &read(&bytes).unwrap().manifest.components {
            assert_eq!(fingerprint_value(c), c["fingerprint"].as_str().unwrap());
        }
    }

    #[test]
    fn height_base_differs_from_height_only_near_splines() {
        let d = every_kind_doc();
        let bytes = package_of(&d);
        let pkg = read(&bytes).unwrap();
        let (h, b) = (heights(&pkg).unwrap(), height_base(&pkg).unwrap());
        assert_eq!(b, d.composite_base().heights());
        let s = d.spec;
        let lines: Vec<(f32, Vec<[f32; 4]>)> = d.splines.iter().map(|sp| (sp.influence_radius() + 0.01, sp.polyline())).collect();
        let near = |x: f32, z: f32| {
            lines.iter().any(|(r, pl)| {
                pl.windows(2).any(|w| {
                    let (ex, ez) = (w[1][0] - w[0][0], w[1][1] - w[0][1]);
                    let l2 = (ex * ex + ez * ez).max(1e-9);
                    let t = (((x - w[0][0]) * ex + (z - w[0][1]) * ez) / l2).clamp(0.0, 1.0);
                    ((x - w[0][0] - ex * t).powi(2) + (z - w[0][1] - ez * t).powi(2)).sqrt() <= *r
                })
            })
        };
        let (mut far_diffs, mut near_diffs) = (0, 0);
        for j in 0..s.rows {
            for i in 0..s.columns {
                let k = (j * s.columns + i) as usize;
                let (x, z) = s.sample_xz(i, j);
                if h[k] != b[k] {
                    if near(x, z) {
                        near_diffs += 1
                    } else {
                        far_diffs += 1
                    }
                }
            }
        }
        assert_eq!(far_diffs, 0, "height equals height_base away from every spline");
        assert!(near_diffs > 100, "splines change the terrain near them ({near_diffs})");
        let mut none = d.clone();
        none.splines.clear();
        assert!(height_base(&read(&package_of(&none)).unwrap()).is_none(), "no spline, no height_base");
    }

    #[test]
    fn revision_parent_and_manifest_schema() {
        let mut d = every_kind_doc();
        d.export_revision = 4;
        let p = plan(&d, "x", &d.composite(), &vec![0; d.spec.sample_count()]);
        assert_eq!(p.manifest.project["export_revision"], 5);
        assert_eq!(p.manifest.project["revision_parent"], 4);
        assert_eq!(p.manifest.schema, [SCHEMA_MAJOR, SCHEMA_MINOR]);
    }

    #[test]
    fn schema_1_0_packages_read_and_migrate() {
        // The committed 1.0 fixture (road v1, water level, mesh).
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/packages/tiny_valid.wfgworld");
        let bytes = std::fs::read(path).unwrap();
        let pkg = read(&bytes).unwrap();
        assert_eq!(pkg.manifest.schema, [1, 0]);
        assert!(height_base(&pkg).is_none());
        let road = pkg.known.iter().find(|c| c.type_ == "path.road").unwrap();
        assert_eq!((road.version, road.fingerprint.as_str()), (1, "unknown"));
        let sp = splines(&pkg).remove(0).unwrap();
        assert_eq!((sp.kind, sp.uuid.as_str(), sp.closed, sp.profile, sp.material), (SplineKind::Road, "2", false, SplineProfile::Smooth, None));
        assert_eq!((sp.width, sp.falloff, sp.points.len()), (16.0, 12.0, 2));
        assert_eq!((sp.points[0].x, sp.points[0].z, sp.points[0].y), (-40.0, 0.0, 30.0), "elevation becomes y");
        // A 1.0 river with a bank, converted.
        let c = Component {
            id: "spline:17".into(),
            type_: "water.river".into(),
            version: 1,
            required: false,
            name: "Old river".into(),
            transform: None,
            params: json!({ "points": [{ "x": 0.0, "z": 0.0, "elevation": 9.0, "world_y": 9.0 }, { "x": 40.0, "z": 0.0, "elevation": 7.0, "world_y": 7.0 }],
                "width": 24.0, "depth": 6.0, "bank": 16.0, "enabled": true, "curve": "catmull-rom" }),
            payloads: vec![],
            assets: vec![],
            dependencies: vec![],
            import: "bake_into_terrain".into(),
            ownership: "package".into(),
            status: Compatibility::Baked,
            fingerprint: "unknown".into(),
        };
        let r = spline_from_block(&spline_block_of(&c).unwrap(), &c.name).unwrap();
        assert_eq!((r.kind, r.uuid.as_str(), r.depth, r.falloff, r.points[1].y), (SplineKind::River, "17", 6.0, 16.0, 7.0));
    }

    #[test]
    fn spline_limits_and_newer_schema_are_enforced() {
        let d = every_kind_doc();
        let comp = d.composite();
        let mats = vec![0u8; d.spec.sample_count()];
        let mut p = plan(&d, "x", &comp, &mats);
        let template = p.manifest.components[1].clone();
        let with = |mutate: &dyn Fn(&mut Value)| {
            let mut v = template.clone();
            v["id"] = json!("spline:extra");
            mutate(&mut v);
            let mut p = plan(&d, "x", &comp, &mats);
            p.manifest.components.push(v);
            encode(&p)
        };
        let pts = |n: usize| Value::Array((0..n).map(|k| json!({ "x": k as f64, "z": 0.0, "y": 0.0 })).collect());
        assert!(read(&with(&|v| v["params"]["spline"]["points"] = pts(4096))).is_ok());
        assert!(matches!(read(&with(&|v| v["params"]["spline"]["points"] = pts(4097))), Err(PackageError::Malformed(m)) if m.contains("4097")));
        assert!(matches!(read(&with(&|v| v["params"]["spline"]["points"][0]["x"] = json!(2.0e6))), Err(PackageError::Malformed(_))));
        assert!(matches!(read(&with(&|v| v["params"]["spline"]["kind"] = json!("canal"))), Err(PackageError::Malformed(_))));
        for k in 0..2048 {
            let mut v = template.clone();
            v["id"] = json!(format!("spline:extra-{k}"));
            p.manifest.components.push(v);
        }
        assert!(matches!(read(&encode(&p)), Err(PackageError::TooLarge(_))), "more than 2048 splines");
        let mut newer = plan(&d, "x", &comp, &mats);
        newer.manifest.schema = [1, 2];
        assert!(matches!(read(&encode(&newer)), Err(PackageError::Version(_))));
        newer.manifest.schema = [1, 0];
        assert!(read(&encode(&newer)).is_ok(), "1.0 label accepted");
    }

    #[test]
    fn atomic_write_keeps_previous_file_on_failure() {
        let dir = std::env::temp_dir().join(format!("astraeus-wfg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("world.wfgworld");
        let (p, _) = plan_fixture();
        write(&path, &p).unwrap();
        let before = std::fs::read(&path).unwrap();
        let mut bad = encode(&p);
        let n = bad.len();
        bad[n - 3] ^= 1;
        assert!(save_bytes_atomically(&path, &bad, |b| read(b).map(|_| ()).map_err(|e| ProjectError::Corrupt(e.to_string()))).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before, "previous package intact");
        assert!(write(&dir, &p).is_err(), "directory target fails cleanly");
    }
}
