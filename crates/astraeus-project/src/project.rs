//! Project container version 6 (v6 adds the feature-programme data, so far gameplay markers; migration
//! v5 → v6: no markers). Version 5 and earlier: the full editable [`Document`] (v3 added project ID,
//! export revision and heightmap import provenance to the v2 manifest; v4 stores the
//! unified spline model: kinds, uuid, falloff, profile, material, per-point width and handles;
//! v5 adds schema 1.2 data: point mode/tangent/depth/height, shoulder/bank and edge material,
//! lakes, waterfalls, ocean coverage, Roblox terrain settings and object placement fields).
//!
//! Migration v4 → v5: points without `tangent` stay 1.1 legacy points (geometry unchanged),
//! objects take `uuid = id` (§9.2) and layer `default`, ocean coverage defaults to the mask.
//!
//! Layout (integers little-endian):
//! ```text
//! 16 bytes  magic "ASTRAEUS-PROJECT"
//! u32       container version (2 to 6)
//! u32       manifest length N (≤ 16 MiB)
//! N bytes   manifest, UTF-8 JSON
//! u32       CRC-32 of the manifest
//! M bytes   data blob: raster chunks referenced by the manifest
//! ```
//! Each raster is a [`ChunkRef`]: either a constant value or a byte range of
//! the blob (f32 little-endian or u8, row-major, row 0 = min Z) with its own
//! CRC-32. Chunks must lie inside the blob and the blob must end exactly at
//! the last chunk. Version 1 files (base heights only) are read and migrated
//! to a document with one empty sculpt layer; version 2 reads with a new project ID;
//! versions 2 and 3 hold the old `Road(..)` / `River(..)` splines, which `Spline`'s
//! deserialiser migrates (the identity of a migrated spline is its numeric id, matching
//! the `spline:<id>` it was exported under); saving always writes version 6.

use std::path::Path;

use astraeus_core::document::{BlendMode, Layer, LayerSource, MeshObject};
use astraeus_core::heightfield::{MAX_SAMPLES_PER_AXIS, check_height};
use astraeus_core::water::{Lake, OceanCoverage, RobloxSettings, Waterfall};
use astraeus_core::{Document, Heightfield, Material, MaterialRule, Spline, TerrainSpec, TiledRaster};
use serde::{Deserialize, Serialize};

use crate::format::{self, MAGIC, ProjectError, save_bytes_atomically};

pub const VERSION: u32 = 6;
const MAX_MANIFEST: usize = 16 << 20;
const MAX_LAYERS: usize = 256;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
struct ChunkRef {
    kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    constant: Option<f64>,
    #[serde(default)]
    offset: u64,
    #[serde(default)]
    length: u64,
    #[serde(default)]
    crc32: u32,
}

#[derive(Serialize, Deserialize)]
struct LayerEntry {
    id: u64,
    name: String,
    visible: bool,
    opacity: f32,
    mode: BlendMode,
    source: LayerSource,
    delta: ChunkRef,
    mask: Option<ChunkRef>,
}

#[derive(Serialize, Deserialize)]
struct Terrain {
    columns: u32,
    rows: u32,
    spacing_studs: f32,
    origin_studs: [f32; 3],
    height_units: String,
    sample_convention: String,
    axes: [String; 3],
    raster_order: String,
}

#[derive(Serialize, Deserialize)]
struct Manifest {
    format: String,
    format_version: u32,
    generator: String,
    terrain: Terrain,
    base: ChunkRef,
    layers: Vec<LayerEntry>,
    active_layer: u64,
    protect: ChunkRef,
    selection: ChunkRef,
    selection_active: bool,
    material_paint: ChunkRef,
    material_rules: Vec<MaterialRule>,
    default_material: Material,
    splines: Vec<Spline>,
    meshes: Vec<MeshObject>,
    water_level: Option<f32>,
    next_id: u64,
    #[serde(default)]
    project_id: String,
    #[serde(default)]
    export_revision: u64,
    #[serde(default)]
    imports: Vec<astraeus_core::document::ImportRecord>,
    // [wave2:B] begin vegetation layers and masks
    #[serde(default)]
    vegetation: Vec<astraeus_core::vegetation::VegetationLayer>,
    #[serde(default)]
    veg_masks: std::collections::BTreeMap<String, ChunkRef>,
    // [wave2:B] end
    #[serde(default)]
    ocean_coverage: OceanCoverage,
    #[serde(default)]
    lakes: Vec<Lake>,
    #[serde(default)]
    waterfalls: Vec<Waterfall>,
    #[serde(default)]
    roblox_settings: Option<RobloxSettings>,
    /// Version 6.
    #[serde(default)]
    markers: Vec<astraeus_core::markers::Marker>,
    /// Version 6: saved masks (F24).
    #[serde(default)]
    named_masks: Vec<NamedMaskEntry>,
    /// Version 6: height gradient (F71).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    material_gradient: Vec<astraeus_core::material::GradientStop>,
    /// Version 6: snow line and tree line (F72).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    snow_line: Option<astraeus_core::material::SnowLine>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tree_line: Option<f32>,
    /// Version 6: camera bookmarks (F117).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    camera_bookmarks: Vec<astraeus_core::document::CameraBookmark>,
    /// Version 6: project notes and tags (F124).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    notes: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    tags: Vec<String>,
    /// Version 6: flythrough keys and duration (F119).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    flythrough: Vec<astraeus_core::document::CameraBookmark>,
    #[serde(default = "default_fly_seconds")]
    flythrough_seconds: f32,
}

