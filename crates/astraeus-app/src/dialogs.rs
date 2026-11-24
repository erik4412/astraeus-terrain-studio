//! Modal and floating dialogs, plus global keyboard shortcut dispatch.

use std::path::PathBuf;

use astraeus_core::erosion::{HydraulicParams, ThermalParams};
use astraeus_core::noise::NoiseParams;
use astraeus_core::ops::{OperationSpec, Scope};
use astraeus_core::{Heightfield, TerrainSpec};
use astraeus_project::export::{self, ExportReport, ExportSettings, Resolution};
use eframe::egui::{self, RichText};
use glam::Vec3;

use crate::app::{Command, EditorApp, commands};
use crate::jobs::{Kind, OpPurpose};
use crate::settings::NavScheme;
use crate::theme;

#[derive(Clone, Copy, PartialEq)]
pub enum Content {
    Flat,
    Fixture,
}

pub struct NewForm {
    pub width: f32,
    pub length: f32,
    pub spacing: f32,
    pub elevation: f32,
    pub content: Content,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ExportTarget {
    Standard,
    Package,
    Luau,
}

pub struct ExportForm {
    pub settings: ExportSettings,
    cache: Option<(ExportSettings, u64, Result<ExportReport, String>)>,
    pub target: ExportTarget,
    pub project_name: String,
    package: Option<(u64, String, std::sync::Arc<astraeus_project::wfg::PackagePlan>)>,
    luau: Option<(u64, String, Result<std::sync::Arc<astraeus_project::luau::LuauExport>, String>)>,
}

pub struct OpForm {
    pub spec: OperationSpec,
    pub regenerate: Option<u64>,
    pub auto_preview: bool,
    dirty_since: Option<f64>,
}

#[derive(Default)]
pub struct Dialogs {
    pub new: Option<NewForm>,
    pub export: Option<ExportForm>,
    pub operation: Option<OpForm>,
    pub confirm: Option<Command>,
    pub error: Option<(String, String)>,
    pub recovery: Option<Vec<(PathBuf, String)>>,
    pub settings: bool,
    pub shortcuts: bool,
    pub palette: Option<(String, usize)>,
    pub orbit_pivot: Option<Vec3>,
    /// Mirrors `EditorApp::import.is_some()` for input routing.
    pub import_open: bool,
}

impl Dialogs {
    pub fn open_new(&mut self, spec: &TerrainSpec) {
        let (w, l) = spec.footprint();
        self.new = Some(NewForm { width: w, length: l, spacing: spec.spacing, elevation: 0.0, content: Content::Flat });
    }
    pub fn open_export(&mut self, comp: &Heightfield) {
        if self.export.is_none() {
            self.export = Some(ExportForm {
                settings: ExportSettings::from_data(comp),
                cache: None,
                target: ExportTarget::Standard,
                project_name: "Astraeus world".into(),
                package: None,
                luau: None,
            });
        }
    }
    pub fn open_operation(&mut self, spec: OperationSpec, regenerate: Option<u64>) {
        self.operation = Some(OpForm { spec, regenerate, auto_preview: true, dirty_since: Some(0.0) });
    }
    pub fn open_palette(&mut self) {
        self.palette = Some((String::new(), 0));
    }
    /// True when a modal dialog should own pointer input.
    pub fn blocks_viewport(&self) -> bool {
        self.new.is_some() || self.export.is_some() || self.import_open || self.confirm.is_some() || self.error.is_some() || self.recovery.is_some() || self.palette.is_some()
    }
}

pub fn shortcuts(app: &mut EditorApp, ctx: &egui::Context) {
    if app.script.is_some() {
        return; // scripted runs ignore real keyboard input
    }
    if ctx.egui_wants_keyboard_input() || app.dialogs.blocks_viewport() {
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            let d = &mut app.dialogs;
            d.new = None;
            d.export = None;
            d.palette = None;
            d.confirm = None;
        }
        return;
    }
    let list = commands();
    let mut fired = vec![];
    ctx.input_mut(|i| {
        for c in &list {
            if let Some(s) = &c.shortcut
                && i.consume_shortcut(s) {
                    fired.push(c.cmd.clone());
                }
        }
    });
    for c in fired {
        app.request(c);
    }
}

pub fn show(app: &mut EditorApp, ctx: &egui::Context) {
    confirm(app, ctx);
    error(app, ctx);
    recovery(app, ctx);
    new_terrain(app, ctx);
    export_dialog(app, ctx);
    operation(app, ctx);
    settings(app, ctx);
    shortcut_help(app, ctx);
    palette(app, ctx);
}

