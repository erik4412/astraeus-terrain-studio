//! Heightmap import window, shared by New Project from Heightmap, Import
//! Heightmap as Layer and Replace Base Terrain. Nothing in the project changes
//! until the user confirms; Cancel discards the window.

use std::path::PathBuf;
use std::sync::Arc;

use astraeus_core::document::{ImportRecord, LayerSource};
use astraeus_core::{Document, TerrainSpec, TiledRaster};
use astraeus_project::decode::{self, RawParams, RawSample, SourceFormat, SourceImage};
use astraeus_project::import::{self, ChannelSel, FitMode, ImportResult, ImportSettings, Interpretation, NoDataPolicy, Resample, RowOrder};
use astraeus_render::{Camera, ColorMode, FrameInputs, ViewOptions, ViewportRenderer};
use eframe::egui::{self, Align2, Color32, FontId, RichText, Sense, pos2, vec2};
use glam::Vec3;

use crate::app::EditorApp;
use crate::jobs::{Kind, Outcome};
use crate::theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportMode {
    NewProject,
    Layer,
    ReplaceBase,
}

impl ImportMode {
    pub fn title(self) -> &'static str {
        match self {
            ImportMode::NewProject => "New Project from Heightmap",
            ImportMode::Layer => "Import Heightmap as Layer",
            ImportMode::ReplaceBase => "Replace Base Terrain",
        }
    }
    fn confirm(self) -> &'static str {
        match self {
            ImportMode::NewProject => "Create project",
            ImportMode::Layer => "Create layer",
            ImportMode::ReplaceBase => "Replace base terrain",
        }
    }
}

/// How the imported heights become the layer (F38 adds Pro blend modes).
pub type LayerContent = astraeus_project::import::HeightBlend;

pub struct ImportDialog {
    pub mode: ImportMode,
    pub path: PathBuf,
    pub raw: Option<RawParams>,
    pub src: Option<Arc<SourceImage>>,
    pub error: Option<String>,
    pub settings: Option<ImportSettings>,
    pub layer_content: LayerContent,
    /// F38 (Pro): use the current selection as the new layer's mask.
    pub mask_by_selection: bool,
    pub layer_name: String,
    decoding: bool,
    committing: bool,
    last: Option<(ImportSettings, u32)>,
    stats: Option<import::Stats>,
    thumb: Option<egui::TextureHandle>,
    preview: Option<ImportResult>,
    preview_error: Option<String>,
    renderer: Option<ViewportRenderer>,
    preview_tex: Option<egui::TextureId>,
    camera: Camera,
    target: Option<TerrainSpec>,
}

impl ImportDialog {
    pub fn new(mode: ImportMode, path: PathBuf, project: &TerrainSpec) -> Self {
        let len = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let head = std::fs::read(&path).ok().map(|b| b[..b.len().min(16)].to_vec()).unwrap_or_default();
        let fmt = decode::detect(&path, &head);
        let raw = matches!(fmt, Some(SourceFormat::Raw) | None).then(|| RawParams::guess(&path, len));
        let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        Self {
            mode,
            path,
            raw,
            src: None,
            error: None,
            settings: None,
            layer_content: LayerContent::Add,
            mask_by_selection: false,
            layer_name: format!("Import: {name}"),
            decoding: false,
            committing: false,
            last: None,
            stats: None,
            thumb: None,
            preview: None,
            preview_error: None,
            renderer: None,
            preview_tex: None,
            camera: Camera { yaw: 0.6, pitch: 0.6, ..Default::default() },
            target: (mode != ImportMode::NewProject).then_some(*project),
        }
    }
}

fn record(src: &SourceImage, path: &std::path::Path, s: &ImportSettings, target: &str, summary: String, id: u64) -> ImportRecord {
    ImportRecord {
        id,
        source_path: path.display().to_string(),
        file_name: src.file_name.clone(),
        file_bytes: src.file_bytes,
        file_crc32: src.file_crc32,
        format: src.format.label().into(),
        sample_type: src.sample_type.label().into(),
        source_size: [src.width, src.height],
        target: target.into(),
        settings_json: serde_json::to_string(s).unwrap_or_default(),
        summary,
        licence: String::new(),
    }
}

impl EditorApp {
    /// Opens the file dialog for one of the three import commands.
    pub fn start_import(&mut self, mode: ImportMode) {
        if self.jobs.busy(Kind::File) || !self.op.is_none() {
            return;
        }
        let ctx = self.ctx.clone();
        self.jobs.spawn(&ctx, Kind::File, "Choosing heightmap", false, move |_| Outcome::ImportFile {
            mode,
            path: rfd::FileDialog::new()
                .add_filter("Heightmaps", &["png", "tif", "tiff", "exr", "raw", "r16", "r32", "pgm", "bmp", "jpg", "jpeg"])
                .add_filter("All files", &["*"])
                .pick_file(),
        });
    }

