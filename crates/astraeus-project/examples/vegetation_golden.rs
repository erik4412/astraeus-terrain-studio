//! Writes `vegetation_golden.json`: golden placements for WorldForger's Luau port of schema
//! §10 (`AstraeusVegetation`), plus the §10.2 anchor vectors and the §8.2 column water surface W
//! at every sample centre.
//!
//! Grid: 64 × 48 samples at 4 studs, origin (−100, 0, −60), so 4 × 3 cells of 64 studs.
//! Inputs are given exactly: heights and polylines are f32 values printed as their exact f64
//! value; materials are palette indices (`palette` = Roblox enum names); masks are u8.
//! Water: ocean surface 2 (coverage "mask", bodies value 255), one lake (index 1, surface 9) and
//! the river spline (fills water). Layers cover every generator and rule; each is run at LOW,
//! MEDIUM, HIGH and CUSTOM 0.3. Per layer: the component params, the staged candidates
//! (steps 1–10: `[cellIndex, k, x, z, h, a, m, avoided]`) and per tier the placements and the
//! §10.9 pfp per cell. Compare integers exactly and doubles with |Δ| ≤ 1e-9.
//!
//! Usage: cargo run -p astraeus-project --example vegetation_golden -- <dir>
//!        cargo run --release -p astraeus-project --example vegetation_golden -- --bench
//!        (placement time for a 2048 × 1536-sample world, every QA preset scene, each tier)

use std::collections::BTreeMap;

use astraeus_core::spline::{ControlPoint, SampleF32, Spline, SplineKind};
use astraeus_core::vegetation::hash::*;
use astraeus_core::vegetation::place::{PlaceCtx, Placement, VegSpline, stage_all};
use astraeus_core::vegetation::sample::Grid;
use astraeus_core::vegetation::*;
use astraeus_core::water::{self, Lake, Ocean, OceanCoverage};
use astraeus_core::{Material, TerrainSpec};
use serde_json::{Value, json};

const COLS: u32 = 64;
const ROWS: u32 = 48;

fn spec() -> TerrainSpec {
    TerrainSpec { columns: COLS, rows: ROWS, spacing: 4.0, origin: [-100.0, 0.0, -60.0] }
}

fn heights() -> Vec<f32> {
    let mut h = Vec::with_capacity((COLS * ROWS) as usize);
    for j in 0..ROWS {
        for i in 0..COLS {
            let (fi, fj) = (i as f32, j as f32);
            let mut v = 10.0 + 6.0 * (fi * 0.21).sin() * (fj * 0.17).cos() + fj * 0.15;
            v -= (8.0 - fi).max(0.0) * 2.0; // low west edge: ocean
            let d = ((fi - 40.0).powi(2) + (fj - 30.0).powi(2)).sqrt();
            v -= 12.0 * (1.0 - d / 7.0).max(0.0); // lake pit
            if (50..56).contains(&i) && (6..14).contains(&j) {
                v += 9.0; // steep block
            }
            h.push(v);
        }
    }
    h
}

fn materials(h: &[f32]) -> Vec<u8> {
    let mut m = Vec::with_capacity(h.len());
    for j in 0..ROWS {
        for i in 0..COLS {
            let v = h[(j * COLS + i) as usize];
            let mat = if v > 16.0 {
                Material::Rock
            } else if v < 4.0 {
                Material::Sand
            } else if i % 16 < 4 {
                Material::LeafyGrass
            } else if j > 38 {
                Material::Ground
            } else {
                Material::Grass
            };
            m.push(mat.index());
        }
    }
    m
}

fn masks() -> (Vec<u8>, Vec<u8>) {
    let mut density = Vec::new();
    let mut forest = Vec::new();
    for j in 0..ROWS {
        for i in 0..COLS {
            density.push(((i * 255) / (COLS - 1)) as u8);
            let inside = (10..40).contains(&i) && (5..30).contains(&j);
            let edge = (9..41).contains(&i) && (4..31).contains(&j);
            forest.push(if inside { 255 } else if edge { 128 } else { 0 });
        }
    }
    (density, forest)
}

