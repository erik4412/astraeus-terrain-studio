//! Shots for `--product-shots <dir>`: the product-page pictures, rendered by the app's own 3D view with real
//! materials, plants and water and a low sun. Each terrain is built with the editor's own operations: an
//! environment preset, then hydraulic and thermal erosion, then optional river and road splines and plants.
//! Nothing here is faked or painted over; what the picture shows is what the program makes.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// Set by `--dump-roblox`: build the terrains at Roblox size.
static ROBLOX: AtomicBool = AtomicBool::new(false);

use astraeus_core::erosion::{HydraulicParams, ThermalParams};
use astraeus_core::ops::{OpInput, OperationSpec, Scope};
use astraeus_core::presets::terrain_presets;
use astraeus_core::vegetation::presets::{Scene, scene};
use astraeus_core::{ControlPoint, Document, Edition, Heightfield, Spline, SplineKind, TerrainSpec, TiledRaster};

pub struct Shot {
    pub name: &'static str,
    pub build: fn() -> Document,
    /// Camera yaw and pitch (radians) and a multiplier on the framed distance.
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
    /// Sun azimuth and elevation, degrees.
    pub sun: (f32, f32),
    /// Keep the editor interface in the picture (one shot shows the program itself).
    pub ui: bool,
}

pub fn shots() -> Vec<Shot> {
    vec![
        Shot { name: "01-alpine-lake", build: alpine, yaw: 0.85, pitch: 0.40, distance: 0.62, sun: (235.0, 48.0), ui: false },
        Shot { name: "02-river-valley-road", build: valley, yaw: 2.4, pitch: 0.45, distance: 0.58, sun: (120.0, 50.0), ui: false },
        Shot { name: "03-tropical-coast", build: coast, yaw: -0.45, pitch: 0.42, distance: 0.62, sun: (150.0, 55.0), ui: false },
        Shot { name: "04-fjords", build: fjords, yaw: 1.25, pitch: 0.40, distance: 0.62, sun: (200.0, 45.0), ui: false },
        Shot { name: "05-volcanic", build: volcanic, yaw: 0.4, pitch: 0.42, distance: 0.62, sun: (280.0, 45.0), ui: false },
        Shot { name: "06-forest-closeup", build: valley, yaw: 2.2, pitch: 0.22, distance: 0.16, sun: (120.0, 40.0), ui: false },
        Shot { name: "07-editor", build: valley, yaw: 2.4, pitch: 0.45, distance: 0.75, sun: (120.0, 50.0), ui: true },
    ]
}

fn alpine() -> Document {
    let mut doc = base("Alpine", 7, 1_500_000);
    lake(&mut doc, 0.16);
    natural(&mut doc, "Grass", "Rock", Some(0.72), "Sand");
    plants(&mut doc, Scene::AlpineSparse, 0xA1);
    doc
}

fn valley() -> Document {
    let mut doc = base("Forest", 2, 1_000_000);
    river(&mut doc);
    road(&mut doc);
    natural(&mut doc, "Grass", "Rock", None, "Mud");
    plants(&mut doc, Scene::ForestGroundCover, 0xF0);
    plants(&mut doc, Scene::RiverbankReeds, 0xF1);
    doc
}

fn coast() -> Document {
    let mut doc = base("Tropical Coast", 3, 1_000_000);
    natural(&mut doc, "Grass", "Limestone", None, "Sand");
    plants(&mut doc, Scene::Meadow, 0xC0);
    doc
}

fn fjords() -> Document {
    let mut doc = base("Fjords", 9, 1_500_000);
    natural(&mut doc, "Grass", "Slate", Some(0.62), "Ground");
    doc
}

fn volcanic() -> Document {
    let mut doc = base("Volcanic", 4, 1_200_000);
    natural(&mut doc, "Ground", "Basalt", None, "Slate");
    doc
}

/// Material rules that follow the land, as a user would set them up in the Paint tab: rock on steep slopes,
/// broken ground below them, snow on high gentle slopes, a shore band at the water, and grass mixed with leafy
/// grass so flat areas are not one flat colour. First matching rule wins.
fn natural(doc: &mut Document, ground: &str, rock: &str, snow: Option<f32>, shore: &str) {
    use astraeus_core::material::{Material, MaterialMix, MaterialRule};
    let m = |n: &str| Material::from_enum_name(n).unwrap_or(Material::Grass);
    let mix = |n: &str, amount: f32, scale: f32, seed: u32| Some(MaterialMix { amount, scale, seed, ..MaterialMix::new(m(n)) });
    let (lo, hi) = range(&doc.composite());
    let mut rules = Vec::new();
    if let Some(share) = snow {
        rules.push(MaterialRule { min_elevation: lo + (hi - lo) * share, max_slope_deg: 42.0, mix: mix(rock, 0.2, 24.0, 3), ..MaterialRule::new(Material::Snow) });
    }
    rules.push(MaterialRule { min_slope_deg: 40.0, mix: mix("Slate", 0.25, 30.0, 5), ..MaterialRule::new(m(rock)) });
    rules.push(MaterialRule { min_slope_deg: 30.0, mix: mix(rock, 0.3, 24.0, 7), ..MaterialRule::new(Material::Ground) });
    rules.push(MaterialRule { max_water_dist: 14.0, ..MaterialRule::new(m(shore)) });
    rules.push(MaterialRule::new(m(ground)));
    doc.material_rules = rules;
    doc.default_material = m(ground);
}

