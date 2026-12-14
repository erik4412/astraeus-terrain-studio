//! Vegetation panel: scatter layers (rules and seeds, never plants), species, masks, tier
//! preview and budget statistics, plus the GPU preview upload. Every edit goes through
//! `EditorApp::edit` / `live`, so undo and redo cover it. Placement runs the same §10 code that
//! WorldForger ports, on the inputs the package export writes (`PlaceInputs`).

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::Instant;

use astraeus_core::document::MaskCombine;
use astraeus_core::tiles::TiledRaster;
use astraeus_core::vegetation::hash::u01;
use astraeus_core::vegetation::place::{Placed, Staged, stage_all};
use astraeus_core::vegetation::presets::{GrassClump, Scene, Season, flowers, scene};
use astraeus_core::vegetation::*;
use astraeus_core::{Document, Material, SplineKind};
use astraeus_project::wfg_vegetation::{PlaceInputs, export_warnings};
use astraeus_render::vegetation::VegInstance;
use eframe::egui::{self, RichText};

use crate::app::EditorApp;
use crate::theme;

struct StageResult {
    layers: Vec<VegetationLayer>,
    inputs: Arc<PlaceInputs>,
    staged: Vec<Staged>,
    ms: f64,
}

/// Per-layer numbers for the panel.
#[derive(Clone, Default)]
pub struct LayerStats {
    pub per_tier: [usize; 3],
    pub current: usize,
    pub eligible: usize,
    pub before_budget: usize,
    pub budget_hit: bool,
    pub warnings: Vec<String>,
}

pub struct VegState {
    pub selected: Option<String>,
    pub tier: Tier,
    pub custom: f64,
    pub hidden: HashSet<String>,
    pub edit_mask: Option<String>,
    pub new_mask: String,
    pub combine: MaskCombine,
    pub preset: Scene,
    pub season: Season,
    pub clump: GrassClump,
    pub clump_tris: u32,
    pub hero_tris: u32,
    pub cell_warn: usize,
    pub preview_cap: usize,
    worker: Option<Receiver<StageResult>>,
    have: Option<(Vec<VegetationLayer>, u64)>,
    result: Option<StageResult>,
    placed: Vec<Placed>,
    pub stats: Vec<LayerStats>,
    pub totals: Totals,
    gpu_dirty: bool,
    mask_uploaded: Option<(String, u64)>,
    pub stage_ms: f64,
    pub finish_ms: f64,
    pub upload_ms: f64,
}

#[derive(Clone, Default)]
pub struct Totals {
    pub placements: usize,
    pub clumps: usize,
    pub heroes: usize,
    pub cells: usize,
    pub roblox_instances: usize,
    pub triangles: u64,
    pub max_overdraw: f64,
    pub dense: Vec<(String, usize)>,
    pub drawn: usize,
}

impl Default for VegState {
    fn default() -> Self {
        Self {
            selected: None,
            tier: Tier::Medium,
            custom: 0.3,
            hidden: HashSet::new(),
            edit_mask: None,
            new_mask: "forest".into(),
            combine: MaskCombine::Union,
            preset: Scene::Meadow,
            season: Season::Summer,
            clump: GrassClump::Meadow,
            clump_tris: 120,
            hero_tris: 1500,
            cell_warn: 1500,
            preview_cap: 400_000,
            worker: None,
            have: None,
            result: None,
            placed: vec![],
            stats: vec![],
            totals: Totals::default(),
            gpu_dirty: false,
            mask_uploaded: None,
            stage_ms: 0.0,
            finish_ms: 0.0,
            upload_ms: 0.0,
        }
    }
}

/// Adds the two layers the in-app self-test exports (meadow grass clumps and flowers).
#[allow(dead_code)] // wired into script.rs by A or the lead (see the wave-2 issues log)
pub fn add_self_test_layers(doc: &mut Document) {
    let (layers, _) = scene(Scene::Meadow, 20261123);
    doc.vegetation.extend(layers);
}

/// Called every frame before the viewport renders: restages when rules or terrain changed
/// (on a worker thread), finishes the current tier and uploads instances, heat and the mask.
pub fn prepare(app: &mut EditorApp) {
    let state = app.history.state_id();
    let stale = app.veg.have.as_ref().is_none_or(|(l, s)| *s != state || *l != app.doc.vegetation);
    if let Some(rx) = &app.veg.worker
        && let Ok(r) = rx.try_recv()
    {
        app.veg.worker = None;
        app.veg.stage_ms = r.ms;
        app.veg.result = Some(r);
        finish(app);
    }
    if stale && app.veg.worker.is_none() {
        let layers = app.doc.vegetation.clone();
        app.veg.have = Some((layers.clone(), state));
        if layers.is_empty() {
            app.veg.result = None;
            finish(app);
        } else {
            let inputs = Arc::new(PlaceInputs::from_doc(&app.doc, app.comp.heights(), &app.mats));
            let (tx, rx) = channel();
            app.veg.worker = Some(rx);
            let ctx = app.ctx.clone();
            std::thread::spawn(move || {
                let t = Instant::now();
                let staged = inputs.with_ctx(|c| stage_all(c, &layers));
                let _ = tx.send(StageResult { layers, inputs, staged, ms: t.elapsed().as_secs_f64() * 1000.0 });
                ctx.request_repaint();
            });
        }
    }
    let r = &mut app.renderer.vegetation;
    r.opts.grass_centre = [app.camera.target.x, app.camera.target.z];
    r.opts.grass_material = Material::Grass.index() as u32;
    if app.veg.gpu_dirty {
        app.veg.gpu_dirty = false;
        upload(app);
    }
    let want = app.renderer.vegetation.opts.mask.then(|| app.veg.edit_mask.clone()).flatten();
    if let Some(id) = want
        && app.veg.mask_uploaded.as_ref() != Some(&(id.clone(), state))
    {
        let s = app.doc.spec;
        let data = app.doc.veg_masks.get(&id).map_or_else(|| vec![0; s.sample_count()], |m| m.to_vec());
        app.renderer.vegetation.set_mask(&app.rs.device, &app.rs.queue, (s.columns, s.rows), &data);
        app.veg.mask_uploaded = Some((id, state));
    }
}

