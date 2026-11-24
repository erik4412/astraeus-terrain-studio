//! Editor state, document synchronisation, commands and the frame loop.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

use astraeus_core::document::{LayerSource, MaskCombine};
use astraeus_core::heightfield::asymmetric_fixture;
use astraeus_core::material::Material;
use astraeus_core::ops::{OpInput, OperationSpec, Scope};
use astraeus_core::stamp::Stamp;
use astraeus_core::{BrushSettings, Document, Heightfield, History, Rect, TerrainSpec, Tool};
use astraeus_project::obj::MeshData;
use astraeus_project::{ExportSettings, load_document, save_document};
use astraeus_render::{ColorMode, HeightBounds, ViewOptions, ViewportRenderer};
use eframe::egui;
use glam::Vec3;

use crate::dialogs::Dialogs;
use crate::interaction::{Controller, PointerFrame};
use crate::jobs::{self, Jobs, Kind, OpPurpose, Outcome};
use crate::script::Script;
use crate::settings::Settings;
use crate::stats::Stats;
use crate::theme;
use crate::tools::ToolId;
use crate::viewport::ActiveOp;

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    New,
    Open,
    OpenPath(PathBuf),
    Save,
    SaveAs,
    Export,
    ImportMesh,
    LoadStamp,
    Settings,
    Shortcuts,
    Palette,
    Quit,
    Undo,
    Redo,
    Tool(ToolId),
    FrameAll,
    FrameSelection,
    ViewTop,
    ViewFront,
    ViewSide,
    ToggleOrtho,
    ToggleGrid,
    ToggleWire,
    ToggleContours,
    ToggleWater,
    ToggleRobloxPreview,
    ColorMode(ColorMode),
    AddLayer,
    DuplicateLayer,
    DeleteLayer,
    MergeDown,
    BakeLayers,
    AddLayerMask,
    RemoveLayerMask,
    SelectAll,
    SelectNone,
    InvertSelection,
    ClearProtection,
    InvertProtection,
    ProtectSelection,
    Noise,
    Thermal,
    Hydraulic,
    NewFromHeightmap,
    ImportHeightmapLayer,
    ReplaceBaseFromHeightmap,
    DeleteSelected,
    RadiusDown,
    RadiusUp,
    StrengthDown,
    StrengthUp,
    RotateStamp(f32),
    SampleMaterial,
    ApplyRamp,
}

pub struct CommandInfo {
    pub cmd: Command,
    pub label: &'static str,
    pub shortcut: Option<egui::KeyboardShortcut>,
}

pub fn commands() -> Vec<CommandInfo> {
    use egui::{Key, KeyboardShortcut as K, Modifiers as M};
    let c = M::COMMAND;
    let cs = M::COMMAND | M::SHIFT;
    let n = M::NONE;
    let a = M::ALT;
    let i = |cmd, label, shortcut| CommandInfo { cmd, label, shortcut };
    let mut v = vec![
        i(Command::Palette, "Command palette", Some(K::new(c, Key::K))),
        i(Command::New, "New terrain…", Some(K::new(c, Key::N))),
        i(Command::Open, "Open project…", Some(K::new(c, Key::O))),
        i(Command::SaveAs, "Save as…", Some(K::new(cs, Key::S))),
        i(Command::Save, "Save", Some(K::new(c, Key::S))),
        i(Command::Export, "Export for Roblox…", Some(K::new(c, Key::E))),
        i(Command::ImportMesh, "Import mesh (OBJ)…", Some(K::new(c, Key::I))),
        i(Command::LoadStamp, "Load stamp image (PNG)…", None),
        i(Command::Settings, "Settings…", Some(K::new(c, Key::Comma))),
        i(Command::Shortcuts, "Keyboard shortcuts", Some(K::new(n, Key::F1))),
        i(Command::Redo, "Redo", Some(K::new(cs, Key::Z))),
        i(Command::Redo, "Redo", Some(K::new(c, Key::Y))),
        i(Command::Undo, "Undo", Some(K::new(c, Key::Z))),
        i(Command::FrameSelection, "Frame selection", Some(K::new(M::SHIFT, Key::F))),
        i(Command::FrameAll, "Frame terrain", Some(K::new(n, Key::F))),
        i(Command::ViewTop, "View: top", Some(K::new(n, Key::T))),
        i(Command::ViewFront, "View: front", Some(K::new(n, Key::H))),
        i(Command::ViewSide, "View: side", Some(K::new(n, Key::J))),
        i(Command::ToggleOrtho, "Toggle orthographic", Some(K::new(n, Key::O))),
        i(Command::ToggleGrid, "Toggle ground grid", Some(K::new(n, Key::G))),
        i(Command::ToggleWire, "Toggle wireframe", Some(K::new(n, Key::W))),
        i(Command::ToggleContours, "Toggle contour lines", Some(K::new(n, Key::L))),
        i(Command::ToggleWater, "Toggle water preview", None),
        i(Command::ToggleRobloxPreview, "Toggle Roblox-resolution preview", Some(K::new(n, Key::U))),
        i(Command::ColorMode(ColorMode::Clay), "Shading: shaded", Some(K::new(a, Key::Num1))),
        i(Command::ColorMode(ColorMode::Elevation), "Shading: elevation", Some(K::new(a, Key::Num2))),
        i(Command::ColorMode(ColorMode::Slope), "Shading: slope", Some(K::new(a, Key::Num3))),
        i(Command::ColorMode(ColorMode::Material), "Shading: material", Some(K::new(a, Key::Num4))),
        i(Command::AddLayer, "Layer: add", Some(K::new(cs, Key::N))),
        i(Command::DuplicateLayer, "Layer: duplicate", Some(K::new(cs, Key::D))),
        i(Command::DeleteLayer, "Layer: delete", None),
        i(Command::MergeDown, "Layer: merge down", Some(K::new(cs, Key::M))),
        i(Command::BakeLayers, "Layers: bake all into base", None),
        i(Command::AddLayerMask, "Layer: add mask", None),
        i(Command::RemoveLayerMask, "Layer: remove mask", None),
        i(Command::SelectAll, "Select all", Some(K::new(c, Key::A))),
        i(Command::SelectNone, "Deselect", Some(K::new(c, Key::D))),
        i(Command::InvertSelection, "Invert selection", Some(K::new(cs, Key::I))),
        i(Command::ProtectSelection, "Protect selection", None),
        i(Command::ClearProtection, "Clear protection", None),
        i(Command::InvertProtection, "Invert protection", None),
        i(Command::Noise, "Procedural noise…", None),
        i(Command::Thermal, "Thermal erosion…", None),
        i(Command::Hydraulic, "Hydraulic erosion…", None),
        i(Command::NewFromHeightmap, "New project from heightmap…", Some(K::new(cs, Key::O))),
        i(Command::ImportHeightmapLayer, "Import heightmap as layer…", Some(K::new(cs, Key::L))),
        i(Command::ReplaceBaseFromHeightmap, "Replace base terrain from heightmap…", None),
        i(Command::DeleteSelected, "Delete selected point / spline / object", Some(K::new(n, Key::Delete))),
        i(Command::RadiusDown, "Brush radius smaller", Some(K::new(n, Key::OpenBracket))),
        i(Command::RadiusUp, "Brush radius larger", Some(K::new(n, Key::CloseBracket))),
        i(Command::StrengthDown, "Brush strength lower", Some(K::new(n, Key::Minus))),
        i(Command::StrengthUp, "Brush strength higher", Some(K::new(n, Key::Equals))),
        i(Command::RotateStamp(-15.0), "Stamp: rotate -15°", Some(K::new(n, Key::Comma))),
        i(Command::RotateStamp(15.0), "Stamp: rotate +15°", Some(K::new(n, Key::Period))),
        i(Command::SampleMaterial, "Sample material under cursor", Some(K::new(n, Key::I))),
        i(Command::ApplyRamp, "Apply ramp / finish spline", Some(K::new(n, Key::Enter))),
        i(Command::Quit, "Quit", None),
    ];
    for t in crate::tools::ALL {
        v.push(i(Command::Tool(t), t.label(), Some(K::new(n, t.key()))));
    }
    v
}

