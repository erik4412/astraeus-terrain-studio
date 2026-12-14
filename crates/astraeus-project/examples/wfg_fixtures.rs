//! Writes Worldforger package fixtures for plugin tests (base64 text files next to the packages).
//!
//! Terrain: 32 × 24 samples at 4 studs (128 × 96 studs) centred on the origin. Heights: asymmetric
//! fixture with corners (min X, min Z) 10, (max X, min Z) 40, (min X, max Z) 80, (max X, max Z) 160.
//! Materials: quadrants Snow (min X, min Z), Rock (max X, min Z), Sand (min X, max Z), Mud (max X, max Z).
//! Components: water level 25, one road, one mesh. Variants: valid, unknown optional, unknown
//! required, corrupt payload.
//!
//! `asym` (schema 1.2 §2.2, QA TEST-020 / TEST-007b): 40 × 24 samples at 4 studs, origin
//! (−80, 10, −48), base height 8; 3 × 3 corner blocks at 4 / 12 / 20 / 28 studs (min-X/min-Z,
//! max-X/min-Z, min-X/max-Z, max-X/max-Z); a one-sample pillar of 40 at sample (2, 5) and a 2 × 1
//! marker of 24 at samples (35–36, 20); quadrant materials Grass / Sand / Rock / Snow in the same
//! corner order. Also written as `asym_heightmap.png` + `_IMPORT.txt` for the Studio importer.
//!
//! Usage: cargo run -p astraeus-project --example wfg_fixtures -- <dir>

use astraeus_core::heightfield::asymmetric_fixture;
use astraeus_core::spline::{ControlPoint, Spline, SplineKind};
use astraeus_core::{Document, Heightfield, Material, MeshObject, TerrainSpec};
use astraeus_project::{luau, wfg};

fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).expect("output directory"));
    std::fs::create_dir_all(&dir).unwrap();
    let spec = TerrainSpec::from_footprint(128.0, 96.0, 4.0).unwrap();
    let mut d = Document::from_base(&asymmetric_fixture(spec).unwrap());
    d.project_id = "0123456789abcdef0123456789abcdef".into();
    d.water_level = Some(25.0);
    let id = d.alloc_id();
    let mut road = Spline::new(id, SplineKind::Road, "Road 1", ControlPoint::new(-40.0, 0.0, 30.0));
    road.points.push(ControlPoint::new(40.0, 10.0, 40.0));
    d.splines.push(road);
    let id = d.alloc_id();
    let mut rock = MeshObject::new(id, "Rock", "rock.obj", [5.0, 50.0, 5.0]);
    rock.uuid = id.to_string();
    d.meshes.push(rock);
    let comp = d.composite();
    let mats: Vec<u8> = (0..spec.rows)
        .flat_map(|j| {
            (0..spec.columns).map(move |i| match (i < 16, j < 12) {
                (true, true) => Material::Snow.index(),
                (false, true) => Material::Rock.index(),
                (true, false) => Material::Sand.index(),
                (false, false) => Material::Mud.index(),
            })
        })
        .collect();
    let base = wfg::plan(&d, "Fixture world", &comp, &mats);
    let write = |name: &str, bytes: Vec<u8>| {
        std::fs::write(dir.join(format!("{name}.wfgworld")), &bytes).unwrap();
        std::fs::write(dir.join(format!("{name}.b64")), luau::base64(&bytes)).unwrap();
        println!("{name}: {} bytes", bytes.len());
    };
    write("valid", wfg::encode(&base));
    let mut p = wfg::plan(&d, "Fixture world", &comp, &mats);
    p.manifest.components.push(serde_json::json!({ "id": "future:aurora", "type": "environment.aurora", "version": 2, "required": false, "name": "Aurora", "params": { "intensity": 0.7 } }));
    write("unknown_optional", wfg::encode(&p));
    let mut p = wfg::plan(&d, "Fixture world", &comp, &mats);
    p.manifest.components.push(serde_json::json!({ "id": "future:portal", "type": "gameplay.portal", "version": 1, "required": true, "name": "Portal" }));
    write("unknown_required", wfg::encode(&p));
    let mut bytes = wfg::encode(&base);
    let n = bytes.len();
    bytes[n - 10] ^= 0x01;
    write("corrupt_payload", bytes);
    // Tiny 8 × 6 variant (same corners and quadrant materials) for embedding in Studio test commands.
    let tspec = TerrainSpec::from_footprint(32.0, 24.0, 4.0).unwrap();
    let mut t = Document::from_base(&asymmetric_fixture(tspec).unwrap());
    t.project_id = d.project_id.clone();
    t.water_level = Some(25.0);
    t.splines = d.splines.clone();
    // The road would grade this tiny terrain completely; keep the component but disable its effect.
    t.splines[0].enabled = false;
    t.meshes = d.meshes.clone();
    t.next_id = d.next_id;
    let tcomp = t.composite();
    let tm: Vec<u8> = (0..6u32)
        .flat_map(|j| {
            (0..8u32).map(move |i| match (i < 4, j < 3) {
                (true, true) => Material::Snow.index(),
                (false, true) => Material::Rock.index(),
                (true, false) => Material::Sand.index(),
                (false, false) => Material::Mud.index(),
            })
        })
        .collect();
    let tp = wfg::plan(&t, "Tiny", &tcomp, &tm);
    let compact = serde_json::to_vec(&tp.manifest).unwrap();
    // Encoded by hand with compact JSON to keep the embedded fixture small (format allows any JSON whitespace).
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"WFGWORLD");
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&32u32.to_le_bytes());
    bytes.extend_from_slice(&(compact.len() as u64).to_le_bytes());
    bytes.extend_from_slice(&crc32fast::hash(&compact).to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&compact);
    bytes.extend_from_slice(&tp.heights);
    bytes.extend_from_slice(&tp.materials);
    if let Some(b) = &tp.height_base {
        bytes.extend_from_slice(b);
    }
    for e in &tp.extra {
        bytes.extend_from_slice(&e.bytes);
    }
    assert!(wfg::read(&bytes).is_ok());
    write("tiny_valid", bytes);
    // Asymmetric fixture (§2.2).
    let (c, r) = (40u32, 24u32);
    let mut aspec = TerrainSpec::from_footprint(160.0, 96.0, 4.0).unwrap();
    aspec.origin = [-80.0, 10.0, -48.0];
    let mut h = vec![8.0f32; (c * r) as usize];
    let corners = [(0u32, 0u32, 4.0f32), (c - 3, 0, 12.0), (0, r - 3, 20.0), (c - 3, r - 3, 28.0)];
    for (i0, j0, v) in corners {
        for j in j0..j0 + 3 {
            for i in i0..i0 + 3 {
                h[(j * c + i) as usize] = v;
            }
        }
    }
    h[(5 * c + 2) as usize] = 40.0;
    h[(20 * c + 35) as usize] = 24.0;
    h[(20 * c + 36) as usize] = 24.0;
    let mut a = Document::from_base(&Heightfield::from_raw(aspec, h).unwrap());
    a.project_id = "a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5".into();
    let am: Vec<u8> = (0..r)
        .flat_map(|j| {
            (0..c).map(move |i| match (i < c / 2, j < r / 2) {
                (true, true) => Material::Grass.index(),
                (false, true) => Material::Sand.index(),
                (true, false) => Material::Rock.index(),
                (false, false) => Material::Snow.index(),
            })
        })
        .collect();
    let acomp = a.composite();
    let ap = wfg::plan(&a, "Asymmetric fixture", &acomp, &am);
    let abytes = wfg::encode(&ap);
    let back = wfg::read(&abytes).unwrap();
    assert_eq!(wfg::heights(&back).unwrap()[(5 * c + 2) as usize], 40.0);
    write("asym", abytes);
    let settings = astraeus_project::ExportSettings { min_height: 0.0, max_height: 64.0, ..astraeus_project::ExportSettings::from_data(&acomp) };
    let img = astraeus_project::export::prepare(&acomp, &am, &settings).unwrap();
    let ctx = astraeus_project::ExportContext { terrain: aspec, water_level: None, layers: 1, splines: 0, meshes: 0, edition: astraeus_core::Edition::Pro };
    astraeus_project::export::write_export(&dir.join("asym_heightmap.png"), &img, &settings, &ctx).unwrap();
    println!("asym: heightmap, colormap and instructions written");
    let g = luau::generate(&d.project_id, 1, "Fixture world", &comp, &mats, d.water_level).unwrap();
    std::fs::write(dir.join("fixture_module.lua"), &g.source).unwrap();
    println!("luau: {} bytes", g.source.len());
}