fn spline(id: u64, kind: SplineKind, w: f32, pts: &[(f32, f32, f32)]) -> Spline {
    let mut s = Spline::new(id, kind, format!("{kind:?}"), ControlPoint::new(pts[0].0, pts[0].1, pts[0].2));
    s.points = pts.iter().map(|p| ControlPoint::new(p.0, p.1, p.2)).collect();
    s.uuid = format!("00000000-0000-4000-8000-{id:012x}");
    s.width = w;
    s
}

fn uuid(n: u32) -> String {
    format!("00000000-0000-4000-8000-0000000001{n:02}")
}

fn base(n: u32, name: &str, method: Method, density: f64, spacing: f64) -> VegetationLayer {
    let mut l = VegetationLayer::new(name, 1000 + n);
    l.uuid = uuid(n);
    l.priority = n as i32;
    l.placement.method = method;
    l.placement.density = density;
    l.placement.min_spacing = spacing;
    l.species = vec![
        Species::new("A", 3.0, [0.8, 1.2], [1.0, 2.0, 1.0], [0.3, 0.6, 0.2]),
        Species::new("B", 1.0, [1.0, 2.0], [2.0, 4.0, 2.0], [0.5, 0.4, 0.2]),
        Species::new("C", 0.5, [0.5, 0.7], [1.0, 1.0, 1.0], [0.9, 0.9, 0.2]),
    ];
    l.rules.slope_deg = [None, None];
    l
}

