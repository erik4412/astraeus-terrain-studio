//! `--self-test <dir> [--samples N]`: the end-to-end demonstration, driven in
//! the real window. Pointer input goes through the same controller, picking,
//! tools, history and renderer as a user's. Each step checks its result; the
//! run writes `report.json`, the saved project and the Roblox export.
//!
//! Workflow: create terrain -> navigate (no edits) -> sculpt mountains with
//! every brush -> flatten a base -> protect it -> road and river splines ->
//! paint materials and rules -> procedural noise layer -> cancel an erosion run
//! -> undo everything / redo everything -> save, fail a save, reopen -> export.

use std::path::PathBuf;

use astraeus_core::material::{Material, MaterialRule};
use astraeus_core::noise::NoiseParams;
use astraeus_core::ops::{OperationSpec, Scope};
use astraeus_core::{FlattenTarget, Heightfield, TerrainSpec, Tool};
use astraeus_project::export::{ExportSettings, Resolution};
use eframe::egui;
use glam::Vec3;
use serde_json::{Value, json};

use crate::app::EditorApp;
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
const SNOW: &[(f32, f32)] = &[(250.0, -250.0), (350.0, -150.0)];
const CANCEL: &[(f32, f32)] = &[(-100.0, -200.0), (100.0, -200.0)];
const RAMP: &[(f32, f32)] = &[(-300.0, 500.0), (100.0, 500.0)];
const STAMP: &[(f32, f32)] = &[(-750.0, -150.0)];
const RECT: &[(f32, f32)] = &[(-850.0, 400.0), (-650.0, 600.0)];
const MESH_DRAG: &[(f32, f32)] = &[(0.0, 0.0), (220.0, 330.0)];

fn steps() -> Vec<Step> {
    let s = |name, frames, input| Step { name, frames, input };
    let stroke = |path, shift, ctrl| Input::Stroke { path, shift, ctrl, escape_at: None };
    vec![
        s("warm-up", 30, Input::Idle),
        s("orbit", 60, Input::Orbit),
        s("pan", 40, Input::Pan),
        s("zoom", 20, Input::Zoom),
        s("check navigation", 2, Input::Idle),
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
        s("paint snow", 40, stroke(SNOW, false, false)),
        s("material rules", 2, Input::Idle),
        s("procedural noise", 600, Input::Idle),
        s("cancel erosion", 600, Input::Idle),
        s("ramp", 4, Input::Clicks { points: RAMP }),
        s("apply ramp", 2, Input::Idle),
        s("stamp", 2, Input::Clicks { points: STAMP }),
        s("rect select", 30, stroke(RECT, false, false)),
        s("layer visibility", 2, Input::Idle),
        s("mesh import", 300, Input::Idle),
        s("mesh drag", 40, stroke(MESH_DRAG, false, false)),
        s("undo and redo all", 3, Input::Idle),
        s("save and reopen", 3, Input::Idle),
        s("export", 3, Input::Idle),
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
            Input::Clicks { points } => {
                if ((k / 2) as usize) < points.len() {
                    f.primary_down = k % 2 == 0;
                    f.primary_pressed = k % 2 == 0;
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
            let ctx = astraeus_project::ExportContext { terrain: fx.spec, water_level: None, layers: 1, splines: 0, meshes: 0 };
            let r = astraeus_project::export::prepare(&fc, &m, &s)
                .and_then(|img| astraeus_project::export::write_export(&self.dir.join("fixture.png"), &img, &s, &ctx).map_err(|e| e.to_string()));
            self.check("export orientation fixture", r.is_ok(), format!("{:?}", r.map(|r| (r.width_px, r.height_px))));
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
            Input::Clicks { points } => points.get((k / 2) as usize).and_then(|p| self.world_to_screen(app, p.0, p.1)),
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
                app.run(tool(ToolId::Road));
                app.selected_spline = None;
            }
            "river" => {
                let ok = app.doc.splines.iter().any(|s| matches!(s.kind, astraeus_core::SplineKind::Road(_)) && s.points.len() == ROAD.len());
                self.check("road created by clicking", ok, format!("{} splines", app.doc.splines.len()));
                app.run(tool(ToolId::River));
                app.selected_spline = None;
            }
            "paint snow" => {
                let ok = app
                    .doc
                    .splines
                    .iter()
                    .find(|s| matches!(s.kind, astraeus_core::SplineKind::River(_)))
                    .is_some_and(|r| r.points.len() == RIVER.len() && r.points.windows(2).all(|w| w[1].y <= w[0].y));
                self.check("river created, flowing downhill", ok, "");
                self.protected_unchanged(app, "protected samples unchanged by road and river");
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
            "mesh import" => {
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
            "undo and redo all" => {
                let m = app.doc.meshes.first().map(|m| m.position).unwrap_or([0.0; 3]);
                let (tx, tz) = (MESH_DRAG[1].0 * sc, MESH_DRAG[1].1 * sc);
                let moved = ((m[0] - tx).powi(2) + (m[2] - tz).powi(2)).sqrt() < 4.0 * sc + 4.0;
                let on_ground = app.comp_height_world(m[0], m[2]).is_some_and(|h| (h - m[1]).abs() < 0.01);
                self.check("dragging a mesh moves it over the terrain and snaps it", moved && on_ground, format!("at {:.1}, {:.1}, {:.1}", m[0], m[1], m[2]));
                self.check("meshes never change terrain heights", self.mark.as_ref() == Some(&bits(&app.comp)), "");
                let final_bits = bits(&app.comp);
                let final_doc = app.doc.clone();
                let mut n = 0;
                while app.history.can_undo() {
                    app.undo();
                    n += 1;
                }
                let back = bits(&app.comp) == self.initial && app.doc.splines.is_empty() && app.doc.layers.len() == 1 && app.doc.meshes.is_empty();
                for _ in 0..n {
                    app.redo();
                }
                let fwd = bits(&app.comp) == final_bits
                    && app.doc.splines == final_doc.splines
                    && app.doc.material_paint.to_vec() == final_doc.material_paint.to_vec()
                    && app.doc.protect.to_vec() == final_doc.protect.to_vec()
                    && app.doc.meshes == final_doc.meshes;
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
                            && d.meshes == app.doc.meshes;
                        self.check("save + reopen preserves heights, layers, splines, masks, materials and meshes", saved.is_ok() && v == 2 && same, format!("{saved:?}"));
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
            }
            _ => {}
        }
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
            "check navigation" if self.frame == 0 => {
                let same = bits(&app.comp) == self.initial && !app.history.can_undo();
                self.check("navigation never edits terrain", same, "orbit, pan and zoom over the terrain");
                self.mark = Some(bits(&app.comp));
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
            "phases": { "navigate": phase("navigate"), "sculpt": phase("sculpt"), "other": phase("other"), "setup": phase("step setup (test harness)") },
        });
        let _ = std::fs::write(self.dir.join("report.json"), serde_json::to_string_pretty(&report).unwrap());
    }
}
