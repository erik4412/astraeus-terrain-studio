//! Editor application: state, input routing, panels and dialogs.

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Instant;

use astraeus_core::heightfield::asymmetric_fixture;
use astraeus_core::{BrushSettings, DabOp, Falloff, FlattenTarget, Heightfield, History, Rect, Stroke, TerrainSpec, Tool};
use astraeus_project::{ExportReport, ExportSettings, analyze_export, export_heightmap, load_project, save_project};
use astraeus_render::{BrushVisual, Camera, HeightBounds, ViewOptions, ViewportRenderer, pick};
use eframe::egui::{self, Align2, Color32, FontId, Key, Modifiers, PointerButton, Pos2, Sense, Stroke as UiStroke, pos2, vec2};
use glam::Vec3;

use crate::interaction::{Action, Controller, Mode, PointerFrame};
use crate::script::Script;
use crate::stats::Stats;
use crate::theme;

const HISTORY_LIMIT: usize = 200;

pub enum Job {
    Saved { path: PathBuf, state_id: u64, result: Result<(), String> },
    Opened { path: PathBuf, result: Result<Heightfield, String> },
    Exported { path: PathBuf, result: Result<ExportReport, String> },
    Cancelled,
}

#[derive(Clone, Copy, PartialEq)]
enum Pending {
    New,
    Open,
    Quit,
}

#[derive(Clone, Copy, PartialEq)]
enum Content {
    Flat,
    Fixture,
}

struct NewForm {
    width: f32,
    length: f32,
    spacing: f32,
    elevation: f32,
    content: Content,
}

struct ExportForm {
    settings: ExportSettings,
    cache: Option<(ExportSettings, u64, Result<ExportReport, String>)>,
}

pub struct ActiveStroke {
    pub stroke: Stroke,
    last_pos: Option<[f32; 2]>,
    last_xz: Option<(f32, f32)>,
}

pub struct EditorApp {
    pub(crate) rs: egui_wgpu::RenderState,
    pub(crate) field: Heightfield,
    pub(crate) history: History,
    bounds: HeightBounds,
    renderer: ViewportRenderer,
    texture: Option<egui::TextureId>,
    pub(crate) camera: Camera,
    pub(crate) view: ViewOptions,
    pub(crate) tool: Tool,
    pub(crate) brush: BrushSettings,
    pub(crate) stroke: Option<ActiveStroke>,
    pending_begin: Option<(bool, bool)>,
    controller: Controller,
    hover: Option<Vec3>,
    viewport: egui::Rect,
    frame_pending: bool,
    dirty: Option<Rect>,
    project_path: Option<PathBuf>,
    saved_state: u64,
    jobs_tx: mpsc::Sender<Job>,
    jobs_rx: mpsc::Receiver<Job>,
    job_running: Option<&'static str>,
    new_form: Option<NewForm>,
    export_form: Option<ExportForm>,
    confirm: Option<Pending>,
    allow_close: bool,
    error: Option<(String, String)>,
    toast: Option<(String, f64)>,
    left_open: bool,
    right_open: bool,
    pub(crate) stats: Stats,
    pub(crate) script: Option<Script>,
    ctx: Option<egui::Context>,
    status_pf: PointerFrame,
}

impl EditorApp {
    pub fn new(cc: &eframe::CreationContext<'_>, script: Option<Script>, open: Option<PathBuf>) -> Self {
        theme::apply(&cc.egui_ctx);
        let rs = cc.wgpu_render_state.clone().expect("eframe was started with the wgpu renderer");
        let spec = TerrainSpec::from_footprint(1024.0, 1024.0, 4.0).expect("default terrain is valid");
        let field = Heightfield::flat(spec, 0.0).expect("default terrain is valid");
        let renderer = ViewportRenderer::new(&rs.device, &rs.queue, &field);
        let (jobs_tx, jobs_rx) = mpsc::channel();
        let stats = Stats::new(&rs.adapter.get_info());
        let mut app = Self {
            rs,
            bounds: HeightBounds::of(&field),
            field,
            history: History::new(HISTORY_LIMIT),
            renderer,
            texture: None,
            camera: Camera::default(),
            view: ViewOptions { wireframe: false, elevation_colors: false, grid: true },
            tool: Tool::RaiseLower,
            brush: BrushSettings::default(),
            stroke: None,
            pending_begin: None,
            controller: Controller::default(),
            hover: None,
            viewport: egui::Rect::NOTHING,
            frame_pending: true,
            dirty: None,
            project_path: None,
            saved_state: 0,
            jobs_tx,
            jobs_rx,
            job_running: None,
            new_form: None,
            export_form: None,
            confirm: None,
            allow_close: false,
            error: None,
            toast: None,
            left_open: true,
            right_open: true,
            stats,
            script,
            ctx: None,
            status_pf: PointerFrame::default(),
        };
        // A project passed on the command line (e.g. double-clicked) opens before the first frame.
        if let Some(path) = open {
            match load_project(&path) {
                Ok(f) => app.replace_terrain(f, Some(path)),
                Err(e) => app.error = Some((format!("Could not open {}", path.display()), e.to_string())),
            }
        }
        app
    }

    fn is_dirty(&self) -> bool {
        self.history.state_id() != self.saved_state
    }

    pub(crate) fn replace_terrain(&mut self, field: Heightfield, path: Option<PathBuf>) {
        self.cancel_stroke();
        self.field = field;
        self.history = History::new(HISTORY_LIMIT);
        self.saved_state = self.history.state_id();
        self.bounds = HeightBounds::of(&self.field);
        self.renderer.set_terrain(&self.rs.device, &self.rs.queue, &self.field);
        self.project_path = path;
        self.frame_pending = true;
        self.dirty = None;
    }

    pub(crate) fn fixture(spec: TerrainSpec) -> Heightfield {
        asymmetric_fixture(spec).expect("fixture spec is valid")
    }

    fn mark_dirty(&mut self, r: Option<Rect>) {
        if let Some(r) = r {
            self.bounds.include(&self.field, r);
            self.dirty = Some(self.dirty.map_or(r, |d| d.union(r)));
        }
    }