fn layers() -> Vec<VegetationLayer> {
    let mut v = vec![];
    // 1 uniform with elevation band and a slope floor
    let mut l = base(1, "uniform elevation slope", Method::Uniform, 6.0, 0.0);
    l.rules.elevation = [Some(6.0), Some(16.0)];
    l.rules.slope_deg = [Some(5.0), Some(40.0)];
    v.push(l);
    // 2 poisson with spacing, material deny, avoiding layer 1 (its own avoidance must not affect layer 14)
    let mut l = base(2, "poisson spacing deny rock avoid 1", Method::Poisson, 20.0, 3.0);
    l.placement.jitter = 0.8;
    l.rules.materials.deny = vec!["Rock".into()];
    l.rules.slope_deg = [Some(0.0), Some(35.0)];
    l.rules.avoid_layers.push(AvoidLayer { layer: uuid(1), distance: 2.0 });
    v.push(l);
    // 3 clusters, tier overrides
    let mut l = base(3, "clusters tiers override", Method::Clusters, 10.0, 1.0);
    l.placement.clusters = Clusters { radius: 8.0, size: 6.0 };
    l.tiers = TierFactors { low: 0.1, medium: 0.4, high: 0.9 };
    v.push(l);
    // 4 patches × painted density × two distance rules (multiplier order)
    let mut l = base(4, "patches painted distance", Method::Patches, 30.0, 1.0);
    l.placement.patches = Patches { size: 48.0, coverage: 0.55, softness: 0.3 };
    l.rules.masks.density = Some("mask.density".into());
    l.rules.distance.push(DistanceRule { target: "road".into(), splines: None, measure: Measure::Edge, min: Some(2.0), max: None, fade: 3.0 });
    l.rules.distance.push(DistanceRule { target: "river".into(), splines: None, measure: Measure::Centre, min: None, max: Some(60.0), fade: 10.0 });
    v.push(l);
    // 5 along road, both sides, spacing
    let mut l = base(5, "along road both", Method::AlongSpline, 30.0, 1.5);
    l.placement.along_spline = AlongSpline { kinds: vec!["road".into()], splines: None, offset: [1.0, 6.0], sides: Sides::Both };
    v.push(l);
    // 6 along road, left only, uuid filter
    let mut l = base(6, "along road left", Method::AlongSpline, 10.0, 0.0);
    l.placement.along_spline = AlongSpline { kinds: vec!["road".into(), "river".into()], splines: Some(vec!["00000000-0000-4000-8000-000000000001".into()]), offset: [0.0, 3.0], sides: Sides::Left };
    v.push(l);
    // 7 riverbank, explicit offset, right only
    let mut l = base(7, "riverbank", Method::Riverbank, 25.0, 1.0);
    l.placement.along_spline = AlongSpline { kinds: vec![], splines: None, offset: [0.0, 8.0], sides: Sides::Right };
    v.push(l);
    // 8 shoreline
    let mut l = base(8, "shoreline", Method::Shoreline, 30.0, 1.0);
    l.placement.shoreline = Shoreline { band: 12.0, max_above: 4.0 };
    v.push(l);
    // 9 material allow
    let mut l = base(9, "material leafy", Method::Material, 15.0, 0.0);
    l.rules.materials.allow = vec!["LeafyGrass".into()];
    v.push(l);
    // 10 mask require + exclude
    let mut l = base(10, "mask forest", Method::Mask, 12.0, 0.0);
    l.rules.masks.require.push(MaskRef { payload: "mask.forest".into(), threshold: 0.5 });
    l.rules.masks.exclude.push(MaskRef { payload: "mask.density".into(), threshold: 0.6 });
    v.push(l);
    // 11 painted
    let mut l = base(11, "painted", Method::Painted, 40.0, 0.0);
    l.rules.masks.density = Some("mask.density".into());
    v.push(l);
    // 12 manual only
    let mut l = base(12, "manual", Method::Manual, 0.0, 0.0);
    l.manual_instances = vec![
        ManualInstance { cell: "c0_0".into(), x: -80.0, z: -40.0, species: 1, yaw: 90.0, scale: 1.0, lean_deg: 0.0, lean_dir: 0.0 },
        ManualInstance { cell: "c2_1".into(), x: 50.5, z: 20.25, species: 3, yaw: 12.5, scale: 1.5, lean_deg: 4.0, lean_dir: 200.0 },
    ];
    v.push(l);
    // 13 poisson with a locked cell holding a manual instance
    let mut l = base(13, "locked cell + manual", Method::Poisson, 10.0, 0.0);
    l.locked_cells = vec!["c1_1".into()];
    l.manual_instances = vec![ManualInstance { cell: "c1_1".into(), x: 0.0, z: 30.0, species: 2, yaw: 45.0, scale: 1.2, lean_deg: 2.0, lean_dir: 10.0 }];
    v.push(l);
    // 14 avoids layer 2 (uses its eligible-and-spaced set) and lists a later layer (ignored)
    let mut l = base(14, "avoid 2", Method::Poisson, 30.0, 2.5);
    l.rules.avoid_layers.push(AvoidLayer { layer: uuid(2), distance: 3.0 });
    l.rules.avoid_layers.push(AvoidLayer { layer: uuid(15), distance: 3.0 });
    v.push(l);
    // 15 budget
    let mut l = base(15, "budget 800", Method::Poisson, 50.0, 0.0);
    l.budget = 800;
    v.push(l);
    // 16 underwater allowed, low elevations only
    let mut l = base(16, "underwater", Method::Uniform, 20.0, 0.0);
    l.rules.underwater = true;
    l.rules.elevation = [None, Some(4.0)];
    v.push(l);
    // 17 disabled
    let mut l = base(17, "disabled", Method::Poisson, 20.0, 0.0);
    l.enabled = false;
    v.push(l);
    for l in &mut v {
        l.normalize();
        l.validate().unwrap_or_else(|e| panic!("{}: {e}", l.name));
    }
    v
}

fn pl_json(pl: &[SampleF32]) -> Value {
    Value::Array(pl.iter().map(|s| json!([s.x as f64, s.z as f64, s.y as f64, s.w as f64])).collect())
}

fn placement_json(p: &Placement) -> Value {
    json!({ "cell": cell_id(p.cell.0, p.cell.1), "k": p.k, "x": p.x, "y": p.y, "z": p.z, "species": p.species,
            "scale": p.scale, "yaw": p.yaw, "lean_dir": p.lean_dir, "lean": p.lean, "shade": p.shade, "keep": p.keep })
}

/// §10.9 pfp of one cell's placements in generation order.
fn pfp(list: &[Placement]) -> String {
    let mut s = String::new();
    for p in list {
        s += &format!("{}:{:.2},{:.2},{:.2},{},{:.3},{:.1};", p.k, p.x, p.y, p.z, p.species, p.scale, p.yaw);
    }
    format!("{:08x}", str_hash(&s))
}