pub struct MeshAsset {
    pub data: Option<MeshData>,
    pub error: Option<String>,
}

pub struct ProcPreview {
    pub layer: u64,
    pub spec: OperationSpec,
}

pub struct EditorApp {
    pub rs: egui_wgpu::RenderState,
    pub doc: Document,
    pub history: History,
    pub comp: Heightfield,
    pub mats: Vec<u8>,
    pub bounds: HeightBounds,
    pub polylines: Vec<(u64, Vec<astraeus_core::spline::Sample>)>,
    /// Cached diagnostics per spline (rebuilt with the polylines).
    pub diags: Vec<(u64, astraeus_core::spline::Diagnostics)>,
    /// Bumped whenever the composite changes (keys the water preview cache).
    pub comp_rev: u64,
    /// Roblox water preview triangles (§8.2), keyed by (comp_rev, water inputs hash).
    pub water_mesh: Option<(u64, Vec<astraeus_render::ColorVertex>)>,
    pub water_stats: crate::water_ui::WaterStats,
    /// The spline whose points are being placed by clicking (cleared by Enter, Esc, tool change).
    pub placing: Option<u64>,
    pub renderer: ViewportRenderer,
    pub texture: Option<egui::TextureId>,
    pub camera: astraeus_render::Camera,
    pub view: ViewOptions,
    pub roblox_preview: bool,
    pub tool: ToolId,
    pub brush: BrushSettings,
    pub paint_material: Material,
    pub mask_to_layer: bool,
    pub mask_opacity: f32,
    pub selection_feather: f32,
    pub stamps: Vec<Stamp>,
    pub stamp_index: usize,
    pub stamp_rotation: f32,
    pub stamp_intensity: f32,
    pub ramp: crate::viewport::RampState,
    pub selected_spline: Option<u64>,
    pub selected_point: Option<usize>,
    pub spline_follow_terrain: bool,
    pub selected_mesh: Option<u64>,
    pub mesh_snap: bool,
    pub mesh_assets: HashMap<String, MeshAsset>,
    pub op: ActiveOp,
    pub controller: Controller,
    pub hover: Option<Vec3>,
    pub viewport: egui::Rect,
    pub frame_pending: bool,
    pub dirty: Option<Rect>,
    pub masks_dirty: Option<Rect>,
    pub project_path: Option<PathBuf>,
    pub saved_state: u64,
    pub jobs: Jobs,
    pub dialogs: Dialogs,
    pub settings: Settings,
    pub stats: Stats,
    pub script: Option<Script>,
    pub pending: Vec<Command>,
    pub live_edit: Option<String>,
    pub status: Option<(String, bool, f64)>,
    pub allow_close: bool,
    pub preview: Option<ProcPreview>,
    pub import: Option<crate::import_ui::ImportDialog>,
    pub last_autosave: Instant,
    pub autosaved_state: u64,
    pub status_pf: PointerFrame,
    pub ctx: egui::Context,
    // [wave2:B] begin
    pub veg: crate::vegetation_ui::VegState,
    // [wave2:B] end
    pub pressure: f32,
}

pub fn default_terrain() -> Heightfield {
    Heightfield::flat(TerrainSpec::from_footprint(1024.0, 1024.0, 4.0).expect("valid"), 0.0).expect("valid")
}

impl EditorApp {
    pub fn new(cc: &eframe::CreationContext<'_>, script: Option<Script>, open: Option<PathBuf>) -> Self {
        theme::apply(&cc.egui_ctx);
        let settings: Settings = cc.storage.and_then(|s| eframe::get_value(s, "astraeus-settings")).unwrap_or_default();
        let settings = settings.sanitized();
        cc.egui_ctx.set_zoom_factor(settings.ui_scale);
        let rs = cc.wgpu_render_state.clone().expect("eframe was started with the wgpu renderer");
        let doc = Document::from_base(&default_terrain());
        let comp = doc.composite();
        let renderer = ViewportRenderer::new(&rs.device, &rs.queue, &comp);
        let stats = Stats::new(&rs.adapter.get_info());
        let mut controller = Controller::default();
        controller.scheme = settings.nav;
        controller.zoom_speed = settings.zoom_speed;
        controller.invert_zoom = settings.invert_zoom;
        let mut app = Self {
            rs,
            history: History::new(doc.clone(), settings.undo_budget_mb as usize * (1 << 20)),
            bounds: HeightBounds::of(&comp),
            mats: vec![],
            comp,
            doc,
            polylines: vec![],
            diags: vec![],
            comp_rev: 0,
            water_mesh: None,
            water_stats: Default::default(),
            placing: None,
            renderer,
            texture: None,
            camera: Default::default(),
            view: ViewOptions {
                color_mode: ColorMode::Clay,
                wireframe: false,
                contour_interval: 0.0,
                grid: true,
                show_protection: true,
                show_selection: true,
                show_layer_mask: false,
                water: true,
            },
            roblox_preview: false,
            tool: ToolId::Sculpt(Tool::RaiseLower),
            brush: BrushSettings::default(),
            paint_material: Material::Rock,
            mask_to_layer: false,
            mask_opacity: 1.0,
            selection_feather: 16.0,
            stamps: Stamp::builtins(),
            stamp_index: 0,
            stamp_rotation: 0.0,
            stamp_intensity: 40.0,
            ramp: Default::default(),
            selected_spline: None,
            selected_point: None,
            spline_follow_terrain: false,
            selected_mesh: None,
            mesh_snap: true,
            mesh_assets: HashMap::new(),
            op: ActiveOp::None,
            controller,
            hover: None,
            viewport: egui::Rect::NOTHING,
            frame_pending: true,
            dirty: None,
            masks_dirty: None,
            project_path: None,
            saved_state: 0,
            jobs: Jobs::default(),
            dialogs: Dialogs::default(),
            settings,
            stats,
            script,
            pending: vec![],
            live_edit: None,
            status: None,
            allow_close: false,
            preview: None,
            import: None,
            last_autosave: Instant::now(),
            autosaved_state: 0,
            status_pf: PointerFrame::default(),
            ctx: cc.egui_ctx.clone(),
            // [wave2:B] begin
            veg: Default::default(),
            // [wave2:B] end
            pressure: 1.0,
        };
        app.refresh_all();
        app.saved_state = app.history.state_id();
        app.autosaved_state = app.saved_state;
        if let Some(path) = open {
            match load_document(&path) {
                Ok((d, v)) => app.replace_document(d, Some(path), v),
                Err(e) => app.dialogs.error = Some((format!("Could not open {}", path.display()), e.to_string())),
            }
        } else if app.script.is_none() {
            let saves = jobs::autosaves();
            if !saves.is_empty() {
                app.dialogs.recovery = Some(saves);
            }
        }
        app
    }