    fn toast(&mut self, ctx: &egui::Context, msg: impl Into<String>) {
        self.toast = Some((msg.into(), ctx.input(|i| i.time) + 3.0));
    }

    // ---------- commands ----------

    pub(crate) fn undo(&mut self) {
        if self.stroke.is_some() {
            return;
        }
        let r = self.history.undo(&mut self.field);
        self.after_history(r);
    }

    pub(crate) fn redo(&mut self) {
        if self.stroke.is_some() {
            return;
        }
        let r = self.history.redo(&mut self.field);
        self.after_history(r);
    }

    fn after_history(&mut self, r: Option<Rect>) {
        if let Some(r) = r {
            // Undo can lower the maximum; recompute bounds exactly.
            self.bounds = HeightBounds::of(&self.field);
            self.dirty = Some(self.dirty.map_or(r, |d| d.union(r)));
        }
    }

    pub(crate) fn cancel_stroke(&mut self) {
        self.pending_begin = None;
        if let Some(s) = self.stroke.take() {
            let r = s.stroke.cancel(&mut self.field);
            self.mark_dirty(r);
            self.bounds = HeightBounds::of(&self.field);
        }
    }

    pub(crate) fn frame_terrain(&mut self) {
        let s = self.field.spec();
        let (fw, fl) = s.footprint();
        let (lo, hi) = (self.bounds.lo + s.origin[1], self.bounds.hi + s.origin[1]);
        let aspect = (self.viewport.width() / self.viewport.height().max(1.0)).max(0.1);
        self.camera.frame(
            Vec3::new(s.origin[0], lo, s.origin[2]),
            Vec3::new(s.origin[0] + fw, hi, s.origin[2] + fl),
            if aspect.is_finite() { aspect } else { 1.6 },
        );
    }

    fn adjust_radius(&mut self, f: f32) {
        self.brush.radius *= f;
        self.brush = self.brush.sanitized();
    }

    fn adjust_strength(&mut self, f: f32) {
        match self.tool {
            Tool::RaiseLower => self.brush.raise_rate *= f,
            Tool::Smooth => self.brush.smooth_rate *= f,
            // Scale the remaining gap so the rate stays below 1.
            Tool::Flatten => self.brush.flatten_rate = 1.0 - (1.0 - self.brush.flatten_rate) / f,
        }
        self.brush = self.brush.sanitized();
    }

    fn request(&mut self, p: Pending) {
        if self.is_dirty() {
            self.confirm = Some(p);
        } else {
            self.perform(p);
        }
    }

    fn perform(&mut self, p: Pending) {
        match p {
            Pending::New => {
                let s = self.field.spec();
                let (w, l) = s.footprint();
                self.new_form = Some(NewForm { width: w, length: l, spacing: s.spacing, elevation: 0.0, content: Content::Flat });
            }
            Pending::Open => self.spawn_open(),
            Pending::Quit => self.allow_close = true,
        }
    }

