//! Writes `spline_golden.json`: golden geometry for the Luau port of the spline model
//! (`docs/wfgworld-schema.md` §4–§5).
//!
//! Schema 1.2. Splines 1–8 are 1.1 data (legacy points, tangent absent: open road with per-point
//! widths, closed path, river, ridge, valley, custom flatten, custom raise with a self-intersecting
//! loop, Bézier road with handles) and reproduce the 1.1 golden exactly. Splines 9–15 use 1.2
//! geometry (§12): linear and corner points with a shoulder and edge material, a manual tangent
//! next to automatic points (mixed EXPLICIT/AUTO), manual tangents without handles, a stream with
//! a bank, edge material and per-point depth, a ridge with per-point height, a valley with
//! per-point depth, and a closed custom loop with collinear manual handles. For each:
//! the common spline block as written into packages, the sampled polyline `[x, z, y, w]`, the
//! §5.4 f32 polyline `samples_f32` `[x, z, y, w, depth, height]` (each value the exact f32 as a
//! JSON double: compare bit for bit after `buffer.writef32`), the component type and version
//! (minimum-version rule), the diagnostics, and the result of applying it alone to one shared
//! 64 × 48 grid at 4 studs with
//! origin x0 = -100, z0 = -60, y0 = 0 (cell (i, j) centre at x0 + (i + 0.5)·4, z0 + (j + 0.5)·4)
//! and a non-flat input height pattern. Materials: the spline's material replaces the input
//! index where d ≤ width/2, and `edge_material` where width/2 < d ≤ width/2 + shoulder/bank. Protection is zero. All numbers are plain JSON numbers; non-finite
//! values are null. f32 results are printed in their shortest decimal form, so compare with a
//! tolerance of about 1e-3 studs.
//!
//! Usage: cargo run -p astraeus-project --example spline_golden -- <dir>

use astraeus_core::spline::{ControlPoint, PointMode, Spline, SplineKind, SplineMode, SplineProfile, Tangent};
use astraeus_core::{Material, TerrainSpec};
use astraeus_project::wfg::spline_block;
use serde_json::{Value, json};

fn n(x: f32) -> Value {
    if !x.is_finite() {
        return Value::Null;
    }
    format!("{x}").parse::<f64>().map(Value::from).unwrap_or(Value::Null)
}

/// A 1.1 legacy point (no mode/tangent written).
fn pt(x: f32, z: f32, y: f32) -> ControlPoint {
    ControlPoint::legacy(x, z, y)
}

fn wpt(x: f32, z: f32, y: f32, w: f32) -> ControlPoint {
    ControlPoint { width: Some(w), ..ControlPoint::legacy(x, z, y) }
}

/// A 1.2 point with a mode and an automatic tangent.
fn mp(x: f32, z: f32, y: f32, mode: PointMode) -> ControlPoint {
    ControlPoint { mode, ..ControlPoint::new(x, z, y) }
}

fn make(id: u64, kind: SplineKind, name: &str, pts: Vec<ControlPoint>) -> Spline {
    let mut s = Spline::new(id, kind, name, pts[0]);
    s.points = pts;
    s.uuid = format!("00000000-0000-4000-8000-{id:012x}");
    s
}

