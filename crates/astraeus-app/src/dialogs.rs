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
    /// Project template (F110).
    Template(astraeus_core::templates::Template),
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
    Link,
    Luau,
}

pub struct ExportForm {
    pub settings: ExportSettings,
    cache: Option<(ExportSettings, u64, Result<ExportReport, String>)>,
    pub target: ExportTarget,
    pub project_name: String,
    package: Option<(u64, String, std::sync::Arc<astraeus_project::wfg::PackagePlan>)>,
    /// Link plan for (edit state, name, scatter included).
    link: Option<((u64, String, bool), std::sync::Arc<astraeus_project::wfg::PackagePlan>)>,
    /// Include scatter placement points (F6, Pro).
    pub scatter: bool,
    /// Tiled Link export (F4, Pro): on/off and tile size in samples per axis.
    pub tiles: bool,
    pub tile_samples: u32,
    /// Roblox limit warnings (F3) for the edit state they were computed for.
    checks: Option<(u64, Vec<astraeus_project::checks::Warning>)>,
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
    /// Help window open on this guide tab (`help::GUIDES` index).
    pub help: Option<usize>,
    /// Floating History and Performance windows (View menu).
    pub history_window: bool,
    pub performance_window: bool,
    pub palette: Option<(String, usize)>,
    /// Command whose shortcut is being recorded (F115).
    pub rebinding: Option<&'static str>,
    pub orbit_pivot: Option<Vec3>,
    /// Mirrors `EditorApp::import.is_some()` for input routing.
    pub import_open: bool,
    /// Set when the user clicks a locked feature; shown once as a "Pro only" notice (not a dialog).
    pub pro_only: Option<astraeus_core::Feature>,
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
                link: None,
                scatter: false,
                tiles: false,
                tile_samples: 1024,
                checks: None,
                luau: None,
            });
        }
    }
    pub fn open_operation(&mut self, spec: OperationSpec, regenerate: Option<u64>) {
        self.operation = Some(OpForm { spec, regenerate, auto_preview: true, dirty_since: Some(0.0) });
    }
    /// `Ok` lets the action run; `Err` notes that the feature is Pro only and stops it.
    pub fn allow(&mut self, r: Result<(), astraeus_core::Locked>) -> bool {
        match r {
            Ok(()) => true,
            Err(l) => {
                self.pro_only = Some(l.0);
                false
            }
        }
    }
    pub fn open_palette(&mut self) {
        self.palette = Some((String::new(), 0));
    }
    /// True when a modal dialog should own pointer input.
    pub fn blocks_viewport(&self) -> bool {
        self.new.is_some()
            || self.export.is_some()
            || self.import_open
            || self.confirm.is_some()
            || self.error.is_some()
            || self.recovery.is_some()
            || self.palette.is_some()
            || self.rebinding.is_some()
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
    crate::help::window(app, ctx);
    if let Some(f) = app.dialogs.pro_only.take() {
        app.notify(format!("🔒 {} is a Pro only feature. {}", f.name(), f.description()), false);
    }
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
        ui.heading(RichText::new(title).color(theme::warn()));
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
        ui.set_width(460.0);
        ui.heading("Recover unsaved work?");
        ui.add_space(2.0);
        ui.label(RichText::new("Astraeus found autosave checkpoints from a session that did not close cleanly.").color(theme::text_dim()));
        ui.add_space(10.0);
        for (p, info) in &list {
            theme::card(ui, |ui| ui.horizontal(|ui| {
                let mut lines = info.lines();
                let origin = lines.next().unwrap_or("(unknown project)");
                let name = if origin.starts_with('(') { "Unsaved project".to_owned() } else { std::path::Path::new(origin).file_name().map_or(origin.to_owned(), |n| n.to_string_lossy().into_owned()) };
                let when = lines.next().and_then(|l| l.strip_prefix("Unix time ")).and_then(|s| s.trim().parse::<u64>().ok()).map_or(String::new(), saved_ago);
                ui.vertical(|ui| {
                    ui.label(theme::title(name)).on_hover_text(origin);
                    ui.label(theme::hint(format!("Autosaved {when}")));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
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
            }));
            ui.add_space(4.0);
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button(RichText::new("Discard checkpoints").color(theme::warn())).clicked() {
                EditorApp::clear_autosaves();
                close = true;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Later").clicked() {
                    close = true;
                }
            });
        });
    });
    if close {
        app.dialogs.recovery = None;
    }
}