    pub fn is_dirty(&self) -> bool {
        self.history.state_id() != self.saved_state
    }

    pub fn notify(&mut self, msg: impl Into<String>, error: bool) {
        let t = self.ctx.input(|i| i.time);
        self.status = Some((msg.into(), error, t + if error { 6.0 } else { 3.5 }));
    }

    // ---------- document <-> caches ----------

    pub fn rebuild_polylines(&mut self) {
        let spec = self.doc.spec;
        self.polylines = self.doc.splines.iter().map(|s| (s.id, s.polyline())).collect();
        self.diags = self.doc.splines.iter().zip(&self.polylines).map(|(s, (_, pl))| (s.id, s.diagnostics_for(pl, Some(&spec)))).collect();
    }

    /// Re-evaluates the composite for `rect` and queues material, mask and GPU updates.
    pub fn refresh(&mut self, rect: Rect) {
        let full = self.doc.spec.full_rect();
        let rect = rect.intersect(full);
        if rect.is_empty() {
            return;
        }
        self.doc.evaluate(rect, &mut self.comp, &self.polylines);
        self.comp_rev += 1;
        self.bounds.include(&self.comp, rect);
        let grown = Rect { x0: rect.x0.saturating_sub(1), y0: rect.y0.saturating_sub(1), x1: (rect.x1 + 1).min(full.x1), y1: (rect.y1 + 1).min(full.y1) };
        self.dirty = Some(self.dirty.map_or(grown, |d| d.union(grown)));
        self.masks_dirty = Some(self.masks_dirty.map_or(grown, |d| d.union(grown)));
    }

    pub fn refresh_all(&mut self) {
        self.rebuild_polylines();
        self.comp = self.doc.composite();
        self.bounds = HeightBounds::of(&self.comp);
        let full = self.doc.spec.full_rect();
        self.mats = vec![0; self.doc.spec.sample_count()];
        self.dirty = Some(full);
        self.masks_dirty = Some(full);
    }

    /// Pushes queued composite, material and mask changes to the GPU.
    pub fn flush_gpu(&mut self) {
        let t0 = Instant::now();
        let cols = self.doc.spec.columns as usize;
        if let Some(r) = self.dirty.take() {
            let mut m = Vec::new();
            self.doc.resolve_materials(&self.comp, r, &mut m);
            let w = r.width() as usize;
            for (k, v) in m.iter().enumerate() {
                let (i, j) = (r.x0 as usize + k % w, r.y0 as usize + k / w);
                self.mats[j * cols + i] = *v;
            }
            if self.roblox_preview {
                let pv = self.roblox_preview_heights(r);
                let mut tmp = Heightfield::flat(self.doc.spec, 0.0).expect("valid");
                tmp.write_rect(r, &pv);
                self.renderer.upload_heights(&self.rs.queue, &tmp, r);
            } else {
                self.renderer.upload_heights(&self.rs.queue, &self.comp, r);
            }
            self.renderer.upload_materials(&self.rs.queue, r, &m);
            self.stats.upload_bytes += r.width() as u64 * r.height() as u64 * 5;
        }
        if let Some(r) = self.masks_dirty.take() {
            let p = self.doc.protect.read_rect(r);
            let s = if self.doc.selection_active { self.doc.selection.read_rect(r) } else { vec![0.0; p.len()] };
            let lm = self.doc.layer(self.doc.active_layer).and_then(|l| l.mask.as_ref()).map(|m| m.read_rect(r));
            let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            let mut rgba = Vec::with_capacity(p.len() * 4);
            for k in 0..p.len() {
                rgba.extend_from_slice(&[q(p[k]), q(s[k]), lm.as_ref().map_or(255, |m| q(m[k])), 0]);
            }
            self.renderer.upload_masks(&self.rs.queue, r, &rgba);
        }
        self.stats.upload_ms += t0.elapsed().as_secs_f64() * 1000.0;
    }

    /// Approximation of Roblox's result: 4-stud horizontal resampling and 16-bit quantization over the data range.
    pub fn roblox_preview_heights(&self, r: Rect) -> Vec<f32> {
        let s = self.doc.spec;
        let (lo, hi) = (self.bounds.lo, self.bounds.hi.max(self.bounds.lo + 1.0));
        let step = (hi - lo) / 65535.0;
        let c = &self.comp;
        let mut out = Vec::with_capacity(r.width() as usize * r.height() as usize);
        for j in r.y0..r.y1 {
            for i in r.x0..r.x1 {
                let (x, z) = s.sample_xz(i, j);
                let cx = s.origin[0] + ((x - s.origin[0]) / 4.0).floor() * 4.0 + 2.0;
                let cz = s.origin[2] + ((z - s.origin[2]) / 4.0).floor() * 4.0 + 2.0;
                let (gx, gz) = s.world_to_grid(cx, cz);
                let gx = gx.clamp(0.0, (s.columns - 1) as f32);
                let gz = gz.clamp(0.0, (s.rows - 1) as f32);
                let (i0, j0) = ((gx.floor() as u32).min(s.columns - 2), (gz.floor() as u32).min(s.rows - 2));
                let (u, v) = (gx - i0 as f32, gz - j0 as f32);
                let a = c.get(i0, j0) + (c.get(i0 + 1, j0) - c.get(i0, j0)) * u;
                let b = c.get(i0, j0 + 1) + (c.get(i0 + 1, j0 + 1) - c.get(i0, j0 + 1)) * u;
                let h = a + (b - a) * v;
                out.push(lo + ((h - lo) / step).round().clamp(0.0, 65535.0) * step);
            }
        }
        out
    }

    /// Records the current document as a new history state.
    pub fn commit(&mut self, label: &str) {
        self.history.push(label, self.doc.clone());
    }

    /// Applies a structural change, refreshes what changed and records it.
    pub fn edit(&mut self, label: &str, f: impl FnOnce(&mut Document)) {
        let before = self.doc.clone();
        f(&mut self.doc);
        self.after_change(&before);
        self.commit(label);
    }

    /// Like `edit`, but committed when the interaction ends (sliders, typing).
    pub fn live(&mut self, label: &str, f: impl FnOnce(&mut Document)) {
        let before = self.doc.clone();
        f(&mut self.doc);
        self.after_change(&before);
        if self.live_edit.is_none() {
            self.live_edit = Some(label.to_owned());
        }
    }

    pub fn after_change(&mut self, before: &Document) {
        let splines_changed = self.doc.splines != before.splines;
        if splines_changed {
            self.rebuild_polylines();
        }
        let mask_layer_changed = before.layer(before.active_layer).map(|l| l.mask.is_some())
            != self.doc.layer(self.doc.active_layer).map(|l| l.mask.is_some());
        if before.active_layer != self.doc.active_layer || before.selection_active != self.doc.selection_active || mask_layer_changed {
            self.masks_dirty = Some(self.doc.spec.full_rect());
        }
        if let Some(r) = self.doc.changed_region(before) {
            self.refresh(r);
        }
        if self.doc.layers.len() != before.layers.len() || splines_changed {
            self.bounds = HeightBounds::of(&self.comp);
        }
    }

