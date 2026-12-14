//! Worldforger world package (`.wfgworld`), container version 1, schema 1.2 (reads 1.0 to 1.2).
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
use astraeus_core::markers::{Marker, MarkerKind, Span};
use astraeus_core::material::Material;
use astraeus_core::heightfield::MAX_ABS_COORD;
use astraeus_core::objects::{self, AssetKind, MAX_OBJECTS, MeshObject, Pivot, clean_name};
use astraeus_core::spline::{ControlPoint, MAX_SPLINE_POINTS, MAX_SPLINES, PointMode, SourceRevision, Spline, SplineKind, SplineMode, SplineProfile, Tangent};
use astraeus_core::water::{self, Lake, LakeKind, MAX_LAKES, Ocean, OceanCoverage, RobloxSettings, Shoreline, Waterfall};
use astraeus_core::{Heightfield, Rect, TerrainSpec};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::format::{ProjectError, save_bytes_atomically};

pub const MAGIC: &[u8; 8] = b"WFGWORLD";
pub const CONTAINER_VERSION: u32 = 1;
pub const HEADER_SIZE: usize = 32;
pub const SCHEMA_MAJOR: u32 = 1;
pub const SCHEMA_MINOR: u32 = 2;
pub const MAX_MANIFEST: u64 = 16 << 20;
pub const MAX_PACKAGE: u64 = 1 << 30;
pub const MAX_PAYLOADS: usize = 256;
pub const MAX_COMPONENTS: usize = 100_000;
/// Terrain samples per axis (§1, per axis).
pub const MAX_TERRAIN_AXIS: u32 = 4096;
/// `mask.*` and `water.bodies` payloads per package.
pub const MAX_MASKS: usize = 32;
pub const MAX_VEGETATION_LAYERS: usize = 64;

/// Component families the schema reserves. Astraeus emits only the types marked `emitted`.
pub struct ComponentTypeInfo {
    pub name: &'static str,
    pub family: &'static str,
    pub version: u32,
    pub emitted_by_astraeus: bool,
    /// Understood (validated and parsed) by this reader.
    pub read_by_astraeus: bool,
    pub description: &'static str,
}

pub const COMPONENT_TYPES: &[ComponentTypeInfo] = &[
    ComponentTypeInfo { name: "water.level", family: "Water", version: 1, emitted_by_astraeus: true, read_by_astraeus: true, description: "Global water surface over the terrain footprint" },
    ComponentTypeInfo { name: "water.ocean", family: "Water", version: 1, emitted_by_astraeus: false, read_by_astraeus: false, description: "Ocean body with shoreline region" },
    ComponentTypeInfo { name: "water.lake", family: "Water", version: 1, emitted_by_astraeus: true, read_by_astraeus: true, description: "Lake: index into water.bodies with its own surface elevation and shoreline rule" },
    ComponentTypeInfo { name: "water.river", family: "Water", version: 3, emitted_by_astraeus: true, read_by_astraeus: true, description: "River spline (common spline block): channel and water surface profile" },
    ComponentTypeInfo { name: "water.waterfall", family: "Water", version: 1, emitted_by_astraeus: true, read_by_astraeus: true, description: "Waterfall marker between two elevations (metadata only)" },
    ComponentTypeInfo { name: "water.stream", family: "Water", version: 1, emitted_by_astraeus: true, read_by_astraeus: true, description: "Stream spline: river geometry with stream defaults" },
    ComponentTypeInfo { name: "object.placement", family: "Geometry", version: 1, emitted_by_astraeus: true, read_by_astraeus: true, description: "Placed object: uuid, layer, YXZ-degree transform, Roblox asset id, placeholder" },
    ComponentTypeInfo { name: "roblox.terrain_settings", family: "Environment", version: 1, emitted_by_astraeus: true, read_by_astraeus: true, description: "Global Roblox water appearance and grass decoration" },
    ComponentTypeInfo { name: MATERIAL_VARIANTS_TYPE, family: "Environment", version: 1, emitted_by_astraeus: true, read_by_astraeus: true, description: "Custom materials: Roblox material colours and MaterialVariants with user-supplied texture asset ids (Astraeus Link applies them)" },
    ComponentTypeInfo { name: "vegetation.scatter", family: "Distribution", version: 1, emitted_by_astraeus: true, read_by_astraeus: true, description: "Vegetation layer rules (instances generated by WorldForger)" },
    ComponentTypeInfo { name: "path.road", family: "Paths", version: 4, emitted_by_astraeus: true, read_by_astraeus: true, description: "Road spline (common spline block) with grade profile and cross-section" },
    ComponentTypeInfo { name: "path.trail", family: "Paths", version: 3, emitted_by_astraeus: true, read_by_astraeus: true, description: "Footpath spline (common spline block)" },
    ComponentTypeInfo { name: "terrain.ridge", family: "Terrain", version: 2, emitted_by_astraeus: true, read_by_astraeus: true, description: "Ridge spline: raises terrain along a curve" },
    ComponentTypeInfo { name: "terrain.valley", family: "Terrain", version: 2, emitted_by_astraeus: true, read_by_astraeus: true, description: "Valley spline: lowers terrain along a curve" },
    ComponentTypeInfo { name: "terrain.modifier", family: "Terrain", version: 2, emitted_by_astraeus: true, read_by_astraeus: true, description: "Custom spline modifier: raise, lower or flatten" },
    ComponentTypeInfo { name: "path.railway", family: "Paths", version: 1, emitted_by_astraeus: false, read_by_astraeus: false, description: "Railway" },
    ComponentTypeInfo { name: "path.drainage", family: "Paths", version: 1, emitted_by_astraeus: false, read_by_astraeus: false, description: "Drainage channel" },
    ComponentTypeInfo { name: "path.wall", family: "Paths", version: 1, emitted_by_astraeus: false, read_by_astraeus: false, description: "Wall along a spline" },
    ComponentTypeInfo { name: "path.fence", family: "Paths", version: 1, emitted_by_astraeus: false, read_by_astraeus: false, description: "Fence along a spline" },
    ComponentTypeInfo { name: "geometry.mesh", family: "Geometry", version: 1, emitted_by_astraeus: false, read_by_astraeus: true, description: "Placed mesh (1.0/1.1); read and migrated to object.placement" },
    ComponentTypeInfo { name: "geometry.rock", family: "Geometry", version: 1, emitted_by_astraeus: false, read_by_astraeus: false, description: "Rock" },
    ComponentTypeInfo { name: "geometry.cave", family: "Geometry", version: 1, emitted_by_astraeus: false, read_by_astraeus: false, description: "Cave volume" },
    ComponentTypeInfo { name: "geometry.cliff", family: "Geometry", version: 1, emitted_by_astraeus: false, read_by_astraeus: false, description: "Cliff mesh" },
    ComponentTypeInfo { name: "geometry.bridge", family: "Geometry", version: 1, emitted_by_astraeus: false, read_by_astraeus: false, description: "Bridge" },
    ComponentTypeInfo { name: "geometry.building", family: "Geometry", version: 1, emitted_by_astraeus: false, read_by_astraeus: false, description: "Building" },
    ComponentTypeInfo { name: "terrain.material_rules", family: "Terrain", version: 1, emitted_by_astraeus: true, read_by_astraeus: true, description: "Ordered material rules (already applied to the material payload)" },
    ComponentTypeInfo { name: "distribution.trees", family: "Distribution", version: 1, emitted_by_astraeus: false, read_by_astraeus: false, description: "Tree scatter rule" },
    ComponentTypeInfo { name: "distribution.vegetation", family: "Distribution", version: 1, emitted_by_astraeus: false, read_by_astraeus: false, description: "Vegetation scatter rule" },
    ComponentTypeInfo { name: "distribution.scatter", family: "Distribution", version: 1, emitted_by_astraeus: false, read_by_astraeus: false, description: "Generic procedural scatter" },
    ComponentTypeInfo { name: "structure.biome", family: "World structure", version: 1, emitted_by_astraeus: false, read_by_astraeus: false, description: "Biome region" },
    ComponentTypeInfo { name: "structure.tile", family: "World structure", version: 1, emitted_by_astraeus: false, read_by_astraeus: false, description: "Streaming tile" },
    ComponentTypeInfo { name: "structure.region", family: "World structure", version: 1, emitted_by_astraeus: false, read_by_astraeus: false, description: "Named region" },
    ComponentTypeInfo { name: "structure.location", family: "World structure", version: 1, emitted_by_astraeus: false, read_by_astraeus: false, description: "Named location" },
    ComponentTypeInfo { name: "marker.point", family: "Gameplay", version: 1, emitted_by_astraeus: true, read_by_astraeus: true, description: "Named spawn, town, checkpoint or landmark position (Astraeus Link creates a marker part)" },
    ComponentTypeInfo { name: "marker.span", family: "Gameplay", version: 1, emitted_by_astraeus: true, read_by_astraeus: true, description: "Bridge or tunnel between two points with width and height (marker data)" },
    ComponentTypeInfo { name: "gameplay.spawn", family: "Gameplay", version: 1, emitted_by_astraeus: false, read_by_astraeus: false, description: "Spawn point" },
    ComponentTypeInfo { name: "gameplay.checkpoint", family: "Gameplay", version: 1, emitted_by_astraeus: false, read_by_astraeus: false, description: "Checkpoint" },
    ComponentTypeInfo { name: "gameplay.trigger", family: "Gameplay", version: 1, emitted_by_astraeus: false, read_by_astraeus: false, description: "Trigger volume" },
    ComponentTypeInfo { name: "gameplay.nav_hint", family: "Gameplay", version: 1, emitted_by_astraeus: false, read_by_astraeus: false, description: "Navigation hint" },
    ComponentTypeInfo { name: "environment.lighting", family: "Environment", version: 1, emitted_by_astraeus: false, read_by_astraeus: false, description: "Lighting" },
    ComponentTypeInfo { name: "environment.atmosphere", family: "Environment", version: 1, emitted_by_astraeus: false, read_by_astraeus: false, description: "Atmosphere" },
    ComponentTypeInfo { name: "environment.sky", family: "Environment", version: 1, emitted_by_astraeus: false, read_by_astraeus: false, description: "Sky" },
    ComponentTypeInfo { name: "environment.fog", family: "Environment", version: 1, emitted_by_astraeus: false, read_by_astraeus: false, description: "Fog" },
    ComponentTypeInfo { name: "environment.post", family: "Environment", version: 1, emitted_by_astraeus: false, read_by_astraeus: false, description: "Post-processing" },
    ComponentTypeInfo { name: "reference.texture", family: "References", version: 1, emitted_by_astraeus: false, read_by_astraeus: false, description: "Texture asset" },
    ComponentTypeInfo { name: "reference.decal", family: "References", version: 1, emitted_by_astraeus: false, read_by_astraeus: false, description: "Decal asset" },
    ComponentTypeInfo { name: "reference.sound", family: "References", version: 1, emitted_by_astraeus: false, read_by_astraeus: false, description: "Sound asset" },
    ComponentTypeInfo { name: "reference.asset_id", family: "References", version: 1, emitted_by_astraeus: false, read_by_astraeus: false, description: "Roblox asset ID" },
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
    /// Errors that block the export (shown in the readiness preview; `write` refuses).
    pub blocking: Vec<String>,
    /// Source revision per spline (editor id) written into `ownership`; applied by [`commit_export`].
    pub sources: Vec<(u64, SourceRevision)>,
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

/// The common spline block (`params.spline`, schema §4, 1.2 fields included). `oy` is the datum,
/// for `world_y`; `ownership` = (project id, source revision), omitted when None (golden files).
pub fn spline_block(s: &Spline, oy: f32, ownership: Option<(&str, u64)>) -> Value {
    let points: Vec<Value> = s
        .points
        .iter()
        .map(|p| {
            let mut o = json!({ "x": p.x, "z": p.z, "y": p.y, "world_y": p.y + oy, "width": p.width, "depth": p.depth, "height": p.height,
                "mode": p.mode.slug(), "handle_in": handle(p.handle_in), "handle_out": handle(p.handle_out) });
            // Absent tangent = 1.1 legacy point (§5.1); written only for 1.2 points.
            if let Some(t) = p.tangent {
                o["tangent"] = json!(if t == Tangent::Manual { "manual" } else { "auto" });
            }
            o
        })
        .collect();
    let mut settings = serde_json::Map::new();
    for (k, v) in &s.settings.extra {
        settings.insert(k.clone(), v.clone());
    }
    settings.insert("max_grade_pct".into(), json!(s.settings.max_grade_pct));
    settings.insert("min_radius".into(), json!(s.settings.min_radius));
    settings.insert("mode".into(), serde_json::to_value(s.settings.mode).expect("mode serialises"));
    if s.settings.bank_pct > 0.0 {
        settings.insert("bank_pct".into(), json!(s.settings.bank_pct));
    }
    let e = s.edge_width();
    let (shoulder, bank) = if s.kind.is_water() { (0.0, e) } else { (e, 0.0) };
    let mut b = json!({
        "uuid": s.uuid, "kind": s.kind.slug(), "display_name": clean_name(&s.name), "closed": s.closed && !s.kind.is_water(), "enabled": s.enabled, "curve": "catmull-rom",
        "points": points, "width": s.width, "falloff": s.falloff, "shoulder": shoulder, "bank": bank, "depth": s.depth, "height": s.height,
        "profile": serde_json::to_value(s.profile).expect("profile serialises"),
        "material": s.material.map(|m| m.enum_name()), "edge_material": s.edge_material.filter(|_| e > 0.0).map(|m| m.enum_name()), "seed": s.seed,
        "settings": settings, "metadata": s.metadata,
    });
    if let Some((pid, rev)) = ownership {
        b["ownership"] = json!({ "owner": "package", "project_id": pid, "source_revision": rev });
    }
    b
}

/// The spline component, and the source revision it was written with. `source_revision` stays at
/// the revision that last changed the spline's content, so unchanged splines keep their fingerprint.
fn spline_component(s: &Spline, oy: f32, project_id: &str, revision: u64) -> (Component, SourceRevision) {
    let (type_, version) = s.component_version();
    let content = crc32fast::hash(&serde_json::to_vec(&json!([type_, version, s.name, spline_block(s, oy, None)])).expect("json"));
    let source = if s.source.revision > 0 && s.source.content_crc == content { s.source } else { SourceRevision { revision, content_crc: content } };
    let c = Component {
        id: format!("spline:{}", s.uuid),
        type_: type_.into(),
        version,
        required: false,
        name: clean_name(&s.name),
        transform: None,
        params: json!({ "spline": spline_block(s, oy, Some((project_id, source.revision))) }),
        payloads: vec![],
        assets: vec![],
        dependencies: vec!["terrain.height".into()],
        import: "bake_into_terrain".into(),
        ownership: "package".into(),
        status: Compatibility::Baked,
        fingerprint: String::new(),
    }
    .seal();
    (c, source)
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

/// A handle as `{x, y, z}` or `[x, y, z]` (§4).
fn handle_of(v: Option<&Value>) -> Result<Option<[f32; 3]>, String> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(a)) if a.len() == 3 => {
            let f = |i: usize| a[i].as_f64().map(|x| x as f32).ok_or("bad handle");
            Ok(Some([f(0)?, f(1)?, f(2)?]))
        }
        Some(o) => Ok(Some([num(o, "x").ok_or("bad handle")?, num(o, "y").unwrap_or(0.0), num(o, "z").ok_or("bad handle")?])),
    }
}

