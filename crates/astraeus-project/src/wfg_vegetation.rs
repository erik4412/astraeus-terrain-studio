//! `vegetation.scatter` v1 components and `mask.*` payloads (schema 1.2 §10.1).
//! The component `params` is exactly the serde form of [`VegetationLayer`].

use std::collections::BTreeMap;

use astraeus_core::spline::SampleF32;
use astraeus_core::vegetation::place::{Chunked, PlaceCtx, VegSpline};
use astraeus_core::vegetation::sample::Grid;
use astraeus_core::vegetation::{self, VegetationLayer, valid_mask_payload};
use astraeus_core::water::{self, Lake, Ocean, OceanCoverage};
use astraeus_core::{Document, TerrainSpec};
use serde_json::json;

use crate::wfg::{AssetRef, Compatibility, Component, ExportCtx, ExtraPayload, Package, fingerprint_value};

pub const TYPE: &str = "vegetation.scatter";
pub const VERSION: u32 = 1;

/// Layers that will be exported, normalised, in document order; invalid ones and those past a
/// package-wide limit are left out (see [`export_warnings`]).
fn exportable(doc: &Document) -> Vec<VegetationLayer> {
    let mut out: Vec<VegetationLayer> = vec![];
    let mut budget = 0u64;
    for l in &doc.vegetation {
        let mut l = l.clone();
        l.normalize();
        if l.validate().is_err() || out.len() >= vegetation::MAX_LAYERS || budget + l.budget as u64 > vegetation::MAX_BUDGET_PACKAGE {
            continue;
        }
        budget += l.budget as u64;
        out.push(l);
    }
    out
}

/// Why layers are left out of the export (shown in the export preview and the vegetation panel).
pub fn export_warnings(doc: &Document) -> Vec<String> {
    let kept: Vec<String> = exportable(doc).into_iter().map(|l| l.uuid).collect();
    let mut w = vec![];
    for l in &doc.vegetation {
        if kept.contains(&l.uuid) {
            continue;
        }
        let mut n = l.clone();
        n.normalize();
        w.push(match n.validate() {
            Err(e) => format!("Vegetation layer '{}' not exported: {e}", l.name),
            Ok(()) => format!("Vegetation layer '{}' not exported: package limit of {} layers / {} budget reached", l.name, vegetation::MAX_LAYERS, vegetation::MAX_BUDGET_PACKAGE),
        });
    }
    w
}

/// One component per exportable layer, and the referenced masks as `mask.u8` payloads
/// (a referenced mask the document lacks is written as all zero, which is how placement reads it).
pub fn export_components(doc: &Document, ctx: &ExportCtx) -> (Vec<Component>, Vec<ExtraPayload>) {
    let layers = exportable(doc);
    let n = ctx.spec.sample_count();
    let mut payloads: Vec<ExtraPayload> = vec![];
    let mut comps = vec![];
    for l in layers {
        let refs = l.mask_refs();
        for id in &refs {
            if payloads.iter().any(|p| &p.id == id) || payloads.len() >= vegetation::MAX_MASKS {
                continue;
            }
            let bytes = doc.veg_masks.get(id).map_or_else(|| vec![0u8; n], |m| m.to_vec());
            payloads.push(ExtraPayload {
                id: id.clone(),
                kind: "mask.u8".into(),
                encoding: "u8 row-major; value/255; nearest-sample lookup".into(),
                dims: [ctx.spec.columns, ctx.spec.rows],
                bytes,
                extra: json!({}),
            });
        }
        let assets = l
            .species
            .iter()
            .filter(|s| s.roblox_asset_id.is_some() || s.source_file.is_some())
            .map(|s| AssetRef { kind: "vegetation/model".into(), file_name: s.source_file.clone(), file_crc32: None, roblox_asset_id: s.roblox_asset_id.clone() })
            .collect();
        let mut c = Component {
            id: format!("vegetation:{}", l.uuid),
            type_: TYPE.into(),
            version: VERSION,
            required: false,
            name: l.name.clone(),
            transform: None,
            params: serde_json::to_value(&l).expect("layer serialises"),
            payloads: refs,
            assets,
            dependencies: vec!["terrain.height".into(), "terrain.materials".into()],
            import: if l.enabled { "generate" } else { "metadata_only" }.into(),
            ownership: "package".into(),
            status: Compatibility::Converted,
            fingerprint: String::new(),
        };
        c.fingerprint = fingerprint_value(&serde_json::to_value(&c).expect("component serialises"));
        comps.push(c);
    }
    (comps, payloads)
}