/// 4096 x 4096 studs (1024 x 1024 samples at 4 studs): preset noise, material rules and sea level, then
/// hydraulic and thermal erosion as editable layers, exactly as a user would build it.
fn base(preset: &str, seed: u32, droplets: u32) -> Document {
    // Roblox shots use a 2048 stud area (512 x 512 voxel columns), small enough to write into Studio.
    let roblox = ROBLOX.load(Ordering::Relaxed);
    let (size, scale, relief, droplets) = if roblox { (2048.0, 2.5, 3.0, droplets / 2) } else { (4096.0, 5.0, 2.2, droplets) };
    let spec = TerrainSpec::from_footprint(size, size, 4.0).expect("valid footprint");
    let mut doc = Document::from_base(&Heightfield::flat(spec, 0.0).expect("valid flat terrain"));
    // Presets are tuned for 1-2k stud areas; scale features and relief up for this 4096 stud terrain.
    let mut p = terrain_presets().into_iter().find(|p| p.name == preset).expect("known preset");
    p.scale *= scale;
    p.relief *= relief;
    let flat = doc.composite();
    let _ = p.apply(&mut doc, Edition::Pro, &flat, seed);
    let ops = [
        OperationSpec::Hydraulic { params: HydraulicParams { seed, droplets, ..Default::default() }, scope: Scope::WholeTerrain },
        OperationSpec::Thermal { params: ThermalParams { iterations: 30, talus_deg: 38.0, strength: 0.4 }, scope: Scope::WholeTerrain },
    ];
    for op in ops {
        let input = OpInput::capture(&doc, &doc.composite(), Scope::WholeTerrain);
        let Ok(delta) = astraeus_core::ops::run(Edition::Pro, &op, &input, &AtomicU32::new(0), &AtomicBool::new(false)) else { continue };
        let top = doc.layers.last().map(|l| l.id);
        if let Ok(id) = doc.add_user_layer(Edition::Pro, &op.layer_name(), op.source(), top)
            && let Some(l) = doc.layer_mut(id)
        {
            l.delta = TiledRaster::from_slice(spec.columns, spec.rows, &delta);
        }
    }
    doc
}

/// Water level at `share` of the height range (a mountain lake in the lowest basins).
fn lake(doc: &mut Document, share: f32) {
    let (lo, hi) = range(&doc.composite());
    doc.water_level = Some(lo + (hi - lo) * share);
}

fn plants(doc: &mut Document, s: Scene, seed: u32) {
    doc.vegetation.extend(scene(s, seed).0);
}

/// A river across the terrain that only ever runs downhill: each point sits at the lower of the ground there
/// and the previous point, so it cuts a channel through rises instead of climbing them.
fn river(doc: &mut Document) {
    let h = doc.composite();
    let n = 24;
    let mut pts = Vec::with_capacity(n + 1);
    let mut y = f32::MAX;
    for i in 0..=n {
        let t = i as f32 / n as f32;
        let (x, z) = world(&h, 0.5 + 0.17 * (t * std::f32::consts::TAU * 1.1).sin(), t);
        y = y.min(height(&h, x, z)) - 0.5;
        pts.push(ControlPoint::new(x, z, y));
    }
    let mut s = Spline::new(1, SplineKind::River, "River", pts[0]);
    s.points = pts;
    s.width = 44.0;
    s.depth = 8.0;
    let _ = doc.add_spline(Edition::Pro, s);
}

/// A road along the valley side, its points at a smoothed ground height so it sits on the land.
fn road(doc: &mut Document) {
    let h = doc.composite();
    let n = 14;
    let raw: Vec<(f32, f32, f32)> = (0..=n)
        .map(|i| {
            let t = i as f32 / n as f32;
            let (x, z) = world(&h, 0.12 + 0.76 * t, 0.25 + 0.45 * (t * std::f32::consts::PI).sin());
            (x, z, height(&h, x, z))
        })
        .collect();
    let pts: Vec<ControlPoint> = (0..raw.len())
        .map(|i| {
            let a = raw[i.saturating_sub(1)].2;
            let b = raw[(i + 1).min(raw.len() - 1)].2;
            ControlPoint::new(raw[i].0, raw[i].1, (a + raw[i].2 + b) / 3.0 + 0.5)
        })
        .collect();
    let mut s = Spline::new(2, SplineKind::Road, "Road", pts[0]);
    s.points = pts;
    s.width = 24.0;
    let _ = doc.add_spline(Edition::Pro, s);
}