/// "5 minutes ago" style age of a Unix timestamp (no time zone needed).
fn saved_ago(secs: u64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(secs, |d| d.as_secs());
    let d = now.saturating_sub(secs);
    let (n, unit) = match d {
        0..60 => return "just now".into(),
        60..3600 => (d / 60, "minute"),
        3600..86400 => (d / 3600, "hour"),
        _ => (d / 86400, "day"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

fn new_terrain(app: &mut EditorApp, ctx: &egui::Context) {
    let mut create = None;
    let mut cancel = false;
    let ed = app.edition();
    let Some(form) = app.dialogs.new.as_mut() else { return };
    egui::Modal::new(egui::Id::unique("new terrain")).show(ctx, |ui| {
        ui.set_width(560.0);
        ui.heading("New terrain");
        theme::section_label(ui, "Size presets (square, 4 studs per sample)");
        ui.horizontal_wrapped(|ui| {
            for (studs, label) in [(512.0, "512"), (1024.0, "1,024"), (2048.0, "2,048"), (4096.0, "4,096"), (8192.0, "8,192"), (16384.0, "16,384 · Roblox max")] {
                let on = form.width == studs && form.length == studs && form.spacing == 4.0;
                let locked = ed.check_size(studs as u32 / 4, studs as u32 / 4).is_err();
                if ui.add(egui::Button::new(theme::pro(label, locked)).selected(on)).on_hover_text(format!("{label} × {label} studs = {0} × {0} heightmap pixels", studs as u32 / 4)).clicked() {
                    form.width = studs;
                    form.length = studs;
                    form.spacing = 4.0;
                }
            }
        });
        ui.add_space(4.0);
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
            ui.horizontal_wrapped(|ui| {
                ui.radio_value(&mut form.content, Content::Flat, "Flat");
                for t in astraeus_core::templates::Template::ALL {
                    ui.radio_value(&mut form.content, Content::Template(t), t.label()).on_hover_text(t.hint());
                }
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
            Content::Fixture | Content::Template(_) => Ok(spec),
        });
        match &result {
            Ok(spec) => ui.label(
                RichText::new(format!("{} × {} samples · {:.1} MB per raster", spec.columns, spec.rows, spec.sample_count() as f64 * 4.0 / 1e6))
                    .color(theme::text_dim()),
            ),
            Err(e) => ui.label(RichText::new(e.to_string()).color(theme::warn())),
        };
        ui.label(RichText::new("Spacing 4 studs matches Roblox's 4-stud voxels and heightmap pixels. Limit: 2–4096 samples per axis; 16,384 × 16,384 studs at 4 studs is Roblox's largest heightmap import (4096 × 4096 px). Terrains above 8,192 studs need several GB of memory, and erosion takes longer on them.").small().color(theme::text_dim()));
        let locked = result.as_ref().is_ok_and(|s| ed.check_size(s.columns, s.rows).is_err());
        if locked {
            let n = astraeus_core::limits::FREE_MAX_SAMPLES_PER_AXIS;
            ui.label(RichText::new(format!("Free creates terrains up to {n} × {n} samples ({} × {} studs at 4 studs).", n * 4, n * 4)).color(theme::warn()));
        }
        ui.horizontal(|ui| {
            let b = ui.add_enabled(result.is_ok(), theme::primary_button(&theme::pro("Create", locked)));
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
        if !app.dialogs.allow(app.edition().check_size(spec.columns, spec.rows)) {
            return;
        }
        let doc = match content {
            Content::Flat => astraeus_core::Document::from_base(&Heightfield::flat(spec, elev).expect("validated")),
            Content::Fixture => astraeus_core::Document::from_base(&EditorApp::fixture(spec)),
            Content::Template(t) => match t.build(spec, app.edition(), app.history.state_id() as u32 ^ 0x7E3A) {
                Ok(d) => d,
                Err(l) => {
                    app.dialogs.allow(Err(l));
                    return;
                }
            },
        };
        app.replace_document(doc, None, 2);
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
    let mut do_link = None;
    let mut do_tiles = None;
    let mut do_luau = None;
    let mut close = false;
    let ed = app.edition();
    let over_limit = ed.check_document(&app.doc).is_err();
    let package_locked = ed.check_worldforger_export().is_err();
    let mut pro_only = None;
    let Some(form) = app.dialogs.export.as_mut() else { return };
    let busy = app.jobs.busy(Kind::File);
    egui::Modal::new(egui::Id::unique("export")).show(ctx, |ui| {
        ui.set_width(640.0);
        ui.heading("Export");
        ui.horizontal(|ui| {
            ui.selectable_value(&mut form.target, ExportTarget::Standard, "Standard Files");
            ui.selectable_value(&mut form.target, ExportTarget::Package, theme::pro("Worldforger Package", package_locked));
            ui.selectable_value(&mut form.target, ExportTarget::Link, "Link Package");
            ui.selectable_value(&mut form.target, ExportTarget::Luau, "Generated Luau");
        });
        if form.checks.as_ref().is_none_or(|(id, _)| *id != state) {
            // Terrain payloads (4 + 1 bytes per sample) plus manifest headroom: the smallest package for this terrain.
            let bytes = app.doc.spec.sample_count() as u64 * 5 + (64 << 10);
            form.checks = Some((state, astraeus_project::checks::roblox_warnings(&app.doc.spec, app.comp.heights(), bytes)));
        }
        let warnings = &form.checks.as_ref().unwrap().1;
        let title = if warnings.is_empty() { "Roblox checks: no problems found".to_string() } else { format!("Roblox checks: {} warning(s)", warnings.len()) };
        theme::collapsing(RichText::new(title).color(if warnings.is_empty() { theme::ok() } else { theme::warn() })).id_salt("roblox_checks").default_open(!warnings.is_empty()).show(ui, |ui| {
            for w in warnings {
                ui.label(RichText::new(&w.title).color(theme::warn()));
                ui.label(RichText::new(format!("Fix: {}", w.fix)).small().color(theme::text_dim()));
            }
            ui.label(RichText::new("Warnings only; nothing is blocked.").small().color(theme::text_dim()));
        });
        ui.separator();
        match form.target {
            ExportTarget::Standard => {
                ui.label(RichText::new("16-bit grayscale heightmap, matching material colormap, JSON metadata and import instructions.").small().color(theme::text_dim()));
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
                            let c = if r.clipped_low + r.clipped_high > 0 { theme::warn() } else { theme::ok() };
                            ui.label(RichText::new(format!("{} below, {} above", r.clipped_low, r.clipped_high)).color(c));
                            ui.end_row();
                            ui.label("Materials");
                            ui.label(r.materials.iter().map(|(n, c)| format!("{n} {c}")).collect::<Vec<_>>().join(", "));
                            ui.end_row();
                            ui.label("Water level");
                            ui.label(app.doc.water_level.map_or("none".to_string(), |w| format!("{w:.2} studs (metadata only; use Sea Level in Studio)")));
                            ui.end_row();
                        });
                        // Same numbers as the _IMPORT.txt (export::write_export): Studio maps 1 px to 4 studs; Size Y = white - black.
                        let o = app.doc.spec.origin;
                        let (s, mn, mx) = (r.width_px as f32 * r.studs_per_pixel, form.settings.min_height, form.settings.max_height);
                        let size = [r.width_px as f32 * 4.0, mx - mn, r.height_px as f32 * 4.0];
                        let pos = [o[0] + s * 0.5, o[1] + (mn + mx) * 0.5, o[2] + r.height_px as f32 * r.studs_per_pixel * 0.5];
                        ui.add_space(6.0);
                        theme::card(ui, |ui| {
                            ui.label(RichText::new("In Roblox Studio").size(16.0).strong());
                            ui.label(RichText::new("Terrain Editor › Create › Import. Choose the heightmap (and the colormap), turn off Snap to Voxels, then type exactly:").small().color(theme::text_dim()));
                            egui::Grid::new("studio_values").num_columns(4).spacing([18.0, 4.0]).show(ui, |ui| {
                                for (name, v) in [("Size", size), ("Position", pos)] {
                                    ui.label(RichText::new(name).strong());
                                    for (axis, x) in ["X", "Y", "Z"].iter().zip(v) {
                                        ui.label(RichText::new(format!("{axis}  {x:.2}")).monospace());
                                    }
                                    ui.end_row();
                                }
                            });
                            ui.horizontal(|ui| {
                                if ui.button("Copy values").clicked() {
                                    ui.ctx().copy_text(format!(
                                        "Size X {:.2}  Y {:.2}  Z {:.2}\nPosition X {:.2}  Y {:.2}  Z {:.2}",
                                        size[0], size[1], size[2], pos[0], pos[1], pos[2]
                                    ));
                                }
                                ui.label(RichText::new("Then click Generate. The same steps are saved next to the files as _IMPORT.txt.").small().color(theme::text_dim()));
                            });
                        });
                        if r.exceeds_roblox_limit {
                            ui.label(RichText::new("Larger than Roblox's largest heightmap import (4096 × 4096 px = 16,384 studs). Studio will refuse or crop it; use the Worldforger package instead.").color(theme::warn()));
                        }
                        if r.studs_per_pixel != 4.0 {
                            ui.label(RichText::new("Studio maps 1 pixel to 4 studs; native export at another spacing will be rescaled in Studio.").small().color(theme::warn()));
                        }
                        if !app.doc.meshes.is_empty() {
                            ui.label(RichText::new(format!("{} object(s) are not part of the heightmap export (use the Worldforger package).", app.doc.meshes.len())).small().color(theme::text_dim()));
                        }
                    }
                    Err(e) => {
                        ui.label(RichText::new(e).color(theme::warn()));
                    }
                }
                ui.label(
                    RichText::new("Studio import: orientation, scale and range verified (TEST-007); absolute placement not yet verified.").small().color(theme::warn()),
                );
                ui.horizontal(|ui| {
                    if ui.add_enabled(report.is_ok() && !busy, theme::primary_button(&theme::pro("Export…", over_limit))).clicked() {
                        if over_limit { pro_only = Some(ed.check_document(&app.doc)) } else { do_export = Some(form.settings) }
                    }
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                });
            }
            ExportTarget::Package => {
                ui.label(RichText::new("One .wfgworld file with terrain, materials and every supported scene component, for the Worldforger plugin.").small().color(theme::text_dim()));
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
                            ui.label(RichText::new(format!("  {l}")).small().color(if warn { theme::warn() } else { theme::text() }));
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
                                astraeus_project::wfg::Outcome::Native => theme::accent(),
                                astraeus_project::wfg::Outcome::Converted => theme::text(),
                                astraeus_project::wfg::Outcome::MetadataOnly => theme::text_dim(),
                                astraeus_project::wfg::Outcome::Unsupported => theme::warn(),
                            };
                            ui.label(RichText::new(format!("{} v{} · {}", r.type_, r.version, r.outcome.label())).small().color(c));
                            ui.label(RichText::new(&r.detail).small().color(theme::text_dim()));
                            ui.end_row();
                        }
                    });
                });
                for b in &plan.blocking {
                    ui.label(RichText::new(format!("Blocking: {b}")).color(theme::warn()));
                }
                ui.label(RichText::new("Written to a temporary file, verified, then renamed; Cancel leaves no partial package. Worldforger import status: see the plugin's own preview.").small().color(theme::text_dim()));
                ui.horizontal(|ui| {
                    let b = theme::primary_button(&theme::pro("Export package…", package_locked));
                    if ui.add_enabled(!busy && (package_locked || plan.blocking.is_empty()), b).on_disabled_hover_text("Fix the blocking errors listed above first").clicked() {
                        if package_locked { pro_only = Some(ed.check_worldforger_export()) } else { do_package = Some(plan.clone()) }
                    }
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                });
            }
            ExportTarget::Link => {
                ui.label(RichText::new("One .astlink file with heights, material ids and metadata, for the free Astraeus Link plugin. Water, splines, objects and plants are not included; their effect on heights and paint is.").small().color(theme::text_dim()));
                ui.horizontal(|ui| {
                    ui.label("World name");
                    ui.text_edit_singleline(&mut form.project_name);
                });
                let scatter_locked = ed.check_feature(astraeus_core::Feature::ScatterExport).is_err();
                let plants = app.doc.vegetation.iter().any(|l| l.enabled);
                ui.add_enabled_ui(plants, |ui| {
                    ui.checkbox(&mut form.scatter, theme::pro("Include plant and prop placements", scatter_locked))
                        .on_hover_text("Every placement of the enabled Plants layers (position, rotation, scale, category). In Studio you pick one model per category; the plugin clones it.")
                        .on_disabled_hover_text("Add a layer in the Plants tab first");
                });
                if form.scatter && scatter_locked {
                    form.scatter = false;
                    pro_only = Some(ed.check_feature(astraeus_core::Feature::ScatterExport));
                }
                let key = (state, form.project_name.clone(), form.scatter && plants);
                if form.link.as_ref().is_none_or(|(k, _)| *k != key) {
                    let mut mats = Vec::new();
                    app.doc.resolve_materials(&app.comp, app.doc.spec.full_rect(), &mut mats);
                    let mut plan = astraeus_project::wfg::link_plan(&app.doc, &form.project_name, &app.comp, &mats);
                    if key.2 {
                        let (cats, pts) = astraeus_project::wfg_vegetation::scatter_points(&app.doc, app.comp.heights(), &mats);
                        astraeus_project::wfg::add_scatter(&mut plan, &cats, &pts);
                    }
                    form.link = Some((key, std::sync::Arc::new(plan)));
                }
                let plan = form.link.as_ref().unwrap().1.clone();
                let w = &plan.manifest.world;
                egui::Grid::new("link").num_columns(2).spacing([10.0, 4.0]).show(ui, |ui| {
                    ui.label("Footprint");
                    ui.label(format!("{} × {} studs ({} × {} samples at {} studs)", w.footprint[0], w.footprint[1], w.samples[0], w.samples[1], w.sample_spacing));
                    ui.end_row();
                    ui.label("Origin");
                    ui.label(format!("{:.1}, {:.1}, {:.1} (min-X/min-Z corner; +Y up)", w.origin[0], w.origin[1], w.origin[2]));
                    ui.end_row();
                    ui.label("Elevation");
                    ui.label(format!("{:.2} … {:.2} studs", w.elevation_range[0], w.elevation_range[1]));
                    ui.end_row();
                    ui.label("Size");
                    ui.label(format!("{:.2} MB", plan.estimated_bytes as f64 / 1e6));
                    ui.end_row();
                });
                if w.sample_spacing != 4.0 || w.origin[0] % 4.0 != 0.0 || w.origin[2] % 4.0 != 0.0 {
                    ui.label(RichText::new("Not on Roblox's 4-stud voxel grid: the plugin snaps to the grid and resamples, so edges can shift by less than one voxel.").small().color(theme::warn()));
                }
                for l in &plan.manifest.report.unsupported {
                    ui.label(RichText::new(l).small().color(theme::text_dim()));
                }
                let tiles_locked = ed.check_feature(astraeus_core::Feature::TiledExport).is_err();
                ui.horizontal(|ui| {
                    ui.checkbox(&mut form.tiles, theme::pro("Split into tiles", tiles_locked));
                    ui.add_enabled(form.tiles, egui::DragValue::new(&mut form.tile_samples).range(astraeus_project::wfg::TILE_SAMPLES_RANGE).speed(16).suffix(" samples per tile"));
                });
                if form.tiles {
                    let (nx, nz) = (w.samples[0].div_ceil(form.tile_samples.max(1)), w.samples[1].div_ceil(form.tile_samples.max(1)));
                    ui.label(RichText::new(format!("{nx} × {nz} tiles named <name>_x00_z00.astlink … plus <name>.tiles.json. Choose all the .astlink files in the plugin; it imports them in order in one undo step.")).small().color(theme::text_dim()));
                }
                ui.label(RichText::new("In Studio: Plugins › Astraeus Link › Import, choose the file. Existing terrain in the footprint is replaced; Ctrl+Z undoes the whole import.").small().color(theme::text_dim()));
                ui.horizontal(|ui| {
                    let label = if form.tiles { theme::pro("Export tiles…", over_limit || tiles_locked) } else { theme::pro("Export Link package…", over_limit) };
                    if ui.add_enabled(!busy, theme::primary_button(&label)).clicked() {
                        if over_limit {
                            pro_only = Some(ed.check_document(&app.doc))
                        } else if form.tiles && tiles_locked {
                            pro_only = Some(ed.check_feature(astraeus_core::Feature::TiledExport))
                        } else if form.tiles {
                            do_tiles = Some((plan.clone(), form.tile_samples))
                        } else {
                            do_link = Some(plan.clone())
                        }
                    }
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                });
            }
            ExportTarget::Luau => {
                ui.label(RichText::new("A ModuleScript that rebuilds the terrain at 4-stud voxel resolution. For small scenes and diagnostics only.").small().color(theme::text_dim()));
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
                            ui.label(RichText::new(w).color(theme::warn()));
                        }
                        ui.label(RichText::new("In Studio: require the module, check describe(), then call apply({ confirm = true }).").small().color(theme::text_dim()));
                        ui.horizontal(|ui| {
                            if ui.add_enabled(!busy, theme::primary_button(&theme::pro("Export Luau…", over_limit))).clicked() {
                                if over_limit { pro_only = Some(ed.check_document(&app.doc)) } else { do_luau = Some(l.clone()) }
                            }
                            if ui.button("Close").clicked() {
                                close = true;
                            }
                        });
                    }
                    Err(e) => {
                        ui.label(RichText::new(e).color(theme::warn()));
                        if ui.button("Close").clicked() {
                            close = true;
                        }
                    }
                }
            }
        }
    });
    if let Some(r) = pro_only {
        app.dialogs.allow(r);
    }
    if let Some(s) = do_export {
        app.spawn_export(s);
    }
    if let Some(p) = do_package {
        app.spawn_package_export(p);
    }
    if let Some(p) = do_link {
        app.spawn_link_export(p);
    }
    if let Some((p, n)) = do_tiles {
        app.spawn_link_tiles_export(p, n);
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
    let free = !app.edition().is_pro();
    let locked = app.dialogs.operation.as_ref().map(|f| app.operation_allowed(&f.spec, f.regenerate.map_or(OpPurpose::Preview, OpPurpose::Regenerate)).is_err()).unwrap_or(false);
    let spec = app.doc.spec;
    let gallery_locked = app.edition().check_feature(astraeus_core::Feature::NoiseExplore).is_err();
    let mut wants_pro = false;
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
                wants_pro |= noise_ui(ui, params, &spec, gallery_locked);
                scope
            }
            OperationSpec::Thermal { params, scope } => {
                thermal_ui(ui, params);
                if free {
                    let cap = astraeus_core::limits::FREE_MAX_THERMAL_ITERATIONS;
                    ui.label(RichText::new(format!("Free: up to {cap} iterations per pass · more is 🔒 Pro")).small().color(theme::text_dim()));
                }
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
        ui.label(RichText::new("Protected terrain is never changed. The result becomes its own layer with these parameters recorded, so it can be hidden, masked, regenerated or deleted.").small().color(theme::text_dim()));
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
            if ui.button(theme::pro("Preview", locked)).clicked() {
                action = Some("preview");
            }
            let has_preview = app.preview.is_some();
            let label = if form.regenerate.is_some() { "Regenerate layer" } else { "Apply as layer" };
            // Locked: still clickable, so the click can say it is Pro only, never run.
            if ui.add_enabled(running.is_none() && (locked || has_preview || form.regenerate.is_some()), egui::Button::new(theme::pro(label, locked))).clicked() {
                action = Some(if locked { "preview" } else { "apply" });
            }
            if ui.button("Close").clicked() {
                action = Some("close");
            }
        });
    });
    if form.auto_preview && form.regenerate.is_none() && form.dirty_since.is_some_and(|t| now - t > 0.35) && running.is_none() {
        form.dirty_since = None;
        if !locked {
            action = action.or(Some("preview"));
        } else if app.preview.is_some() {
            // The settings went past what the edition allows: drop the stale preview, never show the Pro notice on a timer.
            action = action.or(Some("discard"));
        }
    }
    if form.dirty_since.is_some() {
        ctx.request_repaint_after(std::time::Duration::from_millis(120));
    }
    let spec = form.spec.clone();
    let regen = form.regenerate;
    if !open {
        action = Some("close");
    }
    if wants_pro {
        app.dialogs.allow(app.edition().check_feature(astraeus_core::Feature::NoiseExplore));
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
        Some("discard") => app.discard_preview(),
        Some("close") => {
            app.dialogs.operation = None;
            app.discard_preview();
        }
        _ => {}
    }
}