fn confirm(app: &mut EditorApp, ctx: &egui::Context) {
    let Some(cmd) = app.dialogs.confirm.clone() else { return };
    let mut close = false;
    egui::Modal::new(egui::Id::unique("confirm")).show(ctx, |ui| {
        ui.heading("Discard unsaved changes?");
        ui.label("The current project has edits that are not saved.");
        ui.horizontal(|ui| {
            if ui.button("Save first").clicked() {
                app.request(Command::Save);
                close = true;
            }
            if ui.button("Discard").clicked() {
                app.run_confirmed(cmd.clone());
                close = true;
            }
            if ui.button("Cancel").clicked() {
                close = true;
            }
        });
    });
    if close {
        app.dialogs.confirm = None;
    }
}

fn error(app: &mut EditorApp, ctx: &egui::Context) {
    let Some((title, detail)) = app.dialogs.error.clone() else { return };
    egui::Modal::new(egui::Id::unique("error")).show(ctx, |ui| {
        ui.set_max_width(520.0);
        ui.heading(RichText::new(title).color(theme::WARN));
        ui.label(detail);
        if ui.button("OK").clicked() {
            app.dialogs.error = None;
        }
    });
}

fn recovery(app: &mut EditorApp, ctx: &egui::Context) {
    let Some(list) = app.dialogs.recovery.clone() else { return };
    let mut close = false;
    egui::Modal::new(egui::Id::unique("recovery")).show(ctx, |ui| {
        ui.set_max_width(560.0);
        ui.heading("Recover unsaved work?");
        ui.label("Astraeus found autosave checkpoints from a session that did not close cleanly.");
        for (p, info) in &list {
            ui.horizontal(|ui| {
                let mut lines = info.lines();
                let origin = lines.next().unwrap_or("(unknown project)");
                ui.label(RichText::new(origin).strong());
                ui.label(RichText::new(lines.next().unwrap_or("")).small().color(theme::TEXT_DIM));
                if ui.button("Recover").clicked() {
                    match astraeus_project::load_document(p) {
                        Ok((d, v)) => {
                            let origin_path = (!origin.starts_with('(')).then(|| PathBuf::from(origin));
                            app.replace_document(d, origin_path, v);
                            // Recovered work is unsaved until the user saves it.
                            app.saved_state = u64::MAX;
                            app.notify("Recovered from autosave. Save to keep it.", false);
                        }
                        Err(e) => app.dialogs.error = Some(("Recovery failed".into(), e.to_string())),
                    }
                    close = true;
                }
            });
        }
        ui.horizontal(|ui| {
            if ui.button("Discard checkpoints").clicked() {
                EditorApp::clear_autosaves();
                close = true;
            }
            if ui.button("Later").clicked() {
                close = true;
            }
        });
    });
    if close {
        app.dialogs.recovery = None;
    }
}

fn new_terrain(app: &mut EditorApp, ctx: &egui::Context) {
    let mut create = None;
    let mut cancel = false;
    let Some(form) = app.dialogs.new.as_mut() else { return };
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
                RichText::new(format!("{} × {} samples · {:.1} MB per raster", spec.columns, spec.rows, spec.sample_count() as f64 * 4.0 / 1e6))
                    .color(theme::TEXT_DIM),
            ),
            Err(e) => ui.label(RichText::new(e.to_string()).color(theme::WARN)),
        };
        ui.label(RichText::new("Spacing 4 studs matches Roblox's 4-stud voxels and heightmap pixels. Prototype limit: 2–2048 samples per axis.").small().color(theme::TEXT_DIM));
        ui.horizontal(|ui| {
            let b = ui.add_enabled(result.is_ok(), egui::Button::new("Create"));
            let b = if let Err(e) = &result { b.on_disabled_hover_text(e.to_string()) } else { b };
            if b.clicked() {
                create = result.ok().map(|s| (s, form.content, form.elevation));
            }
            if ui.button("Cancel").clicked() {
                cancel = true;
            }
        });
    });
    if let Some((spec, content, elev)) = create {
        let f = match content {
            Content::Flat => Heightfield::flat(spec, elev).expect("validated"),
            Content::Fixture => EditorApp::fixture(spec),
        };
        app.replace_document(astraeus_core::Document::from_base(&f), None, 2);
        app.dialogs.new = None;
    }
    if cancel {
        app.dialogs.new = None;
    }
}