    pub fn import_file_chosen(&mut self, mode: ImportMode, path: PathBuf) {
        let mut d = ImportDialog::new(mode, path, &self.doc.spec);
        if d.raw.is_none() {
            self.decode_import(&mut d);
        }
        self.import = Some(d);
    }

    fn decode_import(&mut self, d: &mut ImportDialog) {
        d.decoding = true;
        d.error = None;
        let (path, raw) = (d.path.clone(), d.raw);
        let ctx = self.ctx.clone();
        self.jobs.spawn(&ctx, Kind::File, "Decoding heightmap", false, move |_| Outcome::ImportDecoded {
            result: decode::decode_file(&path, raw.as_ref()).map(Arc::new).map_err(|e| e.to_string()),
        });
    }

    pub fn import_decoded(&mut self, result: Result<Arc<SourceImage>, String>) {
        let Some(d) = self.import.as_mut() else { return };
        d.decoding = false;
        match result {
            Ok(src) => {
                let mut s = ImportSettings::suggest(&src);
                if let Some(t) = d.target {
                    s.columns = t.columns;
                    s.rows = t.rows;
                    s.spacing = t.spacing;
                }
                d.stats = Some(import::stats(&src, &s));
                d.settings = Some(s);
                d.src = Some(src);
                d.last = None;
            }
            Err(e) => d.error = Some(e),
        }
    }

    pub fn import_committed(&mut self, mode: ImportMode, result: Result<(ImportResult, String), String>, content: LayerContent, name: String) {
        let Some(d) = self.import.take() else { return };
        let (res, settings_json) = match result {
            Ok(r) => r,
            Err(e) => {
                self.dialogs.error = Some(("Import failed — the project was not changed".into(), e));
                return;
            }
        };
        let Some(src) = d.src.clone() else { return };
        let Some(s) = d.settings.clone() else { return };
        let summary = format!(
            "{} {}×{} {} to {}×{} samples at {} studs; {}",
            src.format.label(),
            src.width,
            src.height,
            src.sample_type.label(),
            res.heights.spec().columns,
            res.heights.spec().rows,
            res.heights.spec().spacing,
            res.report.warnings.join(" ")
        );
        let _ = settings_json;
        let mask_by_selection = d.mask_by_selection && self.doc.selection_active;
        let ed = self.edition();
        let allowed = match mode {
            ImportMode::NewProject => ed.check_size(res.heights.spec().columns, res.heights.spec().rows),
            ImportMode::Layer => ed.check_layers(self.doc.layers.len() + 1),
            ImportMode::ReplaceBase => Ok(()),
        };
        if !self.dialogs.allow(allowed) {
            return;
        }
        match mode {
            ImportMode::NewProject => {
                let mut doc = Document::from_base(&res.heights);
                let id = doc.alloc_id();
                doc.imports.push(record(&src, &d.path, &s, "new project", summary, id));
                self.replace_document(doc, None, 3);
                // The new project has never been saved.
                self.saved_state = u64::MAX;
                self.notify(format!("Created a project from {}", src.file_name), false);
            }
            ImportMode::ReplaceBase => {
                let spec = self.doc.spec;
                let base = TiledRaster::from_slice(spec.columns, spec.rows, res.heights.heights());
                self.edit("Replace base terrain", |doc| {
                    let id = doc.alloc_id();
                    doc.base = base;
                    doc.imports.push(record(&src, &d.path, &s, "base terrain", summary, id));
                });
                self.notify("Base terrain replaced (Ctrl+Z undoes it)", false);
            }
            ImportMode::Layer => {
                let spec = self.doc.spec;
                let comp = self.comp.clone();
                let active = self.doc.active_layer;
                let mut new_id = 0;
                self.edit(&format!("Import layer {name}"), |doc| {
                    let rid = doc.alloc_id();
                    let Ok(id) = doc.add_user_layer(ed, &name, LayerSource::Imported { import_id: rid }, Some(active)) else { return };
                    let delta = astraeus_project::import::blend_delta(content, res.heights.heights(), comp.heights());
                    // F38: the selection can mask the new layer (times the no-data mask, if any).
                    let sel = mask_by_selection.then(|| doc.selection.to_vec());
                    let mask = match (res.mask.as_ref(), sel) {
                        (Some(m), Some(s)) => Some(m.iter().zip(&s).map(|(a, b)| a * b).collect::<Vec<f32>>()),
                        (Some(m), None) => Some(m.clone()),
                        (None, s) => s,
                    };
                    let l = doc.layer_mut(id).expect("just added");
                    l.delta = TiledRaster::from_slice(spec.columns, spec.rows, &delta);
                    l.mask = mask.as_ref().map(|m| TiledRaster::from_slice(spec.columns, spec.rows, m));
                    doc.imports.push(record(&src, &d.path, &s, &format!("layer {id}"), summary, rid));
                    doc.active_layer = id;
                    new_id = id;
                });
                self.masks_dirty = Some(spec.full_rect());
                self.notify(format!("Imported {} as layer '{name}'", src.file_name), false);
                let _ = new_id;
            }
        }
    }
}

