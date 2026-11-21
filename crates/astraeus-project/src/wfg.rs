//! Worldforger world package (`.wfgworld`), container version 1, schema 1.0.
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
use astraeus_core::spline::SplineKind;
use astraeus_core::{Heightfield, Rect};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::format::{ProjectError, save_bytes_atomically};

pub const MAGIC: &[u8; 8] = b"WFGWORLD";
pub const CONTAINER_VERSION: u32 = 1;
pub const HEADER_SIZE: usize = 32;
pub const SCHEMA_MAJOR: u32 = 1;
pub const SCHEMA_MINOR: u32 = 0;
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
    ComponentTypeInfo { name: "water.river", family: "Water", version: 1, emitted_by_astraeus: true, description: "River spline: control points, channel, water surface profile" },
    ComponentTypeInfo { name: "water.waterfall", family: "Water", version: 1, emitted_by_astraeus: false, description: "Waterfall effect between two elevations" },
    ComponentTypeInfo { name: "path.road", family: "Paths", version: 1, emitted_by_astraeus: true, description: "Road spline with grade profile and cross-section" },
    ComponentTypeInfo { name: "path.trail", family: "Paths", version: 1, emitted_by_astraeus: false, description: "Footpath" },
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
    pub estimated_bytes: u64,
}

fn spline_component(s: &astraeus_core::Spline, oy: f32) -> Component {
    let pts: Vec<Value> = s.points.iter().map(|p| json!({ "x": p.x, "z": p.z, "elevation": p.y, "world_y": p.y + oy })).collect();
    let (type_, params, status, import) = match s.kind {
        SplineKind::Road(r) => (
            "path.road",
            json!({ "points": pts, "width": r.width, "shoulder": r.shoulder, "max_grade_pct": r.max_grade_pct, "min_radius": r.min_radius, "enabled": s.enabled, "curve": "catmull-rom", "elevation_profile": "linear between points" }),
            Compatibility::Baked,
            "bake_into_terrain",
        ),
        SplineKind::River(r) => (
            "water.river",
            json!({ "points": pts, "width": r.width, "depth": r.depth, "bank": r.bank, "enabled": s.enabled, "curve": "catmull-rom", "flow": "first point to last", "surface": "point elevation is the water surface" }),
            Compatibility::Baked,
            "bake_into_terrain",
        ),
    };
    Component {
        id: format!("spline:{}", s.id),
        type_: type_.into(),
        version: 1,
        required: false,
        name: s.name.clone(),
        transform: None,
        params,
        payloads: vec![],
        assets: vec![],
        dependencies: vec!["terrain.height".into()],
        import: import.into(),
        ownership: "package".into(),
        status,
    }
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
        });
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
        });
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
        });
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
    let payloads = vec![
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
    let manifest = Manifest {
        format: "worldforger-world-package".into(),
        schema: [SCHEMA_MAJOR, SCHEMA_MINOR],
        project: json!({ "id": doc.project_id, "name": project_name, "export_revision": doc.export_revision + 1,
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
    let estimated_bytes = HEADER_SIZE as u64 + json_len + heights.len() as u64 + mats.len() as u64;
    PackagePlan { manifest, heights, materials: mats, estimated_bytes }
}

pub fn encode(p: &PackagePlan) -> Vec<u8> {
    let json = serde_json::to_vec_pretty(&p.manifest).expect("manifest serialises");
    let mut out = Vec::with_capacity(HEADER_SIZE + json.len() + p.heights.len() + p.materials.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&CONTAINER_VERSION.to_le_bytes());
    out.extend_from_slice(&(HEADER_SIZE as u32).to_le_bytes());
    out.extend_from_slice(&(json.len() as u64).to_le_bytes());
    out.extend_from_slice(&crc32fast::hash(&json).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&json);
    out.extend_from_slice(&p.heights);
    out.extend_from_slice(&p.materials);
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
    if manifest.schema[0] != SCHEMA_MAJOR {
        return Err(PackageError::Version(format!("schema {}.{}; this reader supports {SCHEMA_MAJOR}.x", manifest.schema[0], manifest.schema[1])));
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
    use astraeus_core::spline::{ControlPoint, Spline};
    use astraeus_core::{MeshObject, TerrainSpec};

    fn plan_fixture() -> (PackagePlan, Document) {
        let mut d = Document::from_base(&asymmetric_fixture(TerrainSpec::from_footprint(256.0, 192.0, 4.0).unwrap()).unwrap());
        d.water_level = Some(42.0);
        let id = d.alloc_id();
        d.splines.push(Spline { id, name: "Road 1".into(), kind: SplineKind::default_road(), points: vec![ControlPoint { x: -50.0, z: 0.0, y: 20.0 }, ControlPoint { x: 50.0, z: 0.0, y: 30.0 }], enabled: true });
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
        assert_eq!(pkg.manifest, p.manifest);
        assert_eq!(pkg.known.len(), 3, "water level, road, mesh");
        assert!(pkg.unknown.is_empty());
        let h = heights(&pkg).unwrap();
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