fn material_of(v: Option<&Value>) -> Option<Material> {
    v.and_then(Value::as_str).and_then(Material::from_enum_name)
}

/// Parses and validates a common spline block (limits: at most 4096 points, finite coordinates
/// within 1e6, 1.2 ranges). 1.1 points (no `mode`/`tangent`) read as smooth with a legacy tangent.
/// The editor-internal `id` is 0. Unknown materials are dropped.
pub fn spline_from_block(b: &Value, name: &str) -> Result<Spline, String> {
    let kind = b.get("kind").and_then(Value::as_str).and_then(SplineKind::from_slug).ok_or("unknown spline kind")?;
    let pts = b.get("points").and_then(Value::as_array).ok_or("missing points")?;
    if pts.len() > MAX_SPLINE_POINTS {
        return Err(format!("{} points; at most {MAX_SPLINE_POINTS}", pts.len()));
    }
    let mut points = Vec::with_capacity(pts.len());
    for q in pts {
        let (x, z) = (num(q, "x").ok_or("point without x")?, num(q, "z").ok_or("point without z")?);
        let y = num(q, "y").or_else(|| num(q, "elevation")).ok_or("point without y")?;
        let mode = match q.get("mode").and_then(Value::as_str) {
            None => PointMode::Smooth,
            Some(m) => PointMode::from_slug(m).ok_or("unknown point mode")?,
        };
        let tangent = match q.get("tangent").and_then(Value::as_str) {
            None => None,
            Some("auto") => Some(Tangent::Auto),
            Some("manual") => Some(Tangent::Manual),
            Some(_) => return Err("unknown point tangent".into()),
        };
        points.push(ControlPoint {
            x,
            z,
            y,
            width: num(q, "width"),
            depth: num(q, "depth"),
            height: num(q, "height"),
            handle_in: handle_of(q.get("handle_in"))?,
            handle_out: handle_of(q.get("handle_out"))?,
            mode,
            tangent,
        });
    }
    let mut s = Spline::new(0, kind, clean_name(name), ControlPoint::new(0.0, 0.0, 0.0));
    s.points = points;
    s.uuid = b.get("uuid").and_then(Value::as_str).ok_or("missing uuid")?.to_string();
    s.closed = b.get("closed").and_then(Value::as_bool).unwrap_or(false);
    if s.closed && kind.is_water() {
        return Err("rivers and streams are never closed".into());
    }
    s.enabled = b.get("enabled").and_then(Value::as_bool).unwrap_or(true);
    s.width = num(b, "width").unwrap_or(s.width);
    s.falloff = num(b, "falloff").unwrap_or(s.falloff);
    s.depth = num(b, "depth").unwrap_or(s.depth);
    s.height = num(b, "height").unwrap_or(s.height);
    s.edge = num(b, if kind.is_water() { "bank" } else { "shoulder" }).unwrap_or(0.0);
    s.profile = match b.get("profile").and_then(Value::as_str) {
        Some("linear") => SplineProfile::Linear,
        _ => SplineProfile::Smooth,
    };
    s.material = material_of(b.get("material"));
    s.edge_material = material_of(b.get("edge_material"));
    s.seed = b.get("seed").and_then(Value::as_u64).unwrap_or(0);
    if let Some(Value::Object(o)) = b.get("settings") {
        for (k, v) in o {
            match k.as_str() {
                "max_grade_pct" => s.settings.max_grade_pct = v.as_f64().ok_or("bad max_grade_pct")? as f32,
                "min_radius" => s.settings.min_radius = v.as_f64().ok_or("bad min_radius")? as f32,
                "bank_pct" => s.settings.bank_pct = v.as_f64().ok_or("bad bank_pct")? as f32,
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

/// A spline component as parsed: block migrated, id = `spline:` + uuid, kind matching the type.
pub fn spline_of(c: &Component) -> Result<Spline, String> {
    let b = spline_block_of(c)?;
    let s = spline_from_block(&b, &c.name)?;
    if c.id != format!("spline:{}", s.uuid) {
        return Err(format!("id {} does not match uuid {}", c.id, s.uuid));
    }
    if s.kind.component().0 != c.type_ {
        return Err(format!("kind {} inside {}", s.kind.slug(), c.type_));
    }
    Ok(s)
}

/// Every spline component this reader understands, parsed (1.0 road and river migrated).
pub fn splines(p: &Package) -> Vec<Result<Spline, String>> {
    p.known.iter().filter(|c| is_spline_type(&c.type_)).map(spline_of).collect()
}

fn envelope(id: String, type_: &str, name: &str, params: Value, import: &str, status: Compatibility) -> Component {
    Component {
        id,
        type_: type_.into(),
        version: 1,
        required: false,
        name: clean_name(name),
        transform: None,
        params,
        payloads: vec![],
        assets: vec![],
        dependencies: vec![],
        import: import.into(),
        ownership: "package".into(),
        status,
        fingerprint: String::new(),
    }
}

/// `marker.point` v1: `params = {uuid, kind, position: [x, y, z] (y relative to origin.y), world_y}`.
/// Component types that carry markers (F5 points, F7 spans).
pub const MARKER_TYPES: [&str; 2] = ["marker.point", "marker.span"];

fn is_marker(c: &Value) -> bool {
    MARKER_TYPES.iter().any(|t| c["type"] == *t)
}

/// `roblox.material_variants` v1 (F68, Pro): see docs/link-package.md.
pub const MATERIAL_VARIANTS_TYPE: &str = "roblox.material_variants";

/// Components a Link package keeps: markers and the custom-material mapping.
fn is_link_component(c: &Value) -> bool {
    is_marker(c) || c["type"] == MATERIAL_VARIANTS_TYPE
}

fn material_variants_component(r: &RobloxSettings) -> Component {
    let asset = |id: Option<u64>| id.map(|v| format!("rbxassetid://{v}"));
    let slots: Vec<Value> = r
        .material_slots
        .iter()
        .map(|s| json!({ "name": s.name, "base": s.base.enum_name(), "color": s.color,
            "color_map": asset(s.color_map), "normal_map": asset(s.normal_map), "roughness_map": asset(s.roughness_map) }))
        .collect();
    let params = json!({ "colors": r.effective_colors(), "slots": slots });
    envelope("roblox:material_variants".into(), MATERIAL_VARIANTS_TYPE, "Custom materials", params, "create", Compatibility::Native).seal()
}

/// Capabilities for the Link components left in a manifest (Link plans and tiles).
fn marker_caps(components: &[Value]) -> Vec<Capability> {
    MARKER_TYPES
        .iter()
        .chain(&[MATERIAL_VARIANTS_TYPE])
        .filter_map(|t| {
            let n = components.iter().filter(|c| c["type"] == *t).count();
            (n > 0).then(|| Capability { type_: (*t).into(), version: 1, count: n as u32, required: false })
        })
        .collect()
}

/// `marker.point` v1: `params = {uuid, kind, position: [x, y, z] (y relative to origin.y), world_y}`;
/// `marker.span` v1 adds `end`, `width`, `height` and `spline` (the road or path uuid, or null).
fn marker_component(m: &Marker, oy: f32) -> Component {
    let [x, y, z] = m.position;
    let mut params = json!({ "uuid": m.uuid, "kind": m.kind, "position": [x, y, z], "world_y": y + oy });
    let ty = match &m.span {
        Some(s) => {
            params["end"] = json!(s.end);
            params["width"] = json!(s.width);
            params["height"] = json!(s.height);
            params["spline"] = json!(s.spline);
            "marker.span"
        }
        None => "marker.point",
    };
    envelope(format!("marker:{}", m.uuid), ty, &m.name, params, "create", Compatibility::Native).seal()
}

fn vec3_of(v: &Value, what: &str) -> Result<[f32; 3], String> {
    let a = v.as_array().filter(|a| a.len() == 3).ok_or(format!("marker {what} must be [x, y, z]"))?;
    let mut o = [0.0f32; 3];
    for (o, v) in o.iter_mut().zip(a) {
        *o = v.as_f64().ok_or(format!("marker {what} must be numbers"))? as f32;
    }
    Ok(o)
}

pub fn marker_of(c: &Component) -> Result<Marker, String> {
    let p = &c.params;
    let uuid = p["uuid"].as_str().ok_or("marker uuid missing")?.to_string();
    if c.id != format!("marker:{uuid}") {
        return Err("marker id does not match its uuid".into());
    }
    let kind: MarkerKind = serde_json::from_value(p["kind"].clone()).map_err(|_| "unknown marker kind")?;
    if kind.is_span() != (c.type_ == "marker.span") {
        return Err(format!("kind {:?} does not belong in {}", kind, c.type_));
    }
    let position = vec3_of(&p["position"], "position")?;
    let span = if kind.is_span() {
        let num = |k: &str| p[k].as_f64().map(|v| v as f32).ok_or(format!("marker {k} must be a number"));
        Some(Span { end: vec3_of(&p["end"], "end")?, width: num("width")?, height: num("height")?, spline: p["spline"].as_str().map(str::to_string) })
    } else {
        None
    };
    let m = Marker { id: 0, uuid, kind, name: c.name.clone(), position, span };
    m.validate()?;
    Ok(m)
}

fn lake_component(l: &Lake, bounds: [u32; 4]) -> Component {
    let params = json!({ "uuid": l.uuid, "index": l.index, "surface_elevation": l.surface, "kind": l.kind.slug(), "bounds": bounds,
        "shoreline": { "material": l.shoreline.material.map(|m| m.enum_name()), "width": l.shoreline.width, "above": l.shoreline.above },
        "appearance": l.color.map(|c| json!({ "color": c })), "metadata": l.metadata });
    let mut c = envelope(format!("lake:{}", l.uuid), "water.lake", &l.name, params, "create", Compatibility::Native);
    c.payloads = vec!["water.bodies".into()];
    c.dependencies = vec!["terrain.height".into()];
    c.seal()
}

fn waterfall_component(w: &Waterfall) -> Component {
    let params = json!({ "uuid": w.uuid, "position": w.position, "top": w.top, "bottom": w.bottom, "width": w.width, "spline": w.spline, "metadata": w.metadata });
    envelope(format!("waterfall:{}", w.uuid), "water.waterfall", &w.name, params, "metadata_only", Compatibility::ReferenceOnly).seal()
}

fn object_component(o: &MeshObject) -> Component {
    let params = json!({ "uuid": o.uuid, "layer": o.layer, "tags": o.tags, "pivot": if o.pivot == Pivot::Bottom { "bottom" } else { "origin" },
        "anchored": o.anchored, "can_collide": o.can_collide, "cast_shadow": o.cast_shadow,
        "placeholder": { "size": o.placeholder_size, "color": o.placeholder_color }, "metadata": { "visible": o.visible } });
    let status = if o.roblox_asset_id.is_some() { Compatibility::Native } else { Compatibility::MissingAsset };
    let mut c = envelope(format!("object:{}", o.uuid), "object.placement", &o.name, params, "create", status);
    c.transform = Some(Transform { position: o.position, rotation_deg: o.rotation_deg, scale: o.scale });
    c.assets = vec![AssetRef { kind: o.asset_kind.slug().into(), file_name: o.file_name(), file_crc32: None, roblox_asset_id: o.roblox_asset_id.clone() }];
    c.seal()
}

fn settings_component(r: &RobloxSettings) -> Component {
    let params = json!({ "water": { "color": r.water_color, "transparency": r.water_transparency, "reflectance": r.water_reflectance,
            "wave_size": r.wave_size, "wave_speed": r.wave_speed },
        "grass": { "decoration": r.decoration, "length": r.grass_length }, "material_colors": r.effective_colors() });
    envelope("roblox:terrain_settings".into(), "roblox.terrain_settings", "Roblox terrain settings", params, "create", Compatibility::Native).seal()
}

fn raster_payload(id: &str, kind: &str, encoding: &str, s: &TerrainSpec, bytes: Vec<u8>, extra: Value) -> ExtraPayload {
    ExtraPayload { id: id.into(), kind: kind.into(), encoding: encoding.into(), dims: [s.columns, s.rows], bytes, extra }
}

/// Builds the package contents from the editor state (`composite` and resolved `materials` cover the full terrain).
pub fn plan(doc: &Document, project_name: &str, composite: &Heightfield, materials: &[u8]) -> PackagePlan {
    let s = doc.spec;
    let (fw, fl) = s.footprint();
    let (lo, hi) = composite.min_max();
    let revision = doc.export_revision + 1;
    let mut heights = Vec::with_capacity(composite.heights().len() * 4);
    for h in composite.heights() {
        heights.extend_from_slice(&h.to_le_bytes());
    }
    let mut mats = materials.to_vec();
    let mut summary = ExportSummary::default();
    let mut blocking: Vec<String> = Vec::new();
    // Water: ocean mask, lakes and the shoreline bake (into both material payloads).
    let ocean = doc.water_level.map(|w| Ocean { surface: w, coverage: doc.ocean_coverage });
    let mut lakes = doc.lakes.clone();
    let enabled_lakes = lakes.iter().filter(|l| l.enabled).count();
    if enabled_lakes > MAX_LAKES {
        blocking.push(format!("{enabled_lakes} lakes; a package holds at most {MAX_LAKES}"));
    }
    let wants_bodies = enabled_lakes > 0 || ocean.is_some_and(|o| o.coverage == OceanCoverage::Mask);
    let (bodies, lake_bounds) = if wants_bodies {
        let (b, bounds) = water::bodies_raster(&s, composite.heights(), ocean, &mut lakes);
        (Some(b), bounds)
    } else {
        (None, vec![None; lakes.len()])
    };
    let height_base_hf = (!doc.splines.is_empty()).then(|| doc.composite_base());
    let mut materials_base = height_base_hf.as_ref().map(|hb| {
        let mut d = doc.clone();
        d.splines.clear();
        let mut m = Vec::new();
        d.resolve_materials(hb, s.full_rect(), &mut m);
        m
    });
    if let Some(b) = &bodies {
        let n = water::bake_shorelines(&s, composite.heights(), b, &lakes, &mut mats);
        if let Some(mb) = materials_base.as_mut() {
            water::bake_shorelines(&s, composite.heights(), b, &lakes, mb);
        }
        if n > 0 {
            summary.baked.push(format!("Shoreline materials on {n} sample(s) baked into terrain.materials"));
        }
    }
    let height_base = height_base_hf.as_ref().map(|hb| {
        let mut b = Vec::with_capacity(heights.len());
        for h in hb.heights() {
            b.extend_from_slice(&h.to_le_bytes());
        }
        b
    });
    let mut comps: Vec<Component> = Vec::new();
    if let Some(o) = ocean {
        let mask = o.coverage == OceanCoverage::Mask;
        let mut c = envelope(
            "water:level".into(),
            "water.level",
            "Water level",
            json!({ "surface_elevation": o.surface, "world_y": o.surface + s.origin[1], "coverage": if mask { "mask" } else { "footprint" },
                "region": if mask { "samples connected to the footprint edge below the surface (water.bodies = 255)" } else { "terrain footprint" },
                "fill": "air below the surface becomes water" }),
            "create",
            Compatibility::Native,
        );
        c.dependencies = vec!["terrain.height".into()];
        if mask {
            c.payloads = vec!["water.bodies".into()];
            summary.warnings.push("Ocean coverage is limited to the water.bodies mask; WorldForger 1.1 ignores the mask and fills the whole footprint.".into());
        }
        comps.push(c.seal());
    }
    if doc.splines.len() > MAX_SPLINES {
        blocking.push(format!("{} splines; at most {MAX_SPLINES}", doc.splines.len()));
    }
    let mut sources = Vec::with_capacity(doc.splines.len());
    for sp in &doc.splines {
        if let Err(e) = sp.validate() {
            blocking.push(format!("Spline '{}': {e}", sp.name));
        }
        let (c, src) = spline_component(sp, s.origin[1], &doc.project_id, revision);
        sources.push((sp.id, src));
        comps.push(c);
    }
    for (l, b) in lakes.iter().zip(&lake_bounds) {
        if let Err(e) = l.validate() {
            blocking.push(format!("Lake '{}': {e}", l.name));
        }
        match (l.enabled, b) {
            (true, Some(b)) => comps.push(lake_component(l, *b)),
            (true, None) => summary.warnings.push(format!("Lake '{}' covers no terrain (its seed lies above its surface) and is not exported", l.name)),
            _ => {}
        }
        if l.enabled && l.color.is_some() {
            summary.unsupported.push(format!("Lake '{}' colour: Roblox water colour is global (use the Roblox terrain settings)", l.name));
        }
    }
    if doc.waterfalls.len() > water::MAX_WATERFALLS {
        blocking.push(format!("{} waterfalls; at most {}", doc.waterfalls.len(), water::MAX_WATERFALLS));
    }
    for w in &doc.waterfalls {
        if let Err(e) = w.validate() {
            blocking.push(format!("Waterfall '{}': {e}", w.name));
        }
        comps.push(waterfall_component(w));
    }
    if doc.meshes.len() > MAX_OBJECTS {
        blocking.push(format!("{} objects; at most {MAX_OBJECTS}", doc.meshes.len()));
    }
    for m in &doc.meshes {
        if let Err(e) = m.validate() {
            blocking.push(format!("Object '{}': {e}", m.name));
        }
        comps.push(object_component(m));
    }
    if let Some(r) = &doc.roblox_settings {
        let bad = r.out_of_range();
        if !bad.is_empty() {
            summary.warnings.push(format!("Roblox terrain settings out of range (clamped on import): {}", bad.join(", ")));
        }
        comps.push(settings_component(r));
        if !r.material_slots.is_empty() {
            comps.push(material_variants_component(r));
        }
    }
    comps.extend(doc.markers.iter().map(|m| marker_component(m, s.origin[1])));
    if !doc.material_rules.is_empty() {
        let mut c = envelope(
            "terrain:material_rules".into(),
            "terrain.material_rules",
            "Material rules",
            json!({ "default": doc.default_material.enum_name(), "rules": doc.material_rules.iter().map(|r| json!({
                "enabled": r.enabled, "material": r.material.enum_name(), "min_elevation": r.min_elevation, "max_elevation": r.max_elevation,
                "min_slope_deg": r.min_slope_deg, "max_slope_deg": r.max_slope_deg, "mask": format!("{:?}", r.mask) })).collect::<Vec<_>>() }),
            "metadata_only",
            Compatibility::Baked,
        );
        c.payloads = vec!["terrain.materials".into()];
        c.dependencies = vec!["terrain.materials".into()];
        comps.push(c.seal());
    }
    let palette: Vec<&str> = Material::ALL.iter().map(|m| m.enum_name()).collect();
    let mut extra: Vec<ExtraPayload> = Vec::new();
    if let Some(mb) = materials_base {
        extra.push(raster_payload("terrain.materials_base", "terrain.materials", "u8 row-major; materials before spline materials; index into extra.palette", &s, mb, json!({ "palette": palette })));
    }
    if let Some(b) = &bodies {
        extra.push(raster_payload("water.bodies", "water.bodies", "u8 row-major", &s, b.clone(), json!({ "values": "0 none, 1-254 lake index, 255 ocean" })));
    }
    {
        let ctx = ExportCtx { spec: s, heights: composite.heights(), materials: &mats, bodies: bodies.as_deref(), splines: &doc.splines, project_id: &doc.project_id, revision };
        // Component exporters that add payloads hook in here (agent B: vegetation, see docs/wave2-module-boundaries.md).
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
            Compatibility::MissingAsset => summary.missing_assets.push(format!("{} - no Roblox asset ID; WorldForger places a placeholder part", c.name)),
            Compatibility::Unsupported => summary.unsupported.push(line),
        }
    }
    summary.baked.push(format!("{} terrain layer(s) composited into terrain.height", doc.layers.len()));
    if height_base.is_some() {
        summary.baked.push(format!(
            "{} spline(s) applied to terrain.height; terrain.height_base and terrain.materials_base hold the terrain before splines",
            doc.splines.len()
        ));
    }
    summary.unsupported.push("Editor-only data not exported: protection and selection masks, layer stack structure, undo history".into());
    if s.spacing != 4.0 {
        summary.warnings.push(format!("Sample spacing is {} studs; Roblox voxels are 4 studs, so the importer resamples.", s.spacing));
    }
    if s.origin[0].rem_euclid(4.0) != 0.0 || s.origin[2].rem_euclid(4.0) != 0.0 {
        summary.warnings.push("Origin X/Z is not a multiple of 4 studs; the import is shifted by a sub-voxel amount.".into());
    }
    let mut caps: BTreeMap<String, Capability> = BTreeMap::new();
    for c in &comps {
        let e = caps.entry(c.type_.clone()).or_insert(Capability { type_: c.type_.clone(), version: c.version, count: 0, required: false });
        e.count += 1;
        e.version = e.version.max(c.version);
        e.required |= c.required;
    }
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
    if payloads.len() > MAX_PAYLOADS {
        blocking.push(format!("{} payloads; at most {MAX_PAYLOADS}", payloads.len()));
    }
    let manifest = Manifest {
        format: "worldforger-world-package".into(),
        schema: [SCHEMA_MAJOR, SCHEMA_MINOR],
        project: json!({ "id": doc.project_id, "name": clean_name(project_name), "export_revision": revision,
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
    PackagePlan { manifest, heights, materials: mats, height_base, extra, estimated_bytes, blocking, sources }
}

/// After a successful write: the export revision and each spline's source revision.
pub fn commit_export(doc: &mut Document, p: &PackagePlan) {
    doc.export_revision = p.manifest.project["export_revision"].as_u64().unwrap_or(doc.export_revision + 1);
    for (id, src) in &p.sources {
        if let Some(s) = doc.splines.iter_mut().find(|s| s.id == *id) {
            s.source = *src;
        }
    }
}

/// File extension of a Link package (docs/link-package.md).
pub const LINK_EXTENSION: &str = "astlink";

/// A Link package for the free Astraeus Link plugin: the same container and manifest as a
/// `.wfgworld` 1.2 package, holding only `terrain.height` and `terrain.materials` (shorelines baked)
/// and no components. It does not advance the export revision, so it never touches the document.
pub fn link_plan(doc: &Document, project_name: &str, composite: &Heightfield, materials: &[u8]) -> PackagePlan {
    let mut p = plan(doc, project_name, composite, materials);
    // roblox.terrain_settings is left out (its material colours travel in roblox.material_variants when there are slots).
    let left_out = p.manifest.components.iter().filter(|c| c["type"] != "terrain.material_rules" && !is_link_component(c)).count();
    let m = &mut p.manifest;
    m.payloads.truncate(2); // plan() always writes terrain.height, terrain.materials first
    m.components.retain(is_link_component); // markers (F5, F7) and custom materials (F68) are data the Link plugin applies
    m.capabilities = marker_caps(&m.components);
    m.project["export_revision"] = json!(doc.export_revision.max(1));
    m.project["revision_parent"] = Value::Null;
    m.report = ExportSummary { native: vec!["terrain.height".into(), "terrain.materials".into()], ..Default::default() };
    if left_out > 0 {
        m.report.unsupported.push(format!("{left_out} scene component(s) (water, splines, objects, plants) are not in a Link package; their effect on heights and paint is."));
    }
    p.height_base = None;
    p.extra.clear();
    p.blocking.clear();
    p.sources.clear();
    let json_len = serde_json::to_vec_pretty(&p.manifest).map_or(0, |v| v.len());
    p.estimated_bytes = (HEADER_SIZE + json_len + p.heights.len() + p.materials.len()) as u64;
    p
}

/// Writes a Link package atomically (verified like [`write`]). Free may write it within its size limit.
pub fn write_link(path: &Path, p: &PackagePlan, ed: astraeus_core::Edition) -> Result<u64, ProjectError> {
    let [c, r] = p.manifest.world.samples;
    ed.check_size(c, r).map_err(ProjectError::Locked)?;
    check_link_content(p, ed)?;
    write_verified(path, p)
}

/// Pro content a Link plan may carry: markers (F5) and scatter points (F6).
fn check_link_content(p: &PackagePlan, ed: astraeus_core::Edition) -> Result<(), ProjectError> {
    use astraeus_core::Feature;
    if p.manifest.components.iter().any(is_marker) {
        ed.check_feature(Feature::Markers).map_err(ProjectError::Locked)?;
    }
    if p.manifest.payloads.iter().any(|e| e.id == SCATTER_PAYLOAD) {
        ed.check_feature(Feature::ScatterExport).map_err(ProjectError::Locked)?;
    }
    if let Some(c) = p.manifest.components.iter().find(|c| c["type"] == MATERIAL_VARIANTS_TYPE) {
        ed.check_feature(Feature::MaterialSlots).map_err(ProjectError::Locked)?;
        let textured = c["params"]["slots"].as_array().is_some_and(|a| a.iter().any(|s| ["color_map", "normal_map", "roughness_map"].iter().any(|k| !s[*k].is_null())));
        if textured {
            ed.check_feature(Feature::MaterialTextures).map_err(ProjectError::Locked)?;
        }
    }
    Ok(())
}

/// Optional payload of scatter placements (F6, Pro): see docs/link-package.md.
pub const SCATTER_PAYLOAD: &str = "scatter.points";
/// Most scatter points one package carries (the vegetation package budget).
pub const MAX_SCATTER_POINTS: usize = astraeus_core::vegetation::MAX_BUDGET_PACKAGE as usize;

/// Appends the `scatter.points` payload to a Link plan. Points past [`MAX_SCATTER_POINTS`] are dropped and reported.
pub fn add_scatter(p: &mut PackagePlan, categories: &[String], points: &[crate::wfg_vegetation::ScatterPoint]) {
    if points.is_empty() {
        return;
    }
    let kept = &points[..points.len().min(MAX_SCATTER_POINTS)];
    if kept.len() < points.len() {
        p.manifest.report.warnings.push(format!("{} scatter points; only the first {MAX_SCATTER_POINTS} are exported.", points.len()));
    }
    let bytes = crate::wfg_vegetation::encode_scatter(kept);
    let offset = (p.heights.len() + p.materials.len() + p.height_base.as_ref().map_or(0, Vec::len) + p.extra.iter().map(|e| e.bytes.len()).sum::<usize>()) as u64;
    let extra = json!({ "categories": categories, "record": "f32 x, f32 y (relative to world.origin[1]), f32 z, f32 yaw_deg, f32 scale, u32 category (0-based index into categories)" });
    let encoding = "24-byte little-endian records, one per point";
    p.manifest.payloads.push(PayloadEntry {
        id: SCATTER_PAYLOAD.into(),
        kind: SCATTER_PAYLOAD.into(),
        encoding: encoding.into(),
        dims: [kept.len() as u32, 1],
        offset,
        length: bytes.len() as u64,
        crc32: crc32fast::hash(&bytes),
        required: false,
        extra: extra.clone(),
    });
    p.manifest.report.native.push(format!("{} scatter point(s) in {} categories", kept.len(), categories.len()));
    p.extra.push(ExtraPayload { id: SCATTER_PAYLOAD.into(), kind: SCATTER_PAYLOAD.into(), encoding: encoding.into(), dims: [kept.len() as u32, 1], bytes, extra });
    let json_len = serde_json::to_vec_pretty(&p.manifest).map_or(0, |v| v.len());
    p.estimated_bytes = (HEADER_SIZE + json_len) as u64 + offset + p.extra.last().map_or(0, |e| e.bytes.len()) as u64;
}

/// The scatter categories and points of a package, if it has them.
pub fn scatter(p: &Package) -> Option<(Vec<String>, Vec<crate::wfg_vegetation::ScatterPoint>)> {
    let e = p.manifest.payloads.iter().find(|e| e.id == SCATTER_PAYLOAD)?;
    let cats = e.extra["categories"].as_array()?.iter().map(|c| c.as_str().unwrap_or("").to_string()).collect();
    Some((cats, crate::wfg_vegetation::decode_scatter(p.payload(SCATTER_PAYLOAD)?)))
}

/// `format` of the tile-set manifest `<stem>.tiles.json` (docs/link-package.md, tiled export).
pub const TILE_SET_FORMAT: &str = "astraeus-link-tiles";
/// Allowed tile sizes (samples per axis). The lower bound keeps every tile at least 8 samples wide.
pub const TILE_SAMPLES_RANGE: std::ops::RangeInclusive<u32> = 16..=4096;

/// One tile of a tiled Link export: a complete Link package for a sub-rectangle of the samples.
pub struct Tile {
    pub file_name: String,
    /// Column and row of the tile in the grid.
    pub index: [u32; 2],
    pub plan: PackagePlan,
}

/// Splits `n` samples into `ceil(n / max)` consecutive runs of near-equal length: (start, length).
fn runs(n: u32, max: u32) -> Vec<(u32, u32)> {
    let k = n.div_ceil(max).max(1);
    let (base, extra) = (n / k, n % k);
    let mut at = 0;
    (0..k)
        .map(|t| {
            let len = base + u32::from(t < extra);
            at += len;
            (at - len, len)
        })
        .collect()
}

/// Splits a Link plan into a grid of tiles of at most `max` samples per axis, named
/// `<stem>_x<col>_z<row>.astlink`. Tiles partition the samples exactly: neighbouring tiles' edge samples are
/// neighbouring samples of the same composite, and every tile origin is the full origin plus whole samples.
/// shortcut: a tile carries no apron, so the Link plugin's occupancy fit at a seam column sees its own edge instead of
/// the next tile's first column (sub-stud difference on slopes); add a 1-sample apron to the format if seams show.
pub fn link_tiles(full: &PackagePlan, stem: &str, max: u32) -> (Vec<Tile>, Value) {
    let max = max.clamp(*TILE_SAMPLES_RANGE.start(), *TILE_SAMPLES_RANGE.end());
    let w = &full.manifest.world;
    let [cols, _] = w.samples;
    let (xs, zs) = (runs(w.samples[0], max), runs(w.samples[1], max));
    let mut tiles = Vec::new();
    for (ix, &(i0, c)) in xs.iter().enumerate() {
        for (iz, &(j0, r)) in zs.iter().enumerate() {
            let mut heights = Vec::with_capacity((c * r * 4) as usize);
            let mut mats = Vec::with_capacity((c * r) as usize);
            let (mut lo, mut hi) = (f32::MAX, f32::MIN);
            for j in j0..j0 + r {
                let k = (j * cols + i0) as usize;
                heights.extend_from_slice(&full.heights[k * 4..(k + c as usize) * 4]);
                mats.extend_from_slice(&full.materials[k..k + c as usize]);
            }
            for h in heights.as_chunks::<4>().0 {
                let h = f32::from_le_bytes(*h);
                (lo, hi) = (lo.min(h), hi.max(h));
            }
            let mut m = full.manifest.clone();
            let sp = w.sample_spacing;
            m.world.origin = [w.origin[0] + i0 as f32 * sp, w.origin[1], w.origin[2] + j0 as f32 * sp];
            m.world.footprint = [c as f32 * sp, r as f32 * sp];
            m.world.samples = [c, r];
            m.world.elevation_range = [lo, hi];
            m.project["tile"] = json!([ix, iz]);
            // Each marker goes to the tile whose footprint holds it (markers off the terrain: the nearest edge tile).
            let inside = |comp: &Value| {
                if !is_marker(comp) {
                    return true; // the custom-material mapping is global: every tile carries it
                }
                let p = &comp["params"]["position"];
                let (x, z) = (p[0].as_f64().unwrap_or(0.0) as f32, p[2].as_f64().unwrap_or(0.0) as f32);
                let (u, v) = (((x - w.origin[0]) / sp).floor(), ((z - w.origin[2]) / sp).floor());
                let (u, v) = (u.clamp(0.0, (w.samples[0] - 1) as f32) as u32, v.clamp(0.0, (w.samples[1] - 1) as f32) as u32);
                (i0..i0 + c).contains(&u) && (j0..j0 + r).contains(&v)
            };
            m.components.retain(inside);
            m.capabilities = marker_caps(&m.components);
            for (p, bytes) in m.payloads.iter_mut().zip([&heights, &mats]) {
                p.dims = [c, r];
                p.length = bytes.len() as u64;
                p.crc32 = crc32fast::hash(bytes);
            }
            m.payloads[1].offset = heights.len() as u64;
            m.payloads.truncate(2); // scatter (if any) is re-added per tile below
            m.report.native.retain(|l| !l.contains("scatter point"));
            let json_len = serde_json::to_vec_pretty(&m).map_or(0, |v| v.len());
            let estimated_bytes = (HEADER_SIZE + json_len + heights.len() + mats.len()) as u64;
            let mut plan = PackagePlan { manifest: m, heights, materials: mats, height_base: None, extra: vec![], estimated_bytes, blocking: vec![], sources: vec![] };
            if let Some(e) = full.extra.iter().find(|e| e.id == SCATTER_PAYLOAD) {
                let cats: Vec<String> = e.extra["categories"].as_array().map(|a| a.iter().map(|c| c.as_str().unwrap_or("").to_string()).collect()).unwrap_or_default();
                let (x0, z0) = (w.origin[0] + i0 as f32 * sp, w.origin[2] + j0 as f32 * sp);
                let (x1, z1) = (x0 + c as f32 * sp, z0 + r as f32 * sp);
                let mine: Vec<_> = crate::wfg_vegetation::decode_scatter(&e.bytes).into_iter().filter(|p| p.x >= x0 && p.x < x1 && p.z >= z0 && p.z < z1).collect();
                add_scatter(&mut plan, &cats, &mine);
            }
            tiles.push(Tile { file_name: format!("{stem}_x{ix:02}_z{iz:02}.{LINK_EXTENSION}"), index: [ix as u32, iz as u32], plan });
        }
    }
    let manifest = json!({
        "format": TILE_SET_FORMAT,
        "version": 1,
        "project": full.manifest.project,
        "world": full.manifest.world,
        "tile_samples": max,
        "grid": [xs.len(), zs.len()],
        "tiles": tiles.iter().map(|t| json!({ "file": t.file_name, "index": t.index, "samples": t.plan.manifest.world.samples, "origin": t.plan.manifest.world.origin })).collect::<Vec<_>>(),
    });
    (tiles, manifest)
}

/// Writes every tile (each atomic and verified) and then `<stem>.tiles.json` into `dir`. Pro only.
/// A failure part-way leaves the tiles already written and no manifest, and says which tile failed.
pub fn write_link_tiles(dir: &Path, stem: &str, tiles: &[Tile], manifest: &Value, ed: astraeus_core::Edition) -> Result<u64, ProjectError> {
    ed.check_feature(astraeus_core::Feature::TiledExport).map_err(ProjectError::Locked)?;
    let [c, r] = manifest["world"]["samples"].as_array().map_or([0, 0], |a| [a[0].as_u64().unwrap_or(0) as u32, a.get(1).and_then(Value::as_u64).unwrap_or(0) as u32]);
    ed.check_size(c, r).map_err(ProjectError::Locked)?;
    let mut total = 0;
    for t in tiles {
        total += write_verified(&dir.join(&t.file_name), &t.plan).map_err(|e| ProjectError::Corrupt(format!("tile {}: {e}", t.file_name)))?;
    }
    let json = serde_json::to_vec_pretty(manifest).expect("tile manifest serialises");
    save_bytes_atomically(&dir.join(format!("{stem}.tiles.json")), &json, |_| Ok(()))?;
    Ok(total + json.len() as u64)
}

/// What WorldForger does with a component (export readiness preview).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Native,
    Converted,
    MetadataOnly,
    Unsupported,
}

impl Outcome {
    pub fn label(self) -> &'static str {
        match self {
            Outcome::Native => "native",
            Outcome::Converted => "converted",
            Outcome::MetadataOnly => "metadata only",
            Outcome::Unsupported => "unsupported",
        }
    }
}

pub struct ReadinessRow {
    pub name: String,
    pub type_: String,
    pub version: u32,
    pub outcome: Outcome,
    pub detail: String,
}

/// One row per component of the plan: what WorldForger 1.2 does with it, plus the 1.1 behaviour
/// where it differs. Blocking errors are `plan.blocking`.
pub fn readiness(p: &PackagePlan) -> Vec<ReadinessRow> {
    p.manifest
        .components
        .iter()
        .map(|c| {
            let ty = c["type"].as_str().unwrap_or("?").to_string();
            let version = c["version"].as_u64().unwrap_or(0) as u32;
            let name = c["name"].as_str().unwrap_or("").to_string();
            let status: Compatibility = serde_json::from_value(c["status"].clone()).unwrap_or(Compatibility::Unsupported);
            let bumped = is_spline_type(&ty) && SplineKind::ALL.iter().any(|k| k.component() == (ty.as_str(), version - 1));
            let banked = SplineKind::ALL.iter().any(|k| k.grades() && k.component() == (ty.as_str(), version.wrapping_sub(2)));
            let (outcome, detail) = match (ty.as_str(), status) {
                ("water.level", _) if c["params"]["coverage"] == "mask" => (Outcome::Native, "ocean voxels where water.bodies = 255 (1.1 fills the whole footprint)".into()),
                ("water.level", _) => (Outcome::Native, "ocean voxels over the footprint".into()),
                ("water.lake", _) if !c["params"]["appearance"].is_null() => (Outcome::Native, "lake voxels; per-lake colour is reported (Roblox water colour is global)".into()),
                ("water.lake", _) => (Outcome::Native, "lake voxels from water.bodies at its own surface".into()),
                ("water.river" | "water.stream", _) => (Outcome::Converted, format!("bed baked into terrain; water filled from the spline{}", if bumped { "; 1.2 geometry (1.1 preserves it unbaked)" } else { "" })),
                (_, Compatibility::Baked) if banked => (Outcome::Converted, "banked road: WorldForger 1.20 keeps it as data without drawing it (the exported terrain already has the banking); a WorldForger build with banking draws it".into()),
                (_, Compatibility::Baked) if is_spline_type(&ty) => (Outcome::Converted, format!("baked into terrain, kept as an editable spline{}", if bumped { "; 1.2 geometry (1.1 preserves it unbaked)" } else { "" })),
                ("water.waterfall", _) => (Outcome::MetadataOnly, "listed in the preview and record; nothing is created".into()),
                ("object.placement", Compatibility::MissingAsset) => (Outcome::Converted, "no Roblox asset id: a placeholder part is created".into()),
                ("object.placement", _) => (Outcome::Native, "asset loaded from its Roblox asset id".into()),
                ("roblox.terrain_settings", _) => (Outcome::Native, "applied on request (clamped; previous values kept for undo)".into()),
                ("terrain.material_rules", _) => (Outcome::MetadataOnly, "already baked into terrain.materials".into()),
                ("marker.point" | "marker.span", _) => (Outcome::MetadataOnly, "kept by WorldForger; the Astraeus Link plugin creates a marker part".into()),
                (MATERIAL_VARIANTS_TYPE, _) => (Outcome::MetadataOnly, "kept by WorldForger; the Astraeus Link plugin sets the material colours and MaterialVariants".into()),
                ("vegetation.scatter", _) => (Outcome::Converted, "instances generated deterministically from the rules".into()),
                (_, Compatibility::Native) => (Outcome::Native, String::new()),
                (_, Compatibility::Converted | Compatibility::Baked | Compatibility::MissingAsset) => (Outcome::Converted, String::new()),
                (_, Compatibility::ReferenceOnly) => (Outcome::MetadataOnly, String::new()),
                (_, Compatibility::Unsupported) => (Outcome::Unsupported, String::new()),
            };
            ReadinessRow { name, type_: ty, version, outcome, detail }
        })
        .collect()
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

/// Writes the package atomically; the temporary file is fully parsed and verified before it
/// replaces `path`. Refused while the plan has blocking errors, and in an edition without package export.
pub fn write(path: &Path, p: &PackagePlan, ed: astraeus_core::Edition) -> Result<u64, ProjectError> {
    ed.check_worldforger_export().map_err(ProjectError::Locked)?;
    write_verified(path, p)
}

fn write_verified(path: &Path, p: &PackagePlan) -> Result<u64, ProjectError> {
    if !p.blocking.is_empty() {
        return Err(ProjectError::Corrupt(format!("export blocked: {}", p.blocking.join("; "))));
    }
    let bytes = encode(p);
    save_bytes_atomically(path, &bytes, |b| {
        let pkg = read(b).map_err(|e| ProjectError::Corrupt(e.to_string()))?;
        match pkg.invalid.first() {
            Some(i) => Err(ProjectError::Corrupt(format!("component {} would be invalid: {}", i.id, i.reason))),
            None => Ok(()),
        }
    })?;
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

/// A known component that breaks a per-component rule (§1): reported and preserved, not imported.
#[derive(Debug, Clone, PartialEq)]
pub struct InvalidComponent {
    pub id: String,
    pub type_: String,
    pub version: u32,
    pub reason: String,
    pub raw: Value,
}

/// A parsed, integrity-checked package.
#[derive(Debug)]
pub struct Package<'a> {
    pub manifest: Manifest,
    /// Known components that passed validation (names cleaned: ≤ 80 chars, no control characters).
    pub known: Vec<Component>,
    /// Components whose type or version this reader does not know: (id, type, version, required, raw JSON).
    pub unknown: Vec<(String, String, u32, bool, Value)>,
    pub invalid: Vec<InvalidComponent>,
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

fn finite_coord(v: f32) -> bool {
    v.is_finite() && v.abs() <= MAX_ABS_COORD
}

/// Per-component rules (§1) for the types this reader understands. Returns the cleaned component.
fn check_component(mut c: Component, settings_seen: &mut bool) -> Result<Component, String> {
    c.name = clean_name(&c.name);
    if c.id.is_empty() || c.id.len() > 64 + 16 {
        return Err("component id must be 1–80 characters".into());
    }
    let meta = c.params.get("metadata").or_else(|| c.params.get("spline").and_then(|s| s.get("metadata")));
    if meta.is_some_and(|m| serde_json::to_vec(m).map_or(0, |v| v.len()) > 64 * 1024) {
        return Err("metadata exceeds 64 KiB".into());
    }
    if let Some(t) = &c.transform
        && !t.position.iter().chain(&t.rotation_deg).chain(&t.scale).all(|v| finite_coord(*v))
    {
        return Err("transform values must be finite and within ±1,000,000".into());
    }
    match c.type_.as_str() {
        t if is_spline_type(t) => {
            spline_of(&c)?;
        }
        "water.lake" => {
            lake_of(&c)?;
        }
        "water.waterfall" => {
            waterfall_of(&c)?;
        }
        "object.placement" | "geometry.mesh" => {
            object_of(&c)?;
        }
        "marker.point" | "marker.span" => {
            marker_of(&c)?;
        }
        "roblox.terrain_settings" => {
            settings_of(&c)?;
            if std::mem::replace(settings_seen, true) {
                return Err("a second roblox.terrain_settings is ignored".into());
            }
        }
        _ => {}
    }
    Ok(c)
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
    let samples = manifest.world.samples;
    if samples[0] > MAX_TERRAIN_AXIS || samples[1] > MAX_TERRAIN_AXIS || samples[0] < 2 || samples[1] < 2 {
        return Err(PackageError::TooLarge(format!("terrain {} × {} samples; each axis must be 2–{MAX_TERRAIN_AXIS}", samples[0], samples[1])));
    }
    let area = bytes.len() - mend;
    let mut ranges: Vec<(u64, u64, &str)> = Vec::new();
    let mut ids: Vec<&str> = manifest.payloads.iter().map(|p| p.id.as_str()).collect();
    ids.sort_unstable();
    if let Some(w) = ids.windows(2).find(|w| w[0] == w[1]) {
        return Err(PackageError::Malformed(format!("duplicate payload id {}", w[0])));
    }
    let mut masks = 0;
    for p in &manifest.payloads {
        let end = p.offset.checked_add(p.length).ok_or_else(|| mal("payload range overflow"))?;
        if end > area as u64 {
            return Err(PackageError::Malformed(format!("payload {} extends past the file", p.id)));
        }
        let cells = p.dims[0] as u64 * p.dims[1] as u64;
        let elem = match p.kind.as_str() {
            "terrain.heightfield" => Some(4),
            "terrain.materials" | "water.bodies" | "mask.u8" => Some(1),
            _ => None,
        };
        if let Some(e) = elem {
            if p.dims != samples {
                return Err(PackageError::Malformed(format!("payload {} is {} × {}, the terrain is {} × {}", p.id, p.dims[0], p.dims[1], samples[0], samples[1])));
            }
            if cells * e != p.length {
                return Err(PackageError::Malformed(format!("payload {} length does not match its dimensions", p.id)));
            }
        }
        if p.kind == "water.bodies" || p.kind == "mask.u8" || p.id.starts_with("mask.") {
            masks += 1;
        }
        ranges.push((p.offset, end, &p.id));
    }
    if masks > MAX_MASKS {
        return Err(PackageError::TooLarge(format!("{masks} mask payloads; at most {MAX_MASKS}")));
    }
    if !manifest.payloads.iter().any(|p| p.id == "terrain.height") {
        return Err(mal("missing terrain.height"));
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
    let mut cids: Vec<&str> = manifest.components.iter().filter_map(|c| c.get("id").and_then(Value::as_str)).collect();
    cids.sort_unstable();
    if let Some(w) = cids.windows(2).find(|w| w[0] == w[1]) {
        return Err(PackageError::Malformed(format!("duplicate component id {}", w[0])));
    }
    // Package-wide counts (known and unknown alike).
    let count = |f: &dyn Fn(&str) -> bool| manifest.components.iter().filter(|c| c.get("type").and_then(Value::as_str).is_some_and(f)).count();
    for (what, n, max) in [
        ("splines", count(&is_spline_type), MAX_SPLINES),
        ("lakes", count(&|t| t == "water.lake"), MAX_LAKES),
        ("waterfalls", count(&|t| t == "water.waterfall"), water::MAX_WATERFALLS),
        ("objects", count(&|t| t == "object.placement" || t == "geometry.mesh"), MAX_OBJECTS),
        ("vegetation layers", count(&|t| t == "vegetation.scatter"), MAX_VEGETATION_LAYERS),
    ] {
        if n > max {
            return Err(PackageError::TooLarge(format!("{n} {what}; at most {max}")));
        }
    }
    let mut known = Vec::new();
    let mut unknown = Vec::new();
    let mut invalid = Vec::new();
    let mut blocked = Vec::new();
    let mut settings_seen = false;
    for raw in &manifest.components {
        let id = raw.get("id").and_then(Value::as_str).unwrap_or("?").to_string();
        let ty = raw.get("type").and_then(Value::as_str).unwrap_or("?").to_string();
        let ver = raw.get("version").and_then(Value::as_u64).unwrap_or(0) as u32;
        let required = raw.get("required").and_then(Value::as_bool).unwrap_or(true);
        let supported = known_types.get(ty.as_str()).is_some_and(|max| ver >= 1 && ver <= *max);
        match (supported, serde_json::from_value::<Component>(raw.clone())) {
            (true, Ok(c)) => match check_component(c, &mut settings_seen) {
                Ok(c) => known.push(c),
                Err(reason) if required => blocked.push(format!("{id} ({ty} v{ver}): {reason}")),
                Err(reason) => invalid.push(InvalidComponent { id, type_: ty, version: ver, reason, raw: raw.clone() }),
            },
            (true, Err(e)) if !required => invalid.push(InvalidComponent { id, type_: ty, version: ver, reason: e.to_string(), raw: raw.clone() }),
            _ if required => blocked.push(format!("{id} ({ty} v{ver})")),
            _ => unknown.push((id, ty, ver, required, raw.clone())),
        }
    }
    if !blocked.is_empty() {
        return Err(PackageError::UnsupportedRequired(blocked));
    }
    // The lead's rulings (issues file): an id/uuid mismatch rejects the package.
    if let Some(i) = invalid.iter().find(|i| i.reason.contains("does not match uuid")) {
        return Err(PackageError::Malformed(format!("component {}: {}", i.id, i.reason)));
    }
    Ok(Package { manifest, known, unknown, invalid, payload_base: mend, bytes })
}

/// Reader capabilities of this build: every type Terrain Studio 1.2 understands, at its newest version
/// (spline types at their 1.2 version, `geometry.mesh` v1 read and migrated, vegetation preserved for B).
pub fn astraeus_types() -> BTreeMap<&'static str, u32> {
    COMPONENT_TYPES.iter().filter(|t| t.read_by_astraeus).map(|t| (t.name, t.version)).collect()
}

pub fn read(bytes: &[u8]) -> Result<Package<'_>, PackageError> {
    read_with(bytes, &astraeus_types())
}

fn f32s(b: &[u8]) -> Vec<f32> {
    b.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect()
}

/// Heights from the package (validated length).
pub fn heights(p: &Package) -> Option<Vec<f32>> {
    Some(f32s(p.payload("terrain.height")?))
}

/// `terrain.height_base` (terrain before splines), when the package has splines.
pub fn height_base(p: &Package) -> Option<Vec<f32>> {
    Some(f32s(p.payload("terrain.height_base")?))
}

pub fn materials<'a>(p: &Package<'a>) -> Option<&'a [u8]> {
    p.payload("terrain.materials")
}

/// `terrain.materials_base` (materials before spline materials), falling back to `terrain.materials`.
pub fn materials_base<'a>(p: &Package<'a>) -> Option<&'a [u8]> {
    p.payload("terrain.materials_base").or_else(|| materials(p))
}

/// `water.bodies` raster (0 none, 1–254 lake, 255 ocean).
pub fn bodies<'a>(p: &Package<'a>) -> Option<&'a [u8]> {
    p.payload("water.bodies")
}