fn combo<T: PartialEq + Copy>(ui: &mut egui::Ui, id: &str, v: &mut T, opts: &[(T, &str)]) {
    let cur = opts.iter().find(|o| o.0 == *v).map_or("?", |o| o.1);
    egui::ComboBox::from_id_salt(id).selected_text(cur).show_ui(ui, |ui| {
        for (o, l) in opts {
            ui.selectable_value(v, *o, *l);
        }
    });
}

pub fn show(app: &mut EditorApp, ctx: &egui::Context) {
    let Some(mut d) = app.import.take() else { return };
    let mut close = false;
    let mut decode = false;
    let mut commit = false;
    let blend_locked = app.edition().check_feature(astraeus_core::Feature::HeightmapBlend).is_err();
    let selection_active = app.doc.selection_active;
    let mut pro_blend = false;
    let screen = ctx.content_rect();
    egui::Modal::new(egui::Id::unique("import")).show(ctx, |ui| {
        ui.set_width((screen.width() - 120.0).clamp(700.0, 1400.0));
        ui.horizontal(|ui| {
            ui.heading(d.mode.title());
            ui.label(RichText::new(d.path.display().to_string()).small().color(theme::text_dim()));
        });
        if d.mode == ImportMode::ReplaceBase {
            ui.label(RichText::new("Replaces the stable base terrain under all layers. Undo restores it.").color(theme::warn()));
        }
        // RAW parameters.
        if let Some(r) = d.raw.as_mut()
            && d.src.is_none() {
                ui.separator();
                ui.label(RichText::new("RAW parameters").strong());
                let len = std::fs::metadata(&d.path).map(|m| m.len()).unwrap_or(0);
                egui::Grid::new("raw").num_columns(4).spacing([10.0, 5.0]).show(ui, |ui| {
                    ui.label("Width");
                    ui.add(egui::DragValue::new(&mut r.width).range(1..=decode::MAX_DIM));
                    ui.label("Height");
                    ui.add(egui::DragValue::new(&mut r.height).range(1..=decode::MAX_DIM));
                    ui.end_row();
                    ui.label("Sample type");
                    combo(ui, "rawsample", &mut r.sample, &RawSample::ALL.map(|s| (s, s.label())));
                    ui.label("Byte order");
                    combo(ui, "rawend", &mut r.big_endian, &[(false, "Little-endian"), (true, "Big-endian")]);
                    ui.end_row();
                    ui.label("Header offset");
                    ui.add(egui::DragValue::new(&mut r.header_offset).range(0..=len).suffix(" bytes"));
                    ui.label("Row order");
                    combo(ui, "rawrows", &mut r.bottom_up, &[(false, "First row is top (min Z)"), (true, "First row is bottom")]);
                    ui.end_row();
                    ui.label("No-data value");
                    let mut has = r.nodata.is_some();
                    let mut v = r.nodata.unwrap_or(0.0);
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut has, "");
                        ui.add_enabled(has, egui::DragValue::new(&mut v));
                    });
                    r.nodata = has.then_some(v);
                    ui.end_row();
                });
                let need = r.expected_len();
                let ok = need.is_some_and(|n| n <= len) && r.width > 0 && r.height > 0;
                let msg = match need {
                    Some(n) if n == len => RichText::new(format!("File is {len} bytes; layout needs exactly {n}.")).color(theme::ok()),
                    Some(n) if n < len => RichText::new(format!("File is {len} bytes; layout needs {n} ({} extra bytes ignored).", len - n)).color(theme::warn()),
                    Some(n) => RichText::new(format!("File is {len} bytes but the layout needs {n}.")).color(theme::warn()),
                    None => RichText::new("Dimensions overflow.").color(theme::warn()),
                };
                ui.label(msg);
                if ui.add_enabled(ok && !d.decoding, egui::Button::new("Decode")).clicked() {
                    decode = true;
                }
            }
        if let Some(e) = &d.error {
            ui.label(RichText::new(e).color(theme::warn()));
        }
        if d.decoding {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new());
                ui.label("Decoding…");
            });
        }
        let (Some(src), Some(_)) = (d.src.clone(), d.settings.as_ref()) else {
            ui.horizontal(|ui| {
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
            return;
        };
        ui.separator();
        // Recompute previews when settings change and the pointer is idle.
        let s_now = d.settings.clone().unwrap();
        let busy = ui.input(|i| i.pointer.any_down());
        if d.last.as_ref().map(|l| &l.0) != Some(&s_now) && !busy {
            d.stats = Some(import::stats(&src, &s_now));
            let (tw, th, vals) = import::source_thumbnail(&src, &s_now, 256);
            let mut img = egui::ColorImage::new([tw as usize, th as usize], vec![Color32::BLACK; (tw * th) as usize]);
            for (p, v) in img.pixels.iter_mut().zip(&vals) {
                *p = if v.is_finite() { Color32::from_gray((v * 255.0) as u8) } else { Color32::from_rgb(200, 40, 160) };
            }
            d.thumb = Some(ctx.load_texture("import_source", img, egui::TextureOptions::NEAREST));
            let preview_target = match d.target {
                Some(t) => {
                    let k = (t.columns.max(t.rows) as f32 / 160.0).max(1.0);
                    let (c, r) = (((t.columns as f32 / k) as u32).max(2), ((t.rows as f32 / k) as u32).max(2));
                    let sp = (t.spacing * t.columns as f32 / c as f32).clamp(0.25, 64.0);
                    Some(TerrainSpec { columns: c, rows: r, spacing: sp, origin: [-(c as f32) * sp * 0.5, 0.0, -(r as f32) * sp * 0.5] })
                }
                None => import::preview_spec(&s_now, 160).ok(),
            };
            match import::run(&src, &s_now, preview_target, d.mode == ImportMode::Layer) {
                Ok(r) => {
                    match d.renderer.as_mut() {
                        Some(rend) => rend.set_terrain(&app.rs.device, &app.rs.queue, &r.heights),
                        None => d.renderer = Some(ViewportRenderer::new(&app.rs.device, &app.rs.queue, &r.heights)),
                    }
                    let s = r.heights.spec();
                    let (fw, fl) = s.footprint();
                    let (lo, hi) = r.heights.min_max();
                    d.camera.frame(Vec3::new(s.origin[0], lo, s.origin[2]), Vec3::new(s.origin[0] + fw, hi.max(lo + 1.0), s.origin[2] + fl), 1.4);
                    d.preview = Some(r);
                    d.preview_error = None;
                }
                Err(e) => {
                    d.preview = None;
                    d.preview_error = Some(e);
                }
            }
            d.last = Some((s_now.clone(), 0));
        }
        let s = d.settings.as_mut().unwrap();
        ui.columns(3, |cols| {
            // ---- Column 1: file info, statistics, source preview ----
            let ui = &mut cols[0];
            ui.label(RichText::new("Source").strong());
            egui::Grid::new("srcinfo").num_columns(2).spacing([8.0, 3.0]).show(ui, |ui| {
                let row = |ui: &mut egui::Ui, k: &str, v: String| {
                    ui.label(RichText::new(k).color(theme::text_dim()));
                    ui.label(v);
                    ui.end_row();
                };
                row(ui, "File", format!("{} ({:.1} KB)", src.file_name, src.file_bytes as f64 / 1024.0));
                row(ui, "Format", src.format.label().into());
                row(ui, "Size", format!("{} × {} px", src.width, src.height));
                row(ui, "Channels", src.channels.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", "));
                row(ui, "Samples", format!("{} ({} bits)", src.sample_type.label(), src.sample_type.bits()));
                if let Some(st) = &d.stats {
                    row(ui, "Min / max", format!("{:.4} / {:.4}", st.min, st.max));
                    row(ui, "Mean", format!("{:.4}", st.mean));
                    row(ui, "Invalid / no-data", format!("{} / {}", st.invalid, st.nodata));
                }
                if let Some(g) = &src.geo {
                    if let Some(p) = g.pixel_scale {
                        row(ui, "GeoTIFF scale", format!("{} × {} × {}", p[0], p[1], p[2]));
                    }
                    if let Some(n) = &g.nodata_text {
                        row(ui, "GeoTIFF no-data", n.clone());
                    }
                }
            });
            for n in &src.notes {
                ui.label(RichText::new(n).small().color(if n.contains("lossy") { theme::warn() } else { theme::text_dim() }));
            }
            if src.is_lossy() {
                ui.label(RichText::new("JPEG is lossy: block artefacts become elevation noise. Not suitable for terrain interchange.").color(theme::warn()));
            }
            if let Some(t) = &d.thumb {
                ui.label(RichText::new("As stored in the file (row 0 at top)").small().color(theme::text_dim()));
                let size = t.size_vec2();
                let k = (ui.available_width() / size.x).min(220.0 / size.y);
                let (r, _) = ui.allocate_exact_size(size * k, Sense::hover());
                ui.painter().image(t.id(), r, egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                ui.painter().text(r.left_top() + vec2(3.0, 2.0), Align2::LEFT_TOP, "(0,0)", FontId::proportional(10.0), theme::accent());
                let (mx, mz) = import::source_origin_corner(&src, s);
                ui.label(RichText::new(format!("Pixel (0,0) lands at the {} {} world corner.", if mz { "+Z (south)" } else { "−Z (north)" }, if mx { "+X (east)" } else { "−X (west)" })).small());
                ui.label(RichText::new("Magenta = invalid or no-data").small().color(theme::text_dim()));
            }

            // ---- Column 2: mapping controls ----
            let ui = &mut cols[1];
            ui.label(RichText::new("Mapping").strong());
            egui::ScrollArea::vertical().id_salt("import_ctrl").max_height(520.0).show(ui, |ui| {
                egui::Grid::new("map").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                    ui.label("Channel");
                    let mut opts: Vec<(ChannelSel, String)> = vec![(ChannelSel::Gray, "Grayscale".into())];
                    if src.channel("R").is_some() {
                        opts.extend([(ChannelSel::Red, "Red".to_string()), (ChannelSel::Green, "Green".into()), (ChannelSel::Blue, "Blue".into()), (ChannelSel::Luminance, "Luminance (Rec. 709)".into())]);
                    }
                    if src.channel("A").is_some() {
                        opts.push((ChannelSel::Alpha, "Alpha".into()));
                    }
                    for (k, c) in src.channels.iter().enumerate() {
                        if !matches!(c.name.as_str(), "Gray" | "R" | "G" | "B" | "A") {
                            opts.push((ChannelSel::Index(k), format!("Channel {}", c.name)));
                        }
                    }
                    let refs: Vec<(ChannelSel, &str)> = opts.iter().map(|(a, b)| (*a, b.as_str())).collect();
                    combo(ui, "chan", &mut s.channel, &refs);
                    ui.end_row();
                    ui.label("Rotate");
                    combo(ui, "rot", &mut s.rotation, &[(0, "0°"), (90, "90° clockwise"), (180, "180°"), (270, "270° clockwise")]);
                    ui.end_row();
                    ui.label("Flip");
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut s.flip_x, "X");
                        ui.checkbox(&mut s.flip_z, "Z");
                    });
                    ui.end_row();
                    ui.label("Row order");
                    combo(ui, "rows", &mut s.row_order, &[(RowOrder::TopIsMinZ, "Row 0 = −Z (north)"), (RowOrder::TopIsMaxZ, "Row 0 = +Z (south)")]);
                    ui.end_row();
                    ui.label("Interpretation");
                    combo(ui, "interp", &mut s.interpretation, &[(Interpretation::Normalized, "Normalized range"), (Interpretation::Absolute, "Absolute elevation")]);
                    ui.end_row();
                    match s.interpretation {
                        Interpretation::Normalized => {
                            ui.label("Source range");
                            ui.horizontal(|ui| {
                                ui.add(egui::DragValue::new(&mut s.source_min).speed(1.0));
                                ui.add(egui::DragValue::new(&mut s.source_max).speed(1.0));
                            });
                            ui.end_row();
                            ui.label("");
                            ui.horizontal(|ui| {
                                if ui.small_button("Data range").clicked()
                                    && let Some(st) = &d.stats {
                                        s.source_min = st.min;
                                        s.source_max = st.max;
                                    }
                                if let Some((a, b)) = src.sample_type.integer_range()
                                    && ui.small_button("Full type range").clicked() {
                                        s.source_min = a;
                                        s.source_max = b;
                                    }
                            });
                            ui.end_row();
                            ui.label("Output range");
                            ui.horizontal(|ui| {
                                ui.add(egui::DragValue::new(&mut s.output_min).speed(0.5).suffix(" studs"));
                                ui.add(egui::DragValue::new(&mut s.output_max).speed(0.5).suffix(" studs"));
                            });
                            ui.end_row();
                        }
                        Interpretation::Absolute => {
                            ui.label("Elevation =");
                            ui.horizontal(|ui| {
                                ui.label("value ×");
                                ui.add(egui::DragValue::new(&mut s.absolute_scale).speed(0.01));
                                ui.label("+");
                                ui.add(egui::DragValue::new(&mut s.absolute_offset).speed(0.5));
                            });
                            ui.end_row();
                        }
                    }
                    let locked = d.target.is_some();
                    ui.label("Spacing");
                    ui.add_enabled(!locked, egui::DragValue::new(&mut s.spacing).range(0.25..=64.0).speed(0.25).suffix(" studs"));
                    ui.end_row();
                    ui.label("Resolution");
                    ui.add_enabled_ui(!locked, |ui| {
                        ui.horizontal(|ui| {
                            ui.add(egui::DragValue::new(&mut s.columns).range(2..=4096).suffix(" cols"));
                            ui.add(egui::DragValue::new(&mut s.rows).range(2..=4096).suffix(" rows"));
                        });
                    });
                    ui.end_row();
                    if !locked {
                        ui.label("Size");
                        ui.horizontal(|ui| {
                            let mut w = s.columns as f32 * s.spacing;
                            let mut l = s.rows as f32 * s.spacing;
                            if ui.add(egui::DragValue::new(&mut w).speed(4.0).suffix(" studs")).changed() {
                                s.columns = ((w / s.spacing).round() as u32).clamp(2, 4096);
                            }
                            if ui.add(egui::DragValue::new(&mut l).speed(4.0).suffix(" studs")).changed() {
                                s.rows = ((l / s.spacing).round() as u32).clamp(2, 4096);
                            }
                        });
                        ui.end_row();
                        ui.label("");
                        if ui.small_button("Match source pixels").clicked() {
                            let (c, r) = s.oriented_size(&src);
                            s.columns = c.min(4096);
                            s.rows = r.min(4096);
                        }
                        ui.end_row();
                    }
                    ui.label("Fit");
                    combo(ui, "fit", &mut s.fit, &[(FitMode::Stretch, "Stretch to fill"), (FitMode::Crop, "Preserve aspect, crop"), (FitMode::Pad, "Preserve aspect, pad")]);
                    ui.end_row();
                    ui.label("Resampling");
                    combo(ui, "res", &mut s.resample, &[(Resample::Auto, "Automatic"), (Resample::Nearest, "Nearest"), (Resample::Bilinear, "Bilinear"), (Resample::Bicubic, "Bicubic"), (Resample::Area, "Area (downsampling)")]);
                    ui.end_row();
                    ui.label("No-data value");
                    let mut has = s.nodata_value.is_some();
                    let mut v = s.nodata_value.unwrap_or(0.0);
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut has, "");
                        ui.add_enabled(has, egui::DragValue::new(&mut v));
                    });
                    s.nodata_value = has.then_some(v);
                    ui.end_row();
                    ui.label("No-data range");
                    let mut hr = s.nodata_range.is_some();
                    let (mut a, mut b) = s.nodata_range.unwrap_or((-1e9, -1e4));
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut hr, "");
                        ui.add_enabled(hr, egui::DragValue::new(&mut a));
                        ui.add_enabled(hr, egui::DragValue::new(&mut b));
                    });
                    s.nodata_range = hr.then_some((a.min(b), a.max(b)));
                    ui.end_row();
                    if src.channel("A").is_some() {
                        ui.label("Transparency");
                        ui.checkbox(&mut s.transparent_is_nodata, "Transparent pixels are no-data");
                        ui.end_row();
                    }
                    ui.label("Invalid samples");
                    let mut opts = vec![(NoDataPolicy::Reject, "Reject import"), (NoDataPolicy::Fill, "Fill with value"), (NoDataPolicy::Interpolate, "Interpolate"), (NoDataPolicy::Clamp, "Clamp to lowest valid")];
                    if d.mode == ImportMode::Layer {
                        opts.push((NoDataPolicy::PreserveMask, "Preserve as layer mask"));
                    }
                    combo(ui, "nd", &mut s.nodata_policy, &opts);
                    ui.end_row();
                    if s.nodata_policy == NoDataPolicy::Fill {
                        ui.label("Fill value");
                        ui.add(egui::DragValue::new(&mut s.fill_value).speed(0.5).suffix(" studs"));
                        ui.end_row();
                    }
                    if d.mode == ImportMode::Layer {
                        ui.label("Layer name");
                        ui.text_edit_singleline(&mut d.layer_name);
                        ui.end_row();
                        ui.label("Layer content");
                        let labels: Vec<(LayerContent, String)> = LayerContent::ALL.iter().map(|b| (*b, crate::theme::pro(b.label(), blend_locked && b.is_pro()))).collect();
                        let opts: Vec<(LayerContent, &str)> = labels.iter().map(|(b, l)| (*b, l.as_str())).collect();
                        combo(ui, "lc", &mut d.layer_content, &opts);
                        ui.end_row();
                        ui.label("Mask");
                        ui.add_enabled(selection_active, egui::Checkbox::new(&mut d.mask_by_selection, crate::theme::pro("Only inside the current selection", blend_locked)))
                            .on_disabled_hover_text("Make a selection first");
                        ui.end_row();
                        if blend_locked && (d.layer_content.is_pro() || d.mask_by_selection) {
                            d.layer_content = LayerContent::Add;
                            d.mask_by_selection = false;
                            pro_blend = true;
                        }
                    }
                });
            });

            // ---- Column 3: 3D preview and result ----
            let ui = &mut cols[2];
            ui.label(RichText::new("Result preview").strong());
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 300.0), Sense::drag());
            if resp.dragged() {
                d.camera.orbit(resp.drag_delta().x, resp.drag_delta().y);
            }
            if let (Some(rend), Some(p)) = (d.renderer.as_mut(), d.preview.as_ref()) {
                let ppp = ctx.pixels_per_point();
                let px = [(rect.width() * ppp) as u32, (rect.height() * ppp) as u32];
                let (lo, hi) = p.heights.min_max();
                let recreated = rend.render(
                    &app.rs.device,
                    &app.rs.queue,
                    FrameInputs {
                        size: px,
                        camera: &d.camera,
                        field: &p.heights,
                        color_range: (lo, hi.max(lo + 1.0)),
                        brush: None,
                        view: ViewOptions { color_mode: ColorMode::Elevation, wireframe: false, contour_interval: 0.0, grid: true, show_protection: false, show_selection: false, show_layer_mask: false, water: false, material_softness: 0.7, walk_deg: 35.0, hard_deg: 55.0, sun_azimuth: astraeus_render::DEFAULT_SUN.0, sun_elevation: astraeus_render::DEFAULT_SUN.1, reference_opacity: 0.0 },
                        water_y: None,
                        lines: &[],
                        triangles: &[],
                        meshes: &[],
                        palette: &[],
                    },
                );
                if let Some(view) = rend.output_view() {
                    let mut r = app.rs.renderer.write();
                    match d.preview_tex {
                        Some(id) if recreated => r.update_egui_texture_from_wgpu_texture(&app.rs.device, view, egui_wgpu::wgpu::FilterMode::Linear, id),
                        None => d.preview_tex = Some(r.register_native_texture(&app.rs.device, view, egui_wgpu::wgpu::FilterMode::Linear)),
                        _ => {}
                    }
                }
                if let Some(id) = d.preview_tex {
                    ui.painter().image(id, rect, egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                }
                // Corner labels and axes.
                let sp = p.heights.spec();
                let (fw, fl) = sp.footprint();
                let vp = d.camera.view_proj(rect.width() / rect.height().max(1.0));
                let proj = |w: Vec3| {
                    let c = vp * w.extend(1.0);
                    (c.w > 0.0).then(|| {
                        let n = c.truncate() / c.w;
                        pos2(rect.left() + (n.x + 1.0) * 0.5 * rect.width(), rect.top() + (1.0 - n.y) * 0.5 * rect.height())
                    })
                };
                for (i, j, label) in [(0, 0, "−X −Z"), (sp.columns - 1, 0, "+X −Z"), (0, sp.rows - 1, "−X +Z"), (sp.columns - 1, sp.rows - 1, "+X +Z")] {
                    let (x, z) = sp.sample_xz(i, j);
                    if let Some(q) = proj(Vec3::new(x, p.heights.get(i, j), z)) {
                        ui.painter().circle_filled(q, 3.0, theme::accent());
                        ui.painter().text(q + vec2(4.0, -4.0), Align2::LEFT_BOTTOM, format!("{label}  {:.1}", p.heights.get(i, j)), FontId::proportional(11.0), Color32::WHITE);
                    }
                }
                let o = Vec3::new(sp.origin[0], 0.0, sp.origin[2]);
                if let (Some(a), Some(bx), Some(bz)) = (proj(o), proj(o + Vec3::X * fw * 0.3), proj(o + Vec3::Z * fl * 0.3)) {
                    ui.painter().arrow(a, bx - a, egui::Stroke::new(2.0, Color32::from_rgb(230, 90, 80)));
                    ui.painter().arrow(a, bz - a, egui::Stroke::new(2.0, Color32::from_rgb(80, 140, 235)));
                    ui.painter().text(bx, Align2::LEFT_CENTER, "+X", FontId::proportional(11.0), Color32::from_rgb(230, 90, 80));
                    ui.painter().text(bz, Align2::LEFT_CENTER, "+Z", FontId::proportional(11.0), Color32::from_rgb(80, 140, 235));
                }
            } else {
                ui.painter().rect_filled(rect, 4.0, Color32::from_rgb(20, 21, 24));
            }
            ui.label(RichText::new("Drag to orbit. Corner labels show world corners and preview elevations.").small().color(theme::text_dim()));
            if let Some(e) = &d.preview_error {
                ui.label(RichText::new(e).color(theme::warn()));
            }
            let (c, r, sp) = match d.target {
                Some(t) => (t.columns, t.rows, t.spacing),
                None => (s.columns, s.rows, s.spacing),
            };
            egui::Grid::new("result").num_columns(2).spacing([8.0, 3.0]).show(ui, |ui| {
                let row = |ui: &mut egui::Ui, k: &str, v: String| {
                    ui.label(RichText::new(k).color(theme::text_dim()));
                    ui.label(v);
                    ui.end_row();
                };
                row(ui, "Target grid", format!("{c} × {r} samples at {sp} studs{}", if d.target.is_some() { " (current project)" } else { "" }));
                row(ui, "Terrain size", format!("{:.0} × {:.0} studs", c as f32 * sp, r as f32 * sp));
                let raster = c as f64 * r as f64 * 4.0 / 1e6;
                row(ui, "Memory", format!("{:.1} MB per raster, about {:.0} MB in the editor", raster, raster * 5.0));
                let (vx, vz) = ((c as f32 * sp / 4.0).round(), (r as f32 * sp / 4.0).round());
                row(ui, "Roblox footprint", format!("{vx} × {vz} voxel columns (4 studs){}", if vx > 4096.0 || vz > 4096.0 { " — above the 4096-pixel heightmap limit" } else { "" }));
                if let Some(p) = &d.preview {
                    let (lo, hi) = p.heights.min_max();
                    row(ui, "Elevation", format!("{lo:.3} … {hi:.3} studs (preview)"));
                    if let Some(q) = p.report.quantization_step {
                        row(ui, "Precision", format!("{q:.5} studs per source level"));
                    }
                }
            });
            if let Some(p) = &d.preview {
                for w in &p.report.warnings {
                    ui.label(RichText::new(w).small().color(theme::warn()));
                }
            }
        });
        ui.separator();
        ui.horizontal(|ui| {
            let valid = d.settings.as_ref().is_some_and(|s| s.validate(&src).is_ok()) && d.preview.is_some();
            let b = ui.add_enabled(valid && !d.committing && !app.jobs.busy(Kind::File), theme::primary_button(d.mode.confirm()));
            if b.clicked() {
                commit = true;
            }
            if ui.button("Cancel").clicked() {
                close = true;
            }
            if let Some(Err(e)) = d.settings.as_ref().map(|s| s.validate(&src)) {
                ui.label(RichText::new(e).color(theme::warn()));
            }
            ui.label(RichText::new("Nothing changes until you confirm.").small().color(theme::text_dim()));
        });
    });
    if decode {
        app.decode_import_raw(&mut d);
    }
    if commit {
        app.spawn_import_commit(&mut d);
    }
    if pro_blend {
        app.dialogs.allow(app.edition().check_feature(astraeus_core::Feature::HeightmapBlend));
    }
    if !close {
        app.import = Some(d);
    }
}

