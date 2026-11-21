//! `--self-test <dir>`: drives the real editor window with synthetic pointer
//! input through the same controller, picking, brush and render path as a user,
//! checks the results and writes `report.json` plus saved/exported files.

use std::path::PathBuf;

use astraeus_core::{FlattenTarget, Heightfield, TerrainSpec, Tool};
use astraeus_project::{ExportSettings, export_heightmap, load_project, save_project};
use eframe::egui;
use serde_json::{Value, json};

use crate::app::EditorApp;
use crate::interaction::PointerFrame;
use crate::stats::percentile;

pub struct Script {
    dir: PathBuf,
    samples: u32,
    n: u64,
    initial: Vec<u32>,
    after_flatten: Vec<u32>,
    checks: Vec<(String, bool, String)>,
    frames: Vec<(&'static str, f64, f64, f64)>,
    dabs: u64,
}

fn bits(f: &Heightfield) -> Vec<u32> {
    f.heights().iter().map(|h| h.to_bits()).collect()
}

// Frame ranges (inclusive) of each phase.
const WARM: (u64, u64) = (1, 60);
const ORBIT: (u64, u64) = (61, 150);
const PAN: (u64, u64) = (151, 200);
const ZOOM: (u64, u64) = (201, 220);
const RAISE: (u64, u64) = (240, 420);
const SMOOTH: (u64, u64) = (430, 570);
const FLATTEN: (u64, u64) = (590, 710);
const CANCEL: (u64, u64) = (720, 780);
const CANCEL_AT: u64 = 770;
const END: u64 = 800;

impl Script {
    pub fn new(dir: PathBuf, samples: u32) -> Self {
        Self { dir, samples, n: 0, initial: vec![], after_flatten: vec![], checks: vec![], frames: vec![], dabs: 0 }
    }

    fn phase(&self) -> &'static str {
        let n = self.n;
        let within = |r: (u64, u64)| (r.0..=r.1).contains(&n);
        if within(WARM) {
            "idle"
        } else if within(ORBIT) || within(PAN) || within(ZOOM) {
            "navigate"
        } else if within(RAISE) || within(SMOOTH) || within(FLATTEN) {
            "sculpt"
        } else {
            "other"
        }
    }

    fn check(&mut self, name: &str, ok: bool, detail: impl Into<String>) {
        self.checks.push((name.into(), ok, detail.into()));
    }

    /// Replaces real pointer input for this frame.
    pub fn pointer(&self, _real: PointerFrame, size: egui::Vec2) -> PointerFrame {
        let n = self.n;
        let c = [size.x * 0.5, size.y * 0.5];
        let mut f = PointerFrame { pos: Some(c), hovered: true, focused: true, ..Default::default() };
        let within = |r: (u64, u64)| (r.0..=r.1).contains(&n);
        let start = |r: (u64, u64)| n == r.0;
        if within(ORBIT) {
            f.middle_down = true;
            f.middle_pressed = start(ORBIT);
            f.delta = [6.0, 0.4];
        } else if within(PAN) {
            f.middle_down = true;
            f.middle_pressed = start(PAN);
            f.shift = true;
            f.delta = [-2.0, 1.0];
        } else if within(ZOOM) {
            f.scroll = if n.is_multiple_of(2) { 30.0 } else { -20.0 };
        } else if within(RAISE) || within(SMOOTH) || within(CANCEL) {
            let r = if within(RAISE) { RAISE } else if within(SMOOTH) { SMOOTH } else { CANCEL };
            let t = (n - r.0) as f32 / (r.1 - r.0) as f32;
            let a = t * std::f32::consts::TAU;
            let rad = size.x.min(size.y) * 0.18;
            f.pos = Some([c[0] + rad * a.cos(), c[1] + rad * a.sin()]);
            f.primary_down = true;
            f.primary_pressed = start(r);
            f.shift = within(SMOOTH);
            f.escape = n == CANCEL_AT;
        } else if within(FLATTEN) {
            let t = (n - FLATTEN.0) as f32 / (FLATTEN.1 - FLATTEN.0) as f32;
            f.pos = Some([c[0] - size.x * 0.15 + t * size.x * 0.3, c[1] + size.y * 0.05]);
            f.primary_down = true;
            f.primary_pressed = start(FLATTEN);
        }
        f
    }

    pub fn before_frame(&mut self, app: &mut EditorApp, _ctx: &egui::Context) {
        if self.n == 0 {
            std::fs::create_dir_all(&self.dir).ok();
            let spec = TerrainSpec::from_footprint(self.samples as f32 * 4.0, self.samples as f32 * 4.0 * 0.75, 4.0).expect("valid spec");
            app.replace_terrain(EditorApp::fixture(spec), None);
            app.brush.radius = spec.footprint().0 * 0.06;
            app.brush.flatten_mode = FlattenTarget::StrokeStart;
            self.initial = bits(&app.field);
            let r = export_heightmap(&self.dir.join("fixture.png"), &app.field, &ExportSettings { min_height: 0.0, max_height: 200.0 });
            self.check("export fixture", r.is_ok(), format!("{r:?}"));
        }
        if self.n == FLATTEN.0 - 5 {
            app.tool = Tool::Flatten;
        }
        if self.n == CANCEL.0 - 5 {
            app.tool = Tool::RaiseLower;
        }
    }