/// Noise settings with tileable (F54), per-parameter locks + Randomise (F55, Pro) and a 9-seed gallery (F53, Pro).
/// Returns true when a Pro-only control was used while locked (the caller shows the Pro notice).
fn noise_ui(ui: &mut egui::Ui, p: &mut NoiseParams, spec: &TerrainSpec, pro_locked: bool) -> bool {
    let mut wants_pro = false;
    let lock_id = egui::Id::unique("noise_locks");
    let mut locks = ui.ctx().data_mut(|d| d.get_temp::<[bool; 7]>(lock_id)).unwrap_or_default();
    egui::Grid::new("noise").num_columns(3).spacing([10.0, 5.0]).show(ui, |ui| {
        let lock = |ui: &mut egui::Ui, l: &mut bool| {
            ui.checkbox(l, "").on_hover_text("Locked: Randomise keeps this value");
        };
        ui.label("Seed");
        ui.add(egui::DragValue::new(&mut p.seed));
        lock(ui, &mut locks[0]);
        ui.end_row();
        ui.label("Feature size");
        ui.add(egui::DragValue::new(&mut p.feature_size).range(1.0..=100_000.0).speed(4.0).suffix(" studs"));
        lock(ui, &mut locks[1]);
        ui.end_row();
        ui.label("Amplitude");
        ui.add(egui::DragValue::new(&mut p.amplitude).range(-10_000.0..=10_000.0).speed(0.5).suffix(" studs"));
        lock(ui, &mut locks[2]);
        ui.end_row();
        ui.label("Octaves");
        ui.add(egui::DragValue::new(&mut p.octaves).range(1..=12));
        lock(ui, &mut locks[3]);
        ui.end_row();
        ui.label("Persistence");
        ui.add(egui::DragValue::new(&mut p.persistence).range(0.0..=1.0).speed(0.01));
        lock(ui, &mut locks[4]);
        ui.end_row();
        ui.label("Lacunarity");
        ui.add(egui::DragValue::new(&mut p.lacunarity).range(1.0..=4.0).speed(0.01));
        lock(ui, &mut locks[5]);
        ui.end_row();
        ui.label("Style");
        ui.checkbox(&mut p.ridged, "Ridged");
        lock(ui, &mut locks[6]);
        ui.end_row();
        ui.label("Tileable");
        let (fw, fl) = spec.footprint();
        let mut tile = p.tile.is_some();
        if ui.checkbox(&mut tile, "Repeat across the footprint (opposite edges match)").changed() {
            p.tile = tile.then_some([spec.origin[0], spec.origin[2], fw, fl]);
        }
        ui.end_row();
    });
    ui.horizontal(|ui| {
        if ui.button(theme::pro("Randomise", pro_locked)).on_hover_text("New random values for every parameter that is not locked").clicked() {
            if pro_locked {
                wants_pro = true;
            } else {
                randomise_noise(p, &locks);
            }
        }
        ui.label(RichText::new("Tick a box to lock that value.").small().color(theme::text_dim()));
    });
    ui.ctx().data_mut(|d| d.insert_temp(lock_id, locks));
    // Seed gallery (F53): 9 seeds from the page that holds the current seed.
    theme::collapsing(theme::pro("Seed gallery", pro_locked)).id_salt("seed_gallery").show(ui, |ui| {
        if pro_locked {
            ui.label(RichText::new("Pro: compare nine seeds side by side and pick one.").small().color(theme::text_dim()));
            return;
        }
        let page = p.seed / 9 * 9;
        let key = { let mut q = *p; q.seed = page; format!("{q:?}{spec:?}") };
        let gid = egui::Id::unique("seed_gallery_tex");
        let cached = ui.ctx().data_mut(|d| d.get_temp::<(String, Vec<egui::TextureHandle>)>(gid)).filter(|(k, _)| *k == key);
        let textures = match cached {
            Some((_, t)) => t,
            None => {
                let t: Vec<egui::TextureHandle> = (0..9).map(|k| {
                    let mut q = *p;
                    q.seed = page + k;
                    ui.ctx().load_texture(format!("seed{k}"), seed_thumbnail(&q, spec), egui::TextureOptions::LINEAR)
                }).collect();
                ui.ctx().data_mut(|d| d.insert_temp(gid, (key, t.clone())));
                t
            }
        };
        egui::Grid::new("seed_grid").spacing([4.0, 4.0]).show(ui, |ui| {
            for (k, tex) in textures.iter().enumerate() {
                let seed = page + k as u32;
                let img = egui::Image::new((tex.id(), egui::vec2(72.0, 72.0))).sense(egui::Sense::click());
                let resp = ui.add(img).on_hover_text(format!("Seed {seed}"));
                if seed == p.seed {
                    ui.painter().rect_stroke(resp.rect, 2.0, egui::Stroke::new(2.0, theme::accent()), egui::StrokeKind::Outside);
                }
                if resp.clicked() {
                    p.seed = seed;
                }
                if k % 3 == 2 {
                    ui.end_row();
                }
            }
        });
        ui.horizontal(|ui| {
            if ui.button("◀ Previous").clicked() && page >= 9 {
                p.seed = page - 9;
            }
            if ui.button("More seeds ▶").clicked() {
                p.seed = page.saturating_add(9);
            }
        });
    });
    wants_pro
}