fn default_fly_seconds() -> f32 {
    10.0
}

#[derive(Serialize, Deserialize)]
struct NamedMaskEntry {
    id: u64,
    name: String,
    values: ChunkRef,
}

const FORMAT_NAME: &str = "astraeus-terrain-project";
const ORDER: &str = "row-major; row 0 = min Z; column 0 = min X";

struct Blob(Vec<u8>);

impl Blob {
    fn put_f32(&mut self, r: &TiledRaster<f32>) -> ChunkRef {
        if let Some(v) = r.constant_value() {
            return ChunkRef { kind: "f32".into(), constant: Some(v as f64), offset: 0, length: 0, crc32: 0 };
        }
        let start = self.0.len();
        for v in r.to_vec() {
            self.0.extend_from_slice(&v.to_le_bytes());
        }
        ChunkRef {
            kind: "f32".into(),
            constant: None,
            offset: start as u64,
            length: (self.0.len() - start) as u64,
            crc32: crc32fast::hash(&self.0[start..]),
        }
    }
    fn put_u8(&mut self, r: &TiledRaster<u8>) -> ChunkRef {
        if let Some(v) = r.constant_value() {
            return ChunkRef { kind: "u8".into(), constant: Some(v as f64), offset: 0, length: 0, crc32: 0 };
        }
        let start = self.0.len();
        self.0.extend(r.to_vec());
        ChunkRef {
            kind: "u8".into(),
            constant: None,
            offset: start as u64,
            length: (self.0.len() - start) as u64,
            crc32: crc32fast::hash(&self.0[start..]),
        }
    }
}