fn export_dialog(app: &mut EditorApp, ctx: &egui::Context) {
    let state = app.history.state_id();
    let mut do_export = None;
    let mut do_package = None;
    let mut do_luau = None;
    let mut close = false;
    let Some(form) = app.dialogs.export.as_mut() else { return };
    let busy = app.jobs.busy(Kind::File);
    egui::Modal::new(egui::Id::unique("export")).show(ctx, |ui| {
        ui.set_width(640.0);
        ui.heading("Export");
        ui.horizontal(|ui| {
            ui.selectable_value(&mut form.target, ExportTarget::Standard, "Standard Files");
            ui.selectable_value(&mut form.target, ExportTarget::Package, "Worldforger Package");
            ui.selectable_value(&mut form.target, ExportTarget::Luau, "Generated Luau");
        });
        ui.separator();
        match form.target {
            ExportTarget::Standard => {
                ui.label(RichText::new("16-bit grayscale heightmap, matching material colormap, JSON metadata and import instructions.").small().color(theme::TEXT_DIM));
                egui::Grid::new("export").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                    ui.label("Black (0) =");
                    ui.add(egui::DragValue::new(&mut form.settings.min_height).speed(0.5).suffix(" studs").max_decimals(3));
                    ui.end_row();
                    ui.label("White (65535) =");
                    ui.add(egui::DragValue::new(&mut form.settings.max_height).speed(0.5).suffix(" studs").max_decimals(3));
                    ui.end_row();
                    ui.label("Resolution");
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut form.settings.resolution, Resolution::RobloxFourStuds, "4 studs/px (Roblox)");
                        ui.radio_value(&mut form.settings.resolution, Resolution::Native, "Native samples");
                    });
                    ui.end_row();
                    ui.label("Colormap");
                    ui.checkbox(&mut form.settings.colormap, "Export matching material colormap");
                    ui.end_row();
                });
                if ui.button("Fit range to terrain").clicked() {
                    let s = ExportSettings::from_data(&app.comp);
                    form.settings.min_height = s.min_height;
                    form.settings.max_height = s.max_height;
                }
                let stale = form.cache.as_ref().is_none_or(|(s, id, _)| *s != form.settings || *id != state);
                if stale {
                    let mats = {
                        let mut m = Vec::new();
                        app.doc.resolve_materials(&app.comp, app.doc.spec.full_rect(), &mut m);
                        m
                    };
                    let r = export::prepare(&app.comp, &mats, &form.settings).and_then(|img| export::analyze(&img, &form.settings));
                    form.cache = Some((form.settings, state, r));
                }
                let report = form.cache.as_ref().unwrap().2.clone();
                ui.separator();
                match &report {
                    Ok(r) => {
                        let (fw, fl) = (r.width_px as f32 * r.studs_per_pixel, r.height_px as f32 * r.studs_per_pixel);
                        egui::Grid::new("report").num_columns(2).show(ui, |ui| {
                            ui.label("Image");
                            ui.label(format!("{} × {} px · {} studs/px · {} × {} studs", r.width_px, r.height_px, r.studs_per_pixel, fw, fl));
                            ui.end_row();
                            ui.label("Orientation");
                            ui.label("left = -X, top = -Z (verified in Studio)");
                            ui.end_row();
                            ui.label("Terrain range");
                            ui.label(format!("{:.3} … {:.3} studs", r.data_min, r.data_max));
                            ui.end_row();
                            ui.label("Quantization");
                            ui.label(format!("{:.6} studs/level (max error {:.6})", r.quantization_step, r.max_quantization_error));
                            ui.end_row();
                            ui.label("Clipping");
                            let c = if r.clipped_low + r.clipped_high > 0 { theme::WARN } else { theme::OK };
                            ui.label(RichText::new(format!("{} below, {} above", r.clipped_low, r.clipped_high)).color(c));
                            ui.end_row();
                            ui.label("Materials");
                            ui.label(r.materials.iter().map(|(n, c)| format!("{n} {c}")).collect::<Vec<_>>().join(", "));
                            ui.end_row();
                            ui.label("Water level");
                            ui.label(app.doc.water_level.map_or("none".to_string(), |w| format!("{w:.2} studs (metadata only; use Sea Level in Studio)")));
                            ui.end_row();
                        });
                        if r.exceeds_roblox_limit {
                            ui.label(RichText::new("Larger than Roblox's documented 4096 × 4096 limit.").color(theme::WARN));
                        }
                        if r.studs_per_pixel != 4.0 {
                            ui.label(RichText::new("Studio maps 1 pixel to 4 studs; native export at another spacing will be rescaled in Studio.").small().color(theme::WARN));
                        }
                        if !app.doc.meshes.is_empty() {
                            ui.label(RichText::new(format!("{} object(s) are not part of the heightmap export (use the Worldforger package).", app.doc.meshes.len())).small().color(theme::TEXT_DIM));
                        }
                    }
                    Err(e) => {
                        ui.label(RichText::new(e).color(theme::WARN));
                    }
                }
                ui.label(
                    RichText::new("Studio import: orientation, scale and range verified (TEST-007); absolute placement not yet verified.").small().color(theme::WARN),
                );
                ui.horizontal(|ui| {
                    if ui.add_enabled(report.is_ok() && !busy, egui::Button::new("Export…")).clicked() {
                        do_export = Some(form.settings);
                    }
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                });
            }
            ExportTarget::Package => {
                ui.label(RichText::new("One .wfgworld file with terrain, materials and every supported scene component, for the Worldforger plugin.").small().color(theme::TEXT_DIM));
                ui.horizontal(|ui| {
                    ui.label("World name");
                    ui.text_edit_singleline(&mut form.project_name);
                });
                if form.package.as_ref().is_none_or(|(id, name, _)| *id != state || *name != form.project_name) {
                    let mut mats = Vec::new();
                    app.doc.resolve_materials(&app.comp, app.doc.spec.full_rect(), &mut mats);
                    let plan = astraeus_project::wfg::plan(&app.doc, &form.project_name, &app.comp, &mats);
                    form.package = Some((state, form.project_name.clone(), std::sync::Arc::new(plan)));
                }
                let plan = form.package.as_ref().unwrap().2.clone();
                let m = &plan.manifest;
                egui::Grid::new("pkg").num_columns(2).spacing([10.0, 4.0]).show(ui, |ui| {
                    ui.label("Project ID");
                    ui.label(RichText::new(m.project["id"].as_str().unwrap_or("")).monospace());
                    ui.end_row();
                    ui.label("Export revision");
                    ui.label(m.project["export_revision"].to_string());
                    ui.end_row();
                    ui.label("Footprint");
                    ui.label(format!("{} × {} studs ({} × {} samples at {} studs)", m.world.footprint[0], m.world.footprint[1], m.world.samples[0], m.world.samples[1], m.world.sample_spacing));
                    ui.end_row();
                    ui.label("Origin");
                    ui.label(format!("{:.1}, {:.1}, {:.1} (min-X/min-Z corner; +Y up)", m.world.origin[0], m.world.origin[1], m.world.origin[2]));
                    ui.end_row();
                    ui.label("Elevation");
                    ui.label(format!("{:.2} … {:.2} studs", m.world.elevation_range[0], m.world.elevation_range[1]));
                    ui.end_row();
                    ui.label("Payloads");
                    ui.label(m.payloads.iter().map(|p| format!("{} ({:.1} MB)", p.id, p.length as f64 / 1e6)).collect::<Vec<_>>().join(", "));
                    ui.end_row();
                    ui.label("Estimated size");
                    ui.label(format!("{:.2} MB", plan.estimated_bytes as f64 / 1e6));
                    ui.end_row();
                });
                let r = &m.report;
                egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                    for (title, list, warn) in [
                        ("Native components", &r.native, false),
                        ("Converted components", &r.converted, false),
                        ("Baked into terrain", &r.baked, false),
                        ("Reference only", &r.reference_only, false),
                        ("Missing assets", &r.missing_assets, true),
                        ("Unsupported / not exported", &r.unsupported, true),
                        ("Warnings", &r.warnings, true),
                    ] {
                        if list.is_empty() {
                            continue;
                        }
                        ui.label(RichText::new(format!("{title} ({})", list.len())).strong());
                        for l in list {
                            ui.label(RichText::new(format!("  {l}")).small().color(if warn { theme::WARN } else { theme::TEXT }));
                        }
                    }
                });
                ui.add_space(4.0);
                ui.label(RichText::new("WorldForger readiness (schema 1.2)").strong());
                let rows = astraeus_project::wfg::readiness(&plan);
                egui::ScrollArea::vertical().id_salt("readiness").max_height(200.0).show(ui, |ui| {
                    egui::Grid::new("readiness_grid").num_columns(3).striped(true).spacing([8.0, 2.0]).show(ui, |ui| {
                        for r in &rows {
                            ui.label(RichText::new(&r.name).small());
                            let c = match r.outcome {
                                astraeus_project::wfg::Outcome::Native => theme::ACCENT,
                                astraeus_project::wfg::Outcome::Converted => theme::TEXT,
                                astraeus_project::wfg::Outcome::MetadataOnly => theme::TEXT_DIM,
                                astraeus_project::wfg::Outcome::Unsupported => theme::WARN,
                            };
                            ui.label(RichText::new(format!("{} v{} · {}", r.type_, r.version, r.outcome.label())).small().color(c));
                            ui.label(RichText::new(&r.detail).small().color(theme::TEXT_DIM));
                            ui.end_row();
                        }
                    });
                });
                for b in &plan.blocking {
                    ui.label(RichText::new(format!("Blocking: {b}")).color(theme::WARN));
                }
                ui.label(RichText::new("Written to a temporary file, verified, then renamed; Cancel leaves no partial package. Worldforger import status: see the plugin's own preview.").small().color(theme::TEXT_DIM));
                ui.horizontal(|ui| {
                    if ui.add_enabled(!busy && plan.blocking.is_empty(), egui::Button::new("Export package…")).on_disabled_hover_text("Fix the blocking errors listed above first").clicked() {
                        do_package = Some(plan.clone());
                    }
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                });
            }
            ExportTarget::Luau => {
                ui.label(RichText::new("A ModuleScript that rebuilds the terrain at 4-stud voxel resolution. For small scenes and diagnostics only.").small().color(theme::TEXT_DIM));
                if form.luau.as_ref().is_none_or(|(id, name, _)| *id != state || *name != form.project_name) {
                    let mut mats = Vec::new();
                    app.doc.resolve_materials(&app.comp, app.doc.spec.full_rect(), &mut mats);
                    let g = astraeus_project::luau::generate(&app.doc.project_id, app.doc.export_revision, &form.project_name, &app.comp, &mats, app.doc.water_level);
                    form.luau = Some((state, form.project_name.clone(), g.map(std::sync::Arc::new)));
                }
                match form.luau.as_ref().unwrap().2.clone() {
                    Ok(l) => {
                        egui::Grid::new("luau").num_columns(2).spacing([10.0, 4.0]).show(ui, |ui| {
                            ui.label("Columns");
                            ui.label(format!("{} × {} (4-stud voxels), {} chunks", l.columns, l.rows, l.chunks));
                            ui.end_row();
                            ui.label("Script size");
                            ui.label(format!("{:.1} KB (Studio decode measured up to {:.1} MB; Source assignment limit 200,000 chars)", l.source.len() as f64 / 1024.0, astraeus_project::luau::TESTED_BYTES as f64 / 1048576.0));
                            ui.end_row();
                            ui.label("Height precision");
                            ui.label(format!("{:.5} studs per level (16-bit)", l.quantization_step));
                            ui.end_row();
                            ui.label("Voxels");
                            ui.label(format!("about {:.1} million", l.voxels_estimate as f64 / 1e6));
                            ui.end_row();
                            ui.label("Contents");
                            ui.label("terrain heights, materials, water level, project ID and ownership; no splines, meshes or file paths");
                            ui.end_row();
                        });
                        for w in &l.warnings {
                            ui.label(RichText::new(w).color(theme::WARN));
                        }
                        ui.label(RichText::new("In Studio: require the module, check describe(), then call apply({ confirm = true }).").small().color(theme::TEXT_DIM));
                        ui.horizontal(|ui| {
                            if ui.add_enabled(!busy, egui::Button::new("Export Luau…")).clicked() {
                                do_luau = Some(l.clone());
                            }
                            if ui.button("Close").clicked() {
                                close = true;
                            }
                        });
                    }
                    Err(e) => {
                        ui.label(RichText::new(e).color(theme::WARN));
                        if ui.button("Close").clicked() {
                            close = true;
                        }
                    }
                }
            }
        }
    });
    if let Some(s) = do_export {
        app.spawn_export(s);
    }
    if let Some(p) = do_package {
        app.spawn_package_export(p);
    }
    if let Some(l) = do_luau {
        app.spawn_luau_export(l);
    }
    if close {
        app.dialogs.export = None;
    }
}