fn read_one(p: &Package, c: &Component) -> Result<VegetationLayer, String> {
    if c.version != VERSION {
        return Err(format!("{} version {} is not supported", c.id, c.version));
    }
    let l: VegetationLayer = serde_json::from_value(c.params.clone()).map_err(|e| format!("{}: {e}", c.id))?;
    if c.id != format!("vegetation:{}", l.uuid) {
        return Err(format!("{}: id does not match uuid {}", c.id, l.uuid));
    }
    l.validate().map_err(|e| format!("{}: {e}", c.id))?;
    let dims = p.manifest.world.samples;
    for m in l.mask_refs() {
        let e = p.manifest.payloads.iter().find(|e| e.id == m).ok_or_else(|| format!("{}: mask payload {m} is missing", c.id))?;
        if !valid_mask_payload(&e.id) || e.dims != dims || e.length != dims[0] as u64 * dims[1] as u64 {
            return Err(format!("{}: mask payload {m} does not match the terrain dims", c.id));
        }
    }
    Ok(l)
}

/// Every `vegetation.scatter` component, whether this reader's type table lists it as known or not.
pub fn read_components(p: &Package) -> Vec<Result<VegetationLayer, String>> {
    let mut out: Vec<Result<VegetationLayer, String>> = p.known.iter().filter(|c| c.type_ == TYPE).map(|c| read_one(p, c)).collect();
    for (id, ty, _, _, raw) in &p.unknown {
        if ty == TYPE {
            out.push(serde_json::from_value::<Component>(raw.clone()).map_err(|e| format!("{id}: {e}")).and_then(|c| read_one(p, &c)));
        }
    }
    if out.len() > vegetation::MAX_LAYERS {
        return vec![Err(format!("{} vegetation layers; the package limit is {}", out.len(), vegetation::MAX_LAYERS))];
    }
    out
}

/// `mask.*` payloads of a package (for re-reading into a document).
pub fn read_masks(p: &Package) -> Vec<(String, Vec<u8>)> {
    p.manifest.payloads.iter().filter(|e| valid_mask_payload(&e.id) && e.kind == "mask.u8").filter_map(|e| Some((e.id.clone(), p.payload(&e.id)?.to_vec()))).collect()
}


/// Placement inputs exactly as WorldForger will see them in the package: the composite heights,
/// the resolved materials after the shoreline bake, `water.bodies`, filling rivers/streams, the
/// enabled splines' f32 polylines and the masks. Owned, so a preview can stage on a worker thread.
pub struct PlaceInputs {
    pub spec: TerrainSpec,
    pub heights: Vec<f32>,
    pub materials: Vec<u8>,
    pub bodies: Option<Vec<u8>>,
    pub lakes: Vec<Lake>,
    pub ocean: Option<(f32, bool)>,
    pub rivers: Vec<Vec<SampleF32>>,
    pub splines: Vec<VegSpline>,
    pub masks: Vec<(String, Vec<u8>)>,
}

impl PlaceInputs {
    /// `heights` = composite (relative to the datum), `materials` = resolved materials, full terrain.
    pub fn from_doc(doc: &Document, heights: &[f32], materials: &[u8]) -> Self {
        let spec = doc.spec;
        let ocean = doc.water_level.map(|w| Ocean { surface: w, coverage: doc.ocean_coverage });
        let mut lakes = doc.lakes.clone();
        let mut mats = materials.to_vec();
        let bodies = (lakes.iter().any(|l| l.enabled) || ocean.is_some_and(|o| o.coverage == OceanCoverage::Mask)).then(|| {
            let (b, _) = water::bodies_raster(&spec, heights, ocean, &mut lakes);
            water::bake_shorelines(&spec, heights, &b, &lakes, &mut mats);
            b
        });
        let rivers = doc
            .splines
            .iter()
            .filter(|s| s.enabled && s.kind.is_water() && s.metadata.get("fill_water").and_then(serde_json::Value::as_bool) != Some(false))
            .map(|s| s.polyline_f32())
            .collect();
        Self {
            spec,
            heights: heights.to_vec(),
            materials: mats,
            bodies,
            lakes,
            ocean: ocean.map(|o| (o.surface, o.coverage == OceanCoverage::Mask)),
            rivers,
            splines: VegSpline::from_splines(&doc.splines),
            masks: doc.veg_masks.iter().map(|(k, v)| (k.clone(), v.to_vec())).collect(),
        }
    }

