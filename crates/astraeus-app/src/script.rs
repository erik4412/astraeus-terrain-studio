//! `--self-test <dir> [--samples N]`: the end-to-end demonstration, driven in
//! the real window. Pointer input goes through the same controller, picking,
//! tools, history and renderer as a user's. Each step checks its result; the
//! run writes `report.json`, the saved project and the Roblox export.
//!
//! Workflow: import a 16-bit PNG heightmap through the import window (preview,
//! then confirm) -> navigate (no edits) -> sculpt mountains with
//! every brush -> flatten a base -> protect it -> road and river splines ->
//! paint materials and rules -> procedural noise layer -> cancel an erosion run
//! -> cancel a heightmap import -> import an 8-bit map as a layer -> undo
//! everything / redo everything -> save, fail a save, reopen -> export standard
//! everything / redo everything -> save, fail a save, reopen -> export standard
//! files -> add schema 1.2 content (stream, custom modifier, valley, a road with a linear point and
//! a shoulder, ocean mask, one lake with a shoreline, a waterfall, Roblox terrain settings, a
//! Roblox-asset object) -> export a Worldforger package (revision 1: terrain, materials, ocean,
//! lake, road, path, river, stream, ridge, valley, custom modifier, objects), re-read it and run
//! tools/verify_package.py on it (no console window) -> edit (move a road point, change the river
//! width, delete the ridge, add a valley) and export revision 2, then check that only the
//! edited components' fingerprints changed -> generated Luau.

use std::path::PathBuf;

use astraeus_core::material::{Material, MaterialRule};
use astraeus_core::noise::NoiseParams;
use astraeus_core::ops::{OperationSpec, Scope};
use astraeus_core::{FlattenTarget, Heightfield, SplineKind, TerrainSpec, Tool};
use astraeus_project::export::{ExportSettings, Resolution};
use eframe::egui;
use glam::Vec3;
use serde_json::{Value, json};

use crate::app::EditorApp;
use crate::import_ui::ImportMode;
use crate::interaction::PointerFrame;
use crate::jobs::{Kind, OpPurpose};
use crate::stats::percentile;
use crate::tools::ToolId;

