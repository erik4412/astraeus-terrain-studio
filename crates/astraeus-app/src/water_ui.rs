//! Water panel (ocean, lakes, waterfalls, Roblox water and grass settings) and the cached
//! Roblox water preview mesh (schema 1.2 §8.2). Every change is one undo step through
//! `EditorApp::edit` / `live`.

use std::hash::{Hash, Hasher};

use astraeus_core::Material;
use astraeus_core::water::{self, Lake, LakeKind, Ocean, OceanCoverage, RobloxSettings, Waterfall};
use astraeus_render::ColorVertex;
use eframe::egui::{self, RichText};

use crate::app::EditorApp;
use crate::theme;

/// Preview cache contents beyond the triangles: filled samples per lake and ocean samples.
#[derive(Clone, Default)]
pub struct WaterStats {
    pub lake_samples: Vec<(u64, usize)>,
    pub ocean_samples: usize,
    pub wet_columns: usize,
}

fn inputs_key(app: &EditorApp) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    app.comp_rev.hash(&mut h);
    let d = &app.doc;
    serde_json::to_string(&(d.water_level, d.ocean_coverage, &d.lakes, &d.roblox_settings)).unwrap_or_default().hash(&mut h);
    app.tide.to_bits().hash(&mut h);
    for s in d.splines.iter().filter(|s| water::fills_water(s)) {
        if let Some((_, pl)) = app.polylines.iter().find(|(id, _)| *id == s.id) {
            for q in pl {
                for v in q {
                    v.to_bits().hash(&mut h);
                }
            }
        }
    }
    h.finish()
}

/// Water in every column where W > S + 0.001 at height W (ocean, lakes, filling rivers/streams).
pub fn water_mesh(app: &mut EditorApp) -> &[ColorVertex] {
    let key = inputs_key(app);
    if app.water_mesh.as_ref().is_none_or(|(k, _)| *k != key) {
        let (tris, stats) = compute(app);
        app.water_mesh = Some((key, tris));
        app.water_stats = stats;
    }
    &app.water_mesh.as_ref().expect("set above").1
}

fn compute(app: &EditorApp) -> (Vec<ColorVertex>, WaterStats) {
    let d = &app.doc;
    let s = d.spec;
    let h = app.comp.heights();
    // F45: the tide offset moves only the previewed ocean; the document and exports keep the sea level.
    let ocean = d.water_level.map(|w| Ocean { surface: w + app.tide, coverage: d.ocean_coverage });
    let mut lakes = d.lakes.clone();
    let (bodies, _) = water::bodies_raster(&s, h, ocean, &mut lakes);
    let rivers: Vec<Vec<astraeus_core::spline::SampleF32>> = d.splines.iter().filter(|sp| water::fills_water(sp)).map(|sp| sp.polyline_f32()).collect();
    let refs: Vec<&[astraeus_core::spline::SampleF32]> = rivers.iter().map(|v| v.as_slice()).collect();
    let grid = water::surface_grid(&s, Some(&bodies), ocean.map(|o| (o.surface, o.coverage == OceanCoverage::Mask)), &lakes, &refs);
    let rs = d.roblox_settings.clone().unwrap_or_default();
    let c = rs.water_color;
    let alpha = (1.0 - rs.water_transparency.clamp(0.0, 1.0) * 0.6).clamp(0.25, 0.95);
    let lin = |v: f32| v.clamp(0.0, 1.0).powf(2.2);
    let tris = astraeus_render::water::water_triangles(&s, h, &grid, s.origin[1], [lin(c[0]) + 0.02, lin(c[1]) + 0.05, lin(c[2]) + 0.08, alpha]);
    let stats = WaterStats {
        lake_samples: lakes.iter().map(|l| (l.id, if l.index == 0 { 0 } else { bodies.iter().filter(|v| **v == l.index).count() })).collect(),
        ocean_samples: bodies.iter().filter(|v| **v == water::BODY_OCEAN).count(),
        wet_columns: grid.iter().zip(h).filter(|(w, h)| water::is_wet(**h as f64, (!w.is_nan()).then_some(**w as f64))).count(),
    };
    (tris, stats)
}