fn operation(app: &mut EditorApp, ctx: &egui::Context) {
    let now = ctx.input(|i| i.time);
    let running = app.jobs.running.iter().find(|j| j.kind == Kind::Operation).map(|j| (j.id, j.progress.load(std::sync::atomic::Ordering::Relaxed)));
    let mut action = None;
    let selection = app.doc.selection_active;
    let Some(form) = app.dialogs.operation.as_mut() else { return };
    let title = match &form.spec {
        OperationSpec::Noise { .. } => "Procedural noise",
        OperationSpec::Thermal { .. } => "Thermal erosion",
        OperationSpec::Hydraulic { .. } => "Hydraulic erosion",
    };
    let mut open = true;
    egui::Window::new(title).open(&mut open).collapsible(false).resizable(false).default_pos(ctx.content_rect().right_top() + egui::vec2(-650.0, 80.0)).show(ctx, |ui| {
        let before = form.spec.clone();
        let scope = match &mut form.spec {
            OperationSpec::Noise { params, scope } => {
                noise_ui(ui, params);
                scope
            }
            OperationSpec::Thermal { params, scope } => {
                thermal_ui(ui, params);
                scope
            }
            OperationSpec::Hydraulic { params, scope } => {
                hydraulic_ui(ui, params);
                scope
            }
        };
        ui.horizontal(|ui| {
            ui.label("Scope");
            ui.radio_value(scope, Scope::WholeTerrain, "Whole terrain");
            ui.add_enabled_ui(selection, |ui| ui.radio_value(scope, Scope::Selection, "Selection")).response.on_disabled_hover_text("Make a selection first");
        });
        ui.label(RichText::new("Protected terrain is never changed. The result becomes its own layer with these parameters recorded, so it can be hidden, masked, regenerated or deleted.").small().color(theme::TEXT_DIM));
        if form.spec != before {
            form.dirty_since = Some(now);
        }
        ui.checkbox(&mut form.auto_preview, "Live preview");
        if let Some((_, p)) = running {
            ui.horizontal(|ui| {
                ui.add(egui::ProgressBar::new(p as f32 / 1000.0).desired_width(220.0).show_percentage());
                if ui.button("Cancel").clicked() {
                    action = Some("cancel");
                }
            });
        }
        ui.horizontal(|ui| {
            if ui.button("Preview").clicked() {
                action = Some("preview");
            }
            let has_preview = app.preview.is_some();
            let label = if form.regenerate.is_some() { "Regenerate layer" } else { "Apply as layer" };
            if ui.add_enabled(running.is_none() && (has_preview || form.regenerate.is_some()), egui::Button::new(label)).clicked() {
                action = Some("apply");
            }
            if ui.button("Close").clicked() {
                action = Some("close");
            }
        });
    });
    if form.auto_preview && form.regenerate.is_none() && form.dirty_since.is_some_and(|t| now - t > 0.35) && running.is_none() {
        form.dirty_since = None;
        action = action.or(Some("preview"));
    }
    if form.dirty_since.is_some() {
        ctx.request_repaint_after(std::time::Duration::from_millis(120));
    }
    let spec = form.spec.clone();
    let regen = form.regenerate;
    if !open {
        action = Some("close");
    }
    match action {
        Some("preview") if regen.is_none() => app.start_operation(spec, OpPurpose::Preview),
        Some("preview") | Some("apply") if regen.is_some() => {
            app.start_operation(spec, OpPurpose::Regenerate(regen.unwrap()));
            if action == Some("apply") {
                app.dialogs.operation = None;
            }
        }
        Some("apply") => {
            app.accept_preview();
            app.dialogs.operation = None;
        }
        Some("cancel") => app.jobs.cancel_kind(Kind::Operation),
        Some("close") => {
            app.dialogs.operation = None;
            app.discard_preview();
        }
        _ => {}
    }
}