/// Step 11 and statistics for the current tier (cheap; runs on tier changes too).
fn finish(app: &mut EditorApp) {
    let t = Instant::now();
    let st = &mut app.veg;
    st.placed.clear();
    st.stats.clear();
    if let Some(r) = &st.result {
        let (placed, stats) = (&mut st.placed, &mut st.stats);
        let (tier, custom) = (st.tier, st.custom);
        r.inputs.with_ctx(|c| {
            for (l, s) in r.layers.iter().zip(&r.staged) {
                let f = l.tier_factor(if matches!(tier, Tier::Custom(_)) { Tier::Custom(custom) } else { tier });
                let p = s.finish(c, l, f);
                let per_tier = [Tier::Low, Tier::Medium, Tier::High].map(|t| s.finish(c, l, l.tier_factor(t)).total());
                stats.push(LayerStats { per_tier, current: p.total(), eligible: s.eligible, before_budget: p.before_budget, budget_hit: p.budget_hit, warnings: s.warnings.clone() });
                placed.push(p);
            }
        });
    }
    st.finish_ms = t.elapsed().as_secs_f64() * 1000.0;
    st.gpu_dirty = true;
}

fn upload(app: &mut EditorApp) {
    let t = Instant::now();
    let st = &mut app.veg;
    let oy = app.doc.spec.origin[1];
    let (fw, fl) = app.doc.spec.footprint();
    let (cc, cr) = ((fw as f64 / CELL).ceil() as usize, (fl as f64 / CELL).ceil() as usize);
    let mut counts = vec![0usize; cc * cr];
    let mut cover = vec![0.0f64; cc * cr];
    let (mut clumps, mut heroes) = (vec![], vec![]);
    let mut tot = Totals::default();
    let total: usize = st.placed.iter().map(Placed::total).sum();
    let keep_below = if total > st.preview_cap { st.preview_cap as f64 / total as f64 } else { 1.0 };
    if let Some(r) = &st.result {
        for (l, p) in r.layers.iter().zip(&st.placed) {
            if !l.enabled {
                continue;
            }
            tot.cells += p.cells.len();
            for q in p.cells.values().flatten() {
                let si = q.species as usize - 1;
                let sp = &l.species[si];
                let hero = l.species_category(si) == Category::Hero;
                let size = sp.placeholder_size.map(|v| (v * q.scale) as f32);
                let k = (q.cell.1 as usize * cc + q.cell.0 as usize).min(counts.len() - 1);
                counts[k] += 1;
                if hero {
                    tot.heroes += 1;
                } else {
                    tot.clumps += 1;
                    cover[k] += (size[0] * size[2]) as f64 / (CELL * CELL);
                }
                let h = u01(q.keep);
                if st.hidden.contains(&l.uuid) || (q.keep != 0 && h >= keep_below) {
                    continue;
                }
                let (yaw, ld, lean) = (q.yaw.to_radians() as f32, q.lean_dir.to_radians() as f32, q.lean.to_radians().tan() as f32);
                let inst = VegInstance {
                    pos: [q.x as f32, oy + q.y as f32, q.z as f32],
                    kind: hero as u32 as f32,
                    size,
                    hash: (h / keep_below) as f32,
                    dir: [yaw.cos(), yaw.sin()],
                    lean: [lean * ld.cos(), lean * ld.sin()],
                    color: [(sp.color[0] * q.shade) as f32, (sp.color[1] * q.shade) as f32, (sp.color[2] * q.shade) as f32, 1.0],
                };
                if hero { heroes.push(inst) } else { clumps.push(inst) }
            }
        }
    }
    tot.placements = tot.clumps + tot.heroes;
    let layer_folders = st.result.as_ref().map_or(0, |r| r.layers.iter().filter(|l| l.enabled).count());
    tot.roblox_instances = tot.placements + tot.cells + layer_folders;
    tot.triangles = tot.clumps as u64 * st.clump_tris as u64 + tot.heroes as u64 * st.hero_tris as u64;
    tot.max_overdraw = cover.iter().copied().fold(0.0, f64::max);
    let mut dense: Vec<(String, usize)> = counts.iter().enumerate().filter(|(_, n)| **n > st.cell_warn).map(|(k, n)| (cell_id((k % cc) as u32, (k / cc) as u32), *n)).collect();
    dense.sort_by(|a, b| b.1.cmp(&a.1));
    tot.dense = dense;
    let nc = clumps.len() as u32;
    clumps.extend(heroes);
    tot.drawn = clumps.len();
    let warn = st.cell_warn.max(1) as f64;
    let heat: Vec<u8> = counts
        .iter()
        .flat_map(|&n| {
            if n == 0 {
                return [0, 0, 0, 0];
            }
            let t = (n as f64 / warn).min(1.0);
            let (r, g) = if t < 0.5 { (t * 2.0, 1.0) } else { (1.0, 2.0 - t * 2.0) };
            [(r * 230.0) as u8, (g * 200.0) as u8, 40, if n > st.cell_warn { 170 } else { 110 }]
        })
        .collect();
    st.totals = tot;
    let s = app.doc.spec;
    let rv = &mut app.renderer.vegetation;
    rv.set_instances(&app.rs.device, &app.rs.queue, &clumps, nc);
    rv.set_heat(&app.rs.device, &app.rs.queue, (cc as u32, cr as u32), &heat, [s.origin[0], s.origin[2]]);
    st.upload_ms = t.elapsed().as_secs_f64() * 1000.0;
}

fn method_kinds() -> Vec<&'static str> {
    SplineKind::ALL.iter().map(|k| k.slug()).collect()
}

/// Optional bound editor: checkbox + value.
fn bound(ui: &mut egui::Ui, label: &str, v: &mut Option<f64>, default: f64, speed: f64, suffix: &str) -> bool {
    let mut on = v.is_some();
    let mut ch = false;
    ui.horizontal(|ui| {
        ch |= ui.checkbox(&mut on, label).changed();
        if on {
            let mut x = v.unwrap_or(default);
            ch |= ui.add(egui::DragValue::new(&mut x).speed(speed).suffix(suffix)).changed();
            *v = Some(x);
        } else {
            *v = None;
        }
    });
    ch
}

