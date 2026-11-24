//! Spline evaluation timing on a 2048 × 1536 terrain: one spline of every kind, the full
//! composite (layers + splines), the polylines alone, the material resolve, and the package plan.
//! Usage: cargo run --release -p astraeus-project --example spline_bench

use std::time::Instant;

use astraeus_core::spline::{ControlPoint, Spline, SplineKind};
use astraeus_core::{Document, Heightfield, TerrainSpec};
use astraeus_project::wfg;

fn main() {
    let spec = TerrainSpec::from_footprint(8192.0, 6144.0, 4.0).unwrap();
    let base = Heightfield::flat(spec, 40.0).unwrap();
    let mut d = Document::from_base(&base);
    for (k, kind) in SplineKind::ALL.into_iter().enumerate() {
        let id = d.alloc_id();
        let z = -2400.0 + 700.0 * k as f32;
        let mut s = Spline::new(id, kind, kind.label(), ControlPoint::new(-3800.0, z, 50.0));
        for i in 1..12 {
            s.points.push(ControlPoint::new(-3800.0 + 690.0 * i as f32, z + if i % 2 == 0 { 120.0 } else { -120.0 }, 50.0 - i as f32));
        }
        s.material = Some(astraeus_core::Material::Rock);
        d.splines.push(s);
    }
    let reps = 3;
    let t = Instant::now();
    let mut n = 0;
    for _ in 0..reps * 20 {
        n += d.splines.iter().map(|s| s.polyline().len()).sum::<usize>();
    }
    let t_pl = t.elapsed() / (reps * 20) as u32;
    let t = Instant::now();
    let mut comp = d.composite();
    for _ in 1..reps {
        comp = d.composite();
    }
    let t_comp = t.elapsed() / reps as u32;
    let t = Instant::now();
    let _ = d.composite_base();
    let t_base = t.elapsed();
    let t = Instant::now();
    let mut m = Vec::new();
    d.resolve_materials(&comp, spec.full_rect(), &mut m);
    let t_mat = t.elapsed();
    let t = Instant::now();
    let p = wfg::plan(&d, "bench", &comp, &m);
    let t_plan = t.elapsed();
    println!(
        "2048x1536, 6 splines x 12 points ({} samples): polylines {:?}; composite {:?} (layers only {:?}); materials {:?}; package plan {:?} ({} bytes)",
        n / (reps * 20) as usize,
        t_pl,
        t_comp,
        t_base,
        t_mat,
        t_plan,
        p.estimated_bytes
    );
}
