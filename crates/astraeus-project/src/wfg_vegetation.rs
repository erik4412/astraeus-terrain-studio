//! `vegetation.scatter` v1 components and `mask.*` payloads (schema 1.2 §10.1).
//! The component `params` is exactly the serde form of [`VegetationLayer`].

use astraeus_core::Document;
use astraeus_core::vegetation::{self, VegetationLayer, valid_mask_payload};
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
    fn project_round_trip() {
        let d = doc();
        let (e, _) = crate::project::decode_document(&crate::project::encode_document(&d)).unwrap();
        assert_eq!(e.vegetation, d.vegetation);
        assert_eq!(e.veg_masks.keys().collect::<Vec<_>>(), d.veg_masks.keys().collect::<Vec<_>>());
        assert_eq!(e.veg_masks["mask.forest"].to_vec(), d.veg_masks["mask.forest"].to_vec());
    }
}