fn drag(ui: &mut egui::Ui, label: &str, v: &mut f64, lo: f64, hi: f64, speed: f64) -> bool {
    ui.label(label);
    let c = ui.add(egui::DragValue::new(v).range(lo..=hi).speed(speed).max_decimals(3)).changed();
    ui.end_row();
    c
}

fn pair(ui: &mut egui::Ui, label: &str, v: &mut [f64; 2], lo: f64, hi: f64, speed: f64) -> bool {
    ui.label(label);
    let mut c = false;
    ui.horizontal(|ui| {
        c |= ui.add(egui::DragValue::new(&mut v[0]).range(lo..=hi).speed(speed).max_decimals(3)).changed();
        ui.label("to");
        c |= ui.add(egui::DragValue::new(&mut v[1]).range(lo..=hi).speed(speed).max_decimals(3)).changed();
    });
    ui.end_row();
    if v[0] > v[1] {
        v.swap(0, 1);
    }
    c
}

/// The Vegetation section of the properties panel.
pub fn panel(app: &mut EditorApp, ui: &mut egui::Ui) {
    ui.label(
        RichText::new("Layers store rules and seeds; WorldForger generates the same placements. Native Roblox grass grows only where the terrain material is Grass (global Terrain.Decoration); use material rules for it. Mesh grass is a clump layer.")
            .small()
            .color(theme::text_dim()),
    );
    tier_and_stats(app, ui);
    ui.separator();
    layer_list(app, ui);
    clearings(app, ui);
    if let Some(i) = app.veg.selected.as_ref().and_then(|u| app.doc.vegetation.iter().position(|l| &l.uuid == u)) {
        ui.separator();
        layer_editor(app, ui, i);
    }
    ui.separator();
    masks(app, ui);
    ui.separator();
    preview_options(app, ui);
}

/// Automatic clearings (F101, Pro).
fn clearings(app: &mut EditorApp, ui: &mut egui::Ui) {
    let check = app.edition().check_feature(astraeus_core::Feature::AutoClearings);
    let id = egui::Id::unique("auto_clearing_margin");
    let mut margin = ui.ctx().data(|d| d.get_temp::<f64>(id)).unwrap_or(4.0);
    ui.horizontal(|ui| {
        let b = ui.add_enabled(!app.doc.vegetation.is_empty(), egui::Button::new(theme::pro("Automatic clearings", check.is_err())));
        if b.on_hover_text("Every plant layer keeps this distance from road and path edges and skips building pads and painted paths (Shape › Building pad, Roads › Path painter). Undoable.").clicked() && app.dialogs.allow(check) {
            let mut n = 0;
            app.edit("Automatic clearings", |d| n = d.auto_clearings(margin));
            app.notify(format!("Clearings set on {n} plant layer(s)."), false);
        }
        ui.label("margin");
        ui.add(egui::DragValue::new(&mut margin).range(0.0..=256.0).speed(0.25).suffix(" studs"));
    });
    ui.ctx().data_mut(|d| d.insert_temp(id, margin));
}

fn tier_and_stats(app: &mut EditorApp, ui: &mut egui::Ui) {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label("Preview tier");
        for t in [Tier::Low, Tier::Medium, Tier::High, Tier::Custom(0.0)] {
            let on = std::mem::discriminant(&app.veg.tier) == std::mem::discriminant(&t);
            if ui.selectable_label(on, t.label()).clicked() {
                app.veg.tier = t;
                changed = true;
            }
        }
        if matches!(app.veg.tier, Tier::Custom(_)) {
            changed |= ui.add(egui::DragValue::new(&mut app.veg.custom).range(0.0..=1.0).speed(0.01)).changed();
        }
    });
    if changed {
        finish(app);
    }
    let busy = app.veg.worker.is_some();
    let t = &app.veg.totals;
    egui::Grid::new("veg_totals").num_columns(2).min_col_width(theme::LABEL_W).spacing([8.0, 2.0]).show(ui, |ui| {
        let row = |ui: &mut egui::Ui, k: &str, v: String| {
            ui.label(RichText::new(k).color(theme::text_dim()));
            ui.add(egui::Label::new(v).wrap());
            ui.end_row();
        };
        row(ui, "Placements", format!("{} ({} clump, {} hero){}", t.placements, t.clumps, t.heroes, if busy { " · updating…" } else { "" }));
        row(ui, "Roblox instances (est.)", format!("{} (parts + {} cell folders + layer folders)", t.roblox_instances, t.cells));
        row(ui, "Triangles (est.)", format!("{:.2} M", t.triangles as f64 / 1e6));
        let risk = if t.max_overdraw >= 3.0 { "high" } else if t.max_overdraw >= 1.0 { "medium" } else { "low" };
        row(ui, "Transparent overdraw", format!("{risk} (densest cell covered {:.1}× by clumps)", t.max_overdraw));
        row(ui, "Preview", format!("{} GPU proxies{}", t.drawn, if t.drawn < t.placements { " (thinned to the preview cap)" } else { "" }));
        row(ui, "Timing", format!("stage {:.0} ms · tier {:.0} ms · upload {:.0} ms", app.veg.stage_ms, app.veg.finish_ms, app.veg.upload_ms));
    });
    if !t.dense.is_empty() {
        let list: Vec<String> = t.dense.iter().take(5).map(|(c, n)| format!("{c} ({n})")).collect();
        ui.label(RichText::new(format!("{} cell(s) above {} instances: {}", t.dense.len(), app.veg.cell_warn, list.join(", "))).color(theme::warn()));
    }
    let budget: u64 = app.doc.vegetation.iter().map(|l| l.budget as u64).sum();
    if budget > MAX_BUDGET_PACKAGE {
        ui.label(RichText::new(format!("Budgets sum to {budget}; the package limit is {MAX_BUDGET_PACKAGE}.")).color(theme::warn()));
    }
    for w in export_warnings(&app.doc) {
        ui.label(RichText::new(w).small().color(theme::warn()));
    }
}