fn drag(ui: &mut egui::Ui, v: &mut f32, speed: f64, lo: f32, hi: f32, suffix: &str) -> egui::Response {
    ui.add(egui::DragValue::new(v).range(lo..=hi).speed(speed).suffix(suffix).max_decimals(3))
}

fn material_opt(ui: &mut egui::Ui, id: &str, m: &mut Option<Material>, none: &str) {
    egui::ComboBox::from_id_salt(id).selected_text(m.map_or(none, |m| m.display_name())).show_ui(ui, |ui| {
        ui.selectable_value(m, None, none);
        for x in Material::ALL {
            ui.selectable_value(m, Some(x), x.display_name());
        }
    });
}

fn selected(ui: &egui::Ui, key: &str) -> Option<u64> {
    ui.data(|d| d.get_temp::<u64>(egui::Id::NULL.with(key)))
}

fn select(ui: &egui::Ui, key: &str, id: Option<u64>) {
    ui.data_mut(|d| match id {
        Some(v) => {
            d.insert_temp(egui::Id::NULL.with(key), v);
        }
        None => d.remove::<u64>(egui::Id::NULL.with(key)),
    });
}

/// Terrain height (relative) at world x/z.
fn ground(app: &EditorApp, x: f32, z: f32) -> f32 {
    app.comp.surface_height(x, z).unwrap_or(0.0)
}

/// Shape coastline (F41, Pro): beach with shallows, or sea cliffs, along the sea level, into the active layer.
fn coastline(app: &mut EditorApp, ui: &mut egui::Ui) {
    use astraeus_core::coast::CoastMode;
    let locked = app.edition().check_feature(astraeus_core::Feature::WaterTools).is_err();
    theme::collapsing(theme::pro("Shape coastline", locked)).id_salt("coast").show(ui, |ui| {
        let p = &mut app.coast;
        ui.horizontal(|ui| {
            ui.radio_value(&mut p.mode, CoastMode::Beach, "Beach and shallows");
            ui.radio_value(&mut p.mode, CoastMode::Cliffs, "Sea cliffs");
        });
        egui::Grid::new("coast_grid").num_columns(2).min_col_width(theme::LABEL_W).spacing([8.0, 4.0]).show(ui, |ui| {
            ui.label("Band width");
            drag(ui, &mut p.width, 0.5, 4.0, 2000.0, " studs each side");
            ui.end_row();
            if p.mode == CoastMode::Beach {
                ui.label("Beach slope");
                drag(ui, &mut p.slope_deg, 0.1, 0.5, 45.0, "°");
                ui.end_row();
            } else {
                ui.label("Cliff height");
                drag(ui, &mut p.cliff, 0.25, 1.0, 500.0, " studs above the sea");
                ui.end_row();
            }
            ui.label(if p.mode == CoastMode::Beach { "Shallows depth" } else { "Water at the foot" });
            drag(ui, &mut p.shallows, 0.1, 0.0, 200.0, " studs");
            ui.end_row();
        });
        if ui.add(theme::primary_button(&theme::pro("Apply to the coast", locked))).on_hover_text("Written to the active layer; selection and protection limit it; one undo step").clicked() {
            if !app.dialogs.allow(app.edition().check_feature(astraeus_core::Feature::WaterTools)) {
                return;
            }
            let (Some(level), layer) = (app.doc.water_level, app.doc.active_layer) else { return };
            if let Err(e) = app.doc.editable_layer(layer) {
                app.notify(e.to_string(), true);
                return;
            }
            let change = astraeus_core::coast::coastline_change(&app.doc.spec, app.comp.heights(), level, &app.coast);
            let full = app.doc.spec.full_rect();
            app.edit("Shape coastline", |d| {
                let _ = d.apply_height_change(layer, full, &change);
            });
        }
    });
}