    fn spawn_job(&mut self, ctx: &egui::Context, label: &'static str, work: impl FnOnce() -> Job + Send + 'static) {
        if self.job_running.is_some() {
            return;
        }
        self.job_running = Some(label);
        let tx = self.jobs_tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(work());
            ctx.request_repaint();
        });
    }

    fn spawn_open(&mut self) {
        let ctx = self.ctx.clone();
        if let Some(ctx) = ctx {
            self.spawn_job(&ctx, "Opening", || {
                let Some(path) = rfd::FileDialog::new().add_filter("Astraeus project", &["astraeus"]).pick_file() else {
                    return Job::Cancelled;
                };
                let result = load_project(&path).map_err(|e| e.to_string());
                Job::Opened { path, result }
            });
        }
    }

    fn spawn_save(&mut self, ctx: &egui::Context, save_as: bool) {
        let snapshot = self.field.clone();
        let state_id = self.history.state_id();
        let existing = if save_as { None } else { self.project_path.clone() };
        self.spawn_job(ctx, "Saving", move || {
            let path = match existing {
                Some(p) => p,
                None => match rfd::FileDialog::new()
                    .add_filter("Astraeus project", &["astraeus"])
                    .set_file_name("terrain.astraeus")
                    .save_file()
                {
                    Some(p) if p.extension().is_none() => p.with_extension("astraeus"),
                    Some(p) => p,
                    None => return Job::Cancelled,
                },
            };
            let result = save_project(&path, &snapshot).map_err(|e| e.to_string());
            Job::Saved { path, state_id, result }
        });
    }

    fn spawn_export(&mut self, ctx: &egui::Context, settings: ExportSettings) {
        let snapshot = self.field.clone();
        self.spawn_job(ctx, "Exporting", move || {
            let Some(mut path) =
                rfd::FileDialog::new().add_filter("16-bit PNG heightmap", &["png"]).set_file_name("heightmap.png").save_file()
            else {
                return Job::Cancelled;
            };
            if path.extension().is_none() {
                path.set_extension("png");
            }
            let result = export_heightmap(&path, &snapshot, &settings).map_err(|e| e.to_string());
            Job::Exported { path, result }
        });
    }

    fn poll_jobs(&mut self, ctx: &egui::Context) {
        while let Ok(job) = self.jobs_rx.try_recv() {
            self.job_running = None;
            match job {
                Job::Cancelled => {}
                Job::Saved { path, state_id, result } => match result {
                    Ok(()) => {
                        self.saved_state = state_id;
                        self.toast(ctx, format!("Saved {}", path.display()));
                        self.project_path = Some(path);
                    }
                    Err(e) => self.error = Some(("Save failed — the previous file was kept".into(), e)),
                },
                Job::Opened { path, result } => match result {
                    Ok(f) => {
                        self.replace_terrain(f, Some(path.clone()));
                        self.toast(ctx, format!("Opened {}", path.display()));
                    }
                    Err(e) => self.error = Some((format!("Could not open {}", path.display()), e)),
                },
                Job::Exported { path, result } => match result {
                    Ok(r) => {
                        self.export_form = None;
                        self.toast(
                            ctx,
                            format!("Exported {} ({}×{} px, {} clipped)", path.display(), r.width_px, r.height_px, r.clipped_low + r.clipped_high),
                        );
                    }
                    Err(e) => self.error = Some(("Export failed".into(), e)),
                },
            }
        }
    }

    // ---------- viewport ----------

    fn ndc(&self, at: [f32; 2]) -> (f32, f32, f32) {
        let r = self.viewport;
        let aspect = r.width() / r.height().max(1.0);
        (at[0] / r.width() * 2.0 - 1.0, 1.0 - at[1] / r.height() * 2.0, aspect)
    }

    pub(crate) fn pick_at(&self, at: [f32; 2]) -> Option<Vec3> {
        let (x, y, aspect) = self.ndc(at);
        let (o, d) = self.camera.ray(x, y, aspect);
        pick(&self.field, self.bounds, o, d)
    }

    fn surface_rel(&self, p: Vec3) -> f32 {
        p.y - self.field.spec().origin[1]
    }

    pub(crate) fn apply_actions(&mut self, actions: &[Action], now: f64) {
        for &a in actions {
            match a {
                Action::Orbit(d) => self.camera.orbit(d[0], d[1]),
                Action::Pan(d) => self.camera.pan(d[0], d[1], self.viewport.height()),
                Action::Zoom { factor, at } => {
                    let pivot = self.pick_at(at).unwrap_or_else(|| {
                        let (x, y, aspect) = self.ndc(at);
                        let (o, d) = self.camera.ray(x, y, aspect);
                        let t = if d.y.abs() > 1e-4 { (self.camera.target.y - o.y) / d.y } else { -1.0 };
                        if t > 0.0 { o + d * t } else { self.camera.target }
                    });
                    self.camera.zoom_about(pivot, factor);
                }
                Action::SampleElevation { at } => {
                    if let Some(p) = self.pick_at(at) {
                        self.brush.flatten_elevation = self.surface_rel(p);
                        self.brush.flatten_mode = FlattenTarget::Fixed;
                    }
                }
                Action::StrokeBegin { at, shift, ctrl } => {
                    self.pending_begin = Some((shift, ctrl));
                    self.try_begin(at, now);
                }
                Action::StrokeMove { at } => {
                    let Some(at) = at else { continue };
                    if self.stroke.is_none() {
                        self.try_begin(at, now);
                        continue;
                    }
                    let st = self.stroke.as_mut().unwrap();
                    // A stationary cursor keeps its position: re-picking a rising surface would creep toward the camera.
                    let xz = if st.last_pos == Some(at) { st.last_xz } else { None };
                    let xz = xz.or_else(|| self.pick_at(at).map(|p| (p.x, p.z)));
                    let t0 = Instant::now();
                    let st = self.stroke.as_mut().unwrap();
                    if let Some((x, z)) = xz {
                        st.stroke.add_sample(&mut self.field, x, z, now);
                        st.last_pos = Some(at);
                        st.last_xz = Some((x, z));
                    }
                    let r = st.stroke.take_dirty();
                    self.stats.brush_ms += t0.elapsed().as_secs_f64() * 1000.0;
                    self.mark_dirty(r);
                }
                Action::StrokeEnd => {
                    self.pending_begin = None;
                    if let Some(s) = self.stroke.take() {
                        let label = s.stroke.op().label();
                        if let Some(edit) = s.stroke.commit(&self.field, label) {
                            self.history.push(edit);
                        }
                    }
                }
                Action::StrokeCancel => self.cancel_stroke(),
            }
        }
    }

    fn try_begin(&mut self, at: [f32; 2], now: f64) {
        let Some((shift, ctrl)) = self.pending_begin else { return };
        let Some(p) = self.pick_at(at) else { return };
        let op = DabOp::resolve(self.tool, shift, ctrl, &self.brush, self.surface_rel(p));
        let stroke = Stroke::begin(&self.field, op, self.brush, p.x, p.z, now);
        self.stroke = Some(ActiveStroke { stroke, last_pos: Some(at), last_xz: Some((p.x, p.z)) });
        self.pending_begin = None;
    }

    /// The operation the brush would perform now (active stroke, or with the held modifiers).
    fn effective_op(&self, shift: bool, ctrl: bool) -> DabOp {
        if let Some(s) = &self.stroke {
            return s.stroke.op();
        }
        let h = self.hover.map(|p| self.surface_rel(p)).unwrap_or(0.0);
        DabOp::resolve(self.tool, shift, ctrl, &self.brush, h)
    }

    fn pointer_frame(&self, ctx: &egui::Context, hovered: bool) -> PointerFrame {
        ctx.input(|i| {
            let p = &i.pointer;
            PointerFrame {
                pos: p.latest_pos().map(|q| [q.x - self.viewport.min.x, q.y - self.viewport.min.y]),
                hovered,
                primary_pressed: p.button_pressed(PointerButton::Primary),
                primary_down: p.button_down(PointerButton::Primary),
                middle_pressed: p.button_pressed(PointerButton::Middle),
                middle_down: p.button_down(PointerButton::Middle),
                secondary_pressed: p.button_pressed(PointerButton::Secondary),
                secondary_down: p.button_down(PointerButton::Secondary),
                delta: [p.delta().x, p.delta().y],
                scroll: i.smooth_scroll_delta.y,
                shift: i.modifiers.shift,
                ctrl: i.modifiers.ctrl,
                alt: i.modifiers.alt,
                focused: i.focused,
                escape: i.key_pressed(Key::Escape),
            }
        })
    }

    fn viewport_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let rect = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(rect, Sense::click_and_drag());
        self.viewport = rect;
        if self.frame_pending && rect.width() > 1.0 {
            self.frame_terrain();
            self.frame_pending = false;
        }
        let now = ctx.input(|i| i.time);
        let modal_open = self.new_form.is_some() || self.export_form.is_some() || self.confirm.is_some() || self.error.is_some();
        let mut pf = self.pointer_frame(&ctx, response.hovered() && !modal_open);
        if let Some(script) = self.script.as_mut() {
            pf = script.pointer(pf, rect.size());
        }
        let actions = self.controller.update(&pf, self.tool == Tool::Flatten && !pf.shift);
        self.apply_actions(&actions, now);
        if self.stroke.is_some() || self.controller.mode() != Mode::Idle {
            ctx.request_repaint();
        }
        self.hover = if pf.hovered || self.stroke.is_some() { pf.pos.and_then(|p| self.pick_at(p)) } else { None };
        if let Some(st) = &self.stroke
            && let Some((x, z)) = st.last_xz {
                let y = self.field.surface_height(x, z).unwrap_or(0.0) + self.field.spec().origin[1];
                self.hover = Some(Vec3::new(x, y, z));
            }

        // Upload changed regions, then draw.
        let t_up = Instant::now();
        if let Some(r) = self.dirty.take() {
            self.stats.upload_bytes += r.width() as u64 * r.height() as u64 * 4;
            self.renderer.upload_region(&self.rs.queue, &self.field, r);
        }
        let ppp = ctx.pixels_per_point();
        let px = [(rect.width() * ppp).round() as u32, (rect.height() * ppp).round() as u32];
        let brush = self.hover.map(|p| {
            let op = self.effective_op(pf.shift, pf.ctrl);
            let oy = self.field.spec().origin[1];
            let (color, flatten_y) = match op {
                DabOp::Raise { sign } if sign < 0.0 => ([0.20, 0.55, 1.0], None),
                DabOp::Raise { .. } => ([0.95, 0.55, 0.12], None),
                DabOp::Smooth => ([0.80, 0.82, 0.86], None),
                DabOp::Flatten { target } => ([0.25, 0.85, 0.75], Some(oy + target)),
            };
            BrushVisual {
                x: p.x,
                z: p.z,
                radius: self.brush.radius,
                color,
                falloff: Falloff::ALL.iter().position(|f| *f == self.brush.falloff).unwrap_or(0) as u32,
                flatten_y,
            }
        });
        let range = (self.bounds.lo, self.bounds.hi.max(self.bounds.lo + 1.0));
        let recreated =
            self.renderer.render(&self.rs.device, &self.rs.queue, px, &self.camera, &self.field, range, brush, self.view);
        self.stats.upload_ms += t_up.elapsed().as_secs_f64() * 1000.0;
        if let Some(view) = self.renderer.output_view() {
            let mut r = self.rs.renderer.write();
            match self.texture {
                Some(id) if recreated => r.update_egui_texture_from_wgpu_texture(&self.rs.device, view, egui_wgpu::wgpu::FilterMode::Linear, id),
                None => self.texture = Some(r.register_native_texture(&self.rs.device, view, egui_wgpu::wgpu::FilterMode::Linear)),
                _ => {}
            }
        }
        let painter = ui.painter_at(rect);
        if let Some(id) = self.texture {
            painter.image(id, rect, egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        }
        self.paint_gizmo(&painter, rect);
        let proj = if self.camera.ortho { "Orthographic" } else { "Perspective" };
        let top = if self.camera.pitch > 89.0f32.to_radians() { " · Top" } else { "" };
        painter.text(rect.min + vec2(12.0, 10.0), Align2::LEFT_TOP, format!("{proj}{top}"), FontId::proportional(12.5), theme::TEXT_DIM);
        if self.stroke.is_some() {
            painter.text(
                rect.min + vec2(12.0, 28.0),
                Align2::LEFT_TOP,
                "Stroke active · Esc cancels",
                FontId::proportional(12.0),
                theme::ACCENT,
            );
        }
        if response.hovered() && self.stroke.is_none() {
            ctx.set_cursor_icon(match self.controller.mode() {
                Mode::Orbit | Mode::Pan => egui::CursorIcon::Grabbing,
                _ => egui::CursorIcon::Crosshair,
            });
        }
        self.status_pf = pf;
    }

    fn paint_gizmo(&self, painter: &egui::Painter, rect: egui::Rect) {
        let c = pos2(rect.left() + 46.0, rect.bottom() - 46.0);
        painter.circle_filled(c, 34.0, Color32::from_rgba_unmultiplied(20, 21, 24, 170));
        let (r, u, f) = (self.camera.right(), self.camera.up(), self.camera.forward());
        let mut axes = [
            (Vec3::X, "X", Color32::from_rgb(230, 90, 80)),
            (Vec3::Y, "Y", Color32::from_rgb(130, 200, 90)),
            (Vec3::Z, "Z", Color32::from_rgb(80, 140, 235)),
        ];
        axes.sort_by(|a, b| b.0.dot(f).partial_cmp(&a.0.dot(f)).unwrap());
        for (a, label, col) in axes {
            let tip = c + vec2(a.dot(r), -a.dot(u)) * 26.0;
            let neg = c - vec2(a.dot(r), -a.dot(u)) * 26.0;
            painter.circle_filled(neg, 3.0, col.gamma_multiply(0.35));
            painter.line_segment([c, tip], UiStroke::new(2.0, col));
            painter.circle_filled(tip, 7.5, col);
            painter.text(tip, Align2::CENTER_CENTER, label, FontId::proportional(10.5), Color32::from_rgb(15, 15, 18));
        }
    }

    // ---------- panels ----------

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.horizontal_centered(|ui| {
            ui.label(egui::RichText::new("ASTRAEUS").color(theme::ACCENT).strong().size(13.0));
            ui.separator();
            let idle = self.job_running.is_none() && self.stroke.is_none();
            if ui.add_enabled(idle, egui::Button::new("New")).on_hover_text("New terrain (Ctrl+N)").clicked() {
                self.request(Pending::New);
            }
            if ui.add_enabled(idle, egui::Button::new("Open")).on_hover_text("Open project (Ctrl+O)").clicked() {
                self.ctx = Some(ctx.clone());
                self.request(Pending::Open);
            }
            if ui.add_enabled(idle, egui::Button::new("Save")).on_hover_text("Save (Ctrl+S) · Save As: Ctrl+Shift+S").clicked() {
                self.spawn_save(&ctx, false);
            }
            if ui.add_enabled(idle, egui::Button::new("Export")).on_hover_text("Export 16-bit PNG heightmap (Ctrl+E)").clicked() {
                self.open_export();
            }
            ui.separator();
            let undo_tip = self.history.undo_label().map_or("Nothing to undo".to_owned(), |l| format!("Undo {l} (Ctrl+Z)"));
            if ui.add_enabled(self.history.can_undo() && self.stroke.is_none(), egui::Button::new("Undo")).on_hover_text(undo_tip).on_disabled_hover_text("Nothing to undo").clicked() {
                self.undo();
            }
            let redo_tip = self.history.redo_label().map_or("Nothing to redo".to_owned(), |l| format!("Redo {l} (Ctrl+Shift+Z / Ctrl+Y)"));
            if ui.add_enabled(self.history.can_redo() && self.stroke.is_none(), egui::Button::new("Redo")).on_hover_text(redo_tip).on_disabled_hover_text("Nothing to redo").clicked() {
                self.redo();
            }
            ui.separator();
            if ui.selectable_label(self.camera.ortho, "Ortho").on_hover_text("Toggle orthographic / perspective (O)").clicked() {
                self.camera.ortho = !self.camera.ortho;
            }
            if ui.button("Top").on_hover_text("Top view: +X right, +Z down (T)").clicked() {
                self.camera.top();
            }
            if ui.button("Frame").on_hover_text("Frame terrain (F)").clicked() {
                self.frame_terrain();
            }
            ui.separator();
            ui.toggle_value(&mut self.view.grid, "Grid").on_hover_text("Ground grid (G)");
            ui.toggle_value(&mut self.view.wireframe, "Wire").on_hover_text("Sample-grid wireframe (W)");
            ui.toggle_value(&mut self.view.elevation_colors, "Elevation").on_hover_text("Elevation colouring (E)");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.toggle_value(&mut self.right_open, "Properties").on_hover_text("Show or hide the properties panel");
                ui.toggle_value(&mut self.left_open, "Tools").on_hover_text("Show or hide the tool strip");
                ui.separator();
                let name = self.project_path.as_ref().and_then(|p| p.file_name()).map_or("Untitled".into(), |n| n.to_string_lossy().into_owned());
                let dirty = if self.is_dirty() { " •" } else { "" };
                ui.label(egui::RichText::new(format!("{name}{dirty}")).color(theme::TEXT_DIM));
            });
        });
    }

    fn tool_strip(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        for (k, tool) in Tool::ALL.into_iter().enumerate() {
            let tip = match tool {
                Tool::RaiseLower => "Raise / Lower (1)\nDrag to raise · Ctrl inverts to lower\nShift: temporary Smooth",
                Tool::Smooth => "Smooth (2)\nRelaxes toward the local average",
                Tool::Flatten => "Flatten (3)\nPulls toward a target elevation\nCtrl+click samples the target · Shift: temporary Smooth",
            };
            let (rect, resp) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::click());
            let selected = self.tool == tool;
            let p = ui.painter();
            let bg = if selected {
                Color32::from_rgb(70, 54, 30)
            } else if resp.hovered() {
                Color32::from_rgb(48, 50, 56)
            } else {
                Color32::TRANSPARENT
            };
            p.rect_filled(rect, 5.0, bg);
            if selected {
                p.rect_stroke(rect, 5.0, UiStroke::new(1.0, theme::ACCENT), egui::StrokeKind::Inside);
            }
            let col = if selected { theme::ACCENT } else if resp.hovered() { Color32::WHITE } else { theme::TEXT };
            draw_tool_icon(p, rect.shrink(9.0), tool, col);
            p.text(rect.right_bottom() - vec2(4.0, 3.0), Align2::RIGHT_BOTTOM, format!("{}", k + 1), FontId::proportional(9.5), theme::TEXT_DIM);
            if resp.on_hover_text(tip).clicked() {
                self.tool = tool;
            }
            ui.add_space(2.0);
        }
    }

    fn properties(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.add_space(4.0);
            ui.heading(self.tool.label());
            ui.add_space(2.0);
            egui::Grid::new("brush").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                ui.label("Radius").on_hover_text("Brush radius in studs ( [ and ] adjust )");
                let (lo, hi) = astraeus_core::brush::limits::RADIUS;
                ui.add(egui::DragValue::new(&mut self.brush.radius).range(lo..=hi).speed(0.25).suffix(" studs").max_decimals(2));
                ui.end_row();
                ui.label("Strength").on_hover_text(strength_help(self.tool));
                match self.tool {
                    Tool::RaiseLower => {
                        let (lo, hi) = astraeus_core::brush::limits::RAISE_RATE;
                        ui.add(egui::DragValue::new(&mut self.brush.raise_rate).range(lo..=hi).speed(0.2).suffix(" studs/s").max_decimals(2));
                    }
                    Tool::Smooth => {
                        let (lo, hi) = astraeus_core::brush::limits::SMOOTH_RATE;
                        ui.add(egui::DragValue::new(&mut self.brush.smooth_rate).range(lo..=hi).speed(0.2).suffix(" passes/s").max_decimals(1));
                    }
                    Tool::Flatten => {
                        let (lo, hi) = astraeus_core::brush::limits::FLATTEN_RATE;
                        let mut pct = self.brush.flatten_rate * 100.0;
                        if ui.add(egui::DragValue::new(&mut pct).range(lo * 100.0..=hi * 100.0).speed(0.2).suffix(" %/s").max_decimals(1)).changed() {
                            self.brush.flatten_rate = pct / 100.0;
                        }
                    }
                }
                ui.end_row();
                ui.label("Falloff");
                egui::ComboBox::from_id_salt("falloff").selected_text(self.brush.falloff.label()).show_ui(ui, |ui| {
                    for f in Falloff::ALL {
                        ui.selectable_value(&mut self.brush.falloff, f, f.label());
                    }
                });
                ui.end_row();
            });
            falloff_preview(ui, self.brush.falloff);
            ui.label(egui::RichText::new(strength_help(self.tool)).small().color(theme::TEXT_DIM));
            if self.tool == Tool::Flatten {
                ui.add_space(6.0);
                ui.label("Target elevation");
                ui.radio_value(&mut self.brush.flatten_mode, FlattenTarget::StrokeStart, "Height under cursor at stroke start");
                ui.radio_value(&mut self.brush.flatten_mode, FlattenTarget::Fixed, "Fixed elevation");
                ui.horizontal(|ui| {
                    ui.add_enabled(
                        self.brush.flatten_mode == FlattenTarget::Fixed,
                        egui::DragValue::new(&mut self.brush.flatten_elevation).speed(0.1).suffix(" studs").max_decimals(3),
                    );
                    if ui.add_enabled(self.hover.is_some(), egui::Button::new("Sample")).on_hover_text("Ctrl+click the terrain to sample").clicked()
                        && let Some(p) = self.hover {
                            self.brush.flatten_elevation = self.surface_rel(p);
                            self.brush.flatten_mode = FlattenTarget::Fixed;
                        }
                });
                let preview = match (self.brush.flatten_mode, self.hover) {
                    (FlattenTarget::Fixed, _) => format!("Preview: {:.3} studs (teal disc)", self.brush.flatten_elevation),
                    (FlattenTarget::StrokeStart, Some(p)) => format!("Preview: {:.3} studs under cursor", self.surface_rel(p)),
                    _ => "Preview appears over the terrain".into(),
                };
                ui.label(egui::RichText::new(preview).small().color(theme::TEXT_DIM));
            }
            self.brush = self.brush.sanitized();
            ui.add_space(10.0);
            egui::CollapsingHeader::new("Terrain").default_open(true).show(ui, |ui| {
                let s = *self.field.spec();
                let (w, l) = s.footprint();
                egui::Grid::new("terrain").num_columns(2).show(ui, |ui| {
                    ui.label("Footprint");
                    ui.label(format!("{w} × {l} studs"));
                    ui.end_row();
                    ui.label("Samples");
                    ui.label(format!("{} × {}", s.columns, s.rows));
                    ui.end_row();
                    ui.label("Spacing");
                    ui.label(format!("{} studs", s.spacing));
                    ui.end_row();
                    ui.label("Origin");
                    ui.label(format!("{:.1}, {:.1}, {:.1}", s.origin[0], s.origin[1], s.origin[2]));
                    ui.end_row();
                    let (lo, hi) = self.field.min_max();
                    ui.label("Elevation");
                    ui.label(format!("{lo:.2} … {hi:.2} studs"));
                    ui.end_row();
                });
                ui.label(egui::RichText::new("Columns +X · rows +Z · up +Y · cell-centre samples").small().color(theme::TEXT_DIM));
            });
            egui::CollapsingHeader::new("History").default_open(false).show(ui, |ui| {
                let (u, r) = self.history.len();
                ui.label(format!("{u} undo · {r} redo · {:.1} MB", self.history.byte_size() as f64 / 1e6));
            });
            egui::CollapsingHeader::new("Performance").default_open(false).show(ui, |ui| self.stats.ui(ui));
        });
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        let s = *self.field.spec();
        let (w, l) = s.footprint();
        let pf = self.status_pf;
        ui.horizontal_centered(|ui| {
            ui.label(format!("{w} × {l} studs · {} × {} samples @ {} studs", s.columns, s.rows, s.spacing));
            ui.separator();
            match self.hover {
                Some(p) => ui.label(format!("X {:.1}  Z {:.1}  Elev {:.3}", p.x, p.z, self.surface_rel(p))),
                None => ui.label(egui::RichText::new("Cursor off terrain").color(theme::TEXT_DIM)),
            };
            ui.separator();
            let op = self.effective_op(pf.shift, pf.ctrl);
            let strength = match op {
                DabOp::Raise { .. } => format!("{:.2} studs/s", self.brush.raise_rate),
                DabOp::Smooth => format!("{:.1} passes/s", self.brush.smooth_rate),
                DabOp::Flatten { target } => format!("{:.1} %/s → {target:.3}", self.brush.flatten_rate * 100.0),
            };
            ui.label(format!("{} · r {:.2} studs · {strength} · {}", op.label(), self.brush.radius, self.brush.falloff.label()));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(egui::RichText::new(self.stats.summary()).color(theme::TEXT_DIM));
                if let Some(label) = self.job_running {
                    ui.separator();
                    ui.label(format!("{label}…"));
                    ui.add(egui::Spinner::new().size(12.0));
                }
                if let Some((msg, until)) = &self.toast
                    && ui.ctx().input(|i| i.time) < *until {
                        ui.separator();
                        ui.label(egui::RichText::new(msg).color(theme::OK));
                    }
            });
        });
    }

    fn open_export(&mut self) {
        if self.export_form.is_none() {
            self.export_form = Some(ExportForm { settings: ExportSettings::from_data(&self.field), cache: None });
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        if let Some(p) = self.confirm {
            let mut close = false;
            egui::Modal::new(egui::Id::unique("confirm")).show(ctx, |ui| {
                ui.heading("Discard unsaved changes?");
                ui.label("The current terrain has edits that are not saved.");
                ui.horizontal(|ui| {
                    if ui.button("Discard").clicked() {
                        self.perform(p);
                        if p == Pending::Quit {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        close = true;
                    }
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                });
            });
            if close {
                self.confirm = None;
            }
        }
        if let Some((title, detail)) = self.error.clone() {
            egui::Modal::new(egui::Id::unique("error")).show(ctx, |ui| {
                ui.heading(egui::RichText::new(title).color(theme::WARN));
                ui.label(detail);
                if ui.button("OK").clicked() {
                    self.error = None;
                }
            });
        }
        let mut create = None;
        let mut cancel_new = false;
        if let Some(form) = self.new_form.as_mut() {
            egui::Modal::new(egui::Id::unique("new terrain")).show(ctx, |ui| {
                ui.heading("New terrain");
                egui::Grid::new("new").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                    ui.label("Width (X)");
                    ui.add(egui::DragValue::new(&mut form.width).speed(4.0).suffix(" studs"));
                    ui.end_row();
                    ui.label("Length (Z)");
                    ui.add(egui::DragValue::new(&mut form.length).speed(4.0).suffix(" studs"));
                    ui.end_row();
                    ui.label("Sample spacing");
                    ui.add(egui::DragValue::new(&mut form.spacing).speed(0.25).suffix(" studs"));
                    ui.end_row();
                    ui.label("Content");
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut form.content, Content::Flat, "Flat");
                        ui.radio_value(&mut form.content, Content::Fixture, "Orientation test fixture");
                    });
                    ui.end_row();
                    if form.content == Content::Flat {
                        ui.label("Elevation");
                        ui.add(egui::DragValue::new(&mut form.elevation).speed(0.5).suffix(" studs"));
                        ui.end_row();
                    }
                });
                let result = TerrainSpec::from_footprint(form.width, form.length, form.spacing).and_then(|spec| match form.content {
                    Content::Flat => Heightfield::flat(spec, form.elevation).map(|_| spec),
                    Content::Fixture => Ok(spec),
                });
                match &result {
                    Ok(spec) => ui.label(
                        egui::RichText::new(format!(
                            "{} × {} samples · {:.1} MB height data",
                            spec.columns,
                            spec.rows,
                            spec.sample_count() as f64 * 4.0 / 1e6
                        ))
                        .color(theme::TEXT_DIM),
                    ),
                    Err(e) => ui.label(egui::RichText::new(e.to_string()).color(theme::WARN)),
                };
                ui.label(
                    egui::RichText::new("Prototype limit: 2…2048 samples per axis (not an edition limit).").small().color(theme::TEXT_DIM),
                );
                ui.horizontal(|ui| {
                    let ok = result.is_ok();
                    let b = ui.add_enabled(ok, egui::Button::new("Create"));
                    let b = if let Err(e) = &result { b.on_disabled_hover_text(e.to_string()) } else { b };
                    if b.clicked() {
                        create = result.ok().map(|s| (s, form.content, form.elevation));
                    }
                    if ui.button("Cancel").clicked() {
                        cancel_new = true;
                    }
                });
            });
        }
        if let Some((spec, content, elev)) = create {
            let f = match content {
                Content::Flat => Heightfield::flat(spec, elev).expect("validated"),
                Content::Fixture => Self::fixture(spec),
            };
            self.replace_terrain(f, None);
            self.new_form = None;
        }
        if cancel_new {
            self.new_form = None;
        }
        let mut do_export = None;
        let mut close_export = false;
        let state = self.history.state_id();
        if let Some(form) = self.export_form.as_mut() {
            egui::Modal::new(egui::Id::unique("export")).show(ctx, |ui| {
                ui.heading("Export heightmap");
                ui.label(egui::RichText::new("16-bit grayscale PNG + JSON sidecar with dimensions, origin, axes and range").small().color(theme::TEXT_DIM));
                egui::Grid::new("export").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                    ui.label("Black (0) =");
                    ui.add(egui::DragValue::new(&mut form.settings.min_height).speed(0.5).suffix(" studs").max_decimals(3));
                    ui.end_row();
                    ui.label("White (65535) =");
                    ui.add(egui::DragValue::new(&mut form.settings.max_height).speed(0.5).suffix(" studs").max_decimals(3));
                    ui.end_row();
                });
                if ui.button("Fit to terrain range").clicked() {
                    form.settings = ExportSettings::from_data(&self.field);
                }
                let stale = form.cache.as_ref().is_none_or(|(s, id, _)| *s != form.settings || *id != state);
                if stale {
                    form.cache = Some((form.settings, state, analyze_export(&self.field, &form.settings)));
                }
                let report = form.cache.as_ref().unwrap().2.clone();
                ui.separator();
                match &report {
                    Ok(r) => {
                        let s = self.field.spec();
                        egui::Grid::new("report").num_columns(2).show(ui, |ui| {
                            ui.label("Image");
                            ui.label(format!("{} × {} px, {} studs per pixel", r.width_px, r.height_px, s.spacing));
                            ui.end_row();
                            ui.label("Orientation");
                            ui.label("row 0 = min Z (top), column 0 = min X (left)");
                            ui.end_row();
                            ui.label("Terrain range");
                            ui.label(format!("{:.3} … {:.3} studs", r.data_min, r.data_max));
                            ui.end_row();
                            ui.label("Quantization");
                            ui.label(format!("{:.6} studs/step (max error {:.6})", r.quantization_step, r.max_quantization_error));
                            ui.end_row();
                            ui.label("Clipping");
                            let clipped = r.clipped_low + r.clipped_high;
                            let c = if clipped > 0 { theme::WARN } else { theme::OK };
                            ui.label(egui::RichText::new(format!("{} below, {} above range", r.clipped_low, r.clipped_high)).color(c));
                            ui.end_row();
                        });
                        if s.spacing != 4.0 {
                            ui.label(egui::RichText::new("Roblox documents 4 studs per heightmap pixel; this terrain uses a different spacing.").small().color(theme::WARN));
                        }
                    }
                    Err(e) => {
                        ui.label(egui::RichText::new(e).color(theme::WARN));
                    }
                }
                ui.label(egui::RichText::new("Roblox import compatibility: UNVERIFIED — not yet tested in Roblox Studio.").small().color(theme::WARN));
                ui.horizontal(|ui| {
                    if ui.add_enabled(report.is_ok() && self.job_running.is_none(), egui::Button::new("Export…")).clicked() {
                        do_export = Some(form.settings);
                    }
                    if ui.button("Close").clicked() {
                        close_export = true;
                    }
                });
            });
        }
        if let Some(s) = do_export {
            self.spawn_export(ctx, s);
        }
        if close_export {
            self.export_form = None;
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() || self.new_form.is_some() || self.export_form.is_some() {
            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.new_form = None;
                self.export_form = None;
            }
            return;
        }
        use egui::KeyboardShortcut as K;
        let cs = Modifiers::COMMAND | Modifiers::SHIFT;
        let c = Modifiers::COMMAND;
        let (save_as, save, redo1, redo2, undo, new, open, export) = ctx.input_mut(|i| {
            (
                i.consume_shortcut(&K::new(cs, Key::S)),
                i.consume_shortcut(&K::new(c, Key::S)),
                i.consume_shortcut(&K::new(cs, Key::Z)),
                i.consume_shortcut(&K::new(c, Key::Y)),
                i.consume_shortcut(&K::new(c, Key::Z)),
                i.consume_shortcut(&K::new(c, Key::N)),
                i.consume_shortcut(&K::new(c, Key::O)),
                i.consume_shortcut(&K::new(c, Key::E)),
            )
        });
        let idle = self.job_running.is_none() && self.stroke.is_none();
        if idle && save_as {
            self.spawn_save(ctx, true);
        } else if idle && save {
            self.spawn_save(ctx, false);
        }
        if redo1 || redo2 {
            self.redo();
        } else if undo {
            self.undo();
        }
        if idle && new {
            self.request(Pending::New);
        }
        if idle && open {
            self.ctx = Some(ctx.clone());
            self.request(Pending::Open);
        }
        if idle && export {
            self.open_export();
        }
        let n = Modifiers::NONE;
        let keys = ctx.input_mut(|i| {
            [Key::Num1, Key::Num2, Key::Num3, Key::OpenBracket, Key::CloseBracket, Key::Minus, Key::Equals, Key::F, Key::T, Key::O, Key::G, Key::W, Key::E]
                .map(|k| i.consume_key(n, k))
        });
        let [k1, k2, k3, rdn, rup, sdn, sup, f, t, o, g, w, e] = keys;
        if self.stroke.is_none() {
            if k1 {
                self.tool = Tool::RaiseLower;
            }
            if k2 {
                self.tool = Tool::Smooth;
            }
            if k3 {
                self.tool = Tool::Flatten;
            }
        }
        if rdn {
            self.adjust_radius(1.0 / 1.15);
        }
        if rup {
            self.adjust_radius(1.15);
        }
        if sdn {
            self.adjust_strength(1.0 / 1.15);
        }
        if sup {
            self.adjust_strength(1.15);
        }
        if f {
            self.frame_terrain();
        }
        if t {
            self.camera.top();
        }
        if o {
            self.camera.ortho = !self.camera.ortho;
        }
        if g {
            self.view.grid = !self.view.grid;
        }
        if w {
            self.view.wireframe = !self.view.wireframe;
        }
        if e {
            self.view.elevation_colors = !self.view.elevation_colors;
        }
    }
}