fn layer_list(app: &mut EditorApp, ui: &mut egui::Ui) {
    ui.horizontal_wrapped(|ui| {
        if ui.button("Add layer").clicked() {
            let l = VegetationLayer::new("Vegetation", app.doc.vegetation.len() as u32 + 1);
            app.veg.selected = Some(l.uuid.clone());
            app.edit("Add vegetation layer", |d| d.vegetation.push(l));
        }
        egui::ComboBox::from_id_salt("veg_preset").selected_text(app.veg.preset.label()).show_ui(ui, |ui| {
            for s in Scene::ALL {
                ui.selectable_value(&mut app.veg.preset, s, s.label());
            }
        });
        // F102 (Pro): shareable prop sets.
        let check = app.edition().check_feature(astraeus_core::Feature::PropSets);
        ui.menu_button(theme::pro("Prop sets", check.is_err()), |ui| {
            if ui.button("Load prop set…").on_hover_text("Adds the layers of an .astprops file (checked; undoable)").clicked() && app.dialogs.allow(check) {
                app.spawn_prop_set_file(None);
                ui.close();
            }
            let sel: Vec<_> = app.veg.selected.as_ref().and_then(|u| app.doc.vegetation.iter().find(|l| &l.uuid == u)).cloned().into_iter().collect();
            if ui.add_enabled(!sel.is_empty(), egui::Button::new("Save selected layer…")).clicked() && app.dialogs.allow(check) {
                let name = sel[0].name.clone();
                app.spawn_prop_set_file(Some(astraeus_core::vegetation::PropSet::new(&name, sel)));
                ui.close();
            }
            let all: Vec<_> = app.doc.vegetation.iter().take(astraeus_core::vegetation::MAX_PROP_SET_LAYERS).cloned().collect();
            if ui.add_enabled(!all.is_empty(), egui::Button::new("Save all layers…")).on_hover_text("Up to 16 layers").clicked() && app.dialogs.allow(check) {
                app.spawn_prop_set_file(Some(astraeus_core::vegetation::PropSet::new("Prop set", all)));
                ui.close();
            }
        });
        if ui.button("Add preset").on_hover_text("Adds the layers of this QA scene; masks it needs are created empty").clicked() {
            let (layers, masks) = scene(app.veg.preset, app.history.state_id() as u32 ^ 0x5EED);
            app.veg.selected = layers.first().map(|l| l.uuid.clone());
            let s = app.doc.spec;
            app.edit(&format!("Add {} vegetation", app.veg.preset.label()), |d| {
                for m in masks {
                    d.veg_masks.entry(m.to_string()).or_insert_with(|| TiledRaster::new(s.columns, s.rows, 0));
                }
                d.vegetation.extend(layers);
            });
        }
    });
    let order = sort_order(&app.doc.vegetation);
    let mut action: Option<(&str, usize)> = None;
    for &i in &order {
        let l = &app.doc.vegetation[i];
        let st = app.veg.stats.get(i);
        ui.horizontal(|ui| {
            let mut en = l.enabled;
            if ui.checkbox(&mut en, "").on_hover_text("Enabled (disabled layers are exported but generate nothing)").changed() {
                action = Some(("toggle", i));
            }
            let sel = app.veg.selected.as_ref() == Some(&l.uuid);
            let valid = l.validate().is_ok();
            let name = RichText::new(format!("{} · {}", l.name, l.placement.method.label())).color(if valid { theme::text() } else { theme::warn() });
            if ui.selectable_label(sel, name).clicked() {
                app.veg.selected = Some(l.uuid.clone());
            }
            if let Some(s) = st {
                ui.label(RichText::new(format!("{}{}", s.current, if s.budget_hit { " (budget)" } else { "" })).small().color(theme::text_dim()));
            }
            let mut vis = !app.veg.hidden.contains(&l.uuid);
            if ui.checkbox(&mut vis, "show").on_hover_text("Preview only").changed() {
                if vis { app.veg.hidden.remove(&l.uuid) } else { app.veg.hidden.insert(l.uuid.clone()) };
                app.veg.gpu_dirty = true;
            }
        });
    }
    if let Some(("toggle", i)) = action {
        app.edit("Toggle vegetation layer", |d| d.vegetation[i].enabled = !d.vegetation[i].enabled);
    }
}