pub fn encode_document(doc: &Document) -> Vec<u8> {
    let s = doc.spec;
    let mut blob = Blob(Vec::new());
    let base = blob.put_f32(&doc.base);
    let layers = doc
        .layers
        .iter()
        .map(|l| LayerEntry {
            id: l.id,
            name: l.name.clone(),
            visible: l.visible,
            opacity: l.opacity,
            mode: l.mode,
            source: l.source.clone(),
            delta: blob.put_f32(&l.delta),
            mask: l.mask.as_ref().map(|m| blob.put_f32(m)),
        })
        .collect();
    let protect = blob.put_f32(&doc.protect);
    let selection = blob.put_f32(&doc.selection);
    let material_paint = blob.put_u8(&doc.material_paint);
    // [wave2:B] begin
    let veg_masks = doc.veg_masks.iter().map(|(id, m)| (id.clone(), blob.put_u8(m))).collect();
    // [wave2:B] end
    let named_masks = doc.named_masks.iter().map(|m| NamedMaskEntry { id: m.id, name: m.name.clone(), values: blob.put_f32(&m.values) }).collect();
    let manifest = Manifest {
        format: FORMAT_NAME.into(),
        format_version: VERSION,
        generator: concat!("Astraeus Terrain Studio ", env!("CARGO_PKG_VERSION")).into(),
        terrain: Terrain {
            columns: s.columns,
            rows: s.rows,
            spacing_studs: s.spacing,
            origin_studs: s.origin,
            height_units: "studs".into(),
            sample_convention: "cell-centre".into(),
            axes: ["columns +X".into(), "rows +Z".into(), "up +Y".into()],
            raster_order: ORDER.into(),
        },
        base,
        layers,
        active_layer: doc.active_layer,
        protect,
        selection,
        selection_active: doc.selection_active,
        material_paint,
        material_rules: doc.material_rules.clone(),
        default_material: doc.default_material,
        splines: doc.splines.clone(),
        meshes: doc.meshes.clone(),
        water_level: doc.water_level,
        next_id: doc.next_id,
        project_id: doc.project_id.clone(),
        export_revision: doc.export_revision,
        imports: doc.imports.clone(),
        // [wave2:B] begin
        vegetation: doc.vegetation.clone(),
        veg_masks,
        // [wave2:B] end
        ocean_coverage: doc.ocean_coverage,
        lakes: doc.lakes.clone(),
        waterfalls: doc.waterfalls.clone(),
        roblox_settings: doc.roblox_settings.clone(),
        markers: doc.markers.clone(),
        named_masks,
        material_gradient: doc.material_gradient.clone(),
        snow_line: doc.snow_line,
        tree_line: doc.tree_line,
        camera_bookmarks: doc.camera_bookmarks.clone(),
        flythrough: doc.flythrough.clone(),
        notes: doc.notes.clone(),
        tags: doc.tags.clone(),
        flythrough_seconds: doc.flythrough_seconds,
    };
    let json = serde_json::to_vec_pretty(&manifest).expect("manifest serialises");
    let mut out = Vec::with_capacity(32 + json.len() + blob.0.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(&json);
    out.extend_from_slice(&crc32fast::hash(&json).to_le_bytes());
    out.extend_from_slice(&blob.0);
    out
}

fn bad(m: impl Into<String>) -> ProjectError {
    ProjectError::Corrupt(m.into())
}

/// Reads either container version. Version 1 is migrated.
pub fn decode_document(bytes: &[u8]) -> Result<(Document, u32), ProjectError> {
    if bytes.len() < 24 || &bytes[..16] != MAGIC {
        return Err(bad("missing Astraeus project header"));
    }
    let version = u32::from_le_bytes(bytes[16..20].try_into().unwrap());
    match version {
        1 => {
            let h = format::decode_project(bytes)?;
            Ok((Document::from_base(&h), 1))
        }
        2..=VERSION => decode_v2(bytes).map(|d| (d, version)),
        v => Err(ProjectError::UnsupportedVersion(v)),
    }
}

fn decode_v2(bytes: &[u8]) -> Result<Document, ProjectError> {
    let mlen = u32::from_le_bytes(bytes[20..24].try_into().unwrap()) as usize;
    if mlen > MAX_MANIFEST {
        return Err(bad("manifest length is implausible"));
    }
    let end = 24usize.checked_add(mlen).ok_or_else(|| bad("bad manifest length"))?;
    if bytes.len() < end + 4 {
        return Err(bad("file is truncated"));
    }
    let json = &bytes[24..end];
    if crc32fast::hash(json) != u32::from_le_bytes(bytes[end..end + 4].try_into().unwrap()) {
        return Err(bad("manifest checksum mismatch"));
    }
    let blob = &bytes[end + 4..];
    let m: Manifest = serde_json::from_slice(json).map_err(|e| bad(format!("manifest: {e}")))?;
    if m.format != FORMAT_NAME || !(2..=VERSION).contains(&m.format_version) {
        return Err(bad("manifest format identifier mismatch"));
    }
    let t = &m.terrain;
    if t.height_units != "studs" || t.sample_convention != "cell-centre" || t.raster_order != ORDER {
        return Err(bad("unsupported units, sample convention or raster order"));
    }
    let spec = TerrainSpec { columns: t.columns, rows: t.rows, spacing: t.spacing_studs, origin: t.origin_studs };
    spec.validate().map_err(ProjectError::Invalid)?;
    if m.layers.len() > MAX_LAYERS {
        return Err(bad(format!("more than {MAX_LAYERS} layers")));
    }
    let n = spec.sample_count();
    let mut furthest = 0u64;
    let mut f32r = |c: &ChunkRef, what: &str, finite_heights: bool| -> Result<TiledRaster<f32>, ProjectError> {
        if c.kind != "f32" {
            return Err(bad(format!("{what}: expected f32 raster")));
        }
        if let Some(v) = c.constant {
            let v = v as f32;
            if !v.is_finite() {
                return Err(bad(format!("{what}: non-finite constant")));
            }
            return Ok(TiledRaster::new(spec.columns, spec.rows, v));
        }
        let data = chunk(blob, c, n as u64 * 4, what)?;
        furthest = furthest.max(c.offset + c.length);
        let vals: Vec<f32> = data.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect();
        for (k, v) in vals.iter().enumerate() {
            if finite_heights {
                check_height(k, *v).map_err(ProjectError::Invalid)?;
            } else if !v.is_finite() {
                return Err(bad(format!("{what}: non-finite value at sample {k}")));
            }
        }
        Ok(TiledRaster::from_slice(spec.columns, spec.rows, &vals))
    };
    let base = f32r(&m.base, "base", true)?;
    let mut layers = Vec::with_capacity(m.layers.len());
    for l in &m.layers {
        if !(l.opacity.is_finite() && (0.0..=1.0).contains(&l.opacity)) {
            return Err(bad(format!("layer '{}' has invalid opacity", l.name)));
        }
        layers.push(Layer {
            id: l.id,
            name: l.name.clone(),
            visible: l.visible,
            opacity: l.opacity,
            mode: l.mode,
            delta: f32r(&l.delta, "layer delta", true)?,
            mask: match &l.mask {
                Some(c) => Some(f32r(c, "layer mask", false)?),
                None => None,
            },
            source: l.source.clone(),
        });
    }
    let protect = f32r(&m.protect, "protection mask", false)?;
    let selection = f32r(&m.selection, "selection", false)?;
    if m.named_masks.len() > astraeus_core::document::MAX_NAMED_MASKS {
        return Err(bad("too many saved masks"));
    }
    let mut named_masks = Vec::with_capacity(m.named_masks.len());
    for e in &m.named_masks {
        let values = f32r(&e.values, "saved mask", false)?;
        named_masks.push(astraeus_core::document::NamedMask { id: e.id, name: e.name.chars().take(80).collect(), values });
    }
    let material_paint = {
        let c = &m.material_paint;
        if c.kind != "u8" {
            return Err(bad("material raster: expected u8"));
        }
        match c.constant {
            Some(v) => TiledRaster::new(spec.columns, spec.rows, v as u8),
            None => {
                let data = chunk(blob, c, n as u64, "material raster")?;
                furthest = furthest.max(c.offset + c.length);
                if data.iter().any(|v| *v != astraeus_core::material::NO_OVERRIDE && Material::from_index(*v).is_none()) {
                    return Err(bad("material raster holds unknown material indices"));
                }
                TiledRaster::from_slice(spec.columns, spec.rows, data)
            }
        }
    };
    // [wave2:B] begin vegetation masks and layers
    let mut veg_masks = std::collections::BTreeMap::new();
    if m.veg_masks.len() > astraeus_core::vegetation::MAX_MASKS || m.vegetation.len() > astraeus_core::vegetation::MAX_LAYERS {
        return Err(bad("too many vegetation layers or masks"));
    }
    for (id, c) in &m.veg_masks {
        if !astraeus_core::vegetation::valid_mask_payload(id) || c.kind != "u8" {
            return Err(bad(format!("vegetation mask '{id}' is invalid")));
        }
        let r = match c.constant {
            Some(v) => TiledRaster::new(spec.columns, spec.rows, v as u8),
            None => {
                let data = chunk(blob, c, n as u64, "vegetation mask")?;
                furthest = furthest.max(c.offset + c.length);
                TiledRaster::from_slice(spec.columns, spec.rows, data)
            }
        };
        veg_masks.insert(id.clone(), r);
    }
    for l in &m.vegetation {
        l.validate().map_err(|e| bad(format!("vegetation layer '{}': {e}", l.name)))?;
    }
    // [wave2:B] end
    if furthest != blob.len() as u64 {
        return Err(bad("unexpected trailing or missing data"));
    }
    let mut ids: Vec<u64> = layers
        .iter()
        .map(|l| l.id)
        .chain(m.splines.iter().map(|s| s.id))
        .chain(m.meshes.iter().map(|o| o.id))
        .chain(m.lakes.iter().map(|l| l.id))
        .chain(m.waterfalls.iter().map(|w| w.id))
        .chain(m.markers.iter().map(|k| k.id))
        .chain(named_masks.iter().map(|n| n.id))
        .collect();
    ids.sort();
    if ids.windows(2).any(|w| w[0] == w[1]) || ids.last().is_some_and(|&mx| mx >= m.next_id) {
        return Err(bad("object identifiers are inconsistent"));
    }
    if m.splines.len() > astraeus_core::spline::MAX_SPLINES {
        return Err(bad("too many splines"));
    }
    let mut uuids: Vec<&str> = m.splines.iter().map(|s| s.uuid.as_str()).collect();
    uuids.sort();
    if uuids.windows(2).any(|w| w[0] == w[1]) {
        return Err(bad("spline identities are not unique"));
    }
    for s in &m.splines {
        s.validate().map_err(|e| bad(format!("spline '{}': {e}", s.name)))?;
    }
    let mut m = m;
    for o in &mut m.meshes {
        if o.position.iter().chain(&o.rotation_deg).chain(&o.scale).any(|v| !v.is_finite()) {
            return Err(bad(format!("mesh '{}' has a non-finite transform", o.name)));
        }
        o.migrate();
    }
    let mut ouuids: Vec<&str> = m.meshes.iter().map(|o| o.uuid.as_str()).collect();
    ouuids.sort();
    if ouuids.windows(2).any(|w| w[0] == w[1]) {
        return Err(bad("object identities are not unique"));
    }
    for l in &m.lakes {
        l.validate().map_err(|e| bad(format!("lake '{}': {e}", l.name)))?;
    }
    for w in &m.waterfalls {
        w.validate().map_err(|e| bad(format!("waterfall '{}': {e}", w.name)))?;
    }
    if m.markers.len() > astraeus_core::markers::MAX_MARKERS {
        return Err(bad("too many markers"));
    }
    for k in &m.markers {
        k.validate().map_err(|e| bad(format!("marker '{}': {e}", k.name)))?;
    }
    let mut kuuids: Vec<&str> = m.markers.iter().map(|k| k.uuid.as_str()).collect();
    kuuids.sort();
    if kuuids.windows(2).any(|w| w[0] == w[1]) {
        return Err(bad("marker identities are not unique"));
    }
    if m.water_level.is_some_and(|w| !w.is_finite()) {
        return Err(bad("water level is not finite"));
    }
    if m.material_gradient.len() > astraeus_core::material::MAX_GRADIENT_STOPS {
        return Err(bad("too many height gradient stops"));
    }
    let mut material_gradient = m.material_gradient;
    astraeus_core::material::tidy_gradient(&mut material_gradient);
    let mut roblox_settings = m.roblox_settings;
    if let Some(r) = &mut roblox_settings {
        if r.material_slots.len() > astraeus_core::material::MAX_MATERIAL_SLOTS {
            return Err(bad("too many material slots"));
        }
        r.material_slots = std::mem::take(&mut r.material_slots).into_iter().map(|s| s.sanitized()).collect();
    }
    let active_layer = if layers.iter().any(|l| l.id == m.active_layer) { m.active_layer } else { layers.last().map_or(0, |l| l.id) };
    Ok(Document {
        spec,
        base,
        layers,
        active_layer,
        splines: m.splines,
        protect,
        selection,
        selection_active: m.selection_active,
        material_paint,
        material_rules: m.material_rules,
        default_material: m.default_material,
        meshes: m.meshes,
        water_level: m.water_level,
        next_id: m.next_id,
        project_id: if m.project_id.is_empty() { astraeus_core::document::new_project_id() } else { m.project_id },
        export_revision: m.export_revision,
        imports: m.imports,
        // [wave2:B] begin
        vegetation: m.vegetation,
        veg_masks,
        // [wave2:B] end
        ocean_coverage: m.ocean_coverage,
        lakes: m.lakes,
        waterfalls: m.waterfalls,
        roblox_settings,
        markers: m.markers,
        named_masks,
        material_gradient,
        snow_line: m.snow_line.and_then(astraeus_core::material::SnowLine::sanitized),
        tree_line: m.tree_line.filter(|t| t.is_finite()),
        camera_bookmarks: m.camera_bookmarks.into_iter().filter_map(astraeus_core::document::CameraBookmark::sanitized).take(astraeus_core::document::MAX_CAMERA_BOOKMARKS).collect(),
        flythrough: m.flythrough.into_iter().filter_map(astraeus_core::document::CameraBookmark::sanitized).take(astraeus_core::document::MAX_CAMERA_BOOKMARKS).collect(),
        flythrough_seconds: if m.flythrough_seconds.is_finite() { m.flythrough_seconds.clamp(1.0, 600.0) } else { 10.0 },
        notes: m.notes.chars().take(astraeus_core::document::MAX_NOTES_CHARS).collect(),
        tags: astraeus_core::document::clean_tags(m.tags),
    })
}

fn chunk<'a>(blob: &'a [u8], c: &ChunkRef, expected: u64, what: &str) -> Result<&'a [u8], ProjectError> {
    if c.length != expected {
        return Err(bad(format!("{what}: length does not match dimensions")));
    }
    let end = c.offset.checked_add(c.length).ok_or_else(|| bad("chunk range overflow"))?;
    if end > blob.len() as u64 {
        return Err(bad(format!("{what}: data is truncated")));
    }
    let data = &blob[c.offset as usize..end as usize];
    if crc32fast::hash(data) != c.crc32 {
        return Err(bad(format!("{what}: checksum mismatch")));
    }
    Ok(data)
}