#[derive(Clone, Copy)]
enum Input {
    Idle,
    Orbit,
    Pan,
    Zoom,
    /// Drag along a world-space polyline (x, z) with modifiers.
    Stroke { path: &'static [(f32, f32)], shift: bool, ctrl: bool, escape_at: Option<u32> },
    /// A press/release pair at each world point.
    Clicks { points: &'static [(f32, f32)] },
    /// Clicks whose last two points coincide, with a double-click reported on the final release.
    ClicksDouble { points: &'static [(f32, f32)] },
    /// Clicks, then Esc.
    ClicksEscape { points: &'static [(f32, f32)] },
}

struct Step {
    name: &'static str,
    frames: u32,
    input: Input,
}

// World paths for a 2048 × 1536-stud terrain centred on the origin (scaled for other sizes).
const MOUNTAIN_A: &[(f32, f32)] = &[(150.0, -350.0), (450.0, -350.0), (450.0, -50.0), (150.0, -50.0), (150.0, -350.0)];
const MOUNTAIN_B: &[(f32, f32)] = &[(500.0, 100.0), (750.0, 250.0), (600.0, 450.0), (450.0, 300.0)];
const DETAIL: &[(f32, f32)] = &[(200.0, -300.0), (400.0, -100.0)];
const BASE: &[(f32, f32)] = &[(-620.0, 250.0), (-380.0, 250.0), (-500.0, 160.0), (-500.0, 340.0), (-500.0, 250.0), (-500.0, 250.0)];
const PROTECT: &[(f32, f32)] = &[(-600.0, 250.0), (-400.0, 250.0), (-500.0, 170.0), (-500.0, 330.0), (-500.0, 250.0)];
const ACROSS_BASE: &[(f32, f32)] = &[(-760.0, 250.0), (-240.0, 250.0)];
const ROAD: &[(f32, f32)] = &[(-500.0, 250.0), (-200.0, 150.0), (100.0, 100.0), (300.0, 200.0)];
const RIVER: &[(f32, f32)] = &[(-900.0, -600.0), (-400.0, -450.0), (100.0, -600.0), (800.0, -650.0)];
const PATH: &[(f32, f32)] = &[(-300.0, -250.0), (-150.0, -150.0), (0.0, -250.0), (150.0, -150.0)];
const RIDGE: &[(f32, f32)] = &[(150.0, 300.0), (300.0, 380.0), (450.0, 300.0), (600.0, 380.0), (600.0, 380.0)];
const CANCEL_SPLINE: &[(f32, f32)] = &[(-150.0, -400.0), (50.0, -380.0)];
const SNOW: &[(f32, f32)] = &[(250.0, -250.0), (350.0, -150.0)];
const CANCEL: &[(f32, f32)] = &[(-100.0, -200.0), (100.0, -200.0)];
const RAMP: &[(f32, f32)] = &[(-300.0, 500.0), (100.0, 500.0)];
const STAMP: &[(f32, f32)] = &[(-750.0, -150.0)];
const RECT: &[(f32, f32)] = &[(-850.0, 400.0), (-650.0, 600.0)];
const MESH_DRAG: &[(f32, f32)] = &[(0.0, 0.0), (220.0, 330.0)];
const FOOTPATH: &[(f32, f32)] = &[(-900.0, 0.0), (-700.0, 40.0), (-500.0, 0.0)];

fn steps() -> Vec<Step> {
    let s = |name, frames, input| Step { name, frames, input };
    let stroke = |path, shift, ctrl| Input::Stroke { path, shift, ctrl, escape_at: None };
    vec![
        s("warm-up", 30, Input::Idle),
        s("import heightmap", 900, Input::Idle),
        s("orbit", 60, Input::Orbit),
        s("pan", 40, Input::Pan),
        s("zoom", 20, Input::Zoom),
        s("check navigation", 2, Input::Idle),
        s("help window", 9, Input::Idle),
        s("raise mountain A", 150, stroke(MOUNTAIN_A, false, false)),
        s("raise mountain B", 120, stroke(MOUNTAIN_B, false, false)),
        s("clay", 40, stroke(DETAIL, false, false)),
        s("scrape", 40, stroke(DETAIL, false, false)),
        s("terrace", 40, stroke(DETAIL, false, false)),
        s("noise brush", 40, stroke(DETAIL, false, false)),
        s("smooth (shift)", 50, stroke(MOUNTAIN_B, true, false)),
        s("lower (ctrl)", 30, stroke(DETAIL, false, true)),
        s("flatten base", 180, stroke(BASE, false, false)),
        s("protect base", 90, stroke(PROTECT, false, false)),
        s("raise across protected base", 60, stroke(ACROSS_BASE, false, false)),
        s("cancel stroke with Esc", 40, Input::Stroke { path: CANCEL, shift: false, ctrl: false, escape_at: Some(30) }),
        s("road", 10, Input::Clicks { points: ROAD }),
        s("river", 10, Input::Clicks { points: RIVER }),
        s("path", 10, Input::Clicks { points: PATH }),
        s("ridge", 12, Input::ClicksDouble { points: RIDGE }),
        s("cancel spline with Esc", 10, Input::ClicksEscape { points: CANCEL_SPLINE }),
        s("paint snow", 40, stroke(SNOW, false, false)),
        s("material rules", 2, Input::Idle),
        s("procedural noise", 600, Input::Idle),
        s("cancel erosion", 600, Input::Idle),
        s("ramp", 4, Input::Clicks { points: RAMP }),
        s("apply ramp", 2, Input::Idle),
        s("stamp", 2, Input::Clicks { points: STAMP }),
        s("rect select", 30, stroke(RECT, false, false)),
        s("layer visibility", 2, Input::Idle),
        s("path painter", 40, stroke(FOOTPATH, false, false)),
        s("flythrough", 60, Input::Idle),
        s("mesh import", 300, Input::Idle),
        s("mesh drag", 40, stroke(MESH_DRAG, false, false)),
        s("import cancel", 900, Input::Idle),
        s("import layer", 900, Input::Idle),
        s("water and objects (1.2)", 3, Input::Idle),
        s("undo and redo all", 3, Input::Idle),
        s("save and reopen", 3, Input::Idle),
        s("export", 3, Input::Idle),
        s("export package", 3, Input::Idle),
        s("export link", 3, Input::Idle),
        s("revision 2 package", 3, Input::Idle),
        s("export luau", 3, Input::Idle),
        s("end", 1, Input::Idle),
    ]
}

pub struct Script {
    dir: PathBuf,
    samples: u32,
    step: usize,
    frame: u32,
    steps: Vec<Step>,
    scale: f32,
    started: bool,
    checks: Vec<(String, bool, String)>,
    frames: Vec<(&'static str, f64, f64, f64)>,
    worst: Vec<(f64, &'static str, u32)>,
    initial: Vec<u32>,
    protected_before: Vec<(u32, u32, u32)>,
    pending_pos: Option<[f32; 2]>,
    mark: Option<Vec<u32>>,
    dabs: u64,
    import_phase: u8,
    import_heights: Vec<f32>,
    outputs: Vec<(&'static str, u64)>,
    splines_before_cancel: usize,
}

/// Asymmetric 16-bit demo terrain: distinct corners (min X, min Z) 2000, (max X, min Z) 11000,
/// (min X, max Z) 32000, (max X, max Z) 41000, plus a broad hill; row 0 is the image top.
fn demo_level(i: u32, j: u32, w: u32, h: u32) -> u16 {
    let (u, v) = (i as f64 / (w - 1) as f64, j as f64 / (h - 1) as f64);
    let hill = 15000.0 * (-((u - 0.3).powi(2) + (v - 0.6).powi(2)) / 0.02).exp();
    (2000.0 + 9000.0 * u + 30000.0 * v + hill).round() as u16
}

/// 8-bit layer map: 0 at (min X, min Z) rising to 255 at (max X, max Z).
fn layer_level(i: u32, j: u32, w: u32, h: u32) -> u8 {
    (255.0 * (i as f64 / (w - 1) as f64) * (j as f64 / (h - 1) as f64)).round() as u8
}

fn write_png(path: &std::path::Path, w: u32, h: u32, sixteen: bool, data: &[u8]) -> Result<(), String> {
    let f = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut e = png::Encoder::new(std::io::BufWriter::new(f), w, h);
    e.set_color(png::ColorType::Grayscale);
    e.set_depth(if sixteen { png::BitDepth::Sixteen } else { png::BitDepth::Eight });
    let mut wr = e.write_header().map_err(|e| e.to_string())?;
    wr.write_image_data(data).map_err(|e| e.to_string())
}

fn bits(h: &Heightfield) -> Vec<u32> {
    h.heights().iter().map(|v| v.to_bits()).collect()
}

impl Script {
    pub fn new(dir: PathBuf, samples: u32) -> Self {
        Self {
            dir,
            samples,
            step: 0,
            frame: 0,
            steps: steps(),
            scale: 1.0,
            started: false,
            checks: vec![],
            frames: vec![],
            worst: vec![],
            initial: vec![],
            protected_before: vec![],
            pending_pos: None,
            mark: None,
            dabs: 0,
            import_phase: 0,
            import_heights: vec![],
            outputs: vec![],
            splines_before_cancel: 0,
        }
    }

    fn check(&mut self, name: impl Into<String>, ok: bool, detail: impl Into<String>) {
        self.checks.push((name.into(), ok, detail.into()));
    }

    fn world_to_screen(&self, app: &EditorApp, x: f32, z: f32) -> Option<[f32; 2]> {
        let (x, z) = (x * self.scale, z * self.scale);
        let y = app.comp_height_world(x, z).unwrap_or(0.0);
        crate::viewport::project(app, Vec3::new(x, y, z)).map(|p| [p.x - app.viewport.left(), p.y - app.viewport.top()])
    }

    /// Replaces real pointer input for this frame.
    pub fn pointer(&mut self, _real: PointerFrame, size: egui::Vec2) -> PointerFrame {
        let c = [size.x * 0.5, size.y * 0.5];
        let mut f = PointerFrame { pos: Some(self.pending_pos.unwrap_or(c)), hovered: true, focused: true, ..Default::default() };
        let Some(step) = self.steps.get(self.step) else { return f };
        let (k, n) = (self.frame, step.frames);
        match step.input {
            Input::Idle => {}
            Input::Orbit => {
                f.middle_down = true;
                f.middle_pressed = k == 0;
                f.delta = [5.0, 0.5];
            }
            Input::Pan => {
                f.middle_down = true;
                f.middle_pressed = k == 0;
                f.shift = true;
                f.delta = [-2.0, 1.0];
            }
            Input::Zoom => f.scroll = if k % 2 == 0 { 30.0 } else { -25.0 },
            Input::Stroke { shift, ctrl, escape_at, .. } => {
                f.primary_down = k + 2 < n;
                f.primary_pressed = k == 0;
                f.shift = shift;
                f.ctrl = ctrl;
                f.escape = escape_at == Some(k);
            }
            Input::Clicks { points } | Input::ClicksDouble { points } | Input::ClicksEscape { points } => {
                if ((k / 2) as usize) < points.len() {
                    f.primary_down = k % 2 == 0;
                    f.primary_pressed = k % 2 == 0;
                }
                match step.input {
                    Input::ClicksDouble { points } => f.double_click = k as usize == 2 * points.len() - 1,
                    Input::ClicksEscape { points } => f.escape = k as usize == 2 * points.len() + 1,
                    _ => {}
                }
            }
        }
        f
    }

    pub fn before_frame(&mut self, app: &mut EditorApp, _ctx: &egui::Context) {
        if !self.started {
            self.started = true;
            std::fs::create_dir_all(&self.dir).ok();
            let n = self.samples.max(64);
            self.scale = n as f32 / 512.0;
            let spec = TerrainSpec::from_footprint(n as f32 * 4.0, n as f32 * 3.0, 4.0).expect("valid spec");
            app.replace_document(astraeus_core::Document::from_base(&Heightfield::flat(spec, 0.0).unwrap()), None, 2);
            self.initial = bits(&app.comp);
            // Orientation fixture export, independent of the demo terrain.
            let fx = astraeus_core::Document::from_base(&EditorApp::fixture(TerrainSpec::from_footprint(256.0, 192.0, 4.0).unwrap()));
            let fc = fx.composite();
            let mut m = Vec::new();
            fx.resolve_materials(&fc, fx.spec.full_rect(), &mut m);
            let s = ExportSettings { min_height: 0.0, max_height: 200.0, resolution: Resolution::Native, colormap: true };
            let ctx = astraeus_project::ExportContext { terrain: fx.spec, water_level: None, layers: 1, splines: 0, meshes: 0, edition: astraeus_core::Edition::Pro };
            let r = astraeus_project::export::prepare(&fc, &m, &s)
                .and_then(|img| astraeus_project::export::write_export(&self.dir.join("fixture.png"), &img, &s, &ctx).map_err(|e| e.to_string()));
            self.check("export orientation fixture", r.is_ok(), format!("{:?}", r.map(|r| (r.width_px, r.height_px))));
            let (w, h) = (spec.columns, spec.rows);
            let px: Vec<u8> = (0..h).flat_map(|j| (0..w).flat_map(move |i| demo_level(i, j, w, h).to_be_bytes())).collect();
            let r = write_png(&self.dir.join("demo_heightmap_16bit.png"), w, h, true, &px);
            self.check("write 16-bit PNG demo heightmap", r.is_ok(), format!("{w} x {h} {r:?}"));
            self.import_heights = (0..h).flat_map(|j| (0..w).map(move |i| (demo_level(i, j, w, h) as f64 / 65535.0 * 60.0) as f32)).collect();
            let (lw, lh) = (w / 2, h / 2);
            let px: Vec<u8> = (0..lh).flat_map(|j| (0..lw).map(move |i| layer_level(i, j, lw, lh))).collect();
            let r = write_png(&self.dir.join("layer_8bit.png"), lw, lh, false, &px);
            self.check("write 8-bit PNG layer map (half resolution)", r.is_ok(), format!("{lw} x {lh} {r:?}"));
        }
        let Some(step) = self.steps.get(self.step) else { return };
        let (name, k, input, frames) = (step.name, self.frame, step.input, step.frames);
        if k == 0 {
            self.setup_step(app, name);
        }
        self.pending_pos = match input {
            Input::Stroke { path, .. } => {
                let t = (k as f32 / frames.saturating_sub(3).max(1) as f32).min(1.0);
                let seg = (path.len() - 1) as f32 * t;
                let i = (seg.floor() as usize).min(path.len() - 2);
                let u = seg - i as f32;
                let (a, b) = (path[i], path[i + 1]);
                self.world_to_screen(app, a.0 + (b.0 - a.0) * u, a.1 + (b.1 - a.1) * u)
            }
            Input::Clicks { points } | Input::ClicksDouble { points } | Input::ClicksEscape { points } => {
                points.get((k / 2) as usize).and_then(|p| self.world_to_screen(app, p.0, p.1))
            }
            _ => None,
        };
    }

    fn last_label(&mut self, app: &EditorApp, expect: &str) {
        let (labels, idx) = app.history.labels();
        let l = labels.get(idx).copied().unwrap_or("").to_string();
        self.check(format!("stroke recorded as '{expect}'"), l == expect, l);
    }

    fn changed(&mut self, app: &EditorApp, name: &str) {
        let now = bits(&app.comp);
        let ok = self.mark.as_ref().is_some_and(|m| *m != now);
        self.check(name, ok, "");
        self.mark = Some(now);
    }

    fn protected_unchanged(&mut self, app: &EditorApp, name: &str) {
        let bad = self.protected_before.iter().filter(|(i, j, b)| app.comp.get(*i, *j).to_bits() != *b).count();
        self.check(name, bad == 0 && !self.protected_before.is_empty(), format!("{bad} of {} changed", self.protected_before.len()));
    }

    fn setup_step(&mut self, app: &mut EditorApp, name: &str) {
        let sc = self.scale;
        let tool = crate::app::Command::Tool;
        match name {
            "help window" => app.request(crate::app::Command::Help),
            "import heightmap" => {
                self.import_phase = 0;
                app.import_file_chosen(ImportMode::NewProject, self.dir.join("demo_heightmap_16bit.png"));
            }
            "import cancel" | "import layer" => {
                if name == "import cancel" {
                    let m = app.doc.meshes.first().map(|m| m.position).unwrap_or([0.0; 3]);
                    let (tx, tz) = (MESH_DRAG[1].0 * sc, MESH_DRAG[1].1 * sc);
                    let moved = ((m[0] - tx).powi(2) + (m[2] - tz).powi(2)).sqrt() < 4.0 * sc + 4.0;
                    let on_ground = app.comp_height_world(m[0], m[2]).is_some_and(|h| (h - m[1]).abs() < 0.01);
                    self.check("dragging a mesh moves it over the terrain and snaps it", moved && on_ground, format!("at {:.1}, {:.1}, {:.1}", m[0], m[1], m[2]));
                    self.check("meshes never change terrain heights", self.mark.as_ref() == Some(&bits(&app.comp)), "");
                }
                self.import_phase = 0;
                self.mark = Some(bits(&app.comp));
                app.import_file_chosen(ImportMode::Layer, self.dir.join("layer_8bit.png"));
            }
            "raise mountain A" => {
                app.camera.top();
                app.camera.ortho = true;
                app.frame_terrain();
                app.run(tool(ToolId::Sculpt(Tool::RaiseLower)));
                app.brush.radius = 160.0 * sc;
                app.brush.raise_rate = 120.0;
            }
            "raise mountain B" => {
                self.changed(app, "raise stroke builds a mountain");
                self.last_label(app, "Raise");
                app.brush.radius = 140.0 * sc;
            }
            "clay" => {
                self.changed(app, "second mountain");
                app.run(tool(ToolId::Sculpt(Tool::Clay)));
                app.brush.radius = 60.0 * sc;
            }
            "scrape" => {
                self.changed(app, "clay changes terrain");
                app.run(tool(ToolId::Sculpt(Tool::Scrape)));
            }
            "terrace" => {
                self.changed(app, "scrape changes terrain");
                app.run(tool(ToolId::Sculpt(Tool::Terrace)));
            }
            "noise brush" => {
                self.changed(app, "terrace changes terrain");
                app.run(tool(ToolId::Sculpt(Tool::Noise)));
            }
            "smooth (shift)" => {
                self.changed(app, "noise brush changes terrain");
                app.run(tool(ToolId::Sculpt(Tool::RaiseLower)));
                app.brush.radius = 120.0 * sc;
            }
            "lower (ctrl)" => {
                self.changed(app, "shift-smooth changes terrain");
                self.last_label(app, "Smooth");
                app.brush.radius = 60.0 * sc;
            }
            "flatten base" => {
                self.changed(app, "ctrl lowers");
                self.last_label(app, "Lower");
                app.run(tool(ToolId::Sculpt(Tool::Flatten)));
                app.brush.radius = 110.0 * sc;
                app.brush.flatten_mode = FlattenTarget::Fixed;
                app.brush.flatten_elevation = 30.0;
                app.brush.flatten_rate = 0.99;
            }
            "protect base" => {
                let h = app.comp_height_world(-500.0 * sc, 250.0 * sc).unwrap_or(f32::NAN);
                self.check("flatten reaches the numeric target", (h - 30.0).abs() < 0.5, format!("base centre at {h:.3} studs"));
                app.run(tool(ToolId::Protect));
                app.mask_to_layer = false;
                app.brush.radius = 90.0 * sc;
                app.brush.falloff = astraeus_core::Falloff::Constant;
            }
            "raise across protected base" => {
                let cols = app.doc.spec.columns;
                let p = app.doc.protect.to_vec();
                self.protected_before = p
                    .iter()
                    .enumerate()
                    .filter(|(_, v)| **v >= 1.0)
                    .map(|(k, _)| {
                        let (i, j) = (k as u32 % cols, k as u32 / cols);
                        (i, j, app.comp.get(i, j).to_bits())
                    })
                    .collect();
                let n = self.protected_before.len();
                self.check("protection painted", n > 50, format!("{n} fully protected samples"));
                app.brush.falloff = astraeus_core::Falloff::Smooth;
                app.run(tool(ToolId::Sculpt(Tool::RaiseLower)));
                app.brush.radius = 120.0 * sc;
            }
            "cancel stroke with Esc" => {
                self.protected_unchanged(app, "protected samples unchanged by a raise stroke across them");
                self.mark = Some(bits(&app.comp));
            }
            "road" => {
                let same = self.mark.as_ref() == Some(&bits(&app.comp));
                self.check("Esc cancels a stroke and restores the terrain exactly", same && app.op.is_none(), "");
                app.run(tool(ToolId::Spline(SplineKind::Road)));
                app.selected_spline = None;
            }
            "river" => {
                let ok = app.doc.splines.iter().any(|s| s.kind == SplineKind::Road && s.points.len() == ROAD.len());
                self.check("road created by clicking", ok, format!("{} splines", app.doc.splines.len()));
                app.run(crate::app::Command::ApplyRamp);
                self.check("Enter finishes the spline being placed", app.placing.is_none(), "");
                app.run(tool(ToolId::Spline(SplineKind::River)));
                app.selected_spline = None;
            }
            "path" => {
                let ok = app
                    .doc
                    .splines
                    .iter()
                    .find(|s| s.kind == SplineKind::River)
                    .is_some_and(|r| r.points.len() == RIVER.len() && r.points.windows(2).all(|w| w[1].y <= w[0].y));
                self.check("river created, flowing downhill", ok, "");
                app.run(crate::app::Command::ApplyRamp);
                app.run(tool(ToolId::Spline(SplineKind::Path)));
                app.selected_spline = None;
            }
            "ridge" => {
                let ok = app.doc.splines.iter().any(|s| s.kind == SplineKind::Path && s.points.len() == PATH.len());
                self.check("path created by clicking", ok, "");
                app.run(crate::app::Command::ApplyRamp);
                app.run(tool(ToolId::Spline(SplineKind::Ridge)));
                app.selected_spline = None;
            }
            "cancel spline with Esc" => {
                let ok = app.doc.splines.iter().any(|s| s.kind == SplineKind::Ridge && s.points.len() == RIDGE.len() - 1);
                self.check("double-click finishes a ridge without adding a point", ok && app.placing.is_none(), format!("{} splines", app.doc.splines.len()));
                self.splines_before_cancel = app.doc.splines.len();
                app.run(tool(ToolId::Spline(SplineKind::Valley)));
                app.selected_spline = None;
            }
            "paint snow" => {
                let ok = app.doc.splines.len() == self.splines_before_cancel && app.placing.is_none() && app.doc.splines.iter().all(|s| s.kind != SplineKind::Valley);
                self.check("Esc cancels the spline being placed", ok, format!("{} splines", app.doc.splines.len()));
                self.protected_unchanged(app, "protected samples unchanged by splines");
                app.edit("Spline materials", |d| {
                    for s in &mut d.splines {
                        match s.kind {
                            SplineKind::Road => s.material = Some(Material::Asphalt),
                            SplineKind::River => s.material = Some(Material::Mud),
                            SplineKind::Path => s.material = Some(Material::Cobblestone),
                            _ => {}
                        }
                    }
                    d.water_level = Some(30.0);
                });
                app.run(tool(ToolId::Material));
                app.paint_material = Material::Snow;
                app.brush.radius = 60.0 * sc;
            }
            "material rules" => {
                let snow = app.doc.material_paint.to_vec().iter().filter(|m| **m == Material::Snow.index()).count();
                self.check("snow painted", snow > 20, format!("{snow} samples"));
                app.edit("Edit material rules", |d| {
                    d.material_rules = vec![
                        MaterialRule { min_slope_deg: 38.0, ..MaterialRule::new(Material::Rock) },
                        MaterialRule { min_slope_deg: 20.0, ..MaterialRule::new(Material::Ground) },
                    ];
                    d.default_material = Material::Grass;
                });
                app.view.color_mode = astraeus_render::ColorMode::Material;
            }
            "procedural noise" => {
                let params = NoiseParams { amplitude: 25.0, feature_size: 180.0 * sc, ..Default::default() };
                app.dialogs.open_operation(OperationSpec::Noise { params, scope: Scope::WholeTerrain }, None);
                let spec = app.dialogs.operation.as_ref().unwrap().spec.clone();
                app.start_operation(spec, OpPurpose::Preview);
            }
            "cancel erosion" => {
                let ok = app.doc.layers.iter().any(|l| matches!(l.source, astraeus_core::LayerSource::Noise { .. })) && app.preview.is_none();
                self.check("noise preview applied as an editable layer", ok, format!("{} layers", app.doc.layers.len()));
                self.protected_unchanged(app, "protected samples unchanged by procedural noise");
                self.mark = Some(bits(&app.comp));
                let params = astraeus_core::erosion::ThermalParams { iterations: 2000, ..Default::default() };
                app.dialogs.open_operation(OperationSpec::Thermal { params, scope: Scope::WholeTerrain }, None);
                let spec = app.dialogs.operation.as_ref().unwrap().spec.clone();
                app.start_operation(spec, OpPurpose::Preview);
            }
            "ramp" => {
                let unchanged = self.mark.as_ref() == Some(&bits(&app.comp)) && app.preview.is_none();
                self.check("cancelled erosion leaves terrain and layers unchanged", unchanged, format!("{} layers", app.doc.layers.len()));
                app.run(tool(ToolId::Ramp));
                app.ramp.width = 40.0 * sc;
                app.ramp.falloff = 20.0 * sc;
            }
            "apply ramp" => {
                if let Some(start) = app.ramp.start
                    && let Some(e) = app.ramp.end.as_mut() {
                        e[2] = start[2] + 40.0;
                    }
                app.run(crate::app::Command::ApplyRamp);
                self.last_label(app, "Ramp");
                let (a, b) = (RAMP[0], RAMP[1]);
                let mid = app.comp_height_world((a.0 + b.0) * 0.5 * sc, a.1 * sc).unwrap_or(f32::NAN);
                let e0 = app.comp_height_world(a.0 * sc, a.1 * sc).unwrap_or(0.0);
                let e1 = app.comp_height_world(b.0 * sc, b.1 * sc).unwrap_or(0.0);
                self.check("ramp is linear between its ends", (mid - (e0 + e1) * 0.5).abs() < 1.0 && (e1 - e0 - 40.0).abs() < 2.0, format!("ends {e0:.2} / {e1:.2}, middle {mid:.2}"));
            }
            "stamp" => {
                app.run(tool(ToolId::Stamp));
                app.stamp_index = 2;
                app.stamp_rotation = 30.0;
                app.stamp_intensity = 30.0;
                app.brush.radius = 80.0 * sc;
            }
            "rect select" => {
                self.last_label(app, "Stamp Crater");
                app.run(tool(ToolId::SelectRect));
                app.selection_feather = 10.0;
            }
            "layer visibility" => {
                let sel = app.doc.selection_active && app.doc.bounding_rect_of_selection().is_some();
                self.check("rectangle drag creates a feathered selection", sel, "");
                app.run(crate::app::Command::SelectNone);
                let before = bits(&app.comp);
                let id = app.doc.layers.last().unwrap().id;
                app.edit("Hide layer", |d| d.layer_mut(id).unwrap().visible = false);
                let hidden = bits(&app.comp) != before;
                let refuse = app.doc.editable_layer(id).is_err();
                app.edit("Show layer", |d| d.layer_mut(id).unwrap().visible = true);
                self.check("hiding a layer removes its effect; showing restores it exactly", hidden && bits(&app.comp) == before, "");
                self.check("hidden layers refuse edits", refuse, "");
            }
            "path painter" => {
                app.run(tool(ToolId::PathPaint));
                app.path_paint = crate::viewport::PathPaint { width: 8.0 * sc.max(0.5), softness: 6.0, material: Some(Material::Cobblestone) };
                self.mark = Some(bits(&app.comp));
                app.take_compare_snapshot(); // F112: compared after the path is painted
                // F114: a transparent-background capture of the 3D view, checked in the next step.
                app.capture.background = crate::capture::Background::Transparent;
                app.capture.shot = Some(self.dir.join("capture.png"));
            }
            "flythrough" => {
                // F119: record a 1-second flythrough (30 frames) that ends at the current view; checked at "mesh import".
                let c = &app.camera;
                let end = astraeus_core::document::CameraBookmark { name: String::new(), target: c.target.into(), yaw: c.yaw, pitch: c.pitch, distance: c.distance, ortho: c.ortho };
                let start = astraeus_core::document::CameraBookmark { yaw: c.yaw - 0.6, distance: c.distance * 1.3, ..end.clone() };
                (app.doc.flythrough, app.doc.flythrough_seconds) = (vec![start, end], 1.0);
                let fly = self.dir.join("fly");
                std::fs::create_dir_all(&fly).ok();
                app.fly = Some((std::time::Instant::now(), Some((fly, 0, 30))));
                // F120: a before/after slider page from the path painter's snapshot (taken in "path painter").
                app.ba_export = Some(self.dir.join("before-after.html"));
                app.share_export = Some(self.dir.join("demo.astshare")); // F140
                // F125: a solid red reference image at full opacity shows in the recorded frames.
                let s = app.doc.spec;
                app.renderer.upload_reference(&app.rs.queue, &[255u8, 0, 0, 255].repeat(s.sample_count()));
                (app.reference, app.view.reference_opacity) = (Some("red".into()), 1.0);
            }
            "mesh import" => {
                let frames = std::fs::read_dir(self.dir.join("fly")).map(|d| d.flatten().filter(|e| e.file_name().to_string_lossy().starts_with("fly_")).count()).unwrap_or(0);
                self.check("flythrough: a recording writes one PNG per frame and then stops", frames == 30 && app.fly.is_none(), format!("{frames} frames"));
                let red = std::fs::File::open(self.dir.join("fly").join("fly_00030.png")).ok().and_then(|f| {
                    let mut r = png::Decoder::new(std::io::BufReader::new(f)).read_info().ok()?;
                    let mut buf = vec![0; r.output_buffer_size()?];
                    let info = r.next_frame(&mut buf).ok()?;
                    let px = &buf[..info.buffer_size()];
                    Some(px.chunks(4).filter(|p| p[0] > 200 && p[1] < 60 && p[2] < 60).count() as f32 / (px.len() / 4) as f32)
                });
                self.check("reference image overlay is drawn over the terrain", red.is_some_and(|r| r > 0.05), format!("{red:?} of the frame red"));
                (app.reference, app.view.reference_opacity) = (None, 0.0);
                let shared = std::fs::read(self.dir.join("demo.astshare")).map_err(|e| e.to_string()).and_then(|b| astraeus_project::share::decode_share(&b));
                let ok = shared.as_ref().is_ok_and(|(d, t)| d.spec == app.doc.spec && t.starts_with(b"\x89PNG") && d.layers.len() == app.doc.layers.len());
                self.check("share file: project and thumbnail written and read back", ok, shared.err().unwrap_or_default());
                let html = std::fs::read_to_string(self.dir.join("before-after.html")).unwrap_or_default();
                self.check("before/after slider page holds both views", html.matches("data:image/png;base64,").count() == 2 && html.len() > 10_000, format!("{} bytes", html.len()));
                // F81: the path painter drag is one undo step that reshapes the strip and paints it.
                self.last_label(app, "Paint path");
                self.changed(app, "path painter changes the terrain along the stroke");
                let cobble = app.doc.material_paint.to_vec().iter().filter(|m| **m == Material::Cobblestone.index()).count();
                self.check("path painter paints its material on the strip", cobble > 20, format!("{cobble} samples"));
                let differs = app.compare.as_ref().is_some_and(|c| bits(c) != bits(&app.comp));
                app.set_show_before(true);
                let shown = app.show_before && app.dirty == Some(app.doc.spec.full_rect());
                app.set_show_before(false);
                self.check("before/after: the snapshot keeps the old heights and the view can switch to it", differs && shown && !app.show_before, "");
                app.compare = None;
                app.capture.background = crate::capture::Background::Default;
                let cap = std::fs::File::open(self.dir.join("capture.png")).ok().and_then(|f| {
                    let mut r = png::Decoder::new(std::io::BufReader::new(f)).read_info().ok()?;
                    let mut buf = vec![0; r.output_buffer_size()?];
                    let info = r.next_frame(&mut buf).ok()?;
                    let px = &buf[..info.buffer_size()];
                    let opaque = px.chunks(4).filter(|p| p[3] == 255).count();
                    let clear = px.chunks(4).filter(|p| p[3] == 0).count();
                    Some((info.width, info.height, opaque, clear))
                });
                let ok = cap.is_some_and(|(w, h, o, c)| w > 100 && h > 100 && o > 1000 && c > 1000);
                self.check("screenshot: the 3D view is read back and saved as PNG (transparent background)", ok, format!("{cap:?}"));
                let obj = self.dir.join("rock.obj");
                let mut t = String::new();
                let r = 20.0 * sc;
                for (x, y, z) in [(-1.0, 0.0, -1.0), (1.0, 0.0, -1.0), (1.0, 0.0, 1.0), (-1.0, 0.0, 1.0), (0.0, 1.6, 0.0)] {
                    t += &format!("v {} {} {}\n", x * r, y * r, z * r);
                }
                t += "f 1 2 5\nf 2 3 5\nf 3 4 5\nf 4 1 5\nf 4 3 2 1\n";
                let _ = std::fs::write(&obj, t);
                app.camera.target = glam::Vec3::new(0.0, app.camera.target.y, 0.0);
                app.add_mesh_object(obj);
                app.add_mesh_object(self.dir.join("does-not-exist.obj"));
            }
            "mesh drag" => {
                let loaded = app.doc.meshes.iter().filter(|m| app.mesh_assets.get(&m.path).is_some_and(|a| a.data.is_some())).count();
                let missing = app.doc.meshes.iter().filter(|m| app.mesh_assets.get(&m.path).is_some_and(|a| a.error.is_some())).count();
                self.check("OBJ mesh imported; missing file reported", loaded == 1 && missing == 1, format!("{loaded} loaded, {missing} missing"));
                self.mark = Some(bits(&app.comp));
                app.selected_mesh = app.doc.meshes.first().map(|m| m.id);
                app.run(tool(ToolId::Objects));
            }
            "water and objects (1.2)" => self.add_schema_12_content(app),
            "undo and redo all" => {
                let final_bits = bits(&app.comp);
                let final_doc = app.doc.clone();
                let mut n = 0;
                while app.history.can_undo() {
                    app.undo();
                    n += 1;
                }
                let back = bits(&app.comp) == self.initial && app.doc.splines.is_empty() && app.doc.layers.len() == 1 && app.doc.meshes.is_empty() && app.doc.lakes.is_empty() && app.doc.roblox_settings.is_none();
                for _ in 0..n {
                    app.redo();
                }
                let fwd = bits(&app.comp) == final_bits
                    && app.doc.splines == final_doc.splines
                    && app.doc.material_paint.to_vec() == final_doc.material_paint.to_vec()
                    && app.doc.protect.to_vec() == final_doc.protect.to_vec()
                    && app.doc.meshes == final_doc.meshes
                    && app.doc.lakes == final_doc.lakes
                    && app.doc.waterfalls == final_doc.waterfalls
                    && app.doc.roblox_settings == final_doc.roblox_settings;
                self.check(format!("undo {n} steps restores the start exactly"), back, "");
                self.check(format!("redo {n} steps restores the result exactly"), fwd, "");
            }
            "save and reopen" => {
                let p = self.dir.join("demo.astraeus");
                let saved = astraeus_project::save_document(&p, &app.doc);
                let before = std::fs::read(&p).unwrap_or_default();
                let failed = astraeus_project::save_document(&self.dir, &app.doc).is_err();
                let kept = std::fs::read(&p).unwrap_or_default() == before;
                self.check("failed save keeps the previous project", failed && kept, "");
                match astraeus_project::load_document(&p) {
                    Ok((d, v)) => {
                        let c = d.composite();
                        let same = bits(&c) == bits(&app.comp)
                            && d.splines == app.doc.splines
                            && d.layers.len() == app.doc.layers.len()
                            && d.layers.iter().zip(&app.doc.layers).all(|(a, b)| a.source == b.source && a.name == b.name)
                            && d.protect.to_vec() == app.doc.protect.to_vec()
                            && d.material_paint.to_vec() == app.doc.material_paint.to_vec()
                            && d.material_rules == app.doc.material_rules
                            && d.meshes == app.doc.meshes
                            && d.lakes == app.doc.lakes
                            && d.waterfalls == app.doc.waterfalls
                            && d.ocean_coverage == app.doc.ocean_coverage
                            && d.roblox_settings == app.doc.roblox_settings
                            && d.markers == app.doc.markers;
                        let prov = d.imports == app.doc.imports && d.imports.len() == 2 && d.project_id == app.doc.project_id;
                        self.check("reopen preserves import provenance (2 records) and project ID", prov, format!("{} records", d.imports.len()));
                        self.check("save + reopen preserves heights, layers, splines, masks, materials and meshes", saved.is_ok() && v == astraeus_project::project::VERSION && same, format!("{saved:?}, version {v}"));
                        app.replace_document(d, Some(p), v);
                        let again = bits(&app.comp) == bits(&c);
                        self.check("reopened project evaluates identically in the editor", again, "");
                    }
                    Err(e) => self.check("save + reopen", false, e.to_string()),
                }
            }
            "export" => {
                let s = ExportSettings::from_data(&app.comp);
                let mats = app.resolved_materials();
                let r = astraeus_project::export::prepare(&app.comp, &mats, &s)
                    .and_then(|img| astraeus_project::export::write_export(&self.dir.join("demo.png"), &img, &s, &app.export_context()).map_err(|e| e.to_string()));
                // Raw composite for independent comparison (little-endian f32, row-major).
                let raw: Vec<u8> = app.comp.heights().iter().flat_map(|h| h.to_le_bytes()).collect();
                let _ = std::fs::write(self.dir.join("composite.f32"), raw);
                let ok = r.as_ref().is_ok_and(|r| r.materials.len() >= 3);
                self.check("export heightmap, colormap, metadata and instructions", ok, format!("{:?}", r.map(|r| (r.width_px, r.height_px, r.materials))));
                if let Ok(m) = std::fs::metadata(self.dir.join("demo.png")) {
                    self.outputs.push(("demo.png", m.len()));
                }
            }
            "export package" => {
                use astraeus_project::wfg;
                let mats = app.resolved_materials();
                // [wave2:B] begin
                if app.doc.vegetation.len() < 2 {
                    crate::vegetation_ui::add_self_test_layers(&mut app.doc);
                }
                // [wave2:B] end
                let t0 = std::time::Instant::now();
                let plan = wfg::plan(&app.doc, "Self-test world", &app.comp, &mats);
                let p = self.dir.join("demo.wfgworld");
                let written = wfg::write(&p, &plan, app.edition());
                let ms = t0.elapsed().as_secs_f64() * 1000.0;
                let before = std::fs::read(&p).unwrap_or_default();
                let refused = wfg::write(&self.dir, &plan, app.edition()).is_err();
                let intact = std::fs::read(&p).unwrap_or_default() == before;
                self.check("failed package write leaves the previous package intact", refused && intact, "");
                let rev0 = app.doc.export_revision;
                app.package_written(p.clone(), written.as_ref().map(|n| *n).map_err(|e| e.to_string()), &plan);
                self.check("package export increments the export revision (undoable edit)", app.doc.export_revision == rev0 + 1, format!("revision {}", app.doc.export_revision));
                let bytes = std::fs::read(&p).unwrap_or_default();
                self.outputs.push(("demo.wfgworld", bytes.len() as u64));
                match wfg::read(&bytes) {
                    Ok(pkg) => {
                        let h = wfg::heights(&pkg).unwrap_or_default();
                        let same_h = h.len() == app.comp.heights().len() && h.iter().zip(app.comp.heights()).all(|(a, b)| a.to_bits() == b.to_bits());
                        // Lake shorelines are baked into the exported materials (§8.1).
                        let mut expect_m = mats.clone();
                        {
                            use astraeus_core::water;
                            let d = &app.doc;
                            let mut lakes = d.lakes.clone();
                            let ocean = d.water_level.map(|w| water::Ocean { surface: w, coverage: d.ocean_coverage });
                            let (b, _) = water::bodies_raster(&d.spec, app.comp.heights(), ocean, &mut lakes);
                            water::bake_shorelines(&d.spec, app.comp.heights(), &b, &lakes, &mut expect_m);
                        }
                        let same_m = wfg::materials(&pkg) == Some(&expect_m[..]) && expect_m != mats;
                        let id = pkg.manifest.project.get("id").and_then(|v| v.as_str()) == Some(app.doc.project_id.as_str());
                        let rev = pkg.manifest.project.get("export_revision").and_then(|v| v.as_u64()) == Some(rev0 + 1);
                        let s = app.doc.spec;
                        let world = pkg.manifest.world.samples == [s.columns, s.rows] && pkg.manifest.world.origin == s.origin;
                        self.check("package parses; heights bit-exact, materials equal (plus the baked shoreline)", same_h && same_m, format!("{} bytes in {ms:.0} ms", bytes.len()));
                        self.check("package manifest: project ID, revision, samples and origin", id && rev && world, format!("{} components", pkg.manifest.components.len()));
                        let fp_ok = pkg.manifest.components.iter().all(|c| wfg::fingerprint_value(c) == c["fingerprint"].as_str().unwrap_or(""));
                        let parsed = wfg::splines(&pkg);
                        let blocks = parsed.len() == app.doc.splines.len()
                            && parsed.iter().all(|s| s.is_ok())
                            && app.doc.splines.iter().all(|d| parsed.iter().flatten().any(|s| s.uuid == d.uuid && s.kind == d.kind && s.points.len() == d.points.len()));
                        let base = wfg::height_base(&pkg);
                        let base_ok = base.as_ref().is_some_and(|b| b.len() == h.len() && b.iter().zip(&h).any(|(a, c)| a != c));
                        let schema = pkg.manifest.schema == [1, 2] && pkg.manifest.project["revision_parent"].is_null();
                        self.check("package 1.2: schema, fingerprints recompute, spline blocks parse, height_base differs from height", schema && fp_ok && blocks && base_ok, format!("{} spline components; schema {schema}, fingerprints {fp_ok}, blocks {blocks}, height_base {base_ok}", parsed.len()));
                        self.check_schema_12(app, &pkg, &mats);
                        let veg = astraeus_project::wfg_vegetation::read_components(&pkg).iter().filter(|r| r.is_ok()).count();
                        self.check("package carries vegetation layers", veg >= 2, format!("{veg} vegetation.scatter layers"));
                    }
                    Err(e) => self.check("package parses", false, e.to_string()),
                }
                let mut bad = bytes.clone();
                let n = bad.len();
                bad[n - 5] ^= 0x40;
                self.check("corrupted package byte is rejected by checksum", wfg::read(&bad).is_err(), "");
                self.run_verifier(&p, "the 1.2 package");
                self.check("truncated package is rejected", wfg::read(&bytes[..n - 1]).is_err(), "");
            }
            "export link" => {
                use astraeus_project::wfg;
                let mats = app.resolved_materials();
                let full = wfg::plan(&app.doc, "Self-test world", &app.comp, &mats);
                let plan = wfg::link_plan(&app.doc, "Self-test world", &app.comp, &mats);
                let p = self.dir.join(format!("demo.{}", wfg::LINK_EXTENSION));
                let (rev0, state0) = (app.doc.export_revision, app.history.state_id());
                let written = wfg::write_link(&p, &plan, app.edition());
                let bytes = std::fs::read(&p).unwrap_or_default();
                self.outputs.push(("demo.astlink", bytes.len() as u64));
                let ok = match wfg::read(&bytes) {
                    Ok(pkg) => {
                        let ids: Vec<&str> = pkg.manifest.payloads.iter().map(|e| e.id.as_str()).collect();
                        let same_h = wfg::heights(&pkg).is_some_and(|h| h.iter().zip(app.comp.heights()).all(|(a, b)| a.to_bits() == b.to_bits()) && h.len() == app.comp.heights().len());
                        ids == ["terrain.height", "terrain.materials"] && pkg.manifest.components.is_empty() && same_h && wfg::materials(&pkg) == Some(&full.materials[..])
                    }
                    Err(_) => false,
                };
                let untouched = app.doc.export_revision == rev0 && app.history.state_id() == state0;
                self.check("Link package: terrain payloads only, heights bit-exact, same paint as the package, document untouched", written.is_ok() && ok && untouched, format!("{} bytes, {:?}", bytes.len(), written.err()));
                self.run_verifier(&p, "the Link package");
            }
            "revision 2 package" => self.revision_two(app),
            "export luau" => {
                let mats = app.resolved_materials();
                match astraeus_project::luau::generate(&app.doc.project_id, app.doc.export_revision, "Self-test world", &app.comp, &mats, app.doc.water_level) {
                    Ok(l) => {
                        let p = self.dir.join("demo_terrain.lua");
                        let ok = std::fs::write(&p, &l.source).is_ok();
                        self.outputs.push(("demo_terrain.lua", l.source.len() as u64));
                        let chunked = l.chunks == (l.columns.div_ceil(32) * l.rows.div_ceil(32)) as usize && l.source.matches("WriteVoxels(").count() == 1;
                        let ids = l.source.contains(&app.doc.project_id) && !l.source.contains(&self.dir.display().to_string());
                        self.check("generated Luau: chunked data + one decoder, IDs, no local paths", ok && chunked && ids, format!("{} KB, {} chunks, warnings {:?}", l.source.len() / 1024, l.chunks, l.warnings));
                    }
                    Err(e) => self.check("generated Luau", false, e),
                }
            }
            _ => {}
        }
    }

    /// Schema 1.2 content: a stream, a custom modifier, a valley, a road with a linear point and a
    /// shoulder, ocean mask coverage, one lake, a waterfall, Roblox terrain settings, an object.
    fn add_schema_12_content(&mut self, app: &mut EditorApp) {
        use astraeus_core::spline::{PointMode, Spline};
        use astraeus_core::water::{Lake, OceanCoverage, RobloxSettings, Waterfall};
        use astraeus_core::{ControlPoint, MeshObject};
        let sc = self.scale;
        let g = |app: &EditorApp, x: f32, z: f32| app.comp.surface_height(x * sc, z * sc).unwrap_or(0.0);
        let stream_pts: Vec<ControlPoint> = [(600.0, -300.0), (780.0, -170.0), (950.0, -60.0)].iter().map(|&(x, z)| ControlPoint::new(x * sc, z * sc, g(app, x, z) - 0.5)).collect();
        let custom: Vec<ControlPoint> = [(-950.0, -100.0), (-750.0, -40.0)].iter().map(|&(x, z)| ControlPoint::new(x * sc, z * sc, g(app, x, z))).collect();
        let valley: Vec<ControlPoint> = [(650.0, 560.0), (950.0, 650.0)].iter().map(|&(x, z)| ControlPoint::new(x * sc, z * sc, g(app, x, z))).collect();
        let (lx, lz) = (-800.0 * sc, 650.0 * sc);
        let lake_surface = g(app, -800.0, 650.0) + 4.0;
        let fall_y = g(app, 780.0, -170.0);
        app.edit("Add schema 1.2 content", |d| {
            let s = d.spec;
            let id = d.alloc_id();
            let mut st = Spline::new(id, SplineKind::Stream, "Stream 1", stream_pts[0]);
            st.points = stream_pts;
            st.make_downhill();
            st.material = Some(Material::Mud);
            st.edge_material = Some(Material::Sand);
            d.splines.push(st);
            let id = d.alloc_id();
            let mut c = Spline::new(id, SplineKind::Custom, "Custom 1", custom[0]);
            c.points = custom;
            c.settings.mode = astraeus_core::spline::SplineMode::Raise;
            c.height = 6.0;
            d.splines.push(c);
            let id = d.alloc_id();
            let mut v = Spline::new(id, SplineKind::Valley, "Valley 0", valley[0]);
            v.points = valley;
            v.points[1].depth = Some(4.0);
            d.splines.push(v);
            if let Some(r) = d.splines.iter_mut().find(|s| s.kind == SplineKind::Road) {
                r.points[1].mode = PointMode::Linear;
                r.edge = 3.0;
                r.edge_material = Some(Material::Ground);
            }
            if let Some(p) = d.splines.iter_mut().find(|s| s.kind == SplineKind::Path) {
                p.settings.bank_pct = 6.0; // F80 banking: written at path.trail v3
            }
            d.ocean_coverage = OceanCoverage::Mask;
            let id = d.alloc_id();
            let mut lake = Lake::new(id, "Lake 1", [lx, lz], lake_surface);
            let (ci, cj) = (((lx - s.origin[0]) / s.spacing) as u32, ((lz - s.origin[2]) / s.spacing) as u32);
            lake.limit = Some([ci.saturating_sub(16), cj.saturating_sub(16), (ci + 16).min(s.columns - 1), (cj + 16).min(s.rows - 1)]);
            d.lakes.push(lake);
            let id = d.alloc_id();
            d.waterfalls.push(Waterfall { id, uuid: astraeus_core::spline::new_uuid(), name: "Falls 1".into(), position: [780.0 * sc, fall_y + 6.0, -170.0 * sc], top: fall_y + 6.0, bottom: fall_y, width: 6.0, spline: None, metadata: Default::default() });
            d.roblox_settings = Some(RobloxSettings::default());
            let id = d.alloc_id();
            let mut o = MeshObject::new(id, "Crate", "", [100.0 * sc, 40.0, -50.0 * sc]);
            o.roblox_asset_id = Some("1234567890".into());
            o.layer = "props".into();
            o.pivot = astraeus_core::objects::Pivot::Bottom;
            o.rotation_deg = [0.0, 30.0, 0.0];
            d.meshes.push(o);
        });
        let n = crate::water_ui::water_mesh(app).len();
        let lake = app.water_stats.lake_samples.first().map_or(0, |x| x.1);
        self.check("water preview: ocean mask, lake and river channels drawn where W > S", n > 0 && lake > 0, format!("{} triangles, lake {lake} samples, {} wet columns", n / 3, app.water_stats.wet_columns));
        let road_v = app.doc.splines.iter().find(|s| s.kind == SplineKind::Road).map(|s| s.component_version());
        self.check("road with a linear point and a shoulder is written at path.road v3", road_v == Some(("path.road", 3)), format!("{road_v:?}"));
        let path_v = app.doc.splines.iter().find(|s| s.kind == SplineKind::Path).map(|s| s.component_version());
        self.check("banked path is written at path.trail v3", path_v == Some(("path.trail", 3)), format!("{path_v:?}"));
    }

    /// Schema 1.2 package contents: every required component type, lake raster, materials_base, no invalid component.
    fn check_schema_12(&mut self, app: &EditorApp, pkg: &astraeus_project::wfg::Package, mats: &[u8]) {
        use astraeus_project::wfg;
        let types: std::collections::BTreeSet<&str> = pkg.known.iter().map(|c| c.type_.as_str()).collect();
        let want = ["water.level", "water.lake", "water.waterfall", "path.road", "path.trail", "water.river", "water.stream", "terrain.ridge", "terrain.valley", "terrain.modifier", "object.placement", "roblox.terrain_settings", "terrain.material_rules"];
        let missing: Vec<&str> = want.iter().copied().filter(|t| !types.contains(t)).collect();
        self.check("package 1.2 holds terrain, materials, ocean, lake, waterfall, every spline kind, objects and Roblox settings", missing.is_empty() && pkg.invalid.is_empty(), format!("missing {missing:?}; invalid {:?}", pkg.invalid.iter().map(|i| (&i.id, &i.reason)).collect::<Vec<_>>()));
        let lakes: Vec<_> = wfg::lakes(pkg).into_iter().flatten().collect();
        let bodies = wfg::bodies(pkg);
        let lake_ok = lakes.len() == 1 && bodies.is_some_and(|b| b.contains(&lakes[0].index)) && wfg::ocean(pkg).is_some_and(|o| o.1);
        self.check("water.bodies holds the lake index and ocean coverage is the mask", lake_ok, format!("{} lake(s)", lakes.len()));
        let mb = pkg.payload("terrain.materials_base");
        let shore = app.doc.lakes.first().and_then(|l| l.shoreline.material).map(|m| m.index());
        let baked = wfg::materials(pkg).zip(shore).is_some_and(|(m, s)| m.iter().filter(|x| **x == s).count() >= mats.iter().filter(|x| **x == s).count());
        self.check("terrain.materials_base written with height_base; shoreline baked into terrain.materials", mb.is_some_and(|b| b.len() == mats.len()) && baked, "");
        let objs = wfg::objects(pkg);
        let crate_ok = objs.iter().any(|(id, o)| id.starts_with("object:") && o.as_ref().is_ok_and(|o| o.roblox_asset_id.as_deref() == Some("1234567890") && o.rotation_deg == [0.0, 30.0, 0.0]));
        self.check("objects exported as object.placement with asset id and YXZ rotation_deg; missing OBJ is a placeholder", crate_ok && objs.len() == app.doc.meshes.len(), format!("{} objects", objs.len()));
        let rows = wfg::readiness(&wfg::plan(&app.doc, "Self-test world", &app.comp, mats));
        let meta = rows.iter().filter(|r| r.outcome == wfg::Outcome::MetadataOnly).count();
        self.check("readiness preview lists every component (waterfall and material rules metadata only)", rows.len() == pkg.manifest.components.len() && meta >= 2, format!("{} rows, {meta} metadata only", rows.len()));
    }

    /// Runs tools/verify_package.py (independent Python reader) on the package, without a console window.
    fn run_verifier(&mut self, pkg: &std::path::Path, what: &str) {
        let name = format!("tools/verify_package.py accepts {what} (independent reader)");
        let tool = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/verify_package.py");
        let mut cmd = std::process::Command::new("python");
        cmd.arg("-I").arg(&tool).arg(pkg).arg(self.dir.join("composite.f32"));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: never show or focus a console
        }
        match cmd.output() {
            Ok(o) => {
                let out = String::from_utf8_lossy(&o.stdout).lines().next().unwrap_or("").chars().take(200).collect::<String>();
                let err = String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or("").to_string();
                self.check(&name, o.status.success(), if o.status.success() { out } else { format!("{out} {err}") });
            }
            Err(e) => self.check(&name, false, format!("python not runnable: {e}")),
        }
    }

    /// Edits the world (move a road point, change the river width, delete the ridge, add a valley), exports
    /// revision 2 next to revision 1 and checks that only the edited components' fingerprints changed.
    fn revision_two(&mut self, app: &mut EditorApp) {
        use astraeus_core::{ControlPoint, Spline};
        use astraeus_project::wfg;
        let r1 = std::fs::read(self.dir.join("demo.wfgworld")).unwrap_or_default();
        let uuid_of = |app: &EditorApp, k: SplineKind| app.doc.splines.iter().find(|s| s.kind == k).map(|s| s.uuid.clone()).unwrap_or_default();
        let (road, river, ridge, path) = (uuid_of(app, SplineKind::Road), uuid_of(app, SplineKind::River), uuid_of(app, SplineKind::Ridge), uuid_of(app, SplineKind::Path));
        let sc = self.scale;
        app.edit("Move road point", |d| {
            if let Some(s) = d.splines.iter_mut().find(|s| s.kind == SplineKind::Road) {
                s.points[1].x += 12.0 * (d.spec.spacing / 4.0);
            }
        });
        app.edit("Change river width", |d| {
            if let Some(s) = d.splines.iter_mut().find(|s| s.kind == SplineKind::River) {
                s.width += 6.0;
            }
        });
        app.edit("Delete ridge", |d| d.splines.retain(|s| s.kind != SplineKind::Ridge));
        let mut valley = String::new();
        app.edit("Add valley", |d| {
            let id = d.alloc_id();
            let mut s = Spline::new(id, SplineKind::Valley, "Valley 1", ControlPoint::new(-200.0 * sc, 500.0 * sc, 0.0));
            s.points.push(ControlPoint::new(100.0 * sc, 560.0 * sc, 0.0));
            valley = s.uuid.clone();
            d.splines.push(s);
        });
        let mats = app.resolved_materials();
        let plan = wfg::plan(&app.doc, "Self-test world", &app.comp, &mats);
        let p2 = self.dir.join("demo-r2.wfgworld");
        let written = wfg::write(&p2, &plan, astraeus_core::Edition::Pro);
        app.package_written(p2.clone(), written.as_ref().map(|n| *n).map_err(|e| e.to_string()), &plan);
        let r2 = std::fs::read(&p2).unwrap_or_default();
        self.outputs.push(("demo-r2.wfgworld", r2.len() as u64));
        let (Ok(a), Ok(b)) = (wfg::read(&r1), wfg::read(&r2)) else {
            self.check("revision 1 and 2 packages parse", false, "");
            return;
        };
        let fps = |p: &wfg::Package| -> std::collections::BTreeMap<String, String> {
            p.manifest.components.iter().map(|c| (c["id"].as_str().unwrap_or("").to_string(), c["fingerprint"].as_str().unwrap_or("").to_string())).collect()
        };
        let (fa, fb) = (fps(&a), fps(&b));
        let id = |u: &str| format!("spline:{u}");
        let changed: Vec<&String> = fa.iter().filter(|(k, v)| fb.get(*k).is_some_and(|w| w != *v)).map(|(k, _)| k).collect();
        let expected = [id(&road), id(&river)];
        let only_expected = changed.len() == 2 && expected.iter().all(|e| changed.contains(&e));
        let detail = format!("changed {changed:?}; removed {:?}; added {:?}", fa.keys().filter(|k| !fb.contains_key(*k)).collect::<Vec<_>>(), fb.keys().filter(|k| !fa.contains_key(*k)).collect::<Vec<_>>());
        self.check("revision 2: only the moved road and the widened river changed fingerprint", only_expected, detail);
        let touched = [id(&road), id(&river), id(&ridge), id(&valley)];
        let others_same = fa.iter().filter(|(k, _)| !touched.contains(k)).all(|(k, v)| fb.get(k) == Some(v));
        let removed = fa.contains_key(&id(&ridge)) && !fb.contains_key(&id(&ridge));
        let added = !fa.contains_key(&id(&valley)) && fb.contains_key(&id(&valley));
        self.check("revision 2: ridge removed, valley added, path/water/mesh/material rules unchanged", removed && added && others_same, "");
        let same_ids = [&road, &river, &path].iter().all(|u| fa.contains_key(&id(u)) && fb.contains_key(&id(u)));
        let rev = b.manifest.project["export_revision"] == 2 && b.manifest.project["revision_parent"] == 1 && a.manifest.project["export_revision"] == 1;
        self.check("revision 2: spline identities stable, revision 2 with parent 1", same_ids && rev, format!("{} -> {}", a.manifest.project["export_revision"], b.manifest.project["export_revision"]));
        let (ha, hb) = (wfg::heights(&a).unwrap_or_default(), wfg::heights(&b).unwrap_or_default());
        let base_same = wfg::height_base(&a).is_some() && wfg::height_base(&a) == wfg::height_base(&b);
        self.check("revision 2: terrain.height changed, terrain.height_base identical", ha != hb && base_same, "");
    }

    /// Returns false when finished.
    pub fn after_frame(&mut self, app: &mut EditorApp, ctx: &egui::Context) -> bool {
        let st = &app.stats;
        let phase = if self.frame == 0 { "step setup (test harness)" } else { self.steps.get(self.step).map_or("other", |s| match s.input {
            Input::Stroke { .. } => "sculpt",
            Input::Orbit | Input::Pan | Input::Zoom => "navigate",
            _ => "other",
        }) };
        self.frames.push((phase, st.last_interval, st.last_cpu, st.last_brush + st.last_upload));
        if let Some(step) = self.steps.get(self.step) {
            self.worst.push((st.last_cpu, step.name, self.frame));
        }
        if let crate::viewport::ActiveOp::Stroke(s) = &app.op {
            self.dabs = self.dabs.max(s.stroke.dab_count());
        }
        let Some(step) = self.steps.get(self.step) else {
            self.write_report(app);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return false;
        };
        let (name, frames) = (step.name, step.frames);
        let mut advance = self.frame + 1 >= frames;
        match name {
            "import heightmap" | "import cancel" | "import layer" => {
                if self.drive_import(app, name) {
                    advance = true;
                } else if advance {
                    self.check(format!("{name} finished in time"), false, format!("phase {}", self.import_phase));
                }
            }
            "check navigation" if self.frame == 0 => {
                let same = bits(&app.comp) == self.initial && !app.history.can_undo();
                self.check("navigation never edits terrain", same, "orbit, pan and zoom over the terrain");
                self.mark = Some(bits(&app.comp));
            }
            // Draws each guide tab for three frames, then closes the window.
            "help window" => {
                if self.frame == 0 {
                    self.check("Help › User guide opens the Terrain Studio guide", app.dialogs.help == Some(1), format!("{:?}", app.dialogs.help));
                }
                app.dialogs.help = Some([1, 1, 1, 2, 2, 2, 0, 0, 0][self.frame as usize % 9]);
                if advance {
                    app.dialogs.help = None;
                }
            }
            "procedural noise" => {
                if app.preview.is_some() && !app.jobs.busy(Kind::Operation) {
                    app.accept_preview();
                    app.dialogs.operation = None;
                    advance = true;
                }
            }
            "mesh import" => {
                let pending = app.doc.meshes.iter().any(|m| app.mesh_assets.get(&m.path).is_none_or(|a| a.data.is_none() && a.error.is_none()));
                if !pending && self.frame > 2 {
                    advance = true;
                }
            }
            "cancel erosion" => {
                if self.frame == 3 {
                    app.jobs.cancel_kind(Kind::Operation);
                }
                if self.frame > 3 && !app.jobs.busy(Kind::Operation) {
                    app.dialogs.operation = None;
                    app.discard_preview();
                    advance = true;
                }
            }
            _ => {}
        }
        if advance {
            self.frame = 0;
            self.step += 1;
        } else {
            self.frame += 1;
        }
        true
    }

    /// Drives the real import window: wait for decode, set mapping, wait for the preview, then confirm or cancel.
    fn drive_import(&mut self, app: &mut EditorApp, name: &str) -> bool {
        let spec = app.doc.spec;
        match self.import_phase {
            0 => {
                let Some(d) = app.import.as_mut() else { return false };
                if let Some(e) = d.error.clone() {
                    self.check(format!("{name}: decode"), false, e);
                    app.import = None;
                    return true;
                }
                let (Some(src), Some(s)) = (d.src.clone(), d.settings.as_mut()) else { return false };
                if name == "import heightmap" {
                    let fmt = format!("{} {} {}x{}", src.format.label(), src.sample_type.label(), src.width, src.height);
                    s.source_min = 0.0;
                    s.source_max = 65535.0;
                    s.output_min = 0.0;
                    s.output_max = 60.0;
                    self.check("16-bit PNG decoded as 16-bit (no 8-bit intermediate)", src.sample_type.bits() == 16, fmt);
                } else {
                    s.source_min = 0.0;
                    s.source_max = 255.0;
                    s.output_min = 0.0;
                    s.output_max = 20.0;
                    s.resample = astraeus_project::import::Resample::Bilinear;
                    let target = (s.columns, s.rows) == (spec.columns, spec.rows);
                    let detail = format!("{}x{} -> {}x{}", src.width, src.height, s.columns, s.rows);
                    self.check(format!("{name}: half-resolution source targets the project grid"), target, detail);
                }
                self.import_phase = 1;
                false
            }
            1 => {
                let Some(d) = app.import.as_ref() else { return false };
                if !d.ready() {
                    return false;
                }
                let p = d.preview().expect("ready");
                let ph = &p.heights;
                let (c, r) = (ph.spec().columns - 1, ph.spec().rows - 1);
                let k = [ph.get(0, 0), ph.get(c, 0), ph.get(0, r), ph.get(c, r)];
                let ordered = if name == "import heightmap" { k[0] < k[1] && k[1] < k[2] && k[2] < k[3] } else { /* coarse preview grid samples just inside the corners */ k[0] < 0.1 && k[1] < 0.1 && k[2] < 0.1 && k[3] > 19.5 };
                self.check(format!("{name}: 3D preview corners keep source orientation"), ordered, format!("{k:.2?}"));
                if name == "import cancel" {
                    let state = app.history.state_id();
                    app.import = None;
                    let same = self.mark.as_ref() == Some(&bits(&app.comp)) && app.history.state_id() == state;
                    self.check("cancelling the import window leaves the project unchanged", same, "");
                    return true;
                }
                let mut d = app.import.take().unwrap();
                app.spawn_import_commit(&mut d);
                app.import = Some(d);
                self.import_phase = 2;
                false
            }
            _ => {
                if app.import.is_some() || app.jobs.busy(Kind::File) {
                    return false;
                }
                if name == "import heightmap" {
                    let h = app.comp.heights();
                    let err = h.iter().zip(&self.import_heights).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
                    let mut levels: Vec<u32> = h.iter().map(|v| v.to_bits()).collect();
                    levels.sort_unstable();
                    levels.dedup();
                    let s = app.doc.spec;
                    let ok = h.len() == self.import_heights.len() && err < 1e-4;
                    self.check("imported terrain matches the 16-bit source exactly (orientation and precision)", ok, format!("{}x{}, max error {err:.2e} studs, {} distinct levels", s.columns, s.rows, levels.len()));
                    self.check("more than 256 distinct elevation levels survive", levels.len() > 256, "");
                    let rec = app.doc.imports.first();
                    let rec_ok = app.doc.imports.len() == 1 && rec.is_some_and(|r| r.format == "PNG" && r.source_size == [s.columns, s.rows]);
                    let detail = format!("{:?}", rec.map(|r| (&r.format, &r.sample_type, r.source_size)));
                    self.check("import provenance recorded", rec_ok, detail);
                    self.check("new project from heightmap starts with a clean history", !app.history.can_undo(), "");
                    self.initial = bits(&app.comp);
                } else {
                    let before = self.mark.clone().unwrap_or_default();
                    let l = app.doc.layers.last();
                    let imported = l.is_some_and(|l| matches!(l.source, astraeus_core::LayerSource::Imported { .. }));
                    let same_grid = app.doc.spec == spec;
                    let (c, r) = (spec.columns - 1, spec.rows - 1);
                    let corner = |i: u32, j: u32| app.comp.get(i, j) - f32::from_bits(before[(j * spec.columns + i) as usize]);
                    let (d0, d1) = (corner(0, 0), corner(c, r));
                    self.check("import as layer: new Imported layer, project grid unchanged", imported && same_grid && app.doc.imports.len() == 2, format!("{} layers", app.doc.layers.len()));
                    self.check("layer adds 0 at (min X, min Z) and 20 at (max X, max Z)", d0.abs() < 1e-3 && (d1 - 20.0).abs() < 1e-3, format!("{d0:.4} / {d1:.4}"));
                    let (labels, idx) = app.history.labels();
                    let l = labels.get(idx).copied().unwrap_or("").to_string();
                    self.check("layer import is one undoable step", l.starts_with("Import layer"), l);
                }
                true
            }
        }
    }

    fn write_report(&self, app: &EditorApp) {
        let phase = |name: &str| -> Value {
            let f: Vec<_> = self.frames.iter().filter(|f| f.0 == name).collect();
            let iv: Vec<f64> = f.iter().map(|f| f.1).collect();
            let cpu: Vec<f64> = f.iter().map(|f| f.2).collect();
            let b: Vec<f64> = f.iter().map(|f| f.3).collect();
            json!({
                "frames": f.len(),
                "interval_ms": { "p50": percentile(&iv, 0.5), "p95": percentile(&iv, 0.95), "max": percentile(&iv, 1.0) },
                "cpu_ms": { "p50": percentile(&cpu, 0.5), "p95": percentile(&cpu, 0.95), "max": percentile(&cpu, 1.0) },
                "brush_upload_ms": { "p50": percentile(&b, 0.5), "p95": percentile(&b, 0.95), "max": percentile(&b, 1.0) },
            })
        };
        let s = app.doc.spec;
        let mut w = self.worst.clone();
        w.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
        w.truncate(12);
        let worst: Vec<Value> = w.iter().map(|(c, n, f)| json!({ "cpu_ms": c, "step": n, "frame": f })).collect();
        let report = json!({
            "adapter": app.stats.adapter,
            "backend": app.stats.backend,
            "terrain": { "columns": s.columns, "rows": s.rows, "spacing": s.spacing },
            "layers": app.doc.layers.iter().map(|l| l.name.clone()).collect::<Vec<_>>(),
            "splines": app.doc.splines.len(),
            "history_bytes": app.history.byte_size(),
            "max_dabs_in_one_stroke": self.dabs,
            "worst_cpu_frames": worst,
            "checks": self.checks.iter().map(|(n, ok, d)| json!({ "name": n, "pass": ok, "detail": d })).collect::<Vec<_>>(),
            "all_pass": self.checks.iter().all(|c| c.1),
            "outputs": self.outputs.iter().map(|(n, b)| json!({ "file": n, "bytes": b })).collect::<Vec<_>>(),
            "phases": { "navigate": phase("navigate"), "sculpt": phase("sculpt"), "other": phase("other"), "setup": phase("step setup (test harness)") },
        });
        let _ = std::fs::write(self.dir.join("report.json"), serde_json::to_string_pretty(&report).unwrap());
    }
}