fn layer_editor(app: &mut EditorApp, ui: &mut egui::Ui, i: usize) {
    let mut l = app.doc.vegetation[i].clone();
    let others: Vec<(String, String, (i32, String))> = app.doc.vegetation.iter().filter(|o| o.uuid != l.uuid).map(|o| (o.uuid.clone(), o.name.clone(), (o.priority, o.uuid.clone()))).collect();
    let masks: Vec<String> = app.doc.veg_masks.keys().cloned().collect();
    let (mut ch, mut discrete) = (false, false);
    let mut remove = false;
    let mut duplicate = false;
    ui.horizontal(|ui| {
        ui.heading("Layer");
        remove = ui.button("Delete").clicked();
        duplicate = ui.button("Duplicate").clicked();
        if ui.button("Reseed").clicked() {
            l.seed = astraeus_core::vegetation::hash::mix(l.seed, 0x9E37_79B9);
            ch = true;
            discrete = true;
        }
    });
    if let Err(e) = l.validate() {
        ui.label(RichText::new(format!("Not exportable: {e}")).color(theme::warn()));
    }
    if let Some(s) = app.veg.stats.get(i) {
        ui.label(RichText::new(format!("LOW {} · MEDIUM {} · HIGH {} · eligible {} · before budget {} / budget {}", s.per_tier[0], s.per_tier[1], s.per_tier[2], s.eligible, s.before_budget, l.budget)).small().color(theme::text_dim()));
        for w in &s.warnings {
            ui.label(RichText::new(w).small().color(theme::warn()));
        }
    }
    egui::Grid::new("veg_layer").num_columns(2).min_col_width(theme::LABEL_W).spacing([8.0, 4.0]).show(ui, |ui| {
        ui.label("Name");
        ch |= ui.text_edit_singleline(&mut l.name).changed();
        ui.end_row();
        ui.label("Seed");
        ch |= ui.add(egui::DragValue::new(&mut l.seed)).changed();
        ui.end_row();
        ui.label("Priority");
        ch |= ui.add(egui::DragValue::new(&mut l.priority).range(-1000..=1000)).on_hover_text("Generation order (ascending); avoid_layers may only name earlier layers").changed();
        ui.end_row();
        ui.label("Category");
        egui::ComboBox::from_id_salt("veg_cat").selected_text(format!("{:?}", l.category)).show_ui(ui, |ui| {
            for c in [Category::Clump, Category::Hero] {
                if ui.selectable_value(&mut l.category, c, format!("{c:?}")).changed() {
                    ch = true;
                    discrete = true;
                }
            }
        });
        ui.end_row();
        ui.label("Method");
        egui::ComboBox::from_id_salt("veg_method").selected_text(l.placement.method.label()).show_ui(ui, |ui| {
            for m in Method::ALL {
                if ui.selectable_value(&mut l.placement.method, m, m.label()).changed() {
                    ch = true;
                    discrete = true;
                }
            }
        });
        ui.end_row();
        let p = &mut l.placement;
        ch |= drag(ui, "Density / 1000 stud²", &mut p.density, 0.0, 1000.0, 0.1);
        ch |= drag(ui, "Min spacing", &mut p.min_spacing, 0.0, 32.0, 0.05);
        ch |= drag(ui, "Jitter", &mut p.jitter, 0.0, 1.0, 0.01);
        ui.label("Budget");
        ch |= ui.add(egui::DragValue::new(&mut l.budget).range(0..=MAX_BUDGET_LAYER).speed(50)).changed();
        ui.end_row();
    });
    let p = &mut l.placement;
    match p.method {
        Method::Clusters => {
            egui::Grid::new("veg_clusters").num_columns(2).min_col_width(theme::LABEL_W).show(ui, |ui| {
                ch |= drag(ui, "Cluster radius", &mut p.clusters.radius, 1.0, 32.0, 0.1);
                ch |= drag(ui, "Plants per cluster", &mut p.clusters.size, 1.0, 64.0, 0.1);
            });
        }
        Method::Patches => {
            egui::Grid::new("veg_patches").num_columns(2).min_col_width(theme::LABEL_W).show(ui, |ui| {
                ch |= drag(ui, "Patch size", &mut p.patches.size, 8.0, 1024.0, 1.0);
                ch |= drag(ui, "Coverage", &mut p.patches.coverage, 0.0, 1.0, 0.01);
                ch |= drag(ui, "Softness (falloff)", &mut p.patches.softness, 0.0, 1.0, 0.01);
            });
        }
        Method::AlongSpline | Method::Riverbank => {
            let a = &mut p.along_spline;
            if p.method == Method::AlongSpline {
                ui.horizontal_wrapped(|ui| {
                    ui.label("Spline kinds");
                    for k in method_kinds() {
                        let mut on = a.kinds.iter().any(|x| x == k);
                        if ui.checkbox(&mut on, k).changed() {
                            a.kinds.retain(|x| x != k);
                            if on {
                                a.kinds.push(k.into());
                            }
                            ch = true;
                            discrete = true;
                        }
                    }
                });
            }
            egui::Grid::new("veg_along").num_columns(2).min_col_width(theme::LABEL_W).show(ui, |ui| {
                ch |= pair(ui, "Offset from edge", &mut a.offset, 0.0, 64.0, 0.1);
                ui.label("Sides");
                egui::ComboBox::from_id_salt("veg_sides").selected_text(format!("{:?}", a.sides)).show_ui(ui, |ui| {
                    for s in [Sides::Both, Sides::Left, Sides::Right] {
                        if ui.selectable_value(&mut a.sides, s, format!("{s:?}")).changed() {
                            ch = true;
                            discrete = true;
                        }
                    }
                });
                ui.end_row();
            });
        }
        Method::Shoreline => {
            egui::Grid::new("veg_shore").num_columns(2).min_col_width(theme::LABEL_W).show(ui, |ui| {
                ch |= drag(ui, "Shore band", &mut p.shoreline.band, 0.0, 256.0, 0.1);
                ch |= drag(ui, "Max above water", &mut p.shoreline.max_above, 0.0, 256.0, 0.1);
            });
        }
        Method::Manual => {
            ui.label(RichText::new("Only manual instances are generated.").small().color(theme::text_dim()));
        }
        _ => {}
    }
    theme::collapsing(format!("Species ({})", l.species.len())).id_salt("veg_species").default_open(true).show(ui, |ui| {
        let mut del = None;
        for (k, s) in l.species.iter_mut().enumerate() {
            ui.push_id(k, |ui| {
                ui.horizontal(|ui| {
                    ch |= ui.add(egui::TextEdit::singleline(&mut s.name).desired_width(90.0)).changed();
                    ui.label("w");
                    ch |= ui.add(egui::DragValue::new(&mut s.weight).range(0.01..=1000.0).speed(0.05)).changed();
                    let mut c = s.color.map(|v| v as f32);
                    if ui.color_edit_button_rgb(&mut c).changed() {
                        s.color = c.map(|v| v as f64);
                        ch = true;
                    }
                    let cat = s.category.map_or("inherit".to_string(), |c| format!("{c:?}"));
                    egui::ComboBox::from_id_salt("cat").selected_text(cat).width(70.0).show_ui(ui, |ui| {
                        for c in [None, Some(Category::Clump), Some(Category::Hero)] {
                            if ui.selectable_value(&mut s.category, c, c.map_or("inherit".into(), |c| format!("{c:?}"))).changed() {
                                ch = true;
                                discrete = true;
                            }
                        }
                    });
                    if ui.small_button("✖").on_hover_text("Delete").clicked() {
                        del = Some(k);
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("scale");
                    ch |= ui.add(egui::DragValue::new(&mut s.scale[0]).range(0.05..=20.0).speed(0.01)).changed();
                    ch |= ui.add(egui::DragValue::new(&mut s.scale[1]).range(0.05..=20.0).speed(0.01)).changed();
                    ui.label("size");
                    for v in &mut s.placeholder_size {
                        ch |= ui.add(egui::DragValue::new(v).range(0.05..=2048.0).speed(0.05)).changed();
                    }
                });
                ui.horizontal(|ui| {
                    for (label, id) in [("near id", &mut s.roblox_asset_id), ("far id", &mut s.far_asset_id)] {
                        ui.label(label);
                        let mut t = id.clone().unwrap_or_default();
                        let ok = t.is_empty() || valid_asset_id(&t);
                        if ui.add(egui::TextEdit::singleline(&mut t).desired_width(100.0).text_color(if ok { theme::text() } else { theme::warn() })).changed() {
                            *id = (!t.is_empty()).then_some(t);
                            ch = true;
                        }
                    }
                });
            });
        }
        if let Some(k) = del {
            l.species.remove(k);
            ch = true;
            discrete = true;
        }
        ui.horizontal(|ui| {
            if ui.button("Add species").clicked() {
                l.species.push(Species::new("Plant", 1.0, [0.8, 1.2], [1.0, 2.0, 1.0], [0.3, 0.55, 0.2]));
                ch = true;
                discrete = true;
            }
            egui::ComboBox::from_id_salt("veg_clump").selected_text(app.veg.clump.label()).show_ui(ui, |ui| {
                for c in GrassClump::ALL {
                    ui.selectable_value(&mut app.veg.clump, c, c.label());
                }
            });
            if ui.button("Add grass clump").on_hover_text("Mesh grass instances (not native grass)").clicked() {
                l.species.push(app.veg.clump.species());
                ch = true;
                discrete = true;
            }
        });
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("veg_season").selected_text(app.veg.season.label()).show_ui(ui, |ui| {
                for s in Season::ALL {
                    ui.selectable_value(&mut app.veg.season, s, s.label());
                }
            });
            if ui.button("Use seasonal flowers").on_hover_text("Replaces the species with weighted flower species and colours for the season").clicked() {
                l.species = flowers(app.veg.season);
                ch = true;
                discrete = true;
            }
        });
    });
    theme::collapsing("Transform and colour").id_salt("veg_tf").show(ui, |ui| {
        egui::Grid::new("veg_tf_g").num_columns(2).min_col_width(theme::LABEL_W).show(ui, |ui| {
            ch |= pair(ui, "Yaw °", &mut l.transform.yaw, 0.0, 360.0, 1.0);
            ch |= pair(ui, "Lean °", &mut l.transform.lean_deg, 0.0, 45.0, 0.2);
            ch |= drag(ui, "Sink", &mut l.transform.sink, 0.0, 4.0, 0.01);
            ch |= drag(ui, "Colour variation", &mut l.color.variation, 0.0, 1.0, 0.01);
            ui.label("Cast shadow");
            egui::ComboBox::from_id_salt("veg_shadow").selected_text(format!("{:?}", l.export.cast_shadow)).show_ui(ui, |ui| {
                for c in [CastShadow::Auto, CastShadow::On, CastShadow::Off] {
                    if ui.selectable_value(&mut l.export.cast_shadow, c, format!("{c:?}")).changed() {
                        ch = true;
                        discrete = true;
                    }
                }
            });
            ui.end_row();
        });
    });
    theme::collapsing("Rules").id_salt("veg_rules").show(ui, |ui| {
        let r = &mut l.rules;
        ch |= bound(ui, "Min elevation", &mut r.elevation[0], 0.0, 0.5, " studs");
        ch |= bound(ui, "Max elevation", &mut r.elevation[1], 100.0, 0.5, " studs");
        ch |= bound(ui, "Min slope", &mut r.slope_deg[0], 0.0, 0.2, "°");
        ch |= bound(ui, "Max slope", &mut r.slope_deg[1], 35.0, 0.2, "°");
        ch |= ui.checkbox(&mut r.underwater, "Allow underwater").changed();
        for (label, list) in [("Allowed materials (none = any)", &mut r.materials.allow), ("Denied materials", &mut r.materials.deny)] {
            theme::collapsing(format!("{label}: {}", if list.is_empty() { "-".into() } else { list.join(", ") })).id_salt(label).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for m in Material::ALL {
                        let n = m.enum_name();
                        let mut on = list.iter().any(|x| x == n);
                        if ui.checkbox(&mut on, n).changed() {
                            list.retain(|x| x != n);
                            if on {
                                list.push(n.into());
                            }
                            ch = true;
                            discrete = true;
                        }
                    }
                });
            });
        }
        ui.label("Masks");
        for (label, list) in [("require", &mut r.masks.require), ("exclude", &mut r.masks.exclude)] {
            let mut del = None;
            for (k, m) in list.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(format!("{label} {}", m.payload));
                    ui.label("≥");
                    ch |= ui.add(egui::DragValue::new(&mut m.threshold).range(0.0..=1.0).speed(0.01)).changed();
                    if ui.small_button("✖").on_hover_text("Delete").clicked() {
                        del = Some(k);
                    }
                });
            }
            if let Some(k) = del {
                list.remove(k);
                ch = true;
                discrete = true;
            }
            ui.horizontal(|ui| {
                ui.menu_button(format!("Add {label} mask"), |ui| {
                    for id in &masks {
                        if ui.button(id).clicked() {
                            list.push(MaskRef { payload: id.clone(), threshold: 0.5 });
                            ch = true;
                            discrete = true;
                            ui.close();
                        }
                    }
                    if masks.is_empty() {
                        ui.label("Create a mask below first");
                    }
                });
            });
        }
        ui.horizontal(|ui| {
            ui.label("Painted density");
            let cur = r.masks.density.clone().unwrap_or_else(|| "none".into());
            egui::ComboBox::from_id_salt("veg_density_mask").selected_text(cur).show_ui(ui, |ui| {
                for v in std::iter::once(None).chain(masks.iter().cloned().map(Some)) {
                    let t = v.clone().unwrap_or_else(|| "none".into());
                    if ui.selectable_value(&mut r.masks.density, v, t).changed() {
                        ch = true;
                        discrete = true;
                    }
                }
            });
        });
        ui.label("Distance to splines (density falloff with fade)");
        let mut del = None;
        for (k, d) in r.distance.iter_mut().enumerate() {
            ui.push_id(("dist", k), |ui| {
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt("t").selected_text(d.target.clone()).width(70.0).show_ui(ui, |ui| {
                        for kd in method_kinds() {
                            if ui.selectable_value(&mut d.target, kd.to_string(), kd).changed() {
                                ch = true;
                                discrete = true;
                            }
                        }
                    });
                    if ui.selectable_label(d.measure == Measure::Edge, "edge").clicked() {
                        d.measure = if d.measure == Measure::Edge { Measure::Centre } else { Measure::Edge };
                        ch = true;
                        discrete = true;
                    }
                    if ui.small_button("✖").on_hover_text("Delete").clicked() {
                        del = Some(k);
                    }
                });
                ch |= bound(ui, "min", &mut d.min, 3.0, 0.1, " studs");
                ch |= bound(ui, "max", &mut d.max, 40.0, 0.1, " studs");
                ui.horizontal(|ui| {
                    ui.label("fade");
                    ch |= ui.add(egui::DragValue::new(&mut d.fade).range(0.0..=256.0).speed(0.1)).changed();
                });
            });
        }
        if let Some(k) = del {
            r.distance.remove(k);
            ch = true;
            discrete = true;
        }
        if ui.button("Add distance rule").clicked() && r.distance.len() < MAX_DISTANCE_RULES {
            r.distance.push(DistanceRule { target: "road".into(), splines: None, measure: Measure::Edge, min: Some(3.0), max: None, fade: 3.0 });
            ch = true;
            discrete = true;
        }
        ui.label("Avoid other layers");
        let me = (l.priority, l.uuid.clone());
        let mut del = None;
        for (k, a) in r.avoid_layers.iter_mut().enumerate() {
            let name = others.iter().find(|o| o.0 == a.layer).map_or("(missing)".to_string(), |o| o.1.clone());
            ui.horizontal(|ui| {
                ui.label(name);
                ch |= ui.add(egui::DragValue::new(&mut a.distance).range(0.0..=32.0).speed(0.05).suffix(" studs")).changed();
                if ui.small_button("✖").on_hover_text("Delete").clicked() {
                    del = Some(k);
                }
            });
        }
        if let Some(k) = del {
            r.avoid_layers.remove(k);
            ch = true;
            discrete = true;
        }
        ui.menu_button("Avoid layer…", |ui| {
            for (u, n, key) in &others {
                let earlier = (key.0, key.1.as_bytes()) < (me.0, me.1.as_bytes());
                if ui.add_enabled(earlier, egui::Button::new(n)).on_disabled_hover_text("Only layers that generate earlier (priority, then id) can be avoided").clicked() {
                    r.avoid_layers.push(AvoidLayer { layer: u.clone(), distance: 2.0 });
                    ch = true;
                    discrete = true;
                    ui.close();
                }
            }
        });
    });
    theme::collapsing("Tiers, cells and manual instances").id_salt("veg_tiers").show(ui, |ui| {
        egui::Grid::new("veg_tier_g").num_columns(2).min_col_width(theme::LABEL_W).show(ui, |ui| {
            ch |= drag(ui, "LOW factor", &mut l.tiers.low, 0.0, 1.0, 0.01);
            ch |= drag(ui, "MEDIUM factor", &mut l.tiers.medium, 0.0, 1.0, 0.01);
            ch |= drag(ui, "HIGH factor", &mut l.tiers.high, 0.0, 1.0, 0.01);
        });
        if l.tiers.low > l.tiers.medium || l.tiers.medium > l.tiers.high {
            ui.label(RichText::new("Lower tiers are subsets of higher ones only when LOW ≤ MEDIUM ≤ HIGH.").small().color(theme::warn()));
        }
        let o = app.doc.spec.origin;
        let (tx, tz) = (app.camera.target.x as f64, app.camera.target.z as f64);
        let cell = (((tx - o[0] as f64) / CELL).floor().max(0.0) as u32, ((tz - o[2] as f64) / CELL).floor().max(0.0) as u32);
        let cid = cell_id(cell.0, cell.1);
        ui.label(format!("Locked cells: {}", if l.locked_cells.is_empty() { "none".into() } else { l.locked_cells.join(", ") }));
        ui.horizontal(|ui| {
            let locked = l.locked_cells.contains(&cid);
            if ui.button(if locked { format!("Unlock {cid}") } else { format!("Lock {cid}") }).on_hover_text("The cell under the view centre: generates no rule placements").clicked() {
                if locked { l.locked_cells.retain(|c| c != &cid) } else { l.locked_cells.push(cid.clone()) }
                ch = true;
                discrete = true;
            }
            if ui.button("Add manual instance at view centre").clicked() && !l.species.is_empty() {
                l.manual_instances.push(ManualInstance { cell: cid.clone(), x: tx, z: tz, species: 1, yaw: 0.0, scale: 1.0, lean_deg: 0.0, lean_dir: 0.0 });
                ch = true;
                discrete = true;
            }
        });
        if !l.manual_instances.is_empty() {
            ui.horizontal(|ui| {
                ui.label(format!("{} manual instance(s)", l.manual_instances.len()));
                if ui.small_button("Remove last").clicked() {
                    l.manual_instances.pop();
                    ch = true;
                    discrete = true;
                }
            });
        }
    });
    let uuid = l.uuid.clone();
    if remove {
        app.veg.selected = None;
        app.edit("Delete vegetation layer", |d| d.vegetation.retain(|x| x.uuid != uuid));
    } else if duplicate {
        let mut c = l.clone();
        c.uuid = astraeus_core::spline::new_uuid();
        c.name = format!("{} copy", c.name);
        app.veg.selected = Some(c.uuid.clone());
        app.edit("Duplicate vegetation layer", |d| d.vegetation.push(c));
    } else if ch {
        // Derived fields only; the name is cleaned at export so typing is not disturbed.
        let name = std::mem::take(&mut l.name);
        l.normalize();
        l.name = name;
        if discrete {
            app.edit("Edit vegetation layer", |d| d.vegetation[i] = l);
        } else {
            app.live("Edit vegetation layer", |d| d.vegetation[i] = l);
        }
    }
}