fn noise_ui(ui: &mut egui::Ui, p: &mut NoiseParams) {
    egui::Grid::new("noise").num_columns(2).spacing([10.0, 5.0]).show(ui, |ui| {
        ui.label("Seed");
        ui.add(egui::DragValue::new(&mut p.seed));
        ui.end_row();
        ui.label("Feature size");
        ui.add(egui::DragValue::new(&mut p.feature_size).range(1.0..=100_000.0).speed(4.0).suffix(" studs"));
        ui.end_row();
        ui.label("Amplitude");
        ui.add(egui::DragValue::new(&mut p.amplitude).range(-10_000.0..=10_000.0).speed(0.5).suffix(" studs"));
        ui.end_row();
        ui.label("Octaves");
        ui.add(egui::DragValue::new(&mut p.octaves).range(1..=12));
        ui.end_row();
        ui.label("Persistence");
        ui.add(egui::DragValue::new(&mut p.persistence).range(0.0..=1.0).speed(0.01));
        ui.end_row();
        ui.label("Lacunarity");
        ui.add(egui::DragValue::new(&mut p.lacunarity).range(1.0..=4.0).speed(0.01));
        ui.end_row();
        ui.label("Style");
        ui.checkbox(&mut p.ridged, "Ridged");
        ui.end_row();
    });
}