pub fn load_document(path: &Path) -> Result<(Document, u32), ProjectError> {
    let len = std::fs::metadata(path)?.len();
    let cap = MAX_MANIFEST as u64 + 64 + MAX_SAMPLES_PER_AXIS as u64 * MAX_SAMPLES_PER_AXIS as u64 * 4 * (MAX_LAYERS as u64 * 2 + 4);
    if len > cap {
        return Err(bad("file is larger than any valid project"));
    }
    decode_document(&std::fs::read(path)?)
}

/// Safe save: temporary sibling, re-read and fully decoded, then renamed over `path`.
pub fn save_document(path: &Path, doc: &Document) -> Result<(), ProjectError> {
    let bytes = encode_document(doc);
    save_bytes_atomically(path, &bytes, |b| decode_document(b).map(|_| ()))
}

/// Base heights as a contiguous heightfield (used by migrations and tests).
pub fn base_heights(doc: &Document) -> Heightfield {
    Heightfield::from_raw(doc.spec, doc.base.to_vec()).expect("document base is valid")
}

#[cfg(test)]
mod tests {
    use super::*;
    use astraeus_core::document::LayerSource;
    use astraeus_core::heightfield::asymmetric_fixture;
    use astraeus_core::spline::{ControlPoint, SplineKind};
    use astraeus_core::{BrushSettings, DabOp, Rect, Stroke, StrokeKind};