fn splines() -> Vec<Spline> {
    let mut road = make(1, SplineKind::Road, "open road, per-point widths", vec![wpt(-80.0, -40.0, 22.0, 12.0), wpt(-20.0, 10.0, 26.0, 20.0), pt(40.0, -20.0, 34.0), wpt(120.0, 80.0, 30.0, 8.0)]);
    road.width = 14.0;
    road.falloff = 14.0;
    road.settings.max_grade_pct = 9.0;
    road.material = Some(Material::Asphalt);

    let mut path = make(2, SplineKind::Path, "closed path", vec![pt(40.0, 60.0, 24.0), pt(90.0, 50.0, 26.0), pt(110.0, 90.0, 25.0), pt(70.0, 115.0, 27.0), pt(35.0, 95.0, 24.0)]);
    path.closed = true;
    path.width = 6.0;
    path.falloff = 8.0;
    path.profile = SplineProfile::Linear;
    path.material = Some(Material::Cobblestone);

    let mut river = make(3, SplineKind::River, "river with an uphill step", vec![pt(-90.0, 110.0, 21.0), pt(-30.0, 70.0, 18.0), pt(20.0, 80.0, 19.0), pt(70.0, 20.0, 12.0), pt(140.0, -30.0, 8.0)]);
    river.width = 18.0;
    river.depth = 5.0;
    river.falloff = 10.0;
    river.material = Some(Material::Mud);

    let mut ridge = make(4, SplineKind::Ridge, "ridge", vec![pt(-90.0, -50.0, 0.0), pt(-40.0, -10.0, 0.0), pt(10.0, -40.0, 0.0), pt(60.0, 0.0, 0.0)]);
    ridge.width = 20.0;
    ridge.falloff = 30.0;
    ridge.height = 14.0;
    ridge.material = Some(Material::Rock);

    let mut valley = make(5, SplineKind::Valley, "valley, linear falloff", vec![pt(-100.0, 20.0, 0.0), pt(-40.0, 40.0, 0.0), pt(30.0, 30.0, 0.0), pt(100.0, 60.0, 0.0)]);
    valley.width = 16.0;
    valley.falloff = 25.0;
    valley.depth = 9.0;
    valley.profile = SplineProfile::Linear;
    valley.material = Some(Material::Sand);

    let mut flat = make(6, SplineKind::Custom, "custom flatten", vec![pt(-60.0, 90.0, 15.0), pt(-10.0, 100.0, 18.0), pt(30.0, 125.0, 16.0)]);
    flat.settings.mode = SplineMode::Flatten;
    flat.width = 14.0;
    flat.falloff = 20.0;
    flat.material = Some(Material::Concrete);

    let mut raise = make(7, SplineKind::Custom, "custom raise, self-intersecting loop", vec![pt(60.0, -50.0, 0.0), pt(130.0, 10.0, 0.0), pt(130.0, -50.0, 0.0), pt(60.0, 10.0, 0.0)]);
    raise.settings.mode = SplineMode::Raise;
    raise.width = 30.0;
    raise.falloff = 12.0;
    raise.height = 8.0;

    let mut bez = make(8, SplineKind::Road, "bezier road with handles", vec![
        ControlPoint { handle_out: Some([40.0, 0.0, 40.0]), ..pt(-80.0, -30.0, 10.0) },
        ControlPoint { handle_in: Some([-30.0, 0.0, 0.0]), handle_out: Some([30.0, 0.0, 0.0]), ..pt(0.0, 50.0, 20.0) },
        ControlPoint { handle_in: Some([-40.0, 0.0, 40.0]), ..pt(80.0, -30.0, 12.0) },
        pt(150.0, 40.0, 18.0),
    ]);
    bez.width = 12.0;
    bez.falloff = 10.0;

    let mut lin = make(9, SplineKind::Road, "1.2 road: linear and corner points, shoulder, edge material", vec![
        mp(-90.0, -50.0, 20.0, PointMode::Smooth),
        mp(-40.0, -20.0, 22.0, PointMode::Linear),
        mp(0.0, -40.0, 23.0, PointMode::Linear),
        mp(40.0, 0.0, 25.0, PointMode::Corner),
        mp(90.0, -30.0, 24.0, PointMode::Smooth),
        mp(130.0, 20.0, 26.0, PointMode::Smooth),
    ]);
    lin.width = 10.0;
    lin.falloff = 8.0;
    lin.edge = 4.0;
    lin.material = Some(Material::Asphalt);
    lin.edge_material = Some(Material::Ground);

    let mut mixed = make(10, SplineKind::Path, "1.2 path: manual tangent between automatic points", vec![
        mp(-80.0, 60.0, 24.0, PointMode::Smooth),
        ControlPoint { tangent: Some(Tangent::Manual), handle_in: Some([-20.0, 0.0, -15.0]), handle_out: Some([20.0, 0.0, 15.0]), ..mp(-30.0, 80.0, 25.0, PointMode::Smooth) },
        mp(20.0, 60.0, 26.0, PointMode::Smooth),
        ControlPoint { tangent: Some(Tangent::Manual), handle_in: Some([-10.0, 0.0, 25.0]), handle_out: None, ..mp(60.0, 100.0, 25.0, PointMode::Corner) },
        mp(100.0, 70.0, 24.0, PointMode::Smooth),
    ]);
    mixed.width = 5.0;
    mixed.falloff = 6.0;
    mixed.edge = 1.5;
    mixed.material = Some(Material::Cobblestone);

    let mut manual0 = make(11, SplineKind::Custom, "1.2 custom lower: manual tangents without handles", vec![
        ControlPoint { tangent: Some(Tangent::Manual), ..mp(-90.0, -10.0, 0.0, PointMode::Smooth) },
        ControlPoint { tangent: Some(Tangent::Manual), ..mp(-50.0, 30.0, 0.0, PointMode::Smooth) },
        mp(-10.0, 0.0, 0.0, PointMode::Smooth),
    ]);
    manual0.settings.mode = SplineMode::Lower;
    manual0.width = 12.0;
    manual0.falloff = 10.0;
    manual0.depth = 4.0;

    let mut stream = make(12, SplineKind::Stream, "1.2 stream: bank, edge material, per-point depth", vec![
        ControlPoint { depth: Some(0.5), ..mp(-70.0, 120.0, 22.0, PointMode::Smooth) },
        ControlPoint { depth: Some(2.0), ..mp(-20.0, 95.0, 20.0, PointMode::Smooth) },
        ControlPoint { width: Some(9.0), ..mp(30.0, 105.0, 18.5, PointMode::Smooth) },
        ControlPoint { depth: Some(1.0), ..mp(80.0, 80.0, 17.0, PointMode::Linear) },
    ]);
    stream.material = Some(Material::Mud);
    stream.edge_material = Some(Material::Sand);

    let mut ridge2 = make(13, SplineKind::Ridge, "1.2 ridge: per-point height", vec![
        ControlPoint { height: Some(2.0), ..mp(-90.0, 0.0, 0.0, PointMode::Smooth) },
        ControlPoint { height: Some(16.0), ..mp(-40.0, 30.0, 0.0, PointMode::Smooth) },
        mp(10.0, 10.0, 0.0, PointMode::Smooth),
    ]);
    ridge2.width = 14.0;
    ridge2.falloff = 20.0;
    ridge2.height = 6.0;

    let mut valley2 = make(14, SplineKind::Valley, "1.2 valley: per-point depth", vec![
        ControlPoint { depth: Some(12.0), ..mp(0.0, -50.0, 0.0, PointMode::Smooth) },
        mp(50.0, -20.0, 0.0, PointMode::Corner),
        ControlPoint { depth: Some(1.0), ..mp(100.0, -50.0, 0.0, PointMode::Smooth) },
    ]);
    valley2.width = 10.0;
    valley2.falloff = 15.0;
    valley2.depth = 6.0;

    let mut loopc = make(15, SplineKind::Custom, "1.2 closed custom raise: collinear manual handles", vec![
        mp(50.0, 40.0, 0.0, PointMode::Smooth),
        mp(100.0, 40.0, 0.0, PointMode::Smooth),
        mp(100.0, 90.0, 0.0, PointMode::Smooth),
        mp(50.0, 90.0, 0.0, PointMode::Smooth),
    ]);
    loopc.closed = true;
    loopc.set_handle(0, true, [12.0, 0.0, -8.0]);
    loopc.set_handle(2, false, [10.0, 0.0, 6.0]);
    loopc.settings.mode = SplineMode::Raise;
    loopc.height = 5.0;
    loopc.width = 8.0;
    loopc.falloff = 10.0;
    vec![road, path, river, ridge, valley, flat, raise, bez, lin, mixed, manual0, stream, ridge2, valley2, loopc]
}

fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).expect("output directory"));
    std::fs::create_dir_all(&dir).unwrap();
    let mut spec = TerrainSpec::from_footprint(256.0, 192.0, 4.0).unwrap();
    spec.origin = [-100.0, 0.0, -60.0];
    let (cols, rows) = (spec.columns, spec.rows);
    let input_h: Vec<f32> = (0..rows).flat_map(|j| (0..cols).map(move |i| 20.0 + 6.0 * (i as f32 * 0.21).sin() + 4.0 * (j as f32 * 0.17).cos() + 0.08 * i as f32 + 0.05 * j as f32)).collect();
    let pal = [Material::Grass.index(), Material::Rock.index(), Material::Ground.index()];
    let input_m: Vec<u8> = (0..rows).flat_map(|j| (0..cols).map(move |i| pal[((i / 8 + j / 6) % 3) as usize])).collect();
    let zero = vec![0.0f32; input_h.len()];

    let mut out = Vec::new();
    for s in splines() {
        let samples = s.polyline();
        let mut h = input_h.clone();
        s.apply(&spec, spec.full_rect(), &mut h, &zero, &samples);
        let mut paint = vec![astraeus_core::spline::NO_MATERIAL; h.len()];
        s.paint_material(&spec, spec.full_rect(), &mut paint, &samples);
        let m: Vec<u8> = input_m.iter().zip(&paint).map(|(a, p)| if *p != astraeus_core::spline::NO_MATERIAL { *p } else { *a }).collect();
        let d = s.diagnostics_for(&samples, Some(&spec));
        let kind = |k: &astraeus_core::spline::IssueKind| match k {
            astraeus_core::spline::IssueKind::SteepGrade => "steep_grade",
            astraeus_core::spline::IssueKind::TightBend => "tight_bend",
            astraeus_core::spline::IssueKind::Uphill => "uphill",
            astraeus_core::spline::IssueKind::SelfIntersection => "self_intersection",
        };
        out.push(json!({
            "name": s.name,
            "kind": s.kind.slug(),
            "block": spline_block(&s, spec.origin[1], None),
            "component": { "type": s.component_version().0, "version": s.component_version().1 },
            "samples": samples.iter().map(|q| json!([n(q[0]), n(q[1]), n(q[2]), n(q[3])])).collect::<Vec<_>>(),
            "samples_f32": s.polyline_f32().iter().map(|q| json!([q.x as f64, q.z as f64, q.y as f64, q.w as f64, q.depth as f64, q.height as f64])).collect::<Vec<_>>(),
            "influence_radius": n(s.influence_radius()),
            "diagnostics": {
                "issues": d.issues.iter().map(|(i, k)| json!([i, kind(k)])).collect::<Vec<_>>(),
                "max_grade_pct": n(d.max_grade_pct), "min_radius": n(d.min_radius), "length": n(d.length),
                "outside": d.outside, "voxel_columns": d.voxel_columns, "voxel_layers": d.voxel_layers,
                "voxel_budget_exceeded": d.voxel_budget_exceeded,
            },
            "result": { "heights": h.iter().map(|v| n(*v)).collect::<Vec<_>>(), "materials": m },
        }));
    }
    let doc = json!({
        "schema": "1.2",
        "notes": [
            "Grid cell (i, j) centre: x = origin[0] + (i + 0.5)*spacing, z = origin[2] + (j + 0.5)*spacing; row-major, row 0 = min Z.",
            "samples are [x, z, y, width] of the sampled polyline; y is relative to the datum (origin[1] = 0 here).",
            "samples_f32 are the 5.4 f32 polyline [x, z, y, width, depth, height]: every value is an exact f32 written as a double; compare bit for bit.",
            "component is the type and version a 1.2 writer emits (minimum-version rule, section 3). Points without tangent are 1.1 legacy points.",
            "result.materials also take edge_material where width/2 < d <= width/2 + shoulder (road/path) or bank (river/stream).",
            "diagnostics.issues are [index, kind]; grade and river-uphill indices are polyline segments, tight_bend is a sample index, self_intersection marks both crossing segments.",
            "result.heights apply the spline alone to input_heights with zero protection; result.materials replace the input index where d <= width/2.",
            "tight_bend is checked for road and path only (circumradius of samples k-4, k, k+4 below settings.min_radius).",
        ],
        "grid": { "columns": cols, "rows": rows, "spacing": 4, "origin": spec.origin, "input_heights": input_h.iter().map(|v| n(*v)).collect::<Vec<_>>(), "input_materials": input_m },
        "material_palette": Material::ALL.iter().map(|m| m.enum_name()).collect::<Vec<_>>(),
        "splines": out,
    });
    let path = dir.join("spline_golden.json");
    std::fs::write(&path, serde_json::to_vec(&doc).unwrap()).unwrap();
    println!("{} ({} splines)", path.display(), doc["splines"].as_array().unwrap().len());
    for s in doc["splines"].as_array().unwrap() {
        println!("  {:<40} samples {:>4}  issues {:>3}", s["name"].as_str().unwrap(), s["samples"].as_array().unwrap().len(), s["diagnostics"]["issues"].as_array().unwrap().len());
    }
}