fn thermal_ui(ui: &mut egui::Ui, p: &mut ThermalParams) {
    egui::Grid::new("thermal").num_columns(2).spacing([10.0, 5.0]).show(ui, |ui| {
        ui.label("Iterations");
        ui.add(egui::DragValue::new(&mut p.iterations).range(1..=2000));
        ui.end_row();
        ui.label("Talus angle");
        ui.add(egui::DragValue::new(&mut p.talus_deg).range(0.0..=89.0).suffix("°"));
        ui.end_row();
        ui.label("Strength");
        ui.add(egui::DragValue::new(&mut p.strength).range(0.0..=0.5).speed(0.01));
        ui.end_row();
    });
}

fn hydraulic_ui(ui: &mut egui::Ui, p: &mut HydraulicParams) {
    egui::Grid::new("hydraulic").num_columns(2).spacing([10.0, 5.0]).show(ui, |ui| {
        ui.label("Seed");
        ui.add(egui::DragValue::new(&mut p.seed));
        ui.end_row();
        ui.label("Droplets");
        ui.add(egui::DragValue::new(&mut p.droplets).range(1..=5_000_000).speed(500.0));
        ui.end_row();
        ui.label("Erosion rate");
        ui.add(egui::DragValue::new(&mut p.erode_rate).range(0.0..=1.0).speed(0.01));
        ui.end_row();
        ui.label("Deposition rate");
        ui.add(egui::DragValue::new(&mut p.deposit_rate).range(0.0..=1.0).speed(0.01));
        ui.end_row();
        ui.label("Capacity");
        ui.add(egui::DragValue::new(&mut p.capacity).range(0.1..=32.0).speed(0.1));
        ui.end_row();
        ui.label("Inertia");
        ui.add(egui::DragValue::new(&mut p.inertia).range(0.0..=0.95).speed(0.01));
        ui.end_row();
        ui.label("Evaporation");
        ui.add(egui::DragValue::new(&mut p.evaporation).range(0.001..=0.5).speed(0.001));
        ui.end_row();
        ui.label("Max steps");
        ui.add(egui::DragValue::new(&mut p.max_steps).range(1..=500));
        ui.end_row();
        ui.label("Brush radius");
        ui.add(egui::DragValue::new(&mut p.radius).range(1..=8).suffix(" samples"));
        ui.end_row();
    });
}