    #[test]
    fn project_over_free_limits_opens_and_saves_unchanged() {
        // 600 × 600 samples, 5 layers, 3 splines: over every Free limit. Loading and saving never consult the edition.
        let mut d = Document::from_base(&asymmetric_fixture(TerrainSpec::from_footprint(2400.0, 2400.0, 4.0).unwrap()).unwrap());
        for n in 0..4 {
            let id = d.add_layer(&format!("L{n}"), LayerSource::Sculpt, None);
            d.layer_mut(id).unwrap().delta.set(n, n, n as f32 + 0.5);
        }
        for n in 0..3 {
            let id = d.alloc_id();
            d.splines.push(Spline::new(id, SplineKind::River, format!("R{n}"), ControlPoint::new(n as f32 * 10.0, 0.0, 5.0)));
        }
        assert!(astraeus_core::Edition::Free.check_document(&d).is_err());
        let bytes = encode_document(&d);
        let (back, _) = decode_document(&bytes).unwrap();
        assert_eq!((back.spec.columns, back.layers.len(), back.splines.len()), (600, 5, 3), "nothing dropped on open");
        assert_eq!(encode_document(&back), bytes, "saving again writes the same bytes");
    }

    fn rich_doc() -> Document {
        let mut d = Document::from_base(&asymmetric_fixture(TerrainSpec::from_footprint(256.0, 192.0, 4.0).unwrap()).unwrap());
        let mut c = d.composite();
        let layer = d.active_layer;
        let mut st = Stroke::begin(&d, StrokeKind::Height { op: DabOp::Raise { sign: 1.0 }, layer }, BrushSettings::default(), 0.0, 0.0, 0.0).unwrap();
        st.add_sample(&mut d, &mut c, 40.0, 10.0, 0.5, &[]);
        let id = d.add_layer("Second", LayerSource::Sculpt, Some(layer));
        let l = d.layer_mut(id).unwrap();
        l.opacity = 0.37;
        l.mask = Some(TiledRaster::new(64, 48, 0.25));
        l.delta.set(3, 4, 1.0 / 3.0);
        d.protect.update_rect(Rect { x0: 0, y0: 0, x1: 10, y1: 10 }, |_, _, v| *v = 0.75);
        d.selection_active = true;
        d.selection.set(20, 20, 1.0);
        d.material_paint.set(5, 6, Material::Snow.index());
        d.material_rules.push(MaterialRule { min_slope_deg: 30.0, ..MaterialRule::new(Material::Rock) });
        let sid = d.alloc_id();
        let mut road = Spline::new(sid, SplineKind::Road, "Road", ControlPoint::new(-50.0, 0.0, 20.0));
        road.points.push(ControlPoint { width: Some(9.0), handle_in: Some([-5.0, 0.0, 2.0]), ..ControlPoint::new(50.0, 10.0, 25.0) });
        road.material = Some(Material::Asphalt);
        road.settings.extra.insert("future".into(), serde_json::json!(1));
        d.splines.push(road);
        let mid = d.alloc_id();
        let mut rock = MeshObject::new(mid, "Rock", "C:/models/rock.obj", [1.0, 2.0, 3.0]);
        rock.rotation_deg = [0.0, 45.0, 0.0];
        rock.roblox_asset_id = Some("123456".into());
        rock.layer = "props".into();
        rock.tags = vec!["stone".into()];
        d.meshes.push(rock);
        let lid = d.alloc_id();
        d.lakes.push(astraeus_core::water::Lake::new(lid, "Lake", [0.0, 0.0], 30.0));
        let wid = d.alloc_id();
        d.waterfalls.push(astraeus_core::water::Waterfall { id: wid, uuid: "wf-1".into(), name: "Falls".into(), position: [1.0, 2.0, 3.0], top: 9.0, bottom: 2.0, width: 4.0, spline: None, metadata: Default::default() });
        let slot = astraeus_core::material::MaterialSlot { normal_map: Some(42), ..astraeus_core::material::MaterialSlot::new("Moss", Material::Grass, [0.2, 0.5, 0.1]) };
        d.roblox_settings = Some(astraeus_core::water::RobloxSettings { material_slots: vec![slot], ..Default::default() });
        d.ocean_coverage = astraeus_core::water::OceanCoverage::Footprint;
        let r = &mut d.splines[0];
        r.points[0].mode = astraeus_core::spline::PointMode::Corner;
        r.points[1].depth = Some(2.0);
        r.points[1].tangent = None;
        r.edge = 3.0;
        r.edge_material = Some(Material::Ground);
        d.water_level = Some(12.5);
        d.snow_line = Some(astraeus_core::material::SnowLine::new(90.0));
        d.tree_line = Some(70.0);
        d.camera_bookmarks.push(astraeus_core::document::CameraBookmark { name: "Harbour".into(), target: [10.0, 20.0, -30.0], yaw: 0.5, pitch: 0.4, distance: 250.0, ortho: false });
        d.flythrough = d.camera_bookmarks.clone();
        d.flythrough_seconds = 24.0;
        d.notes = "Spawn on the east beach.\nRoads still rough.".into();
        d.tags = vec!["island".into(), "WIP".into()];
        d.material_gradient = vec![astraeus_core::material::GradientStop { height: 0.0, material: Material::Sand }, astraeus_core::material::GradientStop { height: 30.0, material: Material::Rock }];
        d.imports.push(astraeus_core::document::ImportRecord {
            id: 99,
            source_path: "C:/maps/dem.tif".into(),
            file_name: "dem.tif".into(),
            file_bytes: 1234,
            file_crc32: 0xDEADBEEF,
            format: "TIFF".into(),
            sample_type: "float 32-bit".into(),
            source_size: [64, 48],
            licence: "SRTM 1 Arc-Second, public domain (USGS)".into(),
            target: "layer 3".into(),
            settings_json: "{}".into(),
            summary: "test".into(),
        });
        let kid = d.alloc_id();
        d.markers.push(astraeus_core::markers::Marker::new(kid, astraeus_core::markers::MarkerKind::Spawn, "Spawn 1", [4.0, 12.0, -8.0]));
        d
    }