pub fn panel(app: &mut EditorApp, ui: &mut egui::Ui) {
    let _ = water_mesh(app); // keep stats current
    let stats = app.water_stats.clone();
    // ---- Ocean ----
    theme::section_label(ui, "Ocean");
    let mut has = app.doc.water_level.is_some();
    let mut w = app.doc.water_level.unwrap_or(0.0);
    let mut cov = app.doc.ocean_coverage;
    ui.horizontal(|ui| {
        ui.checkbox(&mut has, "Sea level");
        ui.add_enabled(has, egui::DragValue::new(&mut w).speed(0.25).suffix(" studs"));
    });
    ui.add_enabled_ui(has, |ui| {
        ui.horizontal(|ui| {
            ui.radio_value(&mut cov, OceanCoverage::Mask, "Connected to the edge").on_hover_text("Flood fill from the footprint edge over samples below sea level; inland pits stay dry (water.bodies = 255)");
            ui.radio_value(&mut cov, OceanCoverage::Footprint, "Whole footprint").on_hover_text("1.1 behaviour: every column below sea level fills");
        });
    });
    let nw = has.then_some(w);
    if nw != app.doc.water_level || cov != app.doc.ocean_coverage {
        app.live("Ocean", |d| {
            d.water_level = nw;
            d.ocean_coverage = cov;
        });
    }
    if has {
        ui.label(RichText::new(format!("{} ocean samples · {} wet columns in the preview", stats.ocean_samples, stats.wet_columns)).small().color(theme::text_dim()));
        // Tide preview (F45, Pro): display only.
        let locked = app.edition().check_feature(astraeus_core::Feature::TidePreview).is_err();
        ui.horizontal(|ui| {
            ui.label(theme::pro("Tide preview", locked)).on_hover_text("Shows the sea this much higher or lower. Nothing is changed or exported.");
            let mut t = app.tide;
            if ui.add(egui::Slider::new(&mut t, -20.0..=20.0).suffix(" studs")).changed() {
                if locked {
                    app.dialogs.allow(app.edition().check_feature(astraeus_core::Feature::TidePreview));
                } else {
                    app.tide = t;
                }
            }
            if app.tide != 0.0 && ui.small_button("Reset").clicked() {
                app.tide = 0.0;
            }
        });
        coastline(app, ui);
    }
    ui.separator();
    // ---- Lakes ----
    ui.horizontal(|ui| {
        theme::section_label(ui, "Lakes");
        if ui.button("+ Lake at view centre").on_hover_text("Seed at the camera target; surface 3 studs above the terrain there").clicked() {
            let t = app.camera.target;
            let surface = ground(app, t.x, t.z) + 3.0;
            let mut new_id = 0;
            app.edit("Add lake", |d| {
                new_id = d.alloc_id();
                let n = d.lakes.len() + 1;
                d.lakes.push(Lake::new(new_id, format!("Lake {n}"), [t.x, t.z], surface));
            });
            select(ui, "sel_lake", Some(new_id));
        }
    });
    ui.checkbox(&mut app.lake_click, "Click a basin to fill it").on_hover_text("While on, clicking the terrain adds a lake there, filled up to just below the level where the basin overflows");
    let lake_ids: Vec<(u64, String)> = app.doc.lakes.iter().map(|l| (l.id, l.name.clone())).collect();
    let sel = selected(ui, "sel_lake").filter(|id| lake_ids.iter().any(|(l, _)| l == id));
    ui.horizontal_wrapped(|ui| {
        for (id, name) in &lake_ids {
            let n = stats.lake_samples.iter().find(|(l, _)| l == id).map_or(0, |x| x.1);
            if ui.selectable_label(sel == Some(*id), format!("{name} ({n})")).on_hover_text("Filled samples in brackets").clicked() {
                select(ui, "sel_lake", Some(*id));
            }
        }
    });
    if lake_ids.len() > water::MAX_LAKES {
        ui.label(RichText::new(format!("{} lakes: a package holds at most {}; export is blocked", lake_ids.len(), water::MAX_LAKES)).color(theme::warn()));
    }
    if let Some(id) = sel
        && let Some(l) = app.doc.lakes.iter().find(|l| l.id == id).cloned()
    {
        let mut e = l.clone();
        let mut delete = false;
        egui::Grid::new("lake").num_columns(2).min_col_width(theme::LABEL_W).spacing([8.0, 4.0]).show(ui, |ui| {
            ui.label("Name");
            ui.text_edit_singleline(&mut e.name);
            ui.end_row();
            ui.label("Kind");
            egui::ComboBox::from_id_salt("lake_kind").selected_text(e.kind.slug()).show_ui(ui, |ui| {
                for k in LakeKind::ALL {
                    ui.selectable_value(&mut e.kind, k, k.slug());
                }
            });
            ui.end_row();
            ui.label("Enabled");
            ui.checkbox(&mut e.enabled, "");
            ui.end_row();
            ui.label("Surface");
            ui.horizontal(|ui| {
                drag(ui, &mut e.surface, 0.1, -1.0e6, 1.0e6, " studs");
                if ui.small_button("Terrain + 3").on_hover_text("Surface = terrain at the seed + 3 studs").clicked() {
                    e.surface = ground(app, e.seed[0], e.seed[1]) + 3.0;
                }
            });
            ui.end_row();
            ui.label("Seed X / Z");
            ui.horizontal(|ui| {
                drag(ui, &mut e.seed[0], 0.5, -1.0e6, 1.0e6, "");
                drag(ui, &mut e.seed[1], 0.5, -1.0e6, 1.0e6, "");
                if ui.small_button("View centre").clicked() {
                    e.seed = [app.camera.target.x, app.camera.target.z];
                }
            });
            ui.end_row();
            ui.label("Limit");
            let mut lim = e.limit.is_some();
            ui.horizontal(|ui| {
                ui.checkbox(&mut lim, "").on_hover_text("Limit the fill to an inclusive sample rectangle [i0, j0, i1, j1]");
                if lim {
                    let (c, r) = (app.doc.spec.columns - 1, app.doc.spec.rows - 1);
                    let v = e.limit.get_or_insert([0, 0, c, r]);
                    for (k, hi) in [(0, c), (1, r), (2, c), (3, r)] {
                        ui.add(egui::DragValue::new(&mut v[k]).range(0..=hi));
                    }
                } else {
                    e.limit = None;
                }
            });
            ui.end_row();
            ui.label("Shoreline");
            ui.horizontal(|ui| {
                material_opt(ui, "shore_mat", &mut e.shoreline.material, "None");
                drag(ui, &mut e.shoreline.width, 0.25, 0.0, 64.0, " wide");
                drag(ui, &mut e.shoreline.above, 0.1, 0.0, 64.0, " above");
            });
            ui.end_row();
            ui.label("Colour");
            ui.horizontal(|ui| {
                let mut on = e.color.is_some();
                ui.checkbox(&mut on, "").on_hover_text("Roblox water colour is global: a per-lake colour is reported and used only as the global colour when none is set");
                if on {
                    let c = e.color.get_or_insert([0.05, 0.33, 0.36]);
                    ui.color_edit_button_rgb(c);
                } else {
                    e.color = None;
                }
            });
            ui.end_row();
        });
        ui.horizontal(|ui| {
            if ui.button("Delete lake").clicked() {
                delete = true;
            }
        });
        if delete {
            app.edit("Delete lake", |d| d.lakes.retain(|x| x.id != id));
            select(ui, "sel_lake", None);
        } else if e != l && e.validate().is_ok() {
            app.live(&format!("Edit {}", l.name), |d| {
                if let Some(x) = d.lakes.iter_mut().find(|x| x.id == id) {
                    *x = e;
                }
            });
        }
        if stats.lake_samples.iter().any(|(x, n)| *x == id && *n == 0) {
            ui.label(RichText::new("This lake covers no terrain: its seed lies above its surface. It is not exported.").color(theme::warn()));
        }
    }
    ui.label(RichText::new("A lake fills the connected terrain below its surface from the seed. Shoreline material is baked into the exported materials.").small().color(theme::text_dim()));
    ui.separator();
    // ---- Waterfalls ----
    ui.horizontal(|ui| {
        theme::section_label(ui, "Waterfalls");
        if ui.button("+ Waterfall at view centre").clicked() {
            let t = app.camera.target;
            let g = ground(app, t.x, t.z);
            app.edit("Add waterfall", |d| {
                let id = d.alloc_id();
                let n = d.waterfalls.len() + 1;
                d.waterfalls.push(Waterfall { id, uuid: astraeus_core::spline::new_uuid(), name: format!("Waterfall {n}"), position: [t.x, g + 10.0, t.z], top: g + 10.0, bottom: g, width: 8.0, spline: None, metadata: Default::default() });
            });
        }
    });
    // Waterfall detector (F43, Pro): steep drops along rivers and streams become waterfalls.
    let locked = app.edition().check_feature(astraeus_core::Feature::WaterTools).is_err();
    ui.horizontal(|ui| {
        let id = egui::Id::unique("fall_detect");
        let (mut drop, mut run) = ui.ctx().data_mut(|d| d.get_temp::<(f32, f32)>(id)).unwrap_or((6.0, 16.0));
        if ui.button(theme::pro("Detect waterfalls", locked)).on_hover_text("Along every enabled river and stream: a drop of at least this much within this run becomes a waterfall (existing ones nearby are kept)").clicked()
            && app.dialogs.allow(app.edition().check_feature(astraeus_core::Feature::WaterTools))
        {
            let found = water::detect_waterfalls(&app.doc.splines, drop, run);
            let existing: Vec<[f32; 3]> = app.doc.waterfalls.iter().map(|w| w.position).collect();
            let new: Vec<water::FallCandidate> = found.into_iter().filter(|c| existing.iter().all(|p| (p[0] - c.position[0]).hypot(p[2] - c.position[2]) > c.width.max(8.0))).collect();
            let n = new.len();
            if n > 0 {
                app.edit(&format!("Detect {n} waterfall(s)"), |d| {
                    for c in new {
                        let id = d.alloc_id();
                        let k = d.waterfalls.len() + 1;
                        d.waterfalls.push(Waterfall { id, uuid: astraeus_core::spline::new_uuid(), name: format!("Waterfall {k}"), position: c.position, top: c.top, bottom: c.bottom, width: c.width, spline: Some(c.spline), metadata: Default::default() });
                    }
                });
            }
            app.notify(format!("{n} new waterfall(s) found."), false);
        }
        ui.label("drop ≥");
        drag(ui, &mut drop, 0.25, 1.0, 500.0, " studs");
        ui.label("within");
        drag(ui, &mut run, 0.5, 1.0, 500.0, " studs");
        ui.ctx().data_mut(|d| d.insert_temp(id, (drop, run)));
    });
    let rivers: Vec<(String, String)> = app.doc.splines.iter().filter(|s| s.kind.is_water()).map(|s| (s.uuid.clone(), s.name.clone())).collect();
    let mut remove = None;
    let mut edited: Option<Waterfall> = None;
    for wf in app.doc.waterfalls.clone() {
        let mut e = wf.clone();
        ui.push_id(wf.id, |ui| {
            ui.horizontal(|ui| {
                ui.text_edit_singleline(&mut e.name);
                if ui.small_button("✖").on_hover_text("Delete waterfall").clicked() {
                    remove = Some(wf.id);
                }
            });
            ui.horizontal(|ui| {
                ui.label("Top / bottom / width");
                drag(ui, &mut e.top, 0.1, -1.0e6, 1.0e6, "");
                drag(ui, &mut e.bottom, 0.1, -1.0e6, 1.0e6, "");
                drag(ui, &mut e.width, 0.1, 0.0, 4096.0, "");
            });
            ui.horizontal(|ui| {
                ui.label("At X / Z");
                drag(ui, &mut e.position[0], 0.5, -1.0e6, 1.0e6, "");
                drag(ui, &mut e.position[2], 0.5, -1.0e6, 1.0e6, "");
                let cur = e.spline.as_ref().and_then(|u| rivers.iter().find(|r| &r.0 == u)).map_or("No spline", |r| r.1.as_str()).to_string();
                egui::ComboBox::from_id_salt("wf_spline").selected_text(cur).show_ui(ui, |ui| {
                    ui.selectable_value(&mut e.spline, None, "No spline");
                    for (u, n) in &rivers {
                        ui.selectable_value(&mut e.spline, Some(u.clone()), n);
                    }
                });
            });
            e.position[1] = e.top;
        });
        if e != wf && e.validate().is_ok() {
            edited = Some(e);
        }
    }
    if let Some(id) = remove {
        app.edit("Delete waterfall", |d| d.waterfalls.retain(|w| w.id != id));
    } else if let Some(e) = edited {
        app.live(&format!("Edit {}", e.name), |d| {
            if let Some(x) = d.waterfalls.iter_mut().find(|x| x.id == e.id) {
                *x = e;
            }
        });
    }
    if !app.doc.waterfalls.is_empty() {
        ui.label(RichText::new("Waterfalls are metadata only: WorldForger lists them but creates nothing.").small().color(theme::text_dim()));
    }
    ui.separator();
    // ---- Roblox settings ----
    let mut on = app.doc.roblox_settings.is_some();
    ui.checkbox(&mut on, RichText::new("Roblox water and grass settings").strong()).on_hover_text("Exported as roblox.terrain_settings; WorldForger applies them on request (global, clamped)");
    let cur = app.doc.roblox_settings.clone();
    let mut e = cur.clone().unwrap_or_default();
    if on {
        egui::Grid::new("rbx").num_columns(2).min_col_width(theme::LABEL_W).spacing([8.0, 4.0]).show(ui, |ui| {
            ui.label("Water colour");
            ui.color_edit_button_rgb(&mut e.water_color);
            ui.end_row();
            for (name, v, hi) in [("Transparency", &mut e.water_transparency, 1.0), ("Reflectance", &mut e.water_reflectance, 1.0), ("Wave size", &mut e.wave_size, 1.0), ("Wave speed", &mut e.wave_speed, 100.0)] {
                ui.label(name);
                drag(ui, v, 0.01, 0.0, hi, "");
                ui.end_row();
            }
            ui.label("Grass decoration");
            ui.checkbox(&mut e.decoration, "").on_hover_text("Animated grass renders only on the Grass material (global)");
            ui.end_row();
            ui.label("Grass length");
            drag(ui, &mut e.grass_length, 0.01, 0.1, 1.0, "");
            ui.end_row();
        });
        ui.label("Material colours");
        let mut drop = None;
        for (k, c) in e.material_colors.iter_mut() {
            ui.horizontal(|ui| {
                ui.color_edit_button_rgb(c);
                ui.label(k.as_str());
                if ui.small_button("✖").on_hover_text("Delete").clicked() {
                    drop = Some(k.clone());
                }
            });
        }
        if let Some(k) = drop {
            e.material_colors.remove(&k);
        }
        egui::ComboBox::from_id_salt("add_matcol").selected_text("Add material colour…").show_ui(ui, |ui| {
            for m in Material::ALL {
                if !e.material_colors.contains_key(m.enum_name()) && ui.selectable_label(false, m.display_name()).clicked() {
                    let c = m.colormap_rgb();
                    e.material_colors.insert(m.enum_name().into(), [c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0]);
                }
            }
        });
    }
    let next: Option<RobloxSettings> = on.then_some(e);
    if next != cur {
        app.live("Roblox terrain settings", |d| d.roblox_settings = next);
    }
}