fn settings(app: &mut EditorApp, ctx: &egui::Context) {
    if !app.dialogs.settings {
        return;
    }
    let mut open = true;
    egui::Window::new("Settings").open(&mut open).collapsible(false).resizable(false).show(ctx, |ui| {
        let s = &mut app.settings;
        ui.label(RichText::new("Navigation").strong());
        ui.radio_value(&mut s.nav, NavScheme::MiddleOrbit, NavScheme::MiddleOrbit.label());
        ui.radio_value(&mut s.nav, NavScheme::RightOrbit, NavScheme::RightOrbit.label());
        ui.checkbox(&mut s.orbit_around_cursor, "Orbit around the terrain point under the cursor");
        ui.horizontal(|ui| {
            ui.label("Zoom speed");
            ui.add(egui::Slider::new(&mut s.zoom_speed, 0.1..=5.0).logarithmic(true));
        });
        ui.checkbox(&mut s.invert_zoom, "Invert wheel zoom");
        ui.label(RichText::new("Alt+left drag always orbits; Alt+Shift+left drag pans (laptop friendly).").small().color(theme::TEXT_DIM));
        ui.separator();
        ui.label(RichText::new("Interface").strong());
        ui.horizontal(|ui| {
            ui.label("Interface scale");
            ui.add(egui::Slider::new(&mut s.ui_scale, 0.75..=2.0).step_by(0.05));
        });
        ui.separator();
        ui.label(RichText::new("Safety").strong());
        ui.horizontal(|ui| {
            ui.label("Autosave every");
            ui.add(egui::DragValue::new(&mut s.autosave_minutes).range(0.0..=60.0).speed(0.25).suffix(" min"));
            ui.label(RichText::new("0 = off").small().color(theme::TEXT_DIM));
        });
        ui.horizontal(|ui| {
            ui.label("Undo memory budget");
            ui.add(egui::DragValue::new(&mut s.undo_budget_mb).range(64..=16_384).suffix(" MB"));
        });
        ui.label(RichText::new(format!("Autosave folder: {}", crate::jobs::autosave_dir().display())).small().color(theme::TEXT_DIM));
    });
    app.settings = app.settings.clone().sanitized();
    app.controller.scheme = app.settings.nav;
    app.controller.zoom_speed = app.settings.zoom_speed;
    app.controller.invert_zoom = app.settings.invert_zoom;
    if (ctx.zoom_factor() - app.settings.ui_scale).abs() > 1e-3 && !ctx.input(|i| i.pointer.any_down()) {
        ctx.set_zoom_factor(app.settings.ui_scale);
    }
    app.dialogs.settings = open;
}