    /// Runs `f` with a placement context over these inputs.
    pub fn with_ctx<R>(&self, f: impl FnOnce(&PlaceCtx) -> R) -> R {
        let rivers: Vec<&[SampleF32]> = self.rivers.iter().map(Vec::as_slice).collect();
        let chunked: Vec<Chunked> = self.rivers.iter().map(|r| Chunked::new(r)).collect();
        // A river farther than its widest half-width cannot contribute (d > hw), so it is left out
        // of the call; the result equals passing every river.
        let wf = |x: f64, z: f64| {
            let near: Vec<&[SampleF32]> = rivers.iter().zip(&chunked).filter(|(_, c)| c.min_lb(x, z) <= c.max_hw + 1e-6).map(|(r, _)| *r).collect();
            water::column_surface_pl(&self.spec, self.bodies.as_deref(), self.ocean, &self.lakes, &near, x, z)
        };
        let has_water = self.ocean.is_some() || self.bodies.is_some() || !rivers.is_empty();
        let masks: BTreeMap<String, &[u8]> = self.masks.iter().map(|(k, v)| (k.clone(), v.as_slice())).collect();
        let ctx = PlaceCtx::new(Grid::new(&self.spec, &self.heights), &self.materials, masks, self.splines.clone(), has_water.then_some(&wf as _));
        f(&ctx)
    }
}

/// One scatter placement for the Link package (F6): world x/z, y relative to the datum, yaw in degrees, uniform scale,
/// and the index into the category list ("<layer> / <species>").
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScatterPoint {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub yaw_deg: f32,
    pub scale: f32,
    pub category: u32,
}

/// Bytes per `scatter.points` record: 5 × f32 LE (x, y, z, yaw_deg, scale) + u32 LE category.
pub const SCATTER_RECORD: usize = 24;

/// Every enabled, valid vegetation layer's placements at its HIGH tier, exactly as the preview and WorldForger
/// place them (budgets included). Categories are one per species.
pub fn scatter_points(doc: &Document, heights: &[f32], materials: &[u8]) -> (Vec<String>, Vec<ScatterPoint>) {
    let inp = PlaceInputs::from_doc(doc, heights, materials);
    let (mut cats, mut pts) = (Vec::new(), Vec::new());
    inp.with_ctx(|ctx| {
        for (i, l) in doc.vegetation.iter().enumerate() {
            if !l.enabled || l.validate().is_err() {
                continue;
            }
            let base = cats.len() as u32;
            cats.extend(l.species.iter().map(|s| format!("{} / {}", l.name, s.name)));
            for p in astraeus_core::vegetation::place::place_layer(ctx, &doc.vegetation, i, l.tiers.high).values().flatten() {
                pts.push(ScatterPoint { x: p.x as f32, y: p.y as f32, z: p.z as f32, yaw_deg: p.yaw as f32, scale: p.scale as f32, category: base + p.species.saturating_sub(1) });
            }
        }
    });
    (cats, pts)
}

/// The `scatter.points` payload bytes.
pub fn encode_scatter(points: &[ScatterPoint]) -> Vec<u8> {
    let mut b = Vec::with_capacity(points.len() * SCATTER_RECORD);
    for p in points {
        for v in [p.x, p.y, p.z, p.yaw_deg, p.scale] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.extend_from_slice(&p.category.to_le_bytes());
    }
    b
}