    /// Returns false when the script has finished.
    pub fn after_frame(&mut self, app: &mut EditorApp, ctx: &egui::Context) -> bool {
        let s = &app.stats;
        self.frames.push((self.phase(), s.last_interval, s.last_cpu, s.last_brush + s.last_upload));
        if let Some(st) = &app.stroke {
            self.dabs = self.dabs.max(st.stroke.dab_count());
        }
        let n = self.n;
        if n == ZOOM.1 + 1 {
            let same = bits(&app.field) == self.initial;
            self.check("navigation leaves terrain unchanged", same && !app.history.can_undo(), "orbit, pan, zoom over terrain");
            app.frame_terrain();
        }
        if n == RAISE.1 + 2 {
            let changed = bits(&app.field) != self.initial;
            self.check("raise stroke edits terrain as one undo entry", changed && app.history.len().0 == 1, format!("history {:?}", app.history.len()));
        }
        if n == SMOOTH.1 + 2 {
            self.check("shift stroke smooths as one entry", app.history.undo_label() == Some("Smooth") && app.history.len().0 == 2, format!("{:?}", app.history.undo_label()));
        }
        if n == FLATTEN.1 + 2 {
            self.after_flatten = bits(&app.field);
            self.check("flatten stroke", app.history.undo_label() == Some("Flatten") && app.history.len().0 == 3, format!("{:?}", app.history.undo_label()));
        }
        if n == CANCEL_AT + 1 {
            let restored = bits(&app.field) == self.after_flatten;
            self.check("escape cancels stroke and restores start state", restored && app.stroke.is_none(), "");
        }
        if n == CANCEL.1 + 2 {
            self.check("no history entry from cancelled stroke", app.history.len().0 == 3, format!("{:?}", app.history.len()));
            for _ in 0..3 {
                app.undo();
            }
            let undone = bits(&app.field) == self.initial;
            for _ in 0..3 {
                app.redo();
            }
            let redone = bits(&app.field) == self.after_flatten;
            self.check("undo x3 restores initial bits exactly", undone, "");
            self.check("redo x3 restores sculpted bits exactly", redone, "");
            let proj = self.dir.join("sculpted.astraeus");
            let saved = save_project(&proj, &app.field);
            let reopened = load_project(&proj).map(|f| bits(&f) == self.after_flatten && f.spec() == app.field.spec());
            self.check("save + reopen is bit-exact", matches!(reopened, Ok(true)) && saved.is_ok(), format!("{saved:?} {:?}", reopened.as_ref().map(|_| ())));
            let ex = export_heightmap(&self.dir.join("sculpted.png"), &app.field, &ExportSettings::from_data(&app.field));
            self.check("export sculpted heightmap", ex.is_ok(), format!("{:?}", ex.map(|r| (r.clipped_low, r.clipped_high))));
        }
        if n >= END {
            self.write_report(app);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return false;
        }
        self.n += 1;
        true
    }

    fn write_report(&self, app: &EditorApp) {
        let phase = |name: &str| -> Value {
            let f: Vec<_> = self.frames.iter().filter(|f| f.0 == name).collect();
            let iv: Vec<f64> = f.iter().map(|f| f.1).collect();
            let cpu: Vec<f64> = f.iter().map(|f| f.2).collect();
            let brush: Vec<f64> = f.iter().map(|f| f.3).collect();
            json!({
                "frames": f.len(),
                "interval_ms": { "p50": percentile(&iv, 0.5), "p95": percentile(&iv, 0.95), "max": percentile(&iv, 1.0) },
                "cpu_ms": { "p50": percentile(&cpu, 0.5), "p95": percentile(&cpu, 0.95), "max": percentile(&cpu, 1.0) },
                "brush_and_upload_ms": { "p50": percentile(&brush, 0.5), "p95": percentile(&brush, 0.95), "max": percentile(&brush, 1.0) },
            })
        };
        let spec = app.field.spec();
        let report = json!({
            "adapter": app.stats.adapter,
            "backend": app.stats.backend,
            "terrain": { "columns": spec.columns, "rows": spec.rows, "spacing": spec.spacing },
            "brush_radius_studs": app.brush.radius,
            "max_dabs_in_one_stroke": self.dabs,
            "checks": self.checks.iter().map(|(n, ok, d)| json!({"name": n, "pass": ok, "detail": d})).collect::<Vec<_>>(),
            "all_pass": self.checks.iter().all(|c| c.1),
            "phases": { "idle": phase("idle"), "navigate": phase("navigate"), "sculpt": phase("sculpt") },
            "note": "interval = wall time between frames (vsync-limited); cpu = time inside App::ui incl. input, brush, upload and viewport submit; brush_and_upload = CPU brush evaluation + texture upload + viewport render submit",
        });
        let _ = std::fs::write(self.dir.join("report.json"), serde_json::to_string_pretty(&report).unwrap());
    }
}