pub fn full_rect(p: &Package) -> Rect {
    Rect { x0: 0, y0: 0, x1: p.manifest.world.samples[0], y1: p.manifest.world.samples[1] }
}

/// Ocean (`water.level`): surface elevation and whether coverage is the mask.
pub fn ocean(p: &Package) -> Option<(f32, bool)> {
    let c = p.known.iter().find(|c| c.type_ == "water.level")?;
    Some((num(&c.params, "surface_elevation")?, c.params.get("coverage").and_then(Value::as_str) == Some("mask")))
}

fn lake_of(c: &Component) -> Result<Lake, String> {
    let p = &c.params;
    let uuid = p.get("uuid").and_then(Value::as_str).ok_or("missing uuid")?;
    if c.id != format!("lake:{uuid}") {
        return Err(format!("id {} does not match uuid {uuid}", c.id));
    }
    let index = p.get("index").and_then(Value::as_u64).ok_or("missing index")?;
    if !(1..=254).contains(&index) {
        return Err(format!("lake index {index}; must be 1–254"));
    }
    let surface = num(p, "surface_elevation").filter(|v| finite_coord(*v)).ok_or("bad surface_elevation")?;
    let mut l = Lake::new(0, c.name.clone(), [0.0, 0.0], surface);
    l.uuid = uuid.into();
    l.index = index as u8;
    l.kind = p.get("kind").and_then(Value::as_str).and_then(LakeKind::from_slug).unwrap_or_default();
    if let Some(b) = p.get("bounds").and_then(Value::as_array).filter(|b| b.len() == 4) {
        let v: Vec<u32> = b.iter().filter_map(|x| x.as_u64().map(|x| x as u32)).collect();
        if v.len() == 4 {
            l.limit = Some([v[0], v[1], v[2], v[3]]);
        }
    }
    let sh = p.get("shoreline").cloned().unwrap_or(Value::Null);
    l.shoreline = Shoreline { material: material_of(sh.get("material")), width: num(&sh, "width").unwrap_or(0.0), above: num(&sh, "above").unwrap_or(0.0) };
    l.color = p.get("appearance").and_then(|a| a.get("color")).and_then(|c| serde_json::from_value(c.clone()).ok());
    if let Some(Value::Object(m)) = p.get("metadata") {
        l.metadata = m.clone();
    }
    l.validate()?;
    Ok(l)
}