impl eframe::App for EditorApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let t0 = Instant::now();
        self.ctx = Some(ctx.clone());
        self.poll_jobs(&ctx);
        if ctx.input(|i| i.viewport().close_requested()) && self.is_dirty() && !self.allow_close && self.script.is_none() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.confirm = Some(Pending::Quit);
        }
        self.shortcuts(&ctx);
        if let Some(mut script) = self.script.take() {
            script.before_frame(self, &ctx);
            self.script = Some(script);
        }

        let bar = egui::Frame::new().fill(Color32::from_rgb(22, 23, 26)).inner_margin(egui::Margin::symmetric(8, 4));
        egui::Panel::top("commands").frame(bar).exact_size(34.0).show(ui, |ui| self.top_bar(ui));
        egui::Panel::bottom("status").frame(bar).exact_size(26.0).show(ui, |ui| self.status_bar(ui));
        let (mut left_open, mut right_open) = (self.left_open, self.right_open);
        let side = egui::Frame::new().fill(Color32::from_rgb(27, 28, 31)).inner_margin(egui::Margin::symmetric(6, 4));
        egui::Panel::left("tools").frame(side).resizable(false).exact_size(52.0).show_collapsible(ui, &mut left_open, |ui| self.tool_strip(ui));
        self.left_open = left_open;
        egui::Panel::right("properties")
            .frame(side.inner_margin(egui::Margin::symmetric(10, 6)))
            .resizable(true)
            .default_size(270.0)
            .size_range(220.0..=420.0)
            .show_collapsible(ui, &mut right_open, |ui| self.properties(ui));
        self.right_open = right_open;
        egui::CentralPanel::no_frame().show(ui, |ui| self.viewport_ui(ui));
        self.dialogs(&ctx);

        self.stats.end_frame(t0.elapsed().as_secs_f64() * 1000.0, ctx.input(|i| i.time), self.stroke.is_some());
        if let Some(mut script) = self.script.take() {
            if script.after_frame(self, &ctx) {
                self.script = Some(script);
            } else {
                self.allow_close = true;
            }
            ctx.request_repaint();
        }
    }
}