    #[test]
    fn version_5_projects_migrate_to_6_without_markers() {
        let d = rich_doc();
        let good = encode_document(&d);
        let mlen = u32::from_le_bytes(good[20..24].try_into().unwrap()) as usize;
        let mut m: serde_json::Value = serde_json::from_slice(&good[24..24 + mlen]).unwrap();
        m["format_version"] = 5.into();
        m.as_object_mut().unwrap().remove("markers");
        m.as_object_mut().unwrap().remove("named_masks");
        let json = serde_json::to_vec_pretty(&m).unwrap();
        let mut v5 = good[..16].to_vec();
        v5.extend_from_slice(&5u32.to_le_bytes());
        v5.extend_from_slice(&(json.len() as u32).to_le_bytes());
        v5.extend_from_slice(&json);
        v5.extend_from_slice(&crc32fast::hash(&json).to_le_bytes());
        v5.extend_from_slice(&good[24 + mlen + 4..]);
        let (e, v) = decode_document(&v5).ok().unwrap();
        assert_eq!((v, e.markers.len()), (5, 0));
        assert_eq!(bits(&e), bits(&d), "geometry unchanged");
        let (f, v) = decode_document(&encode_document(&e)).ok().unwrap();
        assert_eq!((v, f.markers.len()), (6, 0));
        // A duplicate marker identity is refused, not silently merged.
        let mut dup = rich_doc();
        let mut k = dup.markers[0].clone();
        k.id = dup.alloc_id();
        dup.markers.push(k);
        assert!(decode_document(&encode_document(&dup)).is_err());
    }

    fn bits(d: &Document) -> Vec<u32> {
        d.composite().heights().iter().map(|v| v.to_bits()).collect()
    }