    fn set_document_from_history(&mut self, doc: Document) {
        let before = std::mem::replace(&mut self.doc, doc);
        self.after_change(&before);
        self.bounds = HeightBounds::of(&self.comp);
        if self.selected_spline.is_some_and(|id| !self.doc.splines.iter().any(|s| s.id == id)) {
            self.selected_spline = None;
            self.selected_point = None;
        }
        if self.placing.is_some_and(|id| !self.doc.splines.iter().any(|s| s.id == id)) {
            self.placing = None;
        }
        if self.selected_mesh.is_some_and(|id| !self.doc.meshes.iter().any(|m| m.id == id)) {
            self.selected_mesh = None;
        }
        self.load_mesh_assets();
    }

    pub fn undo(&mut self) {
        if !self.op.is_none() || self.preview.is_some() {
            return;
        }
        if let Some(d) = self.history.undo().cloned() {
            self.set_document_from_history(d);
        }
    }

    pub fn redo(&mut self) {
        if !self.op.is_none() || self.preview.is_some() {
            return;
        }
        if let Some(d) = self.history.redo().cloned() {
            self.set_document_from_history(d);
        }
    }

    pub fn replace_document(&mut self, doc: Document, path: Option<PathBuf>, version: u32) {
        self.cancel_op();
        self.discard_preview();
        self.doc = doc;
        self.history = History::new(self.doc.clone(), self.settings.undo_budget_mb as usize * (1 << 20));
        self.saved_state = self.history.state_id();
        self.autosaved_state = self.saved_state;
        if self.comp.spec() != &self.doc.spec {
            self.comp = Heightfield::flat(self.doc.spec, 0.0).expect("valid");
            self.renderer.set_terrain(&self.rs.device, &self.rs.queue, &self.comp);
        }
        self.refresh_all();
        self.frame_pending = true;
        self.selected_spline = None;
        self.selected_point = None;
        self.placing = None;
        self.selected_mesh = None;
        self.ramp = Default::default();
        if let Some(p) = &path {
            self.settings.push_recent(&p.display().to_string());
            if version == 1 {
                self.notify(format!("Opened {} (prototype format; saving writes the current format)", p.display()), false);
            }
        }
        self.project_path = path;
        self.load_mesh_assets();
    }

    pub fn fixture(spec: TerrainSpec) -> Heightfield {
        asymmetric_fixture(spec).expect("fixture spec is valid")
    }

    pub fn load_mesh_assets(&mut self) {
        let paths: Vec<String> = self.doc.meshes.iter().map(|m| m.path.clone()).collect();
        for p in paths {
            if self.mesh_assets.contains_key(&p) {
                continue;
            }
            self.mesh_assets.insert(p.clone(), MeshAsset { data: None, error: None });
            let key = p.clone();
            let ctx = self.ctx.clone();
            self.jobs.spawn(&ctx, Kind::Mesh, format!("Loading {p}"), false, move |_| Outcome::MeshLoaded {
                result: astraeus_project::obj::load_obj(std::path::Path::new(&key)),
                key,
            });
        }
    }

    // ---------- operations in progress ----------

    pub fn cancel_op(&mut self) {
        match std::mem::replace(&mut self.op, ActiveOp::None) {
            ActiveOp::Stroke(s) => {
                if let Some(r) = s.stroke.cancel(&mut self.doc) {
                    self.refresh(r);
                    self.bounds = HeightBounds::of(&self.comp);
                }
            }
            ActiveOp::DragPoint { before, .. } | ActiveOp::DragMesh { before, .. } => {
                let cur = std::mem::replace(&mut self.doc, *before);
                self.after_change(&cur);
            }
            ActiveOp::RectSelect { .. } | ActiveOp::None => {}
        }
    }

    pub fn discard_preview(&mut self) {
        if let Some(p) = self.preview.take() {
            self.jobs.cancel_kind(Kind::Operation);
            let before = self.doc.clone();
            if let Some(i) = self.doc.layer_index(p.layer) {
                self.doc.layers.remove(i);
            }
            if self.doc.layer(self.doc.active_layer).is_none() {
                self.doc.active_layer = self.doc.layers.last().map_or(0, |l| l.id);
            }
            self.after_change(&before);
        }
    }

    /// Starts a procedural operation in the background.
    pub fn start_operation(&mut self, spec: OperationSpec, purpose: OpPurpose) {
        if let Err(e) = spec.validate(&self.doc) {
            self.notify(e, true);
            return;
        }
        self.jobs.cancel_kind(Kind::Operation);
        let scope = match &spec {
            OperationSpec::Noise { scope, .. } | OperationSpec::Thermal { scope, .. } | OperationSpec::Hydraulic { scope, .. } => *scope,
        };
        // Operations read the terrain without their own (preview or regenerated) layer.
        let mut base_doc = self.doc.clone();
        let skip = match purpose {
            OpPurpose::Preview => self.preview.as_ref().map(|p| p.layer),
            OpPurpose::Regenerate(id) => Some(id),
        };
        if let Some(i) = skip.and_then(|id| base_doc.layer_index(id)) {
            base_doc.layers.remove(i);
        }
        let comp = base_doc.composite();
        let input = OpInput::capture(&base_doc, &comp, scope);
        let label = spec.layer_name();
        let ctx = self.ctx.clone();
        self.jobs.spawn(&ctx, Kind::Operation, label, true, move |h| {
            let result = astraeus_core::ops::run(&spec, &input, &h.progress, &h.cancel).map_err(|e| match e {
                astraeus_core::ops::OpError::Cancelled => "cancelled".to_string(),
                astraeus_core::ops::OpError::Invalid(m) => m,
            });
            Outcome::Operation { purpose, spec, result }
        });
    }

    fn apply_op_result(&mut self, purpose: OpPurpose, spec: OperationSpec, delta: Vec<f32>) {
        let s = self.doc.spec;
        let raster = astraeus_core::TiledRaster::from_slice(s.columns, s.rows, &delta);
        match purpose {
            OpPurpose::Preview => {
                if self.dialogs.operation.is_none() {
                    return; // dialog closed while running
                }
                let before = self.doc.clone();
                let id = match &self.preview {
                    Some(p) if self.doc.layer(p.layer).is_some() => p.layer,
                    _ => {
                        let active = self.doc.active_layer;
                        self.doc.add_layer("Preview", spec.source(), Some(active))
                    }
                };
                if let Some(l) = self.doc.layer_mut(id) {
                    l.delta = raster;
                    l.source = spec.source();
                    l.name = format!("Preview: {}", spec.layer_name());
                }
                self.preview = Some(ProcPreview { layer: id, spec });
                self.after_change(&before);
            }
            OpPurpose::Regenerate(id) => {
                let name = spec.layer_name();
                self.edit(&format!("Regenerate {name}"), |d| {
                    if let Some(l) = d.layer_mut(id) {
                        l.delta = raster;
                        l.source = spec.source();
                    }
                });
            }
        }
    }

    /// Keeps the previewed procedural layer as a normal, undoable layer.
    pub fn accept_preview(&mut self) {
        if let Some(p) = self.preview.take() {
            let name = p.spec.layer_name();
            if let Some(l) = self.doc.layer_mut(p.layer) {
                l.name = name.clone();
            }
            self.doc.active_layer = p.layer;
            self.masks_dirty = Some(self.doc.spec.full_rect());
            self.commit(&format!("Add {name}"));
        }
    }

    // ---------- file operations ----------