fn strength_help(tool: Tool) -> &'static str {
    match tool {
        Tool::RaiseLower => "Studs per second at the brush centre (- and = adjust)",
        Tool::Smooth => "Relaxation passes per second at the centre (- and = adjust)",
        Tool::Flatten => "Share of the remaining height gap removed per second at the centre (- and = adjust)",
    }
}

fn falloff_preview(ui: &mut egui::Ui, f: Falloff) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width().min(220.0), 34.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 3.0, Color32::from_rgb(20, 21, 24));
    let pts: Vec<Pos2> = (0..=48)
        .map(|k| {
            let t = k as f32 / 48.0; // -1..1 across the diameter
            let x = t * 2.0 - 1.0;
            let w = f.weight(x.abs());
            pos2(rect.left() + t * rect.width(), rect.bottom() - 3.0 - w * (rect.height() - 6.0))
        })
        .collect();
    p.add(egui::Shape::line(pts, UiStroke::new(1.5, theme::ACCENT)));
}

fn draw_tool_icon(p: &egui::Painter, r: egui::Rect, tool: Tool, col: Color32) {
    let s = UiStroke::new(1.8, col);
    let at = |x: f32, y: f32| pos2(r.left() + x * r.width(), r.top() + y * r.height());
    match tool {
        Tool::RaiseLower => {
            p.add(egui::Shape::line(vec![at(0.0, 0.9), at(0.32, 0.45), at(0.5, 0.62), at(0.72, 0.15), at(1.0, 0.9)], s));
            p.line_segment([at(0.72, 0.15), at(0.72, -0.05)], UiStroke::new(1.2, col));
        }
        Tool::Smooth => {
            let pts: Vec<Pos2> = (0..=24)
                .map(|k| {
                    let t = k as f32 / 24.0;
                    at(t, 0.55 - 0.22 * (t * std::f32::consts::TAU).sin() * (1.0 - t))
                })
                .collect();
            p.add(egui::Shape::line(pts, s));
            p.line_segment([at(0.0, 0.9), at(1.0, 0.9)], UiStroke::new(1.0, col.gamma_multiply(0.5)));
        }
        Tool::Flatten => {
            p.add(egui::Shape::line(vec![at(0.0, 0.9), at(0.22, 0.45), at(0.78, 0.45), at(1.0, 0.9)], s));
            p.line_segment([at(0.1, 0.3), at(0.9, 0.3)], UiStroke::new(1.0, col.gamma_multiply(0.6)));
        }
    }
}