/// World position at fractions (u along X, v along Z) of the footprint.
fn world(h: &Heightfield, u: f32, v: f32) -> (f32, f32) {
    let s = h.spec();
    let (fw, fl) = s.footprint();
    (s.origin[0] + fw * u, s.origin[2] + fl * v)
}

/// Height of the nearest sample (row-major grid from the terrain corner).
fn height(h: &Heightfield, x: f32, z: f32) -> f32 {
    let s = h.spec();
    let (fw, fl) = s.footprint();
    let (cols, rows) = (s.columns as usize, s.rows as usize);
    let col = (((x - s.origin[0]) / fw).clamp(0.0, 1.0) * (cols - 1) as f32).round() as usize;
    let row = (((z - s.origin[2]) / fl).clamp(0.0, 1.0) * (rows - 1) as f32).round() as usize;
    h.heights()[row * cols + col]
}

fn range(h: &Heightfield) -> (f32, f32) {
    h.heights().iter().fold((f32::MAX, f32::MIN), |(a, b), &v| (a.min(v), b.max(v)))
}

/// `--dump-roblox <dir>`: writes each terrain as the app resolves it (heights, materials from the rules, water
/// surface from sea, lakes and rivers) at full resolution, for writing into Roblox Studio. File layout,
/// little endian: "AST1", u16 width, u16 height, f32 spacing, f32 lowest height, then per sample u16 height
/// (tenths of a stud above the lowest), u8 material index, u16 water surface (0 = dry, else tenths + 1).
pub fn dump(dir: &std::path::Path) -> std::io::Result<()> {
    ROBLOX.store(true, Ordering::Relaxed);
    std::fs::create_dir_all(dir)?;
    let names: Vec<&str> = astraeus_core::Material::ALL.iter().map(|m| m.enum_name()).collect();
    std::fs::write(dir.join("materials.txt"), names.join(","))?;
    let scenes: [(&str, fn() -> Document); 4] = [("alpine", alpine), ("valley", valley), ("coast", coast), ("fjords", fjords)];
    for (name, build) in scenes {
        let doc = build();
        let comp = doc.composite();
        let s = doc.spec;
        let mut mats = Vec::new();
        doc.resolve_materials(&comp, s.full_rect(), &mut mats);
        let water = water_surface(&doc, &comp);
        let (w, h) = (s.columns as usize, s.rows as usize);
        let (ow, oh) = (w, h);
        let heights = comp.heights();
        let lo = heights.iter().copied().fold(f32::MAX, f32::min);
        let mut out = Vec::with_capacity(16 + ow * oh * 5);
        out.extend_from_slice(b"AST1");
        out.extend_from_slice(&(ow as u16).to_le_bytes());
        out.extend_from_slice(&(oh as u16).to_le_bytes());
        out.extend_from_slice(&s.spacing.to_le_bytes());
        out.extend_from_slice(&lo.to_le_bytes());
        for r in 0..oh {
            for c in 0..ow {
                let i = r * w + c;
                let hm = heights[i];
                let wt = water[i];
                out.extend_from_slice(&(((hm - lo) * 10.0).round().clamp(0.0, 65535.0) as u16).to_le_bytes());
                out.push(mats[i]);
                let wv = if wt.is_nan() || wt <= hm { 0u16 } else { (((wt - lo) * 10.0).round().clamp(0.0, 65534.0) as u16) + 1 };
                out.extend_from_slice(&wv.to_le_bytes());
            }
        }
        std::fs::write(dir.join(format!("{name}.bin")), out)?;
    }
    Ok(())
}

/// Water surface per sample (NaN = none): the same grid the preview and the export use.
fn water_surface(doc: &Document, comp: &Heightfield) -> Vec<f32> {
    use astraeus_core::water::{self, Ocean, OceanCoverage};
    let s = doc.spec;
    let h = comp.heights();
    let ocean = doc.water_level.map(|w| Ocean { surface: w, coverage: doc.ocean_coverage.clone() });
    let mut lakes = doc.lakes.clone();
    let (bodies, _) = water::bodies_raster(&s, h, ocean.clone(), &mut lakes);
    let rivers: Vec<Vec<astraeus_core::spline::SampleF32>> = doc.splines.iter().filter(|sp| water::fills_water(sp)).map(|sp| sp.polyline_f32()).collect();
    let refs: Vec<&[astraeus_core::spline::SampleF32]> = rivers.iter().map(|v| v.as_slice()).collect();
    water::surface_grid(&s, Some(&bodies), ocean.map(|o| (o.surface, o.coverage == OceanCoverage::Mask)), &lakes, &refs)
}
