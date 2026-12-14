//! Export a saved project (or an autosave checkpoint) the same way the app's Export button does.
//! Usage: cargo run --release -p astraeus-project --example export_project -- <project.astraeus> <out/heightmap.png>
use std::path::PathBuf;

use astraeus_project::export::{self, ExportContext, ExportSettings};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (src, out) = (PathBuf::from(&args[1]), PathBuf::from(&args[2]));
    let (doc, _) = astraeus_project::project::load_document(&src).expect("load project");
    let comp = doc.composite();
    let mut mats = Vec::new();
    doc.resolve_materials(&comp, doc.spec.full_rect(), &mut mats);
    let s = ExportSettings::from_data(&comp);
    let img = export::prepare(&comp, &mats, &s).expect("prepare export");
    let ctx = ExportContext { terrain: doc.spec, water_level: doc.water_level, layers: doc.layers.len(), splines: doc.splines.len(), meshes: doc.meshes.len(), edition: astraeus_core::Edition::Pro };
    std::fs::create_dir_all(out.parent().unwrap()).expect("out dir");
    export::write_export(&out, &img, &s, &ctx).expect("write export");
    let (fw, fl) = doc.spec.footprint();
    println!("terrain {fw} x {fl} studs, {} x {} samples @ {} studs", doc.spec.columns, doc.spec.rows, doc.spec.spacing);
    println!("heights {:.2} .. {:.2} studs (relief {:.2}), image {} x {}", s.min_height, s.max_height, s.max_height - s.min_height, img.width, img.height);
    let (blo, bhi) = doc.composite_base().min_max();
    println!("before splines (terrain.height_base): {blo:.2} .. {bhi:.2} studs (relief {:.2})", bhi - blo);
    for sp in &doc.splines { println!("spline {:?} {:?} width {} height {} depth {} points {}", sp.kind, sp.name, sp.width, sp.height, sp.depth, sp.points.len()); }
}