fn waterfall_of(c: &Component) -> Result<Waterfall, String> {
    let p = &c.params;
    let w = Waterfall {
        id: 0,
        uuid: p.get("uuid").and_then(Value::as_str).ok_or("missing uuid")?.into(),
        name: c.name.clone(),
        position: serde_json::from_value(p.get("position").cloned().unwrap_or(Value::Null)).map_err(|_| "bad position")?,
        top: num(p, "top").ok_or("bad top")?,
        bottom: num(p, "bottom").ok_or("bad bottom")?,
        width: num(p, "width").unwrap_or(0.0),
        spline: p.get("spline").and_then(Value::as_str).map(String::from),
        metadata: p.get("metadata").and_then(Value::as_object).cloned().unwrap_or_default(),
    };
    w.validate()?;
    Ok(w)
}

/// `object.placement` v1, or a migrated `geometry.mesh` v1 (§9.3: uuid = id without `mesh:`,
/// layer default, asset kind mesh, placeholder 4³). File names are opaque text, never opened.
fn object_of(c: &Component) -> Result<MeshObject, String> {
    let t = c.transform.as_ref().ok_or("missing transform")?;
    let asset = c.assets.first();
    let mut o = MeshObject::new(0, c.name.clone(), asset.and_then(|a| a.file_name.clone()).unwrap_or_default(), t.position);
    o.rotation_deg = t.rotation_deg;
    o.scale = t.scale;
    o.roblox_asset_id = asset.and_then(|a| a.roblox_asset_id.clone());
    if c.type_ == "geometry.mesh" {
        o.uuid = c.id.strip_prefix("mesh:").unwrap_or(&c.id).into();
        o.visible = c.params.get("visible").and_then(Value::as_bool).unwrap_or(true);
    } else {
        let p = &c.params;
        o.uuid = p.get("uuid").and_then(Value::as_str).ok_or("missing uuid")?.into();
        if c.id != format!("object:{}", o.uuid) {
            return Err(format!("id {} does not match uuid {}", c.id, o.uuid));
        }
        if let Some(f) = asset.and_then(|a| a.file_name.as_deref())
            && (f.len() > 255 || f.contains(['/', '\\', ':']) || f == ".." || f.starts_with(".."))
        {
            return Err("asset file_name must be a file name only (≤ 255 chars)".into());
        }
        o.asset_kind = asset.and_then(|a| AssetKind::from_slug(&a.kind)).unwrap_or_default();
        o.layer = p.get("layer").and_then(Value::as_str).unwrap_or(objects::DEFAULT_LAYER).into();
        o.tags = p.get("tags").and_then(|t| serde_json::from_value(t.clone()).ok()).unwrap_or_default();
        o.pivot = if p.get("pivot").and_then(Value::as_str) == Some("bottom") { Pivot::Bottom } else { Pivot::Origin };
        let flag = |k: &str| p.get(k).and_then(Value::as_bool).unwrap_or(true);
        (o.anchored, o.can_collide, o.cast_shadow) = (flag("anchored"), flag("can_collide"), flag("cast_shadow"));
        if let Some(ph) = p.get("placeholder") {
            o.placeholder_size = ph.get("size").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or(o.placeholder_size);
            o.placeholder_color = ph.get("color").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or(o.placeholder_color);
        }
        o.visible = p.get("metadata").and_then(|m| m.get("visible")).and_then(Value::as_bool).unwrap_or(true);
    }
    o.validate()?;
    Ok(o)
}