impl ImportDialog {
    /// Decoded, settings valid and the preview built: the confirm button is enabled.
    pub fn ready(&self) -> bool {
        let (Some(src), Some(s)) = (&self.src, &self.settings) else { return false };
        // The preview must have been rebuilt for the current settings.
        s.validate(src).is_ok() && self.preview.is_some() && !self.committing && self.last.as_ref().is_some_and(|l| &l.0 == s)
    }

    pub fn preview(&self) -> Option<&ImportResult> {
        self.preview.as_ref()
    }
}

impl EditorApp {
    /// What the confirm button does: runs the full import in the background; the result lands in `import_committed`.
    pub fn spawn_import_commit(&mut self, d: &mut ImportDialog) {
        let (Some(src), Some(s)) = (d.src.clone(), d.settings.clone()) else { return };
        let ed = self.edition();
        let allowed = match d.mode {
            ImportMode::NewProject => ed.check_size(s.columns, s.rows),
            ImportMode::Layer => ed.check_layers(self.doc.layers.len() + 1),
            ImportMode::ReplaceBase => Ok(()),
        };
        if !self.dialogs.allow(allowed) {
            return;
        }
        d.committing = true;
        let (mode, target, content, name) = (d.mode, d.target, d.layer_content, d.layer_name.clone());
        let ctx = self.ctx.clone();
        self.jobs.spawn(&ctx, Kind::File, "Importing heightmap", false, move |_| Outcome::ImportDone {
            mode,
            content,
            name,
            result: import::run(&src, &s, target, mode == ImportMode::Layer).map(|r| (r, serde_json::to_string(&s).unwrap_or_default())),
        });
    }

    fn decode_import_raw(&mut self, d: &mut ImportDialog) {
        self.decode_import(d);
    }
}
