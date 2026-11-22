//! Writes Worldforger package fixtures for plugin tests (base64 text files next to the packages).
//!
//! Terrain: 32 × 24 samples at 4 studs (128 × 96 studs) centred on the origin. Heights: asymmetric
//! fixture with corners (min X, min Z) 10, (max X, min Z) 40, (min X, max Z) 80, (max X, max Z) 160.
//! Materials: quadrants Snow (min X, min Z), Rock (max X, min Z), Sand (min X, max Z), Mud (max X, max Z).
//! Components: water level 25, one road, one mesh. Variants: valid, unknown optional, unknown
//! required, corrupt payload.
//!
//! Usage: cargo run -p astraeus-project --example wfg_fixtures -- <dir>

use astraeus_core::heightfield::asymmetric_fixture;
use astraeus_core::spline::{ControlPoint, Spline, SplineKind};
use astraeus_core::{Document, Material, MeshObject, TerrainSpec};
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
    d.meshes.push(MeshObject { id, name: "Rock".into(), path: "rock.obj".into(), position: [5.0, 50.0, 5.0], rotation_deg: [0.0; 3], scale: [1.0; 3], visible: true });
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
    assert!(wfg::read(&bytes).is_ok());
    write("tiny_valid", bytes);
    let g = luau::generate(&d.project_id, 1, "Fixture world", &comp, &mats, d.water_level).unwrap();
    std::fs::write(dir.join("fixture_module.lua"), &g.source).unwrap();
    println!("luau: {} bytes", g.source.len());
}