    pub fn spawn_open(&mut self, path: Option<PathBuf>) {
        if self.jobs.busy(Kind::File) {
            return;
        }
        let ctx = self.ctx.clone();
        self.jobs.spawn(&ctx, Kind::File, "Opening", false, move |_| {
            let path = match path {
                Some(p) => p,
                None => match rfd::FileDialog::new().add_filter("Astraeus project", &["astraeus"]).pick_file() {
                    Some(p) => p,
                    None => return Outcome::Cancelled,
                },
            };
            let result = load_document(&path).map_err(|e| e.to_string());
            Outcome::Opened { path, result }
        });
    }

    pub fn spawn_save(&mut self, save_as: bool) {
        if self.jobs.busy(Kind::File) || !self.op.is_none() {
            return;
        }
        if self.preview.is_some() {
            self.notify("Apply or cancel the procedural preview before saving.", true);
            return;
        }
        let snapshot = self.doc.clone();
        let state_id = self.history.state_id();
        let existing = if save_as { None } else { self.project_path.clone() };
        let ctx = self.ctx.clone();
        self.jobs.spawn(&ctx, Kind::File, "Saving", false, move |_| {
            let path = match existing {
                Some(p) => p,
                None => match rfd::FileDialog::new().add_filter("Astraeus project", &["astraeus"]).set_file_name("terrain.astraeus").save_file() {
                    Some(p) if p.extension().is_none() => p.with_extension("astraeus"),
                    Some(p) => p,
                    None => return Outcome::Cancelled,
                },
            };
            let result = save_document(&path, &snapshot).map_err(|e| e.to_string());
            Outcome::Saved { path, state_id, result }
        });
    }

    pub fn resolved_materials(&self) -> Vec<u8> {
        let mut m = Vec::new();
        self.doc.resolve_materials(&self.comp, self.doc.spec.full_rect(), &mut m);
        m
    }

    pub fn export_context(&self) -> astraeus_project::ExportContext {
        astraeus_project::ExportContext {
            terrain: self.doc.spec,
            water_level: self.doc.water_level,
            layers: self.doc.layers.len(),
            splines: self.doc.splines.len(),
            meshes: self.doc.meshes.len(),
        }
    }

    pub fn spawn_export(&mut self, settings: ExportSettings) {
        if self.jobs.busy(Kind::File) {
            return;
        }
        let comp = self.comp.clone();
        let mats = self.resolved_materials();
        let info = self.export_context();
        let ctx = self.ctx.clone();
        self.jobs.spawn(&ctx, Kind::File, "Exporting", false, move |_| {
            let Some(mut path) = rfd::FileDialog::new().add_filter("16-bit PNG heightmap", &["png"]).set_file_name("heightmap.png").save_file() else {
                return Outcome::Cancelled;
            };
            if path.extension().is_none() {
                path.set_extension("png");
            }
            let result = astraeus_project::export::prepare(&comp, &mats, &settings)
                .and_then(|img| astraeus_project::export::write_export(&path, &img, &settings, &info).map_err(|e| e.to_string()));
            Outcome::Exported { path, result }
        });
    }

    pub fn spawn_package_export(&mut self, plan: std::sync::Arc<astraeus_project::wfg::PackagePlan>) {
        if self.jobs.busy(Kind::File) {
            return;
        }
        let ctx = self.ctx.clone();
        self.jobs.spawn(&ctx, Kind::File, "Writing Worldforger package", false, move |_| {
            let Some(mut path) = rfd::FileDialog::new().add_filter("Worldforger world package", &["wfgworld"]).set_file_name("world.wfgworld").save_file() else {
                return Outcome::Cancelled;
            };
            if path.extension().is_none() {
                path.set_extension("wfgworld");
            }
            let result = astraeus_project::wfg::write(&path, &plan).map_err(|e| e.to_string());
            Outcome::PackageWritten { path, result, plan }
        });
    }

    pub fn package_written(&mut self, path: PathBuf, result: Result<u64, String>, plan: &astraeus_project::wfg::PackagePlan) {
        match result {
            Ok(n) => {
                let rev = self.doc.export_revision + 1;
                // Revision and per-spline source revisions (ownership) in one undo step.
                self.edit(&format!("Worldforger export revision {rev}"), |d| astraeus_project::wfg::commit_export(d, plan));
                self.dialogs.export = None;
                self.notify(format!("Wrote {} ({:.2} MB, revision {rev})", path.display(), n as f64 / 1e6), false);
            }
            Err(e) => self.dialogs.error = Some(("Package export failed — no file was replaced".into(), e)),
        }
    }

    pub fn spawn_luau_export(&mut self, l: std::sync::Arc<astraeus_project::luau::LuauExport>) {
        if self.jobs.busy(Kind::File) {
            return;
        }
        let ctx = self.ctx.clone();
        self.jobs.spawn(&ctx, Kind::File, "Writing Luau", false, move |_| {
            let Some(mut path) = rfd::FileDialog::new().add_filter("Luau module", &["lua", "luau"]).set_file_name("AstraeusTerrain.lua").save_file() else {
                return Outcome::Cancelled;
            };
            if path.extension().is_none() {
                path.set_extension("lua");
            }
            let result = astraeus_project::format::save_bytes_atomically(&path, l.source.as_bytes(), |_| Ok(())).map(|_| l.source.len() as u64).map_err(|e| e.to_string());
            Outcome::LuauWritten { path, result }
        });
    }

    fn autosave_tick(&mut self) {
        let interval = self.settings.autosave_minutes;
        if interval <= 0.0 || self.script.is_some() || self.preview.is_some() || !self.op.is_none() {
            return;
        }
        let state = self.history.state_id();
        if state == self.autosaved_state || !self.is_dirty() || self.jobs.busy(Kind::Autosave) {
            return;
        }
        if self.last_autosave.elapsed().as_secs_f32() < interval * 60.0 {
            return;
        }
        self.last_autosave = Instant::now();
        self.autosaved_state = state;
        let snapshot = self.doc.clone();
        let origin = self.project_path.as_ref().map_or("(unsaved project)".to_string(), |p| p.display().to_string());
        let ctx = self.ctx.clone();
        self.jobs.spawn(&ctx, Kind::Autosave, "Autosaving", false, move |_| {
            let dir = jobs::autosave_dir();
            let result = (|| {
                std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                // Three rotating checkpoints.
                let p = dir.join(format!("checkpoint-{}.astraeus", (secs / 60) % 3));
                save_document(&p, &snapshot).map_err(|e| e.to_string())?;
                std::fs::write(p.with_extension("txt"), format!("{origin}\nUnix time {secs}")).map_err(|e| e.to_string())
            })();
            Outcome::Autosaved { result }
        });
    }

    pub fn clear_autosaves() {
        for (p, _) in jobs::autosaves() {
            let _ = std::fs::remove_file(&p);
            let _ = std::fs::remove_file(p.with_extension("txt"));
        }
    }