/// A 64 × 64 grayscale preview of the noise over the footprint (F53).
fn seed_thumbnail(p: &NoiseParams, spec: &TerrainSpec) -> egui::ColorImage {
    let n = 64usize;
    let (fw, fl) = spec.footprint();
    let px: Vec<u8> = (0..n * n)
        .map(|k| {
            let (x, z) = (spec.origin[0] + (k % n) as f32 / n as f32 * fw, spec.origin[2] + (k / n) as f32 / n as f32 * fl);
            ((p.sample(x, z) * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0) as u8
        })
        .collect();
    egui::ColorImage::from_gray([n, n], &px)
}

/// F55: new values for every unlocked parameter, within the editor's ranges (amplitude keeps its sign).
fn randomise_noise(p: &mut NoiseParams, locks: &[bool; 7]) {
    let mut s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64) | 1;
    let mut r = move || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        (s >> 40) as f32 / (1u64 << 24) as f32
    };
    if !locks[0] { p.seed = (r() * 1.0e6) as u32; }
    if !locks[1] { p.feature_size = 60.0 * 40f32.powf(r()); } // 60–2400 studs, log-uniform
    if !locks[2] { p.amplitude = (10.0 + 190.0 * r()) * if p.amplitude < 0.0 { -1.0 } else { 1.0 }; }
    if !locks[3] { p.octaves = 2 + (r() * 6.0) as u32; }
    if !locks[4] { p.persistence = 0.3 + 0.4 * r(); }
    if !locks[5] { p.lacunarity = 1.7 + 0.8 * r(); }
    if !locks[6] { p.ridged = r() < 0.3; }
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
        ui.label(RichText::new("Alt+left drag always orbits; Alt+Shift+left drag pans (laptop friendly).").small().color(theme::text_dim()));
        ui.separator();
        ui.label(RichText::new("Interface").strong());
        ui.horizontal(|ui| {
            ui.label("Interface scale");
            ui.add(egui::Slider::new(&mut s.ui_scale, 0.75..=2.0).step_by(0.05));
        });
        ui.horizontal(|ui| {
            ui.label("Theme");
            let before = s.light_theme;
            ui.radio_value(&mut s.light_theme, false, "Dark");
            ui.radio_value(&mut s.light_theme, true, "Light");
            if s.light_theme != before {
                theme::apply(ui.ctx(), s.light_theme);
            }
        });
        ui.separator();
        ui.label(RichText::new("Safety").strong());
        ui.horizontal(|ui| {
            ui.label("Autosave every");
            ui.add(egui::DragValue::new(&mut s.autosave_minutes).range(0.0..=60.0).speed(0.25).suffix(" min"));
            ui.label(RichText::new("0 = off").small().color(theme::text_dim()));
        });
        ui.horizontal(|ui| {
            ui.label("Undo memory budget");
            ui.add(egui::DragValue::new(&mut s.undo_budget_mb).range(64..=16_384).suffix(" MB"));
        });
        ui.label(RichText::new(format!("Autosave folder: {}", crate::jobs::autosave_dir().display())).small().color(theme::text_dim()));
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
            ui.label(RichText::new("Change records the next key combination (Esc cancels). Single-key tool shortcuts are fixed.").small().color(theme::text_dim()));
            let defaults = crate::app::default_commands();
            let list = commands();
            let mut set: Option<(&'static str, String)> = None;
            egui::Grid::new("keys").striped(true).num_columns(3).show(ui, |ui| {
                let mut seen = std::collections::HashSet::new();
                for c in list.iter().filter(|c| seen.insert(c.label)) {
                    ui.label(c.label);
                    if app.dialogs.rebinding == Some(c.label) {
                        ui.label(RichText::new("press keys…").color(theme::warn()));
                    } else {
                        ui.label(RichText::new(c.shortcut.map_or(String::from("—"), |s| ctx.format_shortcut(&s))).monospace().color(theme::accent()));
                    }
                    ui.horizontal(|ui| {
                        if ui.small_button("Change").clicked() {
                            app.dialogs.rebinding = Some(c.label);
                        }
                        let custom = app.settings.shortcuts.contains_key(c.label);
                        if ui.add_enabled(custom, egui::Button::new("Reset").small()).on_hover_text(defaults.iter().find(|d| d.label == c.label).and_then(|d| d.shortcut).map_or("No default".into(), |s| format!("Default: {}", ctx.format_shortcut(&s)))).clicked() {
                            set = Some((c.label, "reset".into()));
                        }
                    });
                    ui.end_row();
                }
            });
            if let Some(label) = app.dialogs.rebinding {
                let pressed = ui.input(|i| {
                    i.events.iter().find_map(|e| match e {
                        egui::Event::Key { key, pressed: true, modifiers, .. } => Some((*key, *modifiers)),
                        _ => None,
                    })
                });
                match pressed {
                    Some((egui::Key::Escape, _)) => app.dialogs.rebinding = None,
                    Some((key, m)) => {
                        let sc = egui::KeyboardShortcut::new(egui::Modifiers { ctrl: false, mac_cmd: false, command: m.command || m.ctrl, ..m }, key);
                        let text = crate::app::shortcut_text(&sc);
                        match list.iter().find(|c| c.label != label && c.shortcut.is_some_and(|s| crate::app::shortcut_text(&s) == text)) {
                            Some(other) => app.notify(format!("{text} is already used by \"{}\".", other.label), true),
                            None => set = Some((label, text)),
                        }
                        app.dialogs.rebinding = None;
                    }
                    None => {}
                }
            }
            if let Some((label, text)) = set {
                if text == "reset" {
                    app.settings.shortcuts.remove(label);
                } else {
                    app.settings.shortcuts.insert(label.to_string(), text);
                }
                crate::app::set_shortcut_overrides(&app.settings.shortcuts);
            }
            egui::Grid::new("keys_fixed").striped(true).num_columns(2).show(ui, |ui| {
                for (l, k) in [
                    ("Orbit", "Middle drag · Alt+Left drag"),
                    ("Pan", "Shift+Middle · Right drag · Alt+Shift+Left"),
                    ("Zoom at cursor", "Wheel"),
                    ("Temporary smooth", "Shift while sculpting"),
                    ("Invert tool", "Ctrl while sculpting / painting"),
                    ("Cancel operation", "Esc"),
                ] {
                    ui.label(l);
                    ui.label(RichText::new(k).monospace().color(theme::accent()));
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
                            ui.label(RichText::new(ctx.format_shortcut(s)).small().color(theme::text_dim()));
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

#[cfg(test)]
mod tests {
    use super::*;
    use astraeus_core::{Edition, Feature, Locked};

    #[test]
    fn locked_click_says_pro_only_and_stops_the_action() {
        let mut d = Dialogs::default();
        let mut ran = false;
        if d.allow(Edition::Free.check_worldforger_export()) {
            ran = true;
        }
        assert!(!ran, "the action did not run");
        assert_eq!(d.pro_only, Some(Feature::WorldforgerExport));
        assert!(!d.blocks_viewport(), "the Pro notice is not a dialog");
        let mut d = Dialogs::default();
        assert!(d.allow(Edition::Pro.check_worldforger_export()) && d.pro_only.is_none(), "Pro runs it, no notice");
        assert!(!d.allow(Err(Locked(Feature::HydraulicErosion))));
        assert_eq!(d.pro_only, Some(Feature::HydraulicErosion));
    }
}