fn masks(app: &mut EditorApp, ui: &mut egui::Ui) {
    theme::section_label(ui, "Masks");
    ui.label(RichText::new("Paint with the Select brush or rectangle, then copy the selection into a mask. Mask to selection loads a mask for editing.").small().color(theme::text_dim()));
    let ids: Vec<String> = app.doc.veg_masks.keys().cloned().collect();
    let mut del = None;
    for id in &ids {
        ui.horizontal(|ui| {
            let sel = app.veg.edit_mask.as_ref() == Some(id);
            if ui.selectable_label(sel, id).clicked() {
                app.veg.edit_mask = Some(id.clone());
                app.renderer.vegetation.opts.mask = true;
            }
            let users = app.doc.vegetation.iter().filter(|l| l.mask_refs().contains(id)).count();
            ui.label(RichText::new(format!("{users} layer(s)")).small().color(theme::text_dim()));
            if ui.small_button("✖").on_hover_text("Delete mask").clicked() {
                del = Some(id.clone());
            }
        });
    }
    if let Some(id) = del {
        if app.veg.edit_mask.as_ref() == Some(&id) {
            app.veg.edit_mask = None;
        }
        app.edit("Delete vegetation mask", |d| {
            d.veg_masks.remove(&id);
        });
    }
    ui.horizontal(|ui| {
        ui.label("mask.");
        ui.add(egui::TextEdit::singleline(&mut app.veg.new_mask).desired_width(90.0));
        let id = format!("mask.{}", app.veg.new_mask);
        let ok = valid_mask_payload(&id) && !app.doc.veg_masks.contains_key(&id) && app.doc.veg_masks.len() < MAX_MASKS;
        if ui.add_enabled(ok, egui::Button::new("Create")).on_disabled_hover_text("a-z, 0-9, _ and -, at most 48 characters, unique, at most 32 masks").clicked() {
            let s = app.doc.spec;
            app.veg.edit_mask = Some(id.clone());
            app.edit("Create vegetation mask", |d| {
                d.veg_masks.insert(id, TiledRaster::new(s.columns, s.rows, 0));
            });
        }
    });
    let Some(id) = app.veg.edit_mask.clone().filter(|id| app.doc.veg_masks.contains_key(id)) else { return };
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt("veg_combine").selected_text(app.veg.combine.label()).show_ui(ui, |ui| {
            for c in MaskCombine::ALL {
                ui.selectable_value(&mut app.veg.combine, c, c.label());
            }
        });
        let active = app.doc.selection_active;
        if ui.add_enabled(active, egui::Button::new("Selection to mask")).on_disabled_hover_text("Make a selection first").clicked() {
            let comb = app.veg.combine;
            app.edit("Selection to vegetation mask", |d| {
                let sel = d.selection.clone();
                let full = d.spec.full_rect();
                if let Some(m) = d.veg_masks.get_mut(&id) {
                    m.update_rect(full, |i, j, v| *v = (comb.apply(*v as f32 / 255.0, sel.get(i, j)) * 255.0).round() as u8);
                }
            });
        }
        if ui.button("Mask to selection").clicked() {
            app.edit("Vegetation mask to selection", |d| {
                let m = d.veg_masks[&id].clone();
                let full = d.spec.full_rect();
                d.selection.update_rect(full, |i, j, v| *v = m.get(i, j) as f32 / 255.0);
                d.selection_active = true;
            });
        }
        if ui.button("Clear").clicked() {
            app.edit("Clear vegetation mask", |d| {
                if let Some(m) = d.veg_masks.get_mut(&id) {
                    m.fill(0);
                }
            });
        }
    });
}