/// Times staging and each tier for all six preset scenes on a 2048 × 1536 world at 4 studs.
fn bench() {
    use astraeus_core::vegetation::presets::{Scene, scene};
    use astraeus_project::wfg_vegetation::PlaceInputs;
    let (c, r) = (2048u32, 1536u32);
    let spec = TerrainSpec { columns: c, rows: r, spacing: 4.0, origin: [-4096.0, 0.0, -3072.0] };
    let mut h = Vec::with_capacity((c * r) as usize);
    for j in 0..r {
        for i in 0..c {
            let (x, z) = (i as f32, j as f32);
            h.push(20.0 + 14.0 * (x * 0.013).sin() * (z * 0.011).cos() + 6.0 * (x * 0.071 + z * 0.05).sin() + (x - 200.0).min(0.0) * 0.2);
        }
    }
    let mats: Vec<u8> = h.iter().enumerate().map(|(k, v)| if *v > 36.0 { Material::Rock } else if k % 2048 < 300 { Material::LeafyGrass } else { Material::Grass }.index()).collect();
    let mut doc = astraeus_core::Document::from_base(&astraeus_core::Heightfield::from_raw(spec, h.clone()).unwrap());
    doc.water_level = Some(4.0);
    let road = spline(1, SplineKind::Road, 12.0, &[(-4000.0, -3000.0, 20.0), (-1000.0, 0.0, 22.0), (1500.0, -500.0, 24.0), (4000.0, 3000.0, 20.0)]);
    let river = spline(2, SplineKind::River, 18.0, &[(-4000.0, 2800.0, 6.0), (-1500.0, 1200.0, 5.0), (800.0, 1800.0, 4.5), (4000.0, -2000.0, 4.0)]);
    doc.splines = vec![road, river];
    let mut forest = astraeus_core::TiledRaster::new(c, r, 0u8);
    forest.update_rect(astraeus_core::Rect { x0: 200, y0: 200, x1: 1200, y1: 1000 }, |_, _, v| *v = 255);
    doc.veg_masks.insert("mask.forest".into(), forest);
    doc.veg_masks.insert("mask.buildings".into(), astraeus_core::TiledRaster::new(c, r, 0u8));
    for (n, sc) in Scene::ALL.into_iter().enumerate() {
        doc.vegetation.extend(scene(sc, 100 + n as u32).0);
    }
    for l in &mut doc.vegetation {
        l.normalize();
    }
    let t = std::time::Instant::now();
    let inputs = PlaceInputs::from_doc(&doc, &h, &mats);
    let prep_ms = t.elapsed().as_secs_f64() * 1000.0;
    inputs.with_ctx(|ctx| {
        let t = std::time::Instant::now();
        let staged = stage_all(ctx, &doc.vegetation);
        let stage_ms = t.elapsed().as_secs_f64() * 1000.0;
        println!("world 2048x1536 samples (8192x6144 studs, {} cells), {} layers (6 QA scenes)", ctx.cell_dims().0 * ctx.cell_dims().1, doc.vegetation.len());
        println!("inputs (water bodies, shoreline bake, polylines) {prep_ms:.0} ms; stage steps 1-10 all layers {stage_ms:.0} ms; eligible+spaced {}", staged.iter().map(|s| s.cands.len()).sum::<usize>());
        for t in [Tier::Low, Tier::Medium, Tier::High] {
            let t0 = std::time::Instant::now();
            let n: usize = doc.vegetation.iter().zip(&staged).map(|(l, s)| s.finish(ctx, l, l.tier_factor(t)).total()).sum();
            println!("  {:6} finish {:6.1} ms, {n} placements; full place_layer per tier = stage + finish", t.label(), t0.elapsed().as_secs_f64() * 1000.0);
        }
        for (l, s) in doc.vegetation.iter().zip(&staged) {
            println!("    {:32} eligible {:8} spaced {:8} HIGH {:8}", l.name, s.eligible, s.cands.len(), s.finish(ctx, l, l.tiers.high).total());
        }
    });
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--bench") {
        return bench();
    }
    let dir = std::env::args().nth(1).unwrap_or_else(|| "tests/fixtures/vegetation".into());
    let spec = spec();
    let h = heights();
    let mats = materials(&h);
    let (density, forest) = masks();
    let road = spline(1, SplineKind::Road, 10.0, &[(-90.0, -50.0, 12.0), (-30.0, 0.0, 12.0), (30.0, -10.0, 13.0), (150.0, 100.0, 14.0)]);
    let river = spline(2, SplineKind::River, 14.0, &[(-100.0, 100.0, 4.0), (-40.0, 60.0, 3.5), (20.0, 70.0, 3.0), (100.0, 20.0, 2.5), (160.0, 10.0, 2.0)]);
    let (road_pl, river_pl) = (road.polyline_f32(), river.polyline_f32());

    let mut lakes = vec![Lake::new(1, "Lake", [62.0, 62.0], 9.0)];
    let ocean = Ocean { surface: 2.0, coverage: OceanCoverage::Mask };
    let (bodies, _) = water::bodies_raster(&spec, &h, Some(ocean), &mut lakes);
    assert_eq!(lakes[0].index, 1);
    let rivers: Vec<&[SampleF32]> = vec![&river_pl];
    let wf = |x: f64, z: f64| water::column_surface_pl(&spec, Some(&bodies), Some((ocean.surface, true)), &lakes, &rivers, x, z);

    let grid = Grid::new(&spec, &h);
    let mut mask_map = BTreeMap::new();
    mask_map.insert("mask.density".to_string(), density.as_slice());
    mask_map.insert("mask.forest".to_string(), forest.as_slice());
    let vs = vec![
        VegSpline { uuid: road.uuid.clone(), kind: "road".into(), pl: road_pl.clone() },
        VegSpline { uuid: river.uuid.clone(), kind: "river".into(), pl: river_pl.clone() },
    ];
    let ctx = PlaceCtx::new(grid, &mats, mask_map, vs, Some(&wf));

    let mut w_grid = Vec::with_capacity(h.len());
    for j in 0..ROWS {
        for i in 0..COLS {
            let x = -100.0 + (i as f64 + 0.5) * 4.0;
            let z = -60.0 + (j as f64 + 0.5) * 4.0;
            w_grid.push(wf(x, z).map_or(Value::Null, Value::from));
        }
    }

    let ls = layers();
    let staged = stage_all(&ctx, &ls);
    let tiers = [Tier::Low, Tier::Medium, Tier::High, Tier::Custom(0.3)];
    let mut out_layers = vec![];
    let mut total = 0usize;
    for (l, st) in ls.iter().zip(&staged) {
        let mut per_tier = serde_json::Map::new();
        for t in tiers {
            let f = l.tier_factor(t);
            let placed = st.finish(&ctx, l, f);
            total += placed.total();
            let mut list = vec![];
            let mut fps = serde_json::Map::new();
            for (c, ps) in &placed.cells {
                fps.insert(cell_id(c.0, c.1), Value::from(pfp(ps)));
                list.extend(ps.iter().map(placement_json));
            }
            per_tier.insert(
                t.label().into(),
                json!({ "factor": f, "count": placed.total(), "before_budget": placed.before_budget, "budget_hit": placed.budget_hit, "pfp": fps, "placements": list }),
            );
        }
        let cands: Vec<Value> = st.cands.iter().zip(&st.avoided).map(|(c, a)| json!([c.ci, c.k, c.x, c.z, c.h, c.a, c.m, a])).collect();
        out_layers.push(json!({
            "uuid": l.uuid, "name": l.name, "params": serde_json::to_value(l).unwrap(),
            "eligible": st.eligible, "spaced": st.cands.len(), "warnings": st.warnings,
            "staged": cands, "tiers": per_tier,
        }));
    }
    let order: Vec<Value> = sort_order(&ls).into_iter().map(|i| Value::from(ls[i].uuid.clone())).collect();
    let uuid1 = "00000000-0000-4000-8000-000000000001";
    let ls1 = layer_seed(1234, uuid1);
    let anchors = json!({
        "mul32": [[0xFFFF_FFFFu32, 0xFFFF_FFFFu32, mul32(0xFFFF_FFFF, 0xFFFF_FFFF)], [0x1234_5678u32, 0x9ABC_DEF0u32, mul32(0x1234_5678, 0x9ABC_DEF0)]],
        "fmix": [[0, fmix(0)], [1, fmix(1)], [0xDEAD_BEEFu32, fmix(0xDEAD_BEEF)]],
        "mix": [[0, 0, mix(0, 0)], [1, 2, mix(1, 2)], [0x4153_5452u32, 1234, mix(0x4153_5452, 1234)]],
        "str_hash": [["", str_hash("")], ["a", str_hash("a")], [uuid1, str_hash(uuid1)]],
        "layer_seed": [1234, uuid1, ls1],
        "cell_seed": [ls1, 3, -1, cell_seed(ls1, 3, -1)],
    });
    let palette: Vec<&str> = Material::ALL.iter().map(|m| m.enum_name()).collect();
    let doc = json!({
        "schema": [1, 2],
        "notes": [
            "Inputs are exact: heights and polylines are f32 values written as their exact f64 value.",
            "Polylines are [x, z, y, w] with w = full width (hw = w/2), the §5.4 f32 polyline of each spline.",
            "Water: W(x, z) = §8.2 max(ocean 2 where bodies = 255, lake surface where bodies = index, river y where d <= hw on the river f32 polyline); w_grid is W at each sample centre (row-major), null = no water.",
            "Step 10 compares against every eligible (steps 1-8) candidate, including ones step 9 drops; step 9 uses the avoided layer's steps 1-8 + 10 set without that layer's own avoidance. Distances compare d² < r² strictly.",
            "m = ((1·painted)·patch)·dist_1·…·dist_n (rules in listed order); keep test u01(r(k,3)) < (a·tier)·m. A distance rule with no target spline has dist = +inf.",
            "Shoreline: Ws = W at each sample centre of the Chebyshev window (clipped to the grid) around the candidate's nearest sample; Wc for the underwater test = W at the candidate point.",
            "along_spline: at most 1 000 000 candidates per layer summed over its splines in uuid order; a zero-length segment is never selected; the bucket cell is min(floor((x - ox)/64), cellCols - 1) after the footprint test; k = splineIndex·1 000 000 + m.",
            "Manual instances: every method and tier, also in locked cells, never tier-tested or budgeted, after the rule placements of their cell; k = 4 000 000 000 + list index (0-based), keep 0, shade 1, y = h(x, z) - sink·scale.",
            "Budget: the first `budget` by (keep, cellIndex, k) ascending; the tier subset property is only guaranteed for layers whose budget is not hit.",
            "Placements are listed by cell ((cx, cz) ascending, cx first) and by k within a cell; compare as sets keyed by (cell, k). pfp per cell is §10.9 over that cell's list in k order."
        ],
        "anchors": anchors,
        "grid": { "cols": COLS, "rows": ROWS, "spacing": 4.0, "origin": [-100.0, 0.0, -60.0], "cell_cols": ctx.cell_dims().0, "cell_rows": ctx.cell_dims().1,
                  "heights": h.iter().map(|v| *v as f64).collect::<Vec<f64>>(), "palette": palette, "materials": mats,
                  "bodies": bodies, "ocean": { "surface_elevation": 2.0, "coverage": "mask" },
                  "lakes": [{ "index": 1, "surface_elevation": 9.0 }],
                  "masks": { "mask.density": density, "mask.forest": forest } },
        "splines": [
            { "uuid": road.uuid, "kind": "road", "enabled": true, "fill_water": false, "polyline": pl_json(&road_pl) },
            { "uuid": river.uuid, "kind": "river", "enabled": true, "fill_water": true, "polyline": pl_json(&river_pl) },
        ],
        "w_grid": w_grid,
        "order": order,
        "layers": out_layers,
    });
    std::fs::create_dir_all(&dir).expect("create output dir");
    let path = std::path::Path::new(&dir).join("vegetation_golden.json");
    std::fs::write(&path, serde_json::to_string(&doc).expect("json")).expect("write golden");
    println!("wrote {} ({} layers, {} placements over all tiers)", path.display(), ls.len(), total);
}