fn shortcut_help(app: &mut EditorApp, ctx: &egui::Context) {
    if !app.dialogs.shortcuts {
        return;
    }
    let mut open = true;
    egui::Window::new("Keyboard shortcuts").open(&mut open).default_size([420.0, 520.0]).show(ctx, |ui| {
        egui::ScrollArea::vertical().show(ui, |ui| {
            egui::Grid::new("keys").striped(true).num_columns(2).show(ui, |ui| {
                for c in commands() {
                    if let Some(s) = c.shortcut {
                        ui.label(c.label);
                        ui.label(RichText::new(ctx.format_shortcut(&s)).monospace().color(theme::ACCENT));
                        ui.end_row();
                    }
                }
                for (l, k) in [
                    ("Orbit", "Middle drag · Alt+Left drag"),
                    ("Pan", "Shift+Middle · Right drag · Alt+Shift+Left"),
                    ("Zoom at cursor", "Wheel"),
                    ("Temporary smooth", "Shift while sculpting"),
                    ("Invert tool", "Ctrl while sculpting / painting"),
                    ("Cancel operation", "Esc"),
                ] {
                    ui.label(l);
                    ui.label(RichText::new(k).monospace().color(theme::ACCENT));
                    ui.end_row();
                }
            });
        });
    });
    app.dialogs.shortcuts = open;
}

fn palette(app: &mut EditorApp, ctx: &egui::Context) {
    let Some((mut query, mut sel)) = app.dialogs.palette.clone() else { return };
    let list = commands();
    let q = query.to_lowercase();
    let mut seen = std::collections::HashSet::new();
    let matches: Vec<&crate::app::CommandInfo> = list
        .iter()
        .filter(|c| q.split_whitespace().all(|w| c.label.to_lowercase().contains(w)))
        .filter(|c| seen.insert(c.label))
        .collect();
    let mut run = None;
    let mut close = false;
    egui::Modal::new(egui::Id::unique("palette")).show(ctx, |ui| {
        ui.set_width(460.0);
        let r = ui.add(egui::TextEdit::singleline(&mut query).hint_text("Type a command…").desired_width(f32::INFINITY));
        r.request_focus();
        if ui.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
            sel = (sel + 1).min(matches.len().saturating_sub(1));
        }
        if ui.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
            sel = sel.saturating_sub(1);
        }
        if r.changed() {
            sel = 0;
        }
        egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
            for (k, c) in matches.iter().enumerate().take(40) {
                ui.horizontal(|ui| {
                    let resp = ui.selectable_label(k == sel, c.label);
                    if let Some(s) = &c.shortcut {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(RichText::new(ctx.format_shortcut(s)).small().color(theme::TEXT_DIM));
                        });
                    }
                    if resp.clicked() {
                        run = Some(c.cmd.clone());
                    }
                });
            }
        });
        if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            run = matches.get(sel).map(|c| c.cmd.clone());
        }
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            close = true;
        }
    });
    if run.is_some() || close {
        app.dialogs.palette = None;
    } else {
        app.dialogs.palette = Some((query, sel));
    }
    if let Some(c) = run {
        app.request(c);
    }
}