fn preview_options(app: &mut EditorApp, ui: &mut egui::Ui) {
    let o = &mut app.renderer.vegetation.opts;
    theme::section_label(ui, "Preview");
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut o.instances, "Proxies");
        ui.checkbox(&mut o.heat, "Density heatmap");
        ui.checkbox(&mut o.cells, "Cell boundaries");
        ui.checkbox(&mut o.mask, "Selected mask");
    });
    let mut grass = o.native_grass.is_some();
    if ui.checkbox(&mut grass, "Native Roblox grass (Grass material only)").on_hover_text("Roblox draws animated grass only on the Grass terrain material, and only with Terrain.Decoration on; GrassLength is global").changed() {
        o.native_grass = grass.then_some(2.0);
    }
    if let Some(h) = o.native_grass.as_mut() {
        ui.horizontal(|ui| {
            ui.label("Blade height");
            ui.add(egui::DragValue::new(h).range(0.3..=3.0).speed(0.02).suffix(" studs"));
        });
    }
    egui::Grid::new("veg_lod").num_columns(2).min_col_width(theme::LABEL_W).show(ui, |ui| {
        ui.label("Near (all clumps)");
        ui.add(egui::DragValue::new(&mut o.near).range(10.0..=5000.0).speed(2.0).suffix(" studs"));
        ui.end_row();
        ui.label("Medium keeps");
        ui.add(egui::DragValue::new(&mut o.mid_keep).range(0.0..=1.0).speed(0.01));
        ui.end_row();
        ui.label("Far (no clumps)");
        ui.add(egui::DragValue::new(&mut o.far).range(10.0..=10000.0).speed(2.0).suffix(" studs"));
        ui.end_row();
        ui.label("Hero distance");
        ui.add(egui::DragValue::new(&mut o.hero_far).range(10.0..=20000.0).speed(5.0).suffix(" studs"));
        ui.end_row();
    });
    let st = &mut app.veg;
    let mut redo = false;
    egui::Grid::new("veg_est").num_columns(2).min_col_width(theme::LABEL_W).show(ui, |ui| {
        ui.label("Triangles per clump / hero");
        ui.horizontal(|ui| {
            redo |= ui.add(egui::DragValue::new(&mut st.clump_tris).range(2..=100_000)).changed();
            redo |= ui.add(egui::DragValue::new(&mut st.hero_tris).range(2..=1_000_000)).changed();
        });
        ui.end_row();
        ui.label("Dense cell warning");
        redo |= ui.add(egui::DragValue::new(&mut st.cell_warn).range(10..=100_000)).changed();
        ui.end_row();
        ui.label("Preview cap");
        redo |= ui.add(egui::DragValue::new(&mut st.preview_cap).range(1000..=2_000_000).speed(1000)).changed();
        ui.end_row();
    });
    st.gpu_dirty |= redo;
}

#[cfg(test)]
mod tests {
    #[test]
    fn self_test_layers_export() {
        let mut d = astraeus_core::Document::from_base(&astraeus_core::Heightfield::flat(astraeus_core::TerrainSpec::from_footprint(256.0, 192.0, 4.0).unwrap(), 5.0).unwrap());
        super::add_self_test_layers(&mut d);
        assert!(d.vegetation.len() >= 2);
        let c = d.composite();
        let mut m = vec![];
        d.resolve_materials(&c, d.spec.full_rect(), &mut m);
        let p = astraeus_project::wfg::plan(&d, "t", &c, &m);
        assert_eq!(p.manifest.components.iter().filter(|c| c["type"] == "vegetation.scatter").count(), d.vegetation.len());
    }
}