    fn poll_jobs(&mut self) {
        for o in self.jobs.poll() {
            match o {
                Outcome::Cancelled => {}
                Outcome::Saved { path, state_id, result } => match result {
                    Ok(()) => {
                        self.saved_state = state_id;
                        self.settings.push_recent(&path.display().to_string());
                        self.notify(format!("Saved {}", path.display()), false);
                        self.project_path = Some(path);
                        Self::clear_autosaves();
                    }
                    Err(e) => self.dialogs.error = Some(("Save failed — the previous file was kept".into(), e)),
                },
                Outcome::Autosaved { result } => {
                    if let Err(e) = result {
                        self.notify(format!("Autosave failed: {e}"), true);
                    }
                }
                Outcome::Opened { path, result } => match result {
                    Ok((d, v)) => {
                        self.replace_document(d, Some(path.clone()), v);
                        if v != 1 {
                            self.notify(format!("Opened {}", path.display()), false);
                        }
                    }
                    Err(e) => self.dialogs.error = Some((format!("Could not open {}", path.display()), e)),
                },
                Outcome::Exported { path, result } => match result {
                    Ok(r) => {
                        self.dialogs.export = None;
                        self.notify(
                            format!(
                                "Exported {} ({}×{} px at {} studs/px, {} clipped)",
                                path.display(),
                                r.width_px,
                                r.height_px,
                                r.studs_per_pixel,
                                r.clipped_low + r.clipped_high
                            ),
                            false,
                        );
                    }
                    Err(e) => self.dialogs.error = Some(("Export failed".into(), e)),
                },
                Outcome::MeshFile { path } => {
                    if let Some(p) = path {
                        self.add_mesh_object(p);
                    }
                }
                Outcome::MeshLoaded { key, result } => match result {
                    Ok(m) => {
                        self.renderer.add_mesh(&self.rs.device, &key, &m.positions, &m.normals);
                        self.mesh_assets.insert(key, MeshAsset { data: Some(m), error: None });
                    }
                    Err(e) => {
                        self.mesh_assets.insert(key, MeshAsset { data: None, error: Some(e.clone()) });
                        self.notify(format!("Mesh missing or unreadable: {e}"), true);
                    }
                },
                Outcome::StampFile { result } => match result.and_then(|(name, w, h, vals)| Stamp::from_gray(&name, w, h, &vals)) {
                    Ok(s) => {
                        self.stamps.push(s);
                        self.stamp_index = self.stamps.len() - 1;
                        self.tool = ToolId::Stamp;
                    }
                    Err(e) => self.notify(e, true),
                },
                Outcome::ImportFile { mode, path } => {
                    if let Some(p) = path {
                        self.import_file_chosen(mode, p);
                    }
                }
                Outcome::ImportDecoded { result } => self.import_decoded(result),
                Outcome::ImportDone { mode, content, name, result } => self.import_committed(mode, result, content, name),
                Outcome::PackageWritten { path, result, plan } => self.package_written(path, result, &plan),
                Outcome::LuauWritten { path, result } => match result {
                    Ok(n) => self.notify(format!("Wrote generated Luau {} ({} KB)", path.display(), n / 1024), false),
                    Err(e) => self.dialogs.error = Some(("Luau export failed".into(), e)),
                },
                Outcome::Operation { purpose, spec, result } => match result {
                    Ok(delta) => self.apply_op_result(purpose, spec, delta),
                    Err(e) if e == "cancelled" => self.notify("Operation cancelled; terrain unchanged.", false),
                    Err(e) => self.notify(e, true),
                },
            }
        }
    }

    pub fn add_mesh_object(&mut self, path: PathBuf) {
        let key = path.display().to_string();
        let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Mesh".into());
        let at = self.camera.target;
        let y = self.comp_height_world(at.x, at.z).unwrap_or(at.y);
        let mut new_id = 0;
        self.edit(&format!("Import {name}"), |d| {
            new_id = d.alloc_id();
            d.meshes.push(astraeus_core::MeshObject::new(new_id, name, key.clone(), [at.x, y, at.z]));
        });
        self.selected_mesh = Some(new_id);
        self.tool = ToolId::Objects;
        self.load_mesh_assets();
    }

    pub fn comp_height_world(&self, x: f32, z: f32) -> Option<f32> {
        self.comp.surface_height(x, z).map(|h| h + self.doc.spec.origin[1])
    }

    // ---------- commands ----------

    pub fn request(&mut self, cmd: Command) {
        self.pending.push(cmd);
    }

    fn guard_unsaved(&mut self, then: Command) -> bool {
        if self.is_dirty() {
            self.dialogs.confirm = Some(then);
            false
        } else {
            true
        }
    }

    /// Runs `cmd` after the user confirmed discarding changes.
    pub fn run_confirmed(&mut self, cmd: Command) {
        self.saved_state = self.history.state_id();
        if cmd == Command::Quit {
            self.allow_close = true;
        }
        self.run(cmd);
    }