fn settings_of(c: &Component) -> Result<RobloxSettings, String> {
    let p = &c.params;
    let d = RobloxSettings::default();
    let w = p.get("water").cloned().unwrap_or(Value::Null);
    let g = p.get("grass").cloned().unwrap_or(Value::Null);
    let r = RobloxSettings {
        water_color: w.get("color").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or(d.water_color),
        water_transparency: num(&w, "transparency").unwrap_or(d.water_transparency),
        water_reflectance: num(&w, "reflectance").unwrap_or(d.water_reflectance),
        wave_size: num(&w, "wave_size").unwrap_or(d.wave_size),
        wave_speed: num(&w, "wave_speed").unwrap_or(d.wave_speed),
        decoration: g.get("decoration").and_then(Value::as_bool).unwrap_or(d.decoration),
        grass_length: num(&g, "length").unwrap_or(d.grass_length),
        material_colors: p.get("material_colors").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default(),
        material_slots: Vec::new(),
    };
    if ![r.water_transparency, r.water_reflectance, r.wave_size, r.wave_speed, r.grass_length].iter().chain(&r.water_color).all(|v| v.is_finite()) {
        return Err("settings must be finite".into());
    }
    Ok(r)
}

/// Lakes (`water.lake`), parsed.
pub fn lakes(p: &Package) -> Vec<Result<Lake, String>> {
    p.known.iter().filter(|c| c.type_ == "water.lake").map(lake_of).collect()
}