pub fn decode_scatter(b: &[u8]) -> Vec<ScatterPoint> {
    b.as_chunks::<SCATTER_RECORD>()
        .0
        .iter()
        .map(|r| {
            let f = |k: usize| f32::from_le_bytes([r[k * 4], r[k * 4 + 1], r[k * 4 + 2], r[k * 4 + 3]]);
            ScatterPoint { x: f(0), y: f(1), z: f(2), yaw_deg: f(3), scale: f(4), category: u32::from_le_bytes([r[20], r[21], r[22], r[23]]) }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use astraeus_core::heightfield::asymmetric_fixture;
    use astraeus_core::tiles::TiledRaster;
    use astraeus_core::vegetation::presets::{Scene, scene};
    use astraeus_core::TerrainSpec;

    fn doc() -> Document {
        let mut d = Document::from_base(&asymmetric_fixture(TerrainSpec::from_footprint(256.0, 192.0, 4.0).unwrap()).unwrap());
        let (mut a, _) = scene(Scene::Meadow, 11);
        let (b, masks) = scene(Scene::ForestGroundCover, 12);
        a.extend(b);
        d.vegetation = a;
        for m in masks {
            let mut r = TiledRaster::new(64, 48, 0u8);
            r.set(10, 10, 200);
            d.veg_masks.insert(m.to_string(), r);
        }
        d
    }

    #[test]
    fn package_round_trip() {
        let d = doc();
        let comp = d.composite();
        let mut mats = vec![];
        d.resolve_materials(&comp, d.spec.full_rect(), &mut mats);
        let plan = crate::wfg::plan(&d, "veg", &comp, &mats);
        let bytes = crate::wfg::encode(&plan);
        let p = crate::wfg::read(&bytes).expect("package reads");
        let layers: Vec<VegetationLayer> = read_components(&p).into_iter().map(|r| r.expect("layer valid")).collect();
        assert_eq!(layers.len(), 4);
        for (a, b) in d.vegetation.iter().zip(&layers) {
            let mut a = a.clone();
            a.normalize();
            assert_eq!(&a, b);
        }
        let masks = read_masks(&p);
        assert_eq!(masks.len(), 1);
        assert_eq!(masks[0].0, "mask.forest");
        assert_eq!(masks[0].1, d.veg_masks["mask.forest"].to_vec());
        let c = p.known.iter().map(|c| c.id.clone()).chain(p.unknown.iter().map(|u| u.0.clone())).filter(|i| i.starts_with("vegetation:")).count();
        assert_eq!(c, 4);
    }

    #[test]
    fn scatter_points_match_the_placement_and_round_trip() {
        let d = doc();
        let comp = d.composite();
        let mut mats = vec![];
        d.resolve_materials(&comp, d.spec.full_rect(), &mut mats);
        let (cats, pts) = scatter_points(&d, comp.heights(), &mats);
        assert_eq!(cats.len(), d.vegetation.iter().map(|l| l.species.len()).sum::<usize>());
        let inp = PlaceInputs::from_doc(&d, comp.heights(), &mats);
        let n: usize = inp.with_ctx(|c| (0..d.vegetation.len()).map(|i| astraeus_core::vegetation::place::place_layer(c, &d.vegetation, i, d.vegetation[i].tiers.high).values().map(Vec::len).sum::<usize>()).sum());
        assert_eq!(pts.len(), n, "one record per placement");
        assert!(!pts.is_empty() && pts.iter().all(|p| (p.category as usize) < cats.len() && p.scale > 0.0));
        assert_eq!(decode_scatter(&encode_scatter(&pts)), pts);
    }

    #[test]
    fn invalid_layers_are_not_exported() {
        let mut d = doc();
        d.vegetation[0].cell_size = 32;
        let comp = d.composite();
        let mut mats = vec![];
        d.resolve_materials(&comp, d.spec.full_rect(), &mut mats);
        let plan = crate::wfg::plan(&d, "veg", &comp, &mats);
        assert_eq!(plan.manifest.components.iter().filter(|c| c["type"] == TYPE).count(), 3);
        assert!(plan.manifest.report.warnings.iter().any(|w| w.contains("cell_size")));
    }

    #[test]
    fn culled_water_equals_full_rule() {
        let mut d = doc();
        d.water_level = Some(3.0);
        let mut r = astraeus_core::Spline::new(1, astraeus_core::SplineKind::River, "r", astraeus_core::ControlPoint::new(-120.0, -90.0, 6.0));
        r.points.push(astraeus_core::ControlPoint::new(0.0, 10.0, 5.0));
        r.points.push(astraeus_core::ControlPoint::new(120.0, 80.0, 4.0));
        r.width = 16.0;
        d.splines.push(r);
        let comp = d.composite();
        let mut mats = vec![];
        d.resolve_materials(&comp, d.spec.full_rect(), &mut mats);
        let inp = PlaceInputs::from_doc(&d, comp.heights(), &mats);
        let rivers: Vec<&[SampleF32]> = inp.rivers.iter().map(Vec::as_slice).collect();
        assert_eq!(rivers.len(), 1);
        let mut wet = 0;
        inp.with_ctx(|c| {
            let f = c.water.unwrap();
            for j in 0..96 {
                for i in 0..128 {
                    let (x, z) = (-128.0 + i as f64 * 2.0 + 0.37, -96.0 + j as f64 * 2.0 + 0.11);
                    let full = water::column_surface_pl(&inp.spec, inp.bodies.as_deref(), inp.ocean, &inp.lakes, &rivers, x, z);
                    assert_eq!(f(x, z), full);
                    wet += full.is_some_and(|w| w > 3.0) as usize;
                }
            }
        });
        assert!(wet > 100, "river channel not exercised");
    }

    #[test]
    fn project_round_trip() {
        let d = doc();
        let (e, _) = crate::project::decode_document(&crate::project::encode_document(&d)).unwrap();
        assert_eq!(e.vegetation, d.vegetation);
        assert_eq!(e.veg_masks.keys().collect::<Vec<_>>(), d.veg_masks.keys().collect::<Vec<_>>());
        assert_eq!(e.veg_masks["mask.forest"].to_vec(), d.veg_masks["mask.forest"].to_vec());
    }
}