    pub fn run(&mut self, cmd: Command) {
        let busy_op = !self.op.is_none();
        match cmd {
            Command::New => {
                if !busy_op && self.guard_unsaved(Command::New) {
                    self.dialogs.open_new(&self.doc.spec);
                }
            }
            Command::Open => {
                if !busy_op && self.guard_unsaved(Command::Open) {
                    self.spawn_open(None);
                }
            }
            Command::OpenPath(p) => {
                if !busy_op && self.guard_unsaved(Command::OpenPath(p.clone())) {
                    self.spawn_open(Some(p));
                }
            }
            Command::Save => self.spawn_save(false),
            Command::SaveAs => self.spawn_save(true),
            Command::Export => self.dialogs.open_export(&self.comp),
            Command::ImportMesh => {
                if !self.jobs.busy(Kind::File) {
                    let ctx = self.ctx.clone();
                    self.jobs.spawn(&ctx, Kind::File, "Choosing mesh", false, |_| Outcome::MeshFile {
                        path: rfd::FileDialog::new().add_filter("Wavefront OBJ", &["obj"]).pick_file(),
                    });
                }
            }
            Command::LoadStamp => {
                if !self.jobs.busy(Kind::File) {
                    let ctx = self.ctx.clone();
                    self.jobs.spawn(&ctx, Kind::File, "Loading stamp", false, |_| {
                        let Some(p) = rfd::FileDialog::new().add_filter("Grayscale PNG", &["png"]).pick_file() else {
                            return Outcome::Cancelled;
                        };
                        Outcome::StampFile { result: load_gray_png(&p) }
                    });
                }
            }
            Command::Settings => self.dialogs.settings = true,
            Command::Shortcuts => self.dialogs.shortcuts = true,
            Command::Palette => self.dialogs.open_palette(),
            Command::Quit => {
                if self.allow_close || self.guard_unsaved(Command::Quit) {
                    self.allow_close = true;
                    self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            Command::Undo => self.undo(),
            Command::Redo => self.redo(),
            Command::Tool(t) => {
                if busy_op {
                    return;
                }
                self.tool = t;
                self.placing = None;
                if t != ToolId::Ramp {
                    self.ramp = Default::default();
                }
                self.view.show_layer_mask = t == ToolId::Protect && self.mask_to_layer;
            }
            Command::FrameAll => self.frame_terrain(),
            Command::FrameSelection => self.frame_selection(),
            Command::ViewTop => self.camera.top(),
            Command::ViewFront => self.camera.front(),
            Command::ViewSide => self.camera.side(),
            Command::ToggleOrtho => self.camera.ortho = !self.camera.ortho,
            Command::ToggleGrid => self.view.grid = !self.view.grid,
            Command::ToggleWire => self.view.wireframe = !self.view.wireframe,
            Command::ToggleContours => {
                self.view.contour_interval = if self.view.contour_interval > 0.0 { 0.0 } else { self.default_contour() };
            }
            Command::ToggleWater => self.view.water = !self.view.water,
            Command::ToggleRobloxPreview => {
                self.roblox_preview = !self.roblox_preview;
                self.dirty = Some(self.doc.spec.full_rect());
                self.notify(
                    if self.roblox_preview {
                        "Roblox preview (approximation): 4-stud cells, 16-bit quantization; use Material shading for the colormap. Not a validated Studio result."
                    } else {
                        "Roblox preview off"
                    },
                    false,
                );
            }
            Command::ColorMode(m) => self.view.color_mode = m,
            Command::AddLayer => {
                let active = self.doc.active_layer;
                self.edit("Add layer", |d| {
                    let n = d.layers.len() + 1;
                    let id = d.add_layer(&format!("Layer {n}"), LayerSource::Sculpt, Some(active));
                    d.active_layer = id;
                });
            }
            Command::DuplicateLayer => {
                let active = self.doc.active_layer;
                self.edit("Duplicate layer", |d| {
                    if let Some(i) = d.layer_index(active) {
                        let mut l = d.layers[i].clone();
                        l.id = d.alloc_id();
                        l.name = format!("{} copy", l.name);
                        let id = l.id;
                        d.layers.insert(i + 1, l);
                        d.active_layer = id;
                    }
                });
            }
            Command::DeleteLayer => {
                if self.doc.layers.len() <= 1 {
                    self.notify("The last layer cannot be deleted; bake it into the base instead.", true);
                    return;
                }
                let active = self.doc.active_layer;
                self.edit("Delete layer", |d| {
                    if let Some(i) = d.layer_index(active) {
                        d.layers.remove(i);
                        d.active_layer = d.layers[i.saturating_sub(1).min(d.layers.len() - 1)].id;
                    }
                });
            }
            Command::MergeDown => {
                let mut test = self.doc.clone();
                match test.merge_down(self.doc.active_layer) {
                    Ok(()) => self.edit("Merge layer down", |d| *d = test),
                    Err(e) => self.notify(e, true),
                }
            }
            Command::BakeLayers => self.edit("Bake layers into base", |d| d.bake_layers_to_base()),
            Command::AddLayerMask => {
                let active = self.doc.active_layer;
                self.edit("Add layer mask", |d| {
                    let (c, r) = (d.spec.columns, d.spec.rows);
                    if let Some(l) = d.layer_mut(active) {
                        l.mask.get_or_insert_with(|| astraeus_core::TiledRaster::new(c, r, 1.0));
                    }
                });
                self.mask_to_layer = true;
                self.tool = ToolId::Protect;
                self.view.show_layer_mask = true;
                self.masks_dirty = Some(self.doc.spec.full_rect());
            }
            Command::RemoveLayerMask => {
                let active = self.doc.active_layer;
                self.edit("Remove layer mask", |d| {
                    if let Some(l) = d.layer_mut(active) {
                        l.mask = None;
                    }
                });
                self.mask_to_layer = false;
                self.view.show_layer_mask = false;
            }
            Command::SelectAll => self.edit("Select all", |d| {
                d.selection.fill(1.0);
                d.selection_active = true;
            }),
            Command::SelectNone => self.edit("Deselect", |d| {
                d.selection.fill(0.0);
                d.selection_active = false;
            }),
            Command::InvertSelection => self.edit("Invert selection", |d| {
                if !d.selection_active {
                    d.selection.fill(0.0);
                }
                let full = d.spec.full_rect();
                d.selection.update_rect(full, |_, _, v| *v = 1.0 - *v);
                d.selection_active = true;
            }),
            Command::ClearProtection => self.edit("Clear protection", |d| d.protect.fill(0.0)),
            Command::InvertProtection => self.edit("Invert protection", |d| {
                let full = d.spec.full_rect();
                d.protect.update_rect(full, |_, _, v| *v = 1.0 - *v);
            }),
            Command::ProtectSelection => {
                if !self.doc.selection_active {
                    self.notify("Nothing is selected.", true);
                    return;
                }
                self.edit("Protect selection", |d| {
                    let sel = d.selection.clone();
                    let full = d.spec.full_rect();
                    d.protect.update_rect(full, |i, j, v| *v = v.max(sel.get(i, j)));
                });
            }
            Command::Noise => self.dialogs.open_operation(OperationSpec::Noise { params: Default::default(), scope: Scope::WholeTerrain }, None),
            Command::Thermal => self.dialogs.open_operation(OperationSpec::Thermal { params: Default::default(), scope: Scope::WholeTerrain }, None),
            Command::NewFromHeightmap => {
                if !busy_op && self.guard_unsaved(Command::NewFromHeightmap) {
                    self.start_import(crate::import_ui::ImportMode::NewProject);
                }
            }
            Command::ImportHeightmapLayer => self.start_import(crate::import_ui::ImportMode::Layer),
            Command::ReplaceBaseFromHeightmap => self.start_import(crate::import_ui::ImportMode::ReplaceBase),
            Command::Hydraulic => self.dialogs.open_operation(OperationSpec::Hydraulic { params: Default::default(), scope: Scope::WholeTerrain }, None),
            Command::DeleteSelected => self.delete_selected(),
            Command::RadiusDown => self.adjust_radius(1.0 / 1.15),
            Command::RadiusUp => self.adjust_radius(1.15),
            Command::StrengthDown => self.adjust_strength(1.0 / 1.15),
            Command::StrengthUp => self.adjust_strength(1.15),
            Command::RotateStamp(d) => self.stamp_rotation = (self.stamp_rotation + d).rem_euclid(360.0),
            Command::SampleMaterial => {
                if let Some(p) = self.hover {
                    let s = self.doc.spec;
                    let (gx, gz) = s.world_to_grid(p.x, p.z);
                    let i = (gx.round().max(0.0) as u32).min(s.columns - 1);
                    let j = (gz.round().max(0.0) as u32).min(s.rows - 1);
                    if let Some(m) = self.mats.get((j * s.columns + i) as usize).and_then(|m| Material::from_index(*m)) {
                        self.paint_material = m;
                        self.notify(format!("Sampled {}", m.display_name()), false);
                    }
                }
            }
            Command::ApplyRamp => match self.tool {
                ToolId::Ramp => crate::viewport::apply_ramp(self),
                ToolId::Spline(_) => self.finish_spline(false),
                _ => {}
            },
        }
    }

    pub fn default_contour(&self) -> f32 {
        let range = (self.bounds.hi - self.bounds.lo).max(10.0);
        let raw = range / 20.0;
        let p = 10f32.powf(raw.log10().floor());
        [1.0, 2.0, 5.0, 10.0].iter().map(|m| m * p).find(|v| *v >= raw).unwrap_or(10.0 * p)
    }

    pub fn adjust_radius(&mut self, f: f32) {
        self.brush.radius *= f;
        self.brush = self.brush.sanitized();
    }

    pub fn adjust_strength(&mut self, f: f32) {
        match self.tool {
            ToolId::Sculpt(t) => self.brush.scale_strength(t, f),
            ToolId::Stamp => self.stamp_intensity = (self.stamp_intensity * f).clamp(0.1, 5000.0),
            ToolId::Protect | ToolId::SelectBrush => self.mask_opacity = (self.mask_opacity * f).clamp(0.05, 1.0),
            _ => {}
        }
    }

    fn delete_selected(&mut self) {
        match (self.tool, self.selected_spline, self.selected_point) {
            (ToolId::Spline(_), Some(sid), Some(pi)) => {
                self.edit("Delete control point", |d| {
                    if let Some(s) = d.splines.iter_mut().find(|s| s.id == sid)
                        && pi < s.points.len() {
                            s.points.remove(pi);
                        }
                });
                self.selected_point = None;
            }
            (ToolId::Spline(_), Some(sid), None) => {
                self.edit("Delete spline", |d| d.splines.retain(|s| s.id != sid));
                self.selected_spline = None;
            }
            (ToolId::Objects, _, _) => {
                if let Some(id) = self.selected_mesh.take() {
                    self.edit("Delete mesh", |d| d.meshes.retain(|m| m.id != id));
                }
            }
            _ => {}
        }
    }

    pub fn frame_terrain(&mut self) {
        let s = self.doc.spec;
        let (fw, fl) = s.footprint();
        let (lo, hi) = (self.bounds.lo + s.origin[1], self.bounds.hi + s.origin[1]);
        let aspect = (self.viewport.width() / self.viewport.height().max(1.0)).max(0.1);
        self.camera.frame(
            Vec3::new(s.origin[0], lo, s.origin[2]),
            Vec3::new(s.origin[0] + fw, hi, s.origin[2] + fl),
            if aspect.is_finite() { aspect } else { 1.6 },
        );
    }

    fn frame_selection(&mut self) {
        let s = self.doc.spec;
        let aspect = (self.viewport.width() / self.viewport.height().max(1.0)).max(0.1);
        if let Some(m) = self.selected_mesh.and_then(|id| self.doc.meshes.iter().find(|m| m.id == id)) {
            let p = Vec3::from(m.position);
            let r = self.mesh_assets.get(&m.path).and_then(|a| a.data.as_ref()).map_or(20.0, |d| {
                (Vec3::from(d.max) - Vec3::from(d.min)).length() * 0.5 * Vec3::from(m.scale).max_element()
            });
            self.camera.frame(p - Vec3::splat(r), p + Vec3::splat(r), aspect);
            return;
        }
        let rect = self
            .selected_spline
            .and_then(|id| self.doc.splines.iter().find(|s| s.id == id))
            .and_then(|sp| sp.bounds(&s))
            .or_else(|| self.doc.bounding_rect_of_selection());
        let Some(r) = rect else {
            self.frame_terrain();
            return;
        };
        let (x0, z0) = s.sample_xz(r.x0, r.y0);
        let (x1, z1) = s.sample_xz(r.x1 - 1, r.y1 - 1);
        let (lo, hi) = (self.bounds.lo + s.origin[1], self.bounds.hi + s.origin[1]);
        self.camera.frame(Vec3::new(x0, lo, z0), Vec3::new(x1, hi, z1), aspect);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn generate_mask(&mut self, to_selection: bool, by_slope: bool, lo: f32, hi: f32, feather: f32, combine: MaskCombine) {
        let comp = self.comp.clone();
        let spacing = self.doc.spec.spacing;
        let label = format!("{} from {}", if to_selection { "Selection" } else { "Protection" }, if by_slope { "slope" } else { "height" });
        self.edit(&label, |d| {
            let full = d.spec.full_rect();
            if to_selection && !d.selection_active {
                d.selection.fill(0.0);
            }
            let target = if to_selection { &mut d.selection } else { &mut d.protect };
            target.update_rect(full, |i, j, v| {
                let x = if by_slope { astraeus_core::document::slope_deg(&comp, i, j, spacing) } else { comp.get(i, j) };
                *v = combine.apply(*v, astraeus_core::document::band(x, lo, hi, feather));
            });
            if to_selection {
                d.selection_active = true;
            }
        });
    }
}

/// Loads a PNG as normalised gray values (8/16-bit; colour images use the red channel).
pub fn load_gray_png(p: &std::path::Path) -> Result<(String, u32, u32, Vec<f32>), String> {
    let bytes = std::fs::read(p).map_err(|e| e.to_string())?;
    let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
    dec.set_transformations(png::Transformations::EXPAND);
    let mut rd = dec.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0; rd.output_buffer_size().ok_or("image too large")?];
    let info = rd.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let ch = info.color_type.samples();
    let (w, h) = (info.width, info.height);
    if w as u64 * h as u64 > 2048 * 2048 {
        return Err("stamp images must be at most 2048 × 2048 pixels".into());
    }
    let sixteen = info.bit_depth == png::BitDepth::Sixteen;
    let mut vals = Vec::with_capacity((w * h) as usize);
    for k in 0..(w * h) as usize {
        vals.push(if sixteen { u16::from_be_bytes([buf[k * ch * 2], buf[k * ch * 2 + 1]]) as f32 / 65535.0 } else { buf[k * ch] as f32 / 255.0 });
    }
    let name = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    Ok((name, w, h, vals))
}

impl eframe::App for EditorApp {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, "astraeus-settings", &self.settings);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let t0 = Instant::now();
        self.poll_jobs();
        let close = ctx.input(|i| i.viewport().close_requested());
        if close && self.script.is_none() {
            if self.is_dirty() && !self.allow_close {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.dialogs.confirm = Some(Command::Quit);
            } else {
                Self::clear_autosaves();
            }
        }
        self.dialogs.import_open = self.import.is_some();
        crate::dialogs::shortcuts(self, &ctx);
        if let Some(mut s) = self.script.take() {
            s.before_frame(self, &ctx);
            self.script = Some(s);
        }

        let bar = egui::Frame::new().fill(theme::BAR).inner_margin(egui::Margin::symmetric(8, 3));
        egui::Panel::top("commands").frame(bar).exact_size(32.0).show(ui, |ui| crate::panels::top_bar(self, ui));
        egui::Panel::bottom("status").frame(bar).exact_size(26.0).show(ui, |ui| crate::panels::status_bar(self, ui));
        let side = egui::Frame::new().fill(theme::PANEL).inner_margin(egui::Margin::symmetric(5, 4));
        let mut left = self.settings.left_panel;
        egui::Panel::left("tools").frame(side).resizable(false).exact_size(58.0).show_collapsible(ui, &mut left, |ui| crate::panels::tool_strip(self, ui));
        self.settings.left_panel = left;
        let mut right = self.settings.right_panel;
        egui::Panel::right("properties")
            .frame(side.inner_margin(egui::Margin::symmetric(10, 6)))
            .resizable(true)
            .default_size(310.0)
            .size_range(250.0..=560.0)
            .show_collapsible(ui, &mut right, |ui| crate::panels::right_panel(self, ui));
        self.settings.right_panel = right;
        egui::CentralPanel::no_frame().show(ui, |ui| crate::viewport::viewport_ui(self, ui));
        crate::dialogs::show(self, &ctx);
        crate::import_ui::show(self, &ctx);

        for c in std::mem::take(&mut self.pending) {
            self.run(c);
        }
        // Commit slider/typing edits once the interaction has ended.
        if self.live_edit.is_some() && !ctx.input(|i| i.pointer.any_down()) && ctx.memory(|m| m.focused().is_none()) {
            let label = self.live_edit.take().unwrap();
            self.commit(&label);
        }
        self.flush_gpu();
        self.autosave_tick();
        if !self.jobs.running.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        self.stats.end_frame(t0.elapsed().as_secs_f64() * 1000.0, 0.0, matches!(self.op, ActiveOp::Stroke(_)));
        if let Some(mut s) = self.script.take() {
            if s.after_frame(self, &ctx) {
                self.script = Some(s);
            } else {
                self.allow_close = true;
            }
            ctx.request_repaint();
        }
    }
}