    #[test]
    fn v2_round_trip_preserves_everything() {
        let mut d = rich_doc();
        d.save_selection_as("North field").unwrap(); // format 6 only: the older-version helpers start without it
        let (e, v) = decode_document(&encode_document(&d)).ok().unwrap();
        assert_eq!(v, VERSION);
        assert_eq!(d.markers, e.markers);
        assert_eq!(d.material_gradient, e.material_gradient);
        assert_eq!((d.snow_line, d.tree_line), (e.snow_line, e.tree_line));
        assert_eq!(d.camera_bookmarks, e.camera_bookmarks);
        assert_eq!((&d.flythrough, d.flythrough_seconds), (&e.flythrough, e.flythrough_seconds));
        assert_eq!((&d.notes, &d.tags), (&e.notes, &e.tags));
        assert_eq!(d.named_masks.iter().map(|m| (m.id, m.name.clone(), m.values.to_vec())).collect::<Vec<_>>(), e.named_masks.iter().map(|m| (m.id, m.name.clone(), m.values.to_vec())).collect::<Vec<_>>());
        assert_eq!((d.project_id.clone(), d.imports.clone()), (e.project_id.clone(), e.imports.clone()));
        assert_eq!(bits(&d), bits(&e));
        assert_eq!(d.base.to_vec(), e.base.to_vec());
        assert_eq!(d.layers.len(), e.layers.len());
        for (a, b) in d.layers.iter().zip(&e.layers) {
            assert_eq!((a.id, &a.name, a.visible, a.opacity, a.mode), (b.id, &b.name, b.visible, b.opacity, b.mode));
            assert_eq!(a.delta.to_vec().iter().map(|v| v.to_bits()).collect::<Vec<_>>(), b.delta.to_vec().iter().map(|v| v.to_bits()).collect::<Vec<_>>());
            assert_eq!(a.mask.as_ref().map(|m| m.to_vec()), b.mask.as_ref().map(|m| m.to_vec()));
        }
        assert_eq!(d.protect.to_vec(), e.protect.to_vec());
        assert_eq!(d.selection.to_vec(), e.selection.to_vec());
        assert_eq!(d.material_paint.to_vec(), e.material_paint.to_vec());
        assert_eq!(d.material_rules, e.material_rules);
        assert_eq!(d.splines, e.splines);
        assert_eq!(d.meshes, e.meshes);
        assert_eq!((d.water_level, d.selection_active, d.active_layer, d.next_id), (e.water_level, e.selection_active, e.active_layer, e.next_id));
        assert_eq!((&d.lakes, &d.waterfalls, &d.roblox_settings, d.ocean_coverage), (&e.lakes, &e.waterfalls, &e.roblox_settings, e.ocean_coverage));
    }

    /// A version 4 file as the 0.4 writer produced it: no 1.2 fields anywhere.
    fn as_v4(doc: &Document) -> Vec<u8> {
        let good = encode_document(doc);
        let mlen = u32::from_le_bytes(good[20..24].try_into().unwrap()) as usize;
        let mut m: serde_json::Value = serde_json::from_slice(&good[24..24 + mlen]).unwrap();
        m["format_version"] = 4.into();
        for k in ["ocean_coverage", "lakes", "waterfalls", "roblox_settings", "markers"] {
            m.as_object_mut().unwrap().remove(k);
        }
        for o in m["meshes"].as_array_mut().unwrap() {
            let o = o.as_object_mut().unwrap();
            o.retain(|k, _| ["id", "name", "path", "position", "rotation_deg", "scale", "visible"].contains(&k.as_str()));
        }
        for sp in m["splines"].as_array_mut().unwrap() {
            let sp = sp.as_object_mut().unwrap();
            for k in ["edge", "edge_material", "source"] {
                sp.remove(k);
            }
            for p in sp["points"].as_array_mut().unwrap() {
                let p = p.as_object_mut().unwrap();
                for k in ["mode", "tangent", "depth", "height"] {
                    p.remove(k);
                }
            }
        }
        let json = serde_json::to_vec_pretty(&m).unwrap();
        let mut out = good[..16].to_vec();
        out.extend_from_slice(&4u32.to_le_bytes());
        out.extend_from_slice(&(json.len() as u32).to_le_bytes());
        out.extend_from_slice(&json);
        out.extend_from_slice(&crc32fast::hash(&json).to_le_bytes());
        out.extend_from_slice(&good[24 + mlen + 4..]);
        out
    }

    #[test]
    fn version_4_projects_migrate_to_5_with_unchanged_geometry() {
        let mut d = rich_doc();
        d.lakes.clear();
        d.waterfalls.clear();
        d.roblox_settings = None;
        let r = &mut d.splines[0];
        r.edge = 0.0;
        r.edge_material = None;
        for p in &mut r.points {
            (p.mode, p.depth, p.height, p.tangent) = (astraeus_core::spline::PointMode::Smooth, None, None, None);
        }
        let (e, v) = decode_document(&as_v4(&d)).ok().unwrap();
        assert_eq!(v, 4);
        assert!(e.splines[0].points.iter().all(|p| p.tangent.is_none()), "v4 points stay 1.1 legacy points");
        assert_eq!(e.splines[0].polyline(), d.splines[0].polyline());
        assert_eq!(bits(&e), bits(&d), "composite bit-identical after migration");
        assert_eq!(e.meshes[0].uuid, e.meshes[0].id.to_string(), "object uuid = id (§9.2)");
        assert_eq!((e.meshes[0].layer.as_str(), e.meshes[0].roblox_asset_id.as_deref()), ("default", None));
        assert_eq!(e.ocean_coverage, astraeus_core::water::OceanCoverage::Mask);
        let (f, v) = decode_document(&encode_document(&e)).ok().unwrap();
        assert_eq!((v, &f.meshes, &f.splines), (VERSION, &e.meshes, &e.splines));
    }

