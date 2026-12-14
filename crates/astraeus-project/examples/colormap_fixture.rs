//! Writes the Studio colormap test asset with the real exporter.
//!
//! Terrain: 256 × 192 samples at 4 studs (1024 × 768 studs), flat at 20 studs,
//! exported with range 0..40. Materials:
//! - rows 64..128 (middle band): 22 vertical stripes, one per material in `Material::ALL` order, along +X
//! - outside the band, quadrants: min-X/min-Z Snow, max-X/min-Z Rock, min-X/max-Z Sand, max-X/max-Z Mud
//!
//! Usage: cargo run -p astraeus-project --example colormap_fixture -- <output.png>

use astraeus_core::{Document, Heightfield, Material, TerrainSpec};
use astraeus_project::export::{self, ExportContext, ExportSettings, Resolution};

pub fn material_at(i: u32, j: u32) -> Material {
    if (64..128).contains(&j) {
        Material::ALL[(i * 22 / 256) as usize]
    } else {
        match (i < 128, j < 64) {
            (true, true) => Material::Snow,
            (false, true) => Material::Rock,
            (true, false) => Material::Sand,
            (false, false) => Material::Mud,
        }
    }
}

fn main() {
    let out = std::env::args().nth(1).expect("output .png path");
    let spec = TerrainSpec::from_footprint(1024.0, 768.0, 4.0).unwrap();
    let mut doc = Document::from_base(&Heightfield::flat(spec, 20.0).unwrap());
    doc.material_paint.update_rect(spec.full_rect(), |i, j, v| *v = material_at(i, j).index());
    let comp = doc.composite();
    let mut mats = Vec::new();
    doc.resolve_materials(&comp, spec.full_rect(), &mut mats);
    let s = ExportSettings { min_height: 0.0, max_height: 40.0, resolution: Resolution::RobloxFourStuds, colormap: true };
    let img = export::prepare(&comp, &mats, &s).unwrap();
    let ctx = ExportContext { terrain: spec, water_level: None, layers: 1, splines: 0, meshes: 0, edition: astraeus_core::Edition::Pro };
    let r = export::write_export(std::path::Path::new(&out), &img, &s, &ctx).unwrap();
    println!("{} x {} px; materials {:?}", r.width_px, r.height_px, r.materials);
}