pub fn waterfalls(p: &Package) -> Vec<Result<Waterfall, String>> {
    p.known.iter().filter(|c| c.type_ == "water.waterfall").map(waterfall_of).collect()
}

/// Objects: `object.placement` and migrated `geometry.mesh`, with their record id.
pub fn objects(p: &Package) -> Vec<(String, Result<MeshObject, String>)> {
    p.known.iter().filter(|c| c.type_ == "object.placement" || c.type_ == "geometry.mesh").map(|c| (c.id.clone(), object_of(c))).collect()
}

pub fn terrain_settings(p: &Package) -> Option<RobloxSettings> {
    p.known.iter().find(|c| c.type_ == "roblox.terrain_settings").and_then(|c| settings_of(c).ok())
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
        let mut rock = MeshObject::new(id, "Rock", "C:/Users/someone/private/rock.obj", [1.0, 2.0, 3.0]);
        rock.rotation_deg = [0.0, 45.0, 0.0];
        d.meshes.push(rock);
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
        assert_eq!(pkg.manifest.schema, [1, 2]);
        assert_eq!(pkg.known.len(), 3, "water level, road, object");
        assert!(pkg.unknown.is_empty() && pkg.invalid.is_empty(), "{:?}", pkg.invalid);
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
        let mesh = pkg.known.iter().find(|c| c.type_ == "object.placement").unwrap();
        assert_eq!(mesh.assets[0].file_name.as_deref(), Some("rock.obj"));
        let text = String::from_utf8_lossy(&bytes[HEADER_SIZE..HEADER_SIZE + 20000.min(bytes.len() - HEADER_SIZE)]);
        assert!(!text.contains("private"), "no local directories in the package");
        assert_eq!(mesh.status, Compatibility::MissingAsset);
        assert_eq!(mesh.id, format!("object:{}", d.meshes[0].uuid));
        assert_eq!(mesh.transform.as_ref().unwrap().rotation_deg, [0.0, 45.0, 0.0]);
        let (rid, o) = objects(&pkg).remove(0);
        assert_eq!((rid.as_str(), o.unwrap().uuid), (mesh.id.as_str(), d.meshes[0].uuid.clone()));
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
        assert_eq!(got.len(), 7);
        for (a, b) in d.splines.iter().zip(&got) {
            let mut b = b.clone();
            b.id = a.id;
            b.source = a.source;
            assert_eq!(&b, a, "{} survives the 1.1 block", a.name);
        }
        let types: Vec<&str> = pkg.known.iter().filter(|c| c.id.starts_with("spline:")).map(|c| c.type_.as_str()).collect();
        assert_eq!(types, ["path.road", "path.trail", "water.river", "water.stream", "terrain.ridge", "terrain.valley", "terrain.modifier"]);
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
        let lines: Vec<(f32, Vec<[f32; 6]>)> = d.splines.iter().map(|sp| (sp.influence_radius() + 0.01, sp.polyline())).collect();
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
            v["params"]["spline"]["uuid"] = json!("extra");
            mutate(&mut v);
            let mut p = plan(&d, "x", &comp, &mats);
            p.manifest.components.push(v);
            encode(&p)
        };
        let pts = |n: usize| Value::Array((0..n).map(|k| json!({ "x": k as f64, "z": 0.0, "y": 0.0 })).collect());
        let invalid = |b: Vec<u8>| read(&b).map(|p| p.invalid.into_iter().map(|i| i.reason).collect::<Vec<_>>()).unwrap();
        assert!(invalid(with(&|v| v["params"]["spline"]["points"] = pts(4096))).is_empty());
        assert!(invalid(with(&|v| v["params"]["spline"]["points"] = pts(4097)))[0].contains("4097"), "per-component limit: invalid, preserved");
        assert_eq!(invalid(with(&|v| v["params"]["spline"]["points"][0]["x"] = json!(2.0e6))).len(), 1);
        assert_eq!(invalid(with(&|v| v["params"]["spline"]["kind"] = json!("canal"))).len(), 1);
        assert_eq!(invalid(with(&|v| v["params"]["spline"]["kind"] = json!("stream"))).len(), 1, "kind must match the type");
        assert_eq!(invalid(with(&|v| v["params"]["spline"]["points"][0]["mode"] = json!("bent"))).len(), 1);
        assert_eq!(invalid(with(&|v| v["params"]["spline"]["points"][0]["depth"] = json!(5000))).len(), 1);
        assert!(matches!(read(&with(&|v| v["params"]["spline"]["uuid"] = json!("other"))), Err(PackageError::Malformed(m)) if m.contains("does not match")), "id/uuid mismatch rejects");
        for k in 0..2048 {
            let mut v = template.clone();
            v["id"] = json!(format!("spline:extra-{k}"));
            v["params"]["spline"]["uuid"] = json!(format!("extra-{k}"));
            p.manifest.components.push(v);
        }
        assert!(matches!(read(&encode(&p)), Err(PackageError::TooLarge(_))), "more than 2048 splines");
        let mut newer = plan(&d, "x", &comp, &mats);
        newer.manifest.schema = [1, 3];
        assert!(matches!(read(&encode(&newer)), Err(PackageError::Version(_))));
        newer.manifest.schema = [1, 0];
        assert!(read(&encode(&newer)).is_ok(), "1.0 label accepted");
        newer.manifest.schema = [1, 1];
        assert!(read(&encode(&newer)).is_ok(), "1.1 label accepted");
    }

    #[test]
    fn atomic_write_keeps_previous_file_on_failure() {
        let dir = std::env::temp_dir().join(format!("astraeus-wfg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("world.wfgworld");
        let (p, _) = plan_fixture();
        assert!(matches!(write(&path, &p, astraeus_core::Edition::Free), Err(ProjectError::Locked(_))) && !path.exists(), "Free has no package export");
        write(&path, &p, astraeus_core::Edition::Pro).unwrap();
        let before = std::fs::read(&path).unwrap();
        let mut bad = encode(&p);
        let n = bad.len();
        bad[n - 3] ^= 1;
        assert!(save_bytes_atomically(&path, &bad, |b| read(b).map(|_| ()).map_err(|e| ProjectError::Corrupt(e.to_string()))).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before, "previous package intact");
        assert!(write(&dir, &p, astraeus_core::Edition::Pro).is_err(), "directory target fails cleanly");
    }
    #[test]
    fn link_package_is_terrain_only_and_leaves_the_document_alone() {
        let mut d = water_doc();
        let kid = d.alloc_id();
        d.markers.push(Marker::new(kid, MarkerKind::Checkpoint, "Gate", [10.0, 5.0, -20.0]));
        let bid = d.alloc_id();
        let mut bridge = Marker::new(bid, MarkerKind::Bridge, "Bridge 1", [-40.0, 9.0, 0.0]);
        bridge.span = Some(Span { end: [40.0, 11.0, 0.0], width: 14.0, height: 12.0, spline: Some(d.splines[0].uuid.clone()) });
        d.markers.push(bridge);
        let comp = d.composite();
        let mut m = Vec::new();
        d.resolve_materials(&comp, d.spec.full_rect(), &mut m);
        let full = plan(&d, "Fixture", &comp, &m);
        let link = link_plan(&d, "Fixture", &comp, &m);
        let bytes = encode(&link);
        assert_eq!(bytes.len() as u64, link.estimated_bytes);
        let pkg = read(&bytes).unwrap();
        assert_eq!(pkg.manifest.payloads.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["terrain.height", "terrain.materials"]);
        assert!(pkg.unknown.is_empty() && pkg.invalid.is_empty());
        assert_eq!(pkg.known.iter().map(|c| c.type_.as_str()).collect::<Vec<_>>(), ["marker.point", "marker.span"], "only markers travel with terrain");
        let span = marker_of(&pkg.known[1]).unwrap();
        assert_eq!((span.kind, &span.span), (MarkerKind::Bridge, &d.markers[1].span), "span round-trips");
        assert_eq!(pkg.manifest.capabilities.len(), 2);
        let back = marker_of(&pkg.known[0]).unwrap();
        assert_eq!((back.kind, back.name.as_str(), back.position, back.uuid.as_str()), (MarkerKind::Checkpoint, "Gate", [10.0, 5.0, -20.0], d.markers[0].uuid.as_str()));
        assert_eq!(pkg.known[0].params["world_y"], json!(5.0 + d.spec.origin[1]));
        assert!(full.manifest.components.iter().any(|c| c["type"] == "marker.point"), "full package carries markers too");
        assert_eq!(heights(&pkg).unwrap(), comp.heights(), "the composite, splines included");
        assert_eq!(materials(&pkg).unwrap(), full.materials.as_slice(), "same paint as the full package (shorelines baked)");
        assert_eq!(pkg.manifest.world, full.manifest.world);
        assert_eq!((pkg.manifest.project["export_revision"].as_u64(), d.export_revision), (Some(1), 0), "revision not advanced");
        assert_eq!(pkg.manifest.report.unsupported.len(), 1, "left-out components are reported");

        let dir = std::env::temp_dir().join(format!("astraeus-link-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("world.{LINK_EXTENSION}"));
        assert!(matches!(write_link(&path, &link, astraeus_core::Edition::Free), Err(ProjectError::Locked(_))), "markers are Pro content");
        let mut free = link_plan(&{ let mut e = d.clone(); e.markers.clear(); e }, "Fixture", &comp, &m);
        assert!(write_link(&path, &free, astraeus_core::Edition::Free).is_ok(), "Free may write a terrain-only Link package");
        add_scatter(&mut free, &["a".into()], &[crate::wfg_vegetation::ScatterPoint { x: 0.0, y: 0.0, z: 0.0, yaw_deg: 0.0, scale: 1.0, category: 0 }]);
        assert!(matches!(write_link(&path, &free, astraeus_core::Edition::Free), Err(ProjectError::Locked(_))), "scatter points are Pro content");
        assert_eq!(write_link(&path, &link, astraeus_core::Edition::Pro).unwrap(), bytes.len() as u64);
        assert_eq!(read(&std::fs::read(&path).unwrap()).unwrap().manifest, pkg.manifest);
        let mut big = link_plan(&d, "Fixture", &comp, &m);
        big.manifest.world.samples = [600, 600];
        assert!(matches!(write_link(&dir.join("big.astlink"), &big, astraeus_core::Edition::Free), Err(ProjectError::Locked(_))));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn link_package_carries_custom_materials_as_pro_data() {
        use astraeus_core::material::MaterialSlot;
        let (_, mut d) = plan_fixture();
        let mut rs = RobloxSettings::default();
        rs.material_colors.insert("Rock".into(), [0.5; 3]);
        rs.material_slots = vec![MaterialSlot::new("Moss", Material::Grass, [0.1, 0.6, 0.2])];
        d.roblox_settings = Some(rs);
        let comp = d.composite();
        let mut m = Vec::new();
        d.resolve_materials(&comp, d.spec.full_rect(), &mut m);
        let link = link_plan(&d, "Fixture", &comp, &m);
        let bytes = encode(&link);
        let pkg = read(&bytes).unwrap();
        assert_eq!(pkg.known.iter().map(|c| c.type_.as_str()).collect::<Vec<_>>(), [MATERIAL_VARIANTS_TYPE]);
        let p = &pkg.known[0].params;
        assert_eq!((&p["colors"]["Grass"], &p["colors"]["Rock"]), (&json!([0.1f32, 0.6f32, 0.2f32]), &json!([0.5, 0.5, 0.5])), "slot colour over the stored colours");
        assert_eq!((&p["slots"][0]["base"], &p["slots"][0]["normal_map"]), (&json!("Grass"), &Value::Null));
        let dir = std::env::temp_dir().join(format!("astraeus-matvar-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("m.astlink");
        assert!(matches!(write_link(&path, &link, astraeus_core::Edition::Free), Err(ProjectError::Locked(_))), "custom materials are Pro");
        assert!(write_link(&path, &link, astraeus_core::Edition::Pro).is_ok());
        d.roblox_settings.as_mut().unwrap().material_slots[0].normal_map = Some(42);
        let textured = link_plan(&d, "Fixture", &comp, &m);
        assert_eq!(read(&encode(&textured)).unwrap().known[0].params["slots"][0]["normal_map"], json!("rbxassetid://42"));
        let (tiles, _) = link_tiles(&textured, "world", 30);
        assert!(tiles.iter().all(|t| t.plan.manifest.components.len() == 1), "every tile carries the global mapping");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn link_tiles_partition_the_samples_with_matching_edges() {
        assert_eq!(runs(64, 16), vec![(0, 16), (16, 16), (32, 16), (48, 16)]);
        assert_eq!(runs(50, 16), vec![(0, 13), (13, 13), (26, 12), (38, 12)]);
        assert_eq!(runs(10, 16), vec![(0, 10)]);
        let (_, mut d) = plan_fixture(); // 64 × 48 samples at 4 studs, origin (-128, 0, -96)
        let kid = d.alloc_id();
        d.markers.push(Marker::new(kid, MarkerKind::Town, "Town 1", [100.0, 0.0, 90.0])); // sample (57, 46): last tile
        let comp = d.composite();
        let mut m = Vec::new();
        d.resolve_materials(&comp, d.spec.full_rect(), &mut m);
        let mut full = link_plan(&d, "Fixture", &comp, &m);
        let pt = |x: f32, z: f32, category| crate::wfg_vegetation::ScatterPoint { x, y: 1.0, z, yaw_deg: 90.0, scale: 1.5, category };
        let pts = [pt(-120.0, -90.0, 0), pt(100.0, 90.0, 1), pt(0.0, 0.0, 1)];
        add_scatter(&mut full, &["Trees / Oak".into(), "Rocks / Boulder".into()], &pts);
        let one = read(&encode(&full)).map(|p| scatter(&p)).unwrap().unwrap();
        assert_eq!((one.0.len(), one.1.as_slice()), (2, &pts[..]), "scatter payload round-trips");
        assert_eq!(encode(&full).len() as u64, full.estimated_bytes);
        let (tiles, manifest) = link_tiles(&full, "world", 30);
        let per_tile: usize = tiles.iter().map(|t| read(&encode(&t.plan)).ok().and_then(|p| scatter(&p)).map_or(0, |s| s.1.len())).sum();
        assert_eq!(per_tile, 3, "every scatter point lands in exactly one tile");
        assert_eq!(manifest["grid"], json!([3, 2]));
        assert_eq!(tiles.len(), 6);
        assert_eq!(tiles[1].file_name, "world_x00_z01.astlink");
        let (mut h_back, mut m_back) = (vec![f32::NAN; 64 * 48], vec![255u8; 64 * 48]);
        for t in &tiles {
            let bytes = encode(&t.plan);
            let pkg = read(&bytes).unwrap();
            assert_eq!(bytes.len() as u64, t.plan.estimated_bytes);
            let w = &pkg.manifest.world;
            let (i0, j0) = (((w.origin[0] - d.spec.origin[0]) / 4.0) as usize, ((w.origin[2] - d.spec.origin[2]) / 4.0) as usize);
            assert!(w.origin[0] % 4.0 == 0.0 && w.origin[2] % 4.0 == 0.0, "tiles stay on the voxel grid");
            let (hs, ms) = (heights(&pkg).unwrap(), materials(&pkg).unwrap());
            for j in 0..w.samples[1] as usize {
                for i in 0..w.samples[0] as usize {
                    let k = (j0 + j) * 64 + i0 + i;
                    assert!(h_back[k].is_nan(), "tiles do not overlap");
                    h_back[k] = hs[j * w.samples[0] as usize + i];
                    m_back[k] = ms[j * w.samples[0] as usize + i];
                }
            }
        }
        let holders: Vec<[u32; 2]> = tiles.iter().filter(|t| !t.plan.manifest.components.is_empty()).map(|t| t.index).collect();
        assert_eq!(holders, [[2, 1]], "the marker travels with exactly the tile that holds it");
        assert_eq!(h_back, comp.heights(), "tiles reassemble the composite exactly");
        assert_eq!(m_back, full.materials);
        let dir = std::env::temp_dir().join(format!("astraeus-tiles-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(matches!(write_link_tiles(&dir, "world", &tiles, &manifest, astraeus_core::Edition::Free), Err(ProjectError::Locked(_))));
        assert!(!dir.join("world_x00_z00.astlink").exists(), "Free writes nothing");
        write_link_tiles(&dir, "world", &tiles, &manifest, astraeus_core::Edition::Pro).unwrap();
        let back: Value = serde_json::from_slice(&std::fs::read(dir.join("world.tiles.json")).unwrap()).unwrap();
        assert_eq!(back["tiles"].as_array().unwrap().len(), 6);
        assert!(dir.join("world_x02_z01.astlink").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Re-encodes a package after editing its manifest JSON (payload bytes unchanged).
    fn reencode(bytes: &[u8], f: impl FnOnce(&mut Value)) -> Vec<u8> {
        let mlen = u64::from_le_bytes(bytes[16..24].try_into().unwrap()) as usize;
        let mut m: Value = serde_json::from_slice(&bytes[HEADER_SIZE..HEADER_SIZE + mlen]).unwrap();
        f(&mut m);
        let json = serde_json::to_vec(&m).unwrap();
        let mut out = bytes[..16].to_vec();
        out.extend_from_slice(&(json.len() as u64).to_le_bytes());
        out.extend_from_slice(&crc32fast::hash(&json).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&json);
        out.extend_from_slice(&bytes[HEADER_SIZE + mlen..]);
        out
    }

    fn water_doc() -> Document {
        let mut d = every_kind_doc();
        d.water_level = Some(20.0);
        d.ocean_coverage = OceanCoverage::Mask;
        let id = d.alloc_id();
        let (x, z) = d.spec.sample_xz(10, 40);
        let mut lake = Lake::new(id, "Pond", [x, z], 95.0);
        lake.limit = Some([2, 36, 20, 46]);
        lake.color = Some([0.1, 0.4, 0.5]);
        d.lakes.push(lake);
        let id = d.alloc_id();
        d.waterfalls.push(Waterfall { id, uuid: "00000000-0000-4000-8000-0000000000f1".into(), name: "Falls".into(), position: [0.0, 40.0, 0.0], top: 40.0, bottom: 30.0, width: 6.0, spline: None, metadata: Default::default() });
        d.roblox_settings = Some(RobloxSettings { grass_length: 5.0, ..Default::default() });
        let id = d.alloc_id();
        let mut o = MeshObject::new(id, "Crate", "", [4.0, 10.0, 4.0]);
        o.roblox_asset_id = Some("1234567".into());
        o.asset_kind = AssetKind::Model;
        o.layer = "props".into();
        o.pivot = Pivot::Bottom;
        d.meshes.push(o);
        d
    }

    #[test]
    fn lead_rulings_duplicate_ids_axis_mask_dims_and_uuid_mismatch_reject() {
        let good = package_of(&water_doc());
        read(&good).unwrap();
        let dup = reencode(&good, |m| {
            let c = m["components"][1].clone();
            m["components"].as_array_mut().unwrap().push(c);
        });
        assert!(matches!(read(&dup), Err(PackageError::Malformed(e)) if e.contains("duplicate component id")));
        let dup_p = reencode(&good, |m| m["payloads"][1]["id"] = json!("terrain.height"));
        assert!(matches!(read(&dup_p), Err(PackageError::Malformed(e)) if e.contains("duplicate payload id")));
        let wide = reencode(&good, |m| m["world"]["samples"] = json!([4097, 2]));
        assert!(matches!(read(&wide), Err(PackageError::TooLarge(_))), "4096 is per axis");
        let mask = reencode(&good, |m| {
            let p = m["payloads"].as_array_mut().unwrap().iter_mut().find(|p| p["id"] == "water.bodies").unwrap();
            let (a, b) = (p["dims"][0].as_u64().unwrap(), p["dims"][1].as_u64().unwrap());
            p["dims"] = json!([a * 2, b / 2]);
        });
        assert!(matches!(read(&mask), Err(PackageError::Malformed(e)) if e.contains("water.bodies")), "mask dims must equal world.samples");
        let mis = reencode(&good, |m| {
            let c = m["components"].as_array_mut().unwrap().iter_mut().find(|c| c["type"] == "path.road").unwrap();
            c["params"]["spline"]["uuid"] = json!("not-the-id");
        });
        assert!(matches!(read(&mis), Err(PackageError::Malformed(e)) if e.contains("does not match")));
    }

    #[test]
    fn materials_base_is_written_with_height_base_and_excludes_spline_materials() {
        let d = every_kind_doc();
        let pkg_bytes = package_of(&d);
        let pkg = read(&pkg_bytes).unwrap();
        let (m, mb) = (materials(&pkg).unwrap(), pkg.payload("terrain.materials_base").expect("written with height_base"));
        assert_eq!(m.len(), mb.len());
        let asphalt = Material::Asphalt.index();
        let diff = m.iter().zip(mb).filter(|(a, b)| a != b).count();
        assert!(diff > 50 && m.iter().zip(mb).filter(|(a, b)| a != b).all(|(a, _)| *a == asphalt), "differs only under spline materials");
        assert!(!mb.contains(&asphalt));
        let mut none = d.clone();
        none.splines.clear();
        let b = package_of(&none);
        let p = read(&b).unwrap();
        assert!(p.payload("terrain.materials_base").is_none() && p.payload("terrain.height_base").is_none());
        assert_eq!(materials_base(&p), materials(&p), "readers fall back to terrain.materials");
    }

    #[test]
    fn water_objects_and_settings_round_trip() {
        let d = water_doc();
        let bytes = package_of(&d);
        let pkg = read(&bytes).unwrap();
        assert!(pkg.invalid.is_empty(), "{:?}", pkg.invalid);
        assert_eq!(ocean(&pkg), Some((20.0, true)));
        let b = bodies(&pkg).expect("water.bodies written");
        let s = d.spec;
        assert_eq!(b.len(), s.sample_count());
        let lakes: Vec<Lake> = lakes(&pkg).into_iter().map(Result::unwrap).collect();
        assert_eq!((lakes.len(), lakes[0].index, lakes[0].uuid.as_str(), lakes[0].color), (1, 1, d.lakes[0].uuid.as_str(), Some([0.1, 0.4, 0.5])));
        let ins = b.iter().filter(|v| **v == 1).count();
        assert!(ins > 0 && b.iter().any(|v| *v == water::BODY_OCEAN) == d.composite().heights().iter().any(|h| *h < 20.0));
        // The §8.2 column rule over the package equals the one over the document.
        let rivers: Vec<Vec<astraeus_core::spline::SampleF32>> = splines(&pkg).into_iter().flatten().filter(|s| s.kind.is_water() && s.enabled).map(|s| s.polyline_f32()).collect();
        let refs: Vec<&[astraeus_core::spline::SampleF32]> = rivers.iter().map(|v| v.as_slice()).collect();
        let (mut lakes_d, comp) = (d.lakes.clone(), d.composite());
        let (bd, _) = water::bodies_raster(&s, comp.heights(), Some(Ocean { surface: 20.0, coverage: OceanCoverage::Mask }), &mut lakes_d);
        assert_eq!(bd.as_slice(), b);
        for j in (0..s.rows).step_by(5) {
            for i in (0..s.columns).step_by(5) {
                let (x, z) = s.sample_xz(i, j);
                let a = water::column_surface_pl(&s, Some(b), ocean(&pkg), &lakes, &refs, x as f64, z as f64);
                let e = water::column_surface(&s, Some(&bd), Some((20.0, true)), &lakes_d, &d.splines.iter().filter(|s| s.kind.is_water()).collect::<Vec<_>>(), x as f64, z as f64);
                assert_eq!(a, e);
            }
        }
        let wf = waterfalls(&pkg).remove(0).unwrap();
        assert_eq!((wf.top, wf.bottom), (40.0, 30.0));
        let (id, o) = objects(&pkg).into_iter().find(|(_, o)| o.as_ref().is_ok_and(|o| o.name == "Crate")).unwrap();
        let o = o.unwrap();
        assert_eq!(id, format!("object:{}", d.meshes[1].uuid));
        assert_eq!((o.roblox_asset_id.as_deref(), o.asset_kind, o.layer.as_str(), o.pivot), (Some("1234567"), AssetKind::Model, "props", Pivot::Bottom));
        let c = pkg.known.iter().find(|c| c.id == id).unwrap();
        assert_eq!((c.status, c.assets[0].file_name.clone()), (Compatibility::Native, None));
        assert_eq!(terrain_settings(&pkg).unwrap().grass_length, 5.0);
        let plan = plan(&d, "x", &d.composite(), &vec![0; s.sample_count()]);
        assert!(plan.manifest.report.warnings.iter().any(|w| w.contains("GrassLength")));
        assert!(plan.manifest.report.unsupported.iter().any(|w| w.contains("Pond")), "per-lake colour reported");
        let rows = readiness(&plan);
        let outcome = |t: &str| rows.iter().find(|r| r.type_ == t).map(|r| r.outcome);
        assert_eq!(outcome("water.waterfall"), Some(Outcome::MetadataOnly));
        assert_eq!(outcome("water.lake"), Some(Outcome::Native));
        assert_eq!(outcome("water.stream"), Some(Outcome::Converted));
        assert_eq!(outcome("terrain.material_rules"), None);
        assert_eq!(rows.len(), plan.manifest.components.len());
    }

    #[test]
    fn geometry_mesh_v1_is_migrated_and_bad_objects_are_invalid() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/packages/tiny_valid.wfgworld");
        let bytes = std::fs::read(path).unwrap();
        let pkg = read(&bytes).unwrap();
        let (id, o) = objects(&pkg).remove(0);
        let o = o.unwrap();
        assert_eq!((id.starts_with("mesh:"), o.uuid.as_str(), o.layer.as_str(), o.placeholder_size), (true, id.strip_prefix("mesh:").unwrap(), "default", [4.0; 3]));
        let good = package_of(&water_doc());
        let bad = |f: &dyn Fn(&mut Value)| {
            let b = reencode(&good, |m| {
                let c = m["components"].as_array_mut().unwrap().iter_mut().find(|c| c["type"] == "object.placement").unwrap();
                f(c);
            });
            read(&b).unwrap().invalid.len()
        };
        assert_eq!(bad(&|c| c["assets"][0]["roblox_asset_id"] = json!("0123")), 1);
        assert_eq!(bad(&|c| c["assets"][0]["file_name"] = json!("../../etc/passwd")), 1);
        assert_eq!(bad(&|c| c["transform"]["position"][0] = json!(2e6)), 1);
        assert_eq!(bad(&|c| c["params"]["layer"] = json!("x".repeat(65))), 1);
        assert_eq!(bad(&|c| c["name"] = json!(format!("Crate\t{}", "N".repeat(100)))), 0, "names are cleaned, not rejected");
        let lake_bad = reencode(&good, |m| {
            let c = m["components"].as_array_mut().unwrap().iter_mut().find(|c| c["type"] == "water.lake").unwrap();
            c["params"]["index"] = json!(255);
        });
        assert!(read(&lake_bad).unwrap().invalid[0].reason.contains("1–254"));
    }

    #[test]
    fn minimum_version_rule_and_stable_source_revisions() {
        let mut d = every_kind_doc();
        for s in &mut d.splines {
            for p in &mut s.points {
                p.tangent = None; // 1.1 data: handles are legacy
            }
            s.edge = 0.0;
        }
        let p = plan(&d, "x", &d.composite(), &vec![0; d.spec.sample_count()]);
        let ver = |p: &PackagePlan, t: &str| p.manifest.components.iter().find(|c| c["type"] == t).map(|c| c["version"].as_u64().unwrap());
        assert_eq!((ver(&p, "path.road"), ver(&p, "path.trail"), ver(&p, "terrain.ridge"), ver(&p, "water.stream")), (Some(2), Some(1), Some(1), Some(1)));
        let road = p.manifest.components.iter().find(|c| c["type"] == "path.road").unwrap();
        assert!(road["params"]["spline"]["points"][0].get("tangent").is_none(), "legacy points are written without tangent");
        assert_eq!(road["params"]["spline"]["ownership"], json!({ "owner": "package", "project_id": d.project_id, "source_revision": 1 }));
        assert_eq!(road["params"]["spline"]["display_name"], "Road 1");
        d.splines[0].points[1].mode = PointMode::Linear;
        d.splines[1].edge = 2.0;
        let p2 = plan(&d, "x", &d.composite(), &vec![0; d.spec.sample_count()]);
        assert_eq!((ver(&p2, "path.road"), ver(&p2, "path.trail")), (Some(3), Some(2)));
        let trail = p2.manifest.components.iter().find(|c| c["type"] == "path.trail").unwrap();
        assert_eq!((trail["params"]["spline"]["shoulder"].as_f64(), trail["params"]["spline"]["bank"].as_f64()), (Some(2.0), Some(0.0)));
        assert!(trail["params"]["spline"]["settings"].get("bank_pct").is_none(), "no banking key unless banked");
        // Banking (§5.5a): one version above 1.2 geometry, and read back into the field (not `extra`).
        let mut banked = d.clone();
        banked.splines[1].settings.bank_pct = 7.5;
        let p3 = plan(&banked, "x", &banked.composite(), &vec![0; banked.spec.sample_count()]);
        assert_eq!(ver(&p3, "path.trail"), Some(3));
        let c: Component = serde_json::from_value(p3.manifest.components.iter().find(|c| c["type"] == "path.trail").unwrap().clone()).unwrap();
        let back = spline_of(&c).unwrap();
        assert_eq!((back.settings.bank_pct, back.settings.extra.contains_key("bank_pct")), (7.5, false));
        // Revision 1 written; revision 2 of an unchanged spline keeps source_revision 1 and its fingerprint.
        commit_export(&mut d, &p2);
        let fp = |p: &PackagePlan, i: usize| p.manifest.components.iter().filter(|c| c["id"].as_str().unwrap().starts_with("spline:")).nth(i).unwrap()["fingerprint"].clone();
        d.splines[3].points[0].x += 1.0;
        let p3 = plan(&d, "x", &d.composite(), &vec![0; d.spec.sample_count()]);
        assert_eq!(p3.manifest.project["export_revision"], 2);
        assert_eq!(fp(&p3, 0), fp(&p2, 0), "unchanged spline: same fingerprint across revisions");
        assert_ne!(fp(&p3, 3), fp(&p2, 3));
        let s3 = p3.manifest.components.iter().filter(|c| c["id"].as_str().unwrap().starts_with("spline:")).nth(3).unwrap();
        assert_eq!(s3["params"]["spline"]["ownership"]["source_revision"], 2);
    }

    #[test]
    fn blocking_errors_stop_the_write() {
        let mut d = water_doc();
        d.meshes[0].roblox_asset_id = Some("12x".into());
        let p = plan(&d, "x", &d.composite(), &vec![0; d.spec.sample_count()]);
        assert!(p.blocking.iter().any(|b| b.contains("Rock")));
        let dir = std::env::temp_dir().join(format!("astraeus-wfg-block-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("w.wfgworld");
        assert!(write(&path, &p, astraeus_core::Edition::Pro).is_err() && !path.exists());
    }

    /// The independent QA fixtures (tests/fixtures/packages/qa, when present) against their expectations.
    #[test]
    fn qa_fixtures_meet_their_expectations() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/packages/qa");
        let Ok(text) = std::fs::read_to_string(dir.join("expectations.json")) else { return };
        let e: Value = serde_json::from_str(&text).unwrap();
        let mut checked = 0;
        for (name, x) in e["fixtures"].as_object().unwrap() {
            let Ok(bytes) = std::fs::read(dir.join(format!("{name}.wfgworld"))) else { continue };
            let r = read(&bytes);
            let expect = x["expect"].as_str().unwrap();
            let class = x["reason_class"].as_str().unwrap_or("");
            // Lead rulings override QA: an id/uuid mismatch rejects; vegetation rules are B's reader.
            let ok = match (expect, &r) {
                (_, Err(_)) if class == "malformed.uuid_mismatch" => true,
                ("reject", r) => r.is_err(),
                ("accept", Ok(_)) => true,
                ("accept_component_invalid", Ok(p)) => !p.invalid.is_empty() || class == "limit.vegetation",
                _ => false,
            };
            assert!(ok, "{name}: expected {expect} ({class}), got {:?}", r.as_ref().map(|p| p.invalid.len()).map_err(|e| e.to_string()));
            if name == "qa-v12-neg-long-name" {
                let p = r.unwrap();
                assert!(p.known.iter().any(|c| c.name.chars().count() == 80 && c.name.starts_with("Crate ")));
            }
            checked += 1;
        }
        assert!(checked >= 20, "{checked} fixtures checked");
    }
}