    /// Rewrites a freshly encoded project as the previous (version 3) writer produced it:
    /// splines as `Road(..)` / `River(..)` with only the old fields.
    fn as_v3(doc: &Document) -> Vec<u8> {
        let good = encode_document(doc);
        let mlen = u32::from_le_bytes(good[20..24].try_into().unwrap()) as usize;
        let mut m: serde_json::Value = serde_json::from_slice(&good[24..24 + mlen]).unwrap();
        m["format_version"] = 3.into();
        m["splines"] = serde_json::json!([
            { "id": 8, "name": "Road 1", "kind": { "Road": { "width": 18.0, "shoulder": 10.0, "max_grade_pct": 9.0, "min_radius": 33.0 } },
              "points": [{ "x": -50.0, "z": 0.0, "y": 20.0 }, { "x": 50.0, "z": 10.0, "y": 25.0 }], "enabled": true },
            { "id": 9, "name": "River 1", "kind": { "River": { "width": 24.0, "depth": 6.0, "bank": 16.0 } },
              "points": [{ "x": 0.0, "z": -50.0, "y": 30.0 }, { "x": 0.0, "z": 50.0, "y": 20.0 }], "enabled": false }
        ]);
        m["next_id"] = 100.into();
        let json = serde_json::to_vec_pretty(&m).unwrap();
        let mut out = good[..16].to_vec();
        out.extend_from_slice(&3u32.to_le_bytes());
        out.extend_from_slice(&(json.len() as u32).to_le_bytes());
        out.extend_from_slice(&json);
        out.extend_from_slice(&crc32fast::hash(&json).to_le_bytes());
        out.extend_from_slice(&good[24 + mlen + 4..]);
        out
    }

    #[test]
    fn version_3_projects_with_road_and_river_splines_still_load() {
        let mut d = rich_doc();
        d.splines.clear();
        let (e, v) = decode_document(&as_v3(&d)).ok().expect("v3 project loads");
        assert_eq!(v, 3);
        let (road, river) = (&e.splines[0], &e.splines[1]);
        assert_eq!((road.kind, road.width, road.falloff, road.settings.max_grade_pct, road.settings.min_radius), (SplineKind::Road, 18.0, 10.0, 9.0, 33.0));
        assert_eq!((river.kind, river.width, river.depth, river.falloff, river.enabled), (SplineKind::River, 24.0, 6.0, 16.0, false));
        assert_eq!((road.uuid.as_str(), river.uuid.as_str()), ("8", "9"), "migrated identity matches the old spline:<id> export id");
        assert_eq!(road.points.len(), 2);
        // Saving migrates to the current version, and the result is stable.
        let (f, v) = decode_document(&encode_document(&e)).ok().unwrap();
        assert_eq!(v, VERSION);
        assert_eq!(f.splines, e.splines);
        assert_eq!(bits(&f), bits(&e));
    }

    #[test]
    fn v1_files_migrate() {
        let h = asymmetric_fixture(TerrainSpec::from_footprint(64.0, 32.0, 4.0).unwrap()).unwrap();
        let (d, v) = decode_document(&format::encode_project(&h)).ok().unwrap();
        assert_eq!(v, 1);
        assert_eq!(d.composite().heights(), h.heights());
        assert_eq!(d.layers.len(), 1);
    }

    #[test]
    fn v2_rejects_corruption() {
        let good = encode_document(&rich_doc());
        let mlen = u32::from_le_bytes(good[20..24].try_into().unwrap()) as usize;
        let mut cases: Vec<(&str, Vec<u8>)> = vec![
            ("truncated", good[..good.len() - 3].to_vec()),
            ("trailing", [good.clone(), vec![1]].concat()),
            ("header only", good[..30].to_vec()),
        ];
        for (name, at) in [("manifest", 60usize), ("manifest crc", 24 + mlen), ("blob", good.len() - 9), ("blob start", 28 + mlen)] {
            let mut b = good.clone();
            b[at] ^= 0x22;
            cases.push((name, b));
        }
        let mut v3 = good.clone();
        v3[16] = VERSION as u8 + 1;
        cases.push(("future version", v3));
        for (name, b) in cases {
            assert!(decode_document(&b).is_err(), "{name} accepted");
        }
    }

    #[test]
    fn failed_v2_save_keeps_previous() {
        let dir = std::env::temp_dir().join(format!("astraeus-v2-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("keep.astraeus");
        let d = rich_doc();
        save_document(&p, &d).unwrap();
        let before = std::fs::read(&p).unwrap();
        let mut bad_bytes = encode_document(&d);
        let n = bad_bytes.len();
        bad_bytes[n - 2] ^= 1;
        assert!(save_bytes_atomically(&p, &bad_bytes, |b| decode_document(b).map(|_| ())).is_err());
        assert_eq!(std::fs::read(&p).unwrap(), before);
        let (e, _) = load_document(&p).ok().unwrap();
        assert_eq!(bits(&e), bits(&d));
    }
}
