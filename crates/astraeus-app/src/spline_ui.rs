//! Spline editing: the properties panel for the spline tools, the spline commands
//! (reverse, duplicate, downhill, snap, bake) and finishing or cancelling a spline
//! that is being placed. Every command is one undo step through `EditorApp::edit`.

use astraeus_core::spline::{IssueKind, PointMode, Spline, SplineKind, SplineMode, SplineProfile, Tangent};
use astraeus_core::{ControlPoint, Material};
use eframe::egui::{self, RichText};

use crate::app::EditorApp;
use crate::theme;
use crate::tools::ToolId;

impl EditorApp {
    /// Ends placement (Enter, double-click or the Finish button). A spline with fewer than two
    /// points is discarded; with `trim_duplicate` a last point that landed on top of the previous
    /// one (the second click of a double-click) is dropped.
    pub fn finish_spline(&mut self, trim_duplicate: bool) {
        self.selected_point = None;
        let Some(id) = self.placing.take() else { return };
        let Some(s) = self.doc.splines.iter().find(|s| s.id == id) else { return };
        let spacing = self.doc.spec.spacing;
        let dup = trim_duplicate
            && s.points.len() >= 2
            && s.points.last().zip(s.points.get(s.points.len() - 2)).is_some_and(|(a, b)| (a.x - b.x).hypot(a.z - b.z) < spacing * 2.0);
        let count = s.points.len() - usize::from(dup);
        if count < 2 {
            self.edit("Cancel spline", |d| d.splines.retain(|s| s.id != id));
            self.selected_spline = None;
            self.notify("A spline needs at least two points; discarded.", false);
        } else if dup {
            self.edit("Finish spline", |d| {
                if let Some(s) = d.splines.iter_mut().find(|s| s.id == id) {
                    s.points.pop();
                }
            });
        }
    }

    /// Esc while placing: removes the spline being placed.
    pub fn cancel_spline(&mut self) {
        let Some(id) = self.placing.take() else { return };
        self.edit("Cancel spline", |d| d.splines.retain(|s| s.id != id));
        self.selected_spline = None;
        self.selected_point = None;
    }

    fn modify_spline(&mut self, sid: u64, label: &str, f: impl FnOnce(&mut Spline)) {
        self.edit(label, |d| {
            if let Some(s) = d.splines.iter_mut().find(|s| s.id == sid) {
                f(s);
            }
        });
    }

    pub fn duplicate_spline(&mut self, sid: u64) {
        let Some(src) = self.doc.splines.iter().find(|s| s.id == sid).cloned() else { return };
        let mut new_id = 0;
        self.edit("Duplicate spline", |d| {
            new_id = d.alloc_id();
            let mut s = src;
            s.id = new_id;
            s.uuid = astraeus_core::spline::new_uuid();
            s.name = format!("{} copy", s.name);
            for p in &mut s.points {
                p.x += 12.0;
                p.z += 12.0;
            }
            d.splines.push(s);
        });
        self.selected_spline = Some(new_id);
        self.selected_point = None;
    }

    /// Sets every point's elevation to the terrain without this spline's own effect.
    pub fn snap_spline_to_terrain(&mut self, sid: u64) {
        let mut without = self.doc.clone();
        without.splines.retain(|s| s.id != sid);
        let ground = without.composite();
        self.modify_spline(sid, "Snap points to terrain", |s| {
            for p in &mut s.points {
                if let Some(h) = ground.surface_height(p.x, p.z) {
                    p.y = h;
                }
            }
        });
    }

    pub fn bake_spline(&mut self, sid: u64) {
        let layer = self.doc.active_layer;
        if let Err(e) = self.doc.editable_layer(layer) {
            self.notify(e.to_string(), true);
            return;
        }
        let Some(sp) = self.doc.splines.iter().find(|s| s.id == sid).cloned() else { return };
        let Some(rect) = sp.bounds(&self.doc.spec) else { return };
        let with = self.comp.read_rect(rect);
        let mut without_doc = self.doc.clone();
        without_doc.splines.retain(|s| s.id != sid);
        let mut tmp = self.comp.clone();
        without_doc.evaluate(rect, &mut tmp, &[]);
        let without = tmp.read_rect(rect);
        let change: Vec<f32> = with.iter().zip(&without).map(|(a, b)| a - b).collect();
        self.edit(&format!("Bake {}", sp.name), |d| {
            d.splines.retain(|s| s.id != sid);
            // Protection is already part of the spline's effect; bake the exact difference.
            let saved = d.protect.clone();
            let sel = d.selection_active;
            d.protect.fill(0.0);
            d.selection_active = false;
            let _ = d.apply_height_change(layer, rect, &change);
            d.protect = saved;
            d.selection_active = sel;
        });
        self.selected_spline = None;
        self.selected_point = None;
        self.placing = None;
    }
}

#[derive(Clone, Copy)]
enum Cmd {
    Reverse,
    Duplicate,
    Downhill,
    CorrectDownhill,
    Snap,
    Bake,
    Delete,
    Extend,
    Finish,
}

fn drag(ui: &mut egui::Ui, v: &mut f32, speed: f64, lo: f32, hi: f32, suffix: &str) {
    ui.add(egui::DragValue::new(v).range(lo..=hi).speed(speed).suffix(suffix).max_decimals(3));
}

fn default_handles(pts: &[ControlPoint], k: usize) -> ([f32; 3], [f32; 3]) {
    let (prev, next) = (pts[k.saturating_sub(1)], pts[(k + 1).min(pts.len() - 1)]);
    let me = pts[k];
    let (dx, dz) = (next.x - prev.x, next.z - prev.z);
    let len = dx.hypot(dz).max(1e-3);
    let (ux, uz) = (dx / len, dz / len);
    let out = ((next.x - me.x).hypot(next.z - me.z) / 3.0).max(1.0);
    let inn = ((me.x - prev.x).hypot(me.z - prev.z) / 3.0).max(1.0);
    ([-ux * inn, 0.0, -uz * inn], [ux * out, 0.0, uz * out])
}

pub fn spline_props(app: &mut EditorApp, ui: &mut egui::Ui) {
    let ToolId::Spline(kind) = app.tool else { return };
    let mut preserve = !app.spline_follow_terrain;
    if ui.checkbox(&mut preserve, "Preserve point elevation while dragging").on_hover_text("Off: dragged points take the terrain elevation under the cursor").changed() {
        app.spline_follow_terrain = !preserve;
    }
    let ids: Vec<(u64, String)> = app.doc.splines.iter().filter(|s| s.kind == kind).map(|s| (s.id, s.name.clone())).collect();
    ui.horizontal_wrapped(|ui| {
        for (id, name) in &ids {
            if ui.selectable_label(app.selected_spline == Some(*id), name).clicked() {
                app.selected_spline = Some(*id);
                app.selected_point = None;
                app.placing = None;
            }
        }
        if ui.button("+ New").on_hover_text("Deselect, then click the terrain to start a new spline").clicked() {
            app.selected_spline = None;
            app.selected_point = None;
            app.placing = None;
        }
    });
    let Some(sid) = app.selected_spline else {
        ui.label(RichText::new("Click the terrain to start a new spline.").color(theme::TEXT_DIM));
        return;
    };
    let Some(sp) = app.doc.splines.iter().find(|s| s.id == sid && s.kind == kind).cloned() else { return };
    let mut edited = sp.clone();
    let mut cmd: Option<Cmd> = None;
    if app.placing == Some(sid) {
        ui.label(RichText::new("Placing: click to add points. Enter or double-click finishes, Esc cancels.").color(theme::ACCENT));
    }
    ui.horizontal(|ui| {
        ui.label("Name");
        ui.text_edit_singleline(&mut edited.name);
    });
    ui.horizontal(|ui| {
        ui.checkbox(&mut edited.enabled, "Affects terrain");
        ui.add_enabled(!kind.is_water(), egui::Checkbox::new(&mut edited.closed, "Closed")).on_hover_text("Closed loops wrap the curve (not available for rivers and streams; needs 3 points)");
    });
    let (uses_depth, uses_height) = match kind {
        SplineKind::River | SplineKind::Stream | SplineKind::Valley => (true, false),
        SplineKind::Ridge => (false, true),
        SplineKind::Custom => (edited.settings.mode == SplineMode::Lower, edited.settings.mode == SplineMode::Raise),
        _ => (false, false),
    };
    egui::Grid::new("spline").num_columns(2).spacing([8.0, 5.0]).show(ui, |ui| {
        if kind == SplineKind::Custom {
            ui.label("Mode");
            egui::ComboBox::from_id_salt("spline_mode").selected_text(edited.settings.mode.label()).show_ui(ui, |ui| {
                for m in SplineMode::ALL {
                    ui.selectable_value(&mut edited.settings.mode, m, m.label());
                }
            });
            ui.end_row();
        }
        ui.label(if kind.is_water() { "Channel width" } else { "Width" });
        drag(ui, &mut edited.width, 0.25, 1.0, 4096.0, " studs");
        ui.end_row();
        if kind.has_edge() {
            ui.label(if kind.is_water() { "Bank" } else { "Shoulder" }).on_hover_text("Widens the full-strength zone beyond the half-width before the falloff starts");
            drag(ui, &mut edited.edge, 0.25, 0.0, 4096.0, " studs");
            ui.end_row();
        }
        ui.label("Falloff");
        drag(ui, &mut edited.falloff, 0.25, 0.0, 4096.0, " studs");
        ui.end_row();
        if uses_depth {
            ui.label("Depth");
            drag(ui, &mut edited.depth, 0.1, 0.0, 1000.0, " studs");
            ui.end_row();
        }
        if uses_height {
            ui.label("Height");
            drag(ui, &mut edited.height, 0.1, 0.0, 1000.0, " studs");
            ui.end_row();
        }
        ui.label("Falloff profile");
        egui::ComboBox::from_id_salt("spline_profile").selected_text(if edited.profile == SplineProfile::Smooth { "Smooth" } else { "Linear" }).show_ui(ui, |ui| {
            ui.selectable_value(&mut edited.profile, SplineProfile::Smooth, "Smooth");
            ui.selectable_value(&mut edited.profile, SplineProfile::Linear, "Linear");
        });
        ui.end_row();
        ui.label(if kind.is_water() { "Bed material" } else { "Material" });
        egui::ComboBox::from_id_salt("spline_material").selected_text(edited.material.map_or("None (terrain rules)", |m| m.display_name())).show_ui(ui, |ui| {
            ui.selectable_value(&mut edited.material, None, "None (terrain rules)");
            for m in Material::ALL {
                ui.selectable_value(&mut edited.material, Some(m), m.display_name());
            }
        });
        ui.end_row();
        if kind.has_edge() {
            ui.label(if kind.is_water() { "Bank material" } else { "Shoulder material" });
            ui.add_enabled_ui(edited.edge > 0.0, |ui| {
                egui::ComboBox::from_id_salt("spline_edge_material").selected_text(edited.edge_material.map_or("None (terrain rules)", |m| m.display_name())).show_ui(ui, |ui| {
                    ui.selectable_value(&mut edited.edge_material, None, "None (terrain rules)");
                    for m in Material::ALL {
                        ui.selectable_value(&mut edited.edge_material, Some(m), m.display_name());
                    }
                });
            });
            ui.end_row();
        }
        if kind.grades() {
            ui.label("Max grade");
            drag(ui, &mut edited.settings.max_grade_pct, 0.1, 0.0, 200.0, " %");
            ui.end_row();
            ui.label("Min bend radius");
            drag(ui, &mut edited.settings.min_radius, 0.5, 0.0, 10_000.0, " studs");
            ui.end_row();
        }
    });
    if let Some((_, d)) = app.diags.iter().find(|(id, _)| *id == sid) {
        ui.label(format!(
            "Length {:.1} studs · max grade {:.1}% · mean {:.1}% · drop {:.2} studs{}",
            d.length,
            d.max_grade_pct,
            d.mean_grade_pct,
            d.drop,
            if d.min_radius.is_finite() { format!(" · tightest bend {:.0} studs", d.min_radius) } else { String::new() }
        ));
        let (ty, ver) = sp.component_version();
        ui.label(RichText::new(format!("Exports as {ty} v{ver}{}", if sp.kind != SplineKind::Stream && ver > sp.kind.component().1 { " (1.2 geometry: WorldForger 1.1 preserves it without drawing)" } else { "" })).small().color(theme::TEXT_DIM));
        let warn = |ui: &mut egui::Ui, t: String| {
            ui.label(RichText::new(t).color(theme::WARN));
        };
        let (steep, bends, uphill, cross) = (d.count(IssueKind::SteepGrade), d.count(IssueKind::TightBend), d.count(IssueKind::Uphill), d.count(IssueKind::SelfIntersection));
        if steep > 0 {
            warn(ui, format!("{steep} segment(s) steeper than the max grade (red)"));
        }
        if bends > 0 {
            warn(ui, format!("{bends} sample(s) in bends tighter than the minimum radius (orange)"));
        }
        if uphill > 0 {
            warn(ui, format!("{uphill} segment(s) flow uphill (red); lower downstream elevations or use Make downhill"));
        }
        if cross > 0 {
            warn(ui, format!("The curve crosses itself ({cross} segments, magenta)"));
        }
        if !d.outside.is_empty() {
            warn(ui, format!("{} point(s) outside the terrain footprint", d.outside.len()));
        }
        if d.voxel_budget_exceeded {
            warn(ui, format!("Very large effect: about {} voxel columns × {} layers exceeds the 64 M budget", d.voxel_columns, d.voxel_layers));
        }
        if d.self_intersection_skipped {
            ui.label(RichText::new("Self-intersection is not checked for curves this long.").small().color(theme::TEXT_DIM));
        }
    }
    ui.label(
        RichText::new(match kind {
            SplineKind::River | SplineKind::Stream => "Elevation = water surface; flow runs from the first point to the last. WorldForger fills the channel with water.",
            SplineKind::Road | SplineKind::Path => "Elevation = surface (grade profile).",
            SplineKind::Custom => "Elevation is used by Flatten mode only.",
            _ => "Elevation is a reference only; the effect is Height / Depth.",
        })
        .small()
        .color(theme::TEXT_DIM),
    );
    egui::Grid::new("points").num_columns(6).striped(true).spacing([6.0, 3.0]).show(ui, |ui| {
        for h in ["#", "X", "Z", "Elevation", "Width", ""] {
            ui.label(h);
        }
        ui.end_row();
        let mut remove = None;
        let spline_width = edited.width;
        for (k, p) in edited.points.iter_mut().enumerate() {
            if ui.selectable_label(app.selected_point == Some(k), format!("{k}")).clicked() {
                app.selected_point = Some(k);
            }
            drag(ui, &mut p.x, 0.5, -1.0e6, 1.0e6, "");
            drag(ui, &mut p.z, 0.5, -1.0e6, 1.0e6, "");
            drag(ui, &mut p.y, 0.1, -1.0e6, 1.0e6, "");
            let mut w = p.width.unwrap_or(spline_width);
            if ui.add(egui::DragValue::new(&mut w).range(0.0..=4096.0).speed(0.25).max_decimals(2)).changed() {
                p.width = Some(w);
            }
            if ui.small_button("x").on_hover_text("Delete point").clicked() {
                remove = Some(k);
            }
            ui.end_row();
        }
        if let Some(k) = remove {
            edited.points.remove(k);
            app.selected_point = None;
        }
    });
    if let Some(k) = app.selected_point.filter(|k| *k < edited.points.len()) {
        ui.separator();
        ui.label(RichText::new(format!("Point {k}")).strong());
        let has_override = edited.points[k].width.is_some();
        let mut over = has_override;
        ui.horizontal(|ui| {
            ui.checkbox(&mut over, "Own width");
            if let Some(w) = edited.points[k].width.as_mut() {
                drag(ui, w, 0.25, 0.0, 4096.0, " studs");
            }
        });
        if over != has_override {
            edited.points[k].width = over.then_some(edited.width);
        }
        for (label, is_depth, used) in [("Own depth", true, uses_depth), ("Own height", false, uses_height)] {
            if !used {
                continue;
            }
            let (block, v) = if is_depth { (edited.depth, &mut edited.points[k].depth) } else { (edited.height, &mut edited.points[k].height) };
            let mut on = v.is_some();
            ui.horizontal(|ui| {
                ui.checkbox(&mut on, label).on_hover_text("Overrides the spline value at this point; interpolated linearly along the curve");
                if let Some(x) = v.as_mut() {
                    drag(ui, x, 0.1, 0.0, 1000.0, " studs");
                }
            });
            if on != v.is_some() {
                *v = on.then_some(block);
            }
        }
        ui.horizontal(|ui| {
            ui.label("Point type");
            let p = &mut edited.points[k];
            egui::ComboBox::from_id_salt("point_mode").selected_text(p.mode.label()).show_ui(ui, |ui| {
                for m in PointMode::ALL {
                    ui.selectable_value(&mut p.mode, m, m.label()).on_hover_text(match m {
                        PointMode::Smooth => "Curved through the point; manual handles stay collinear",
                        PointMode::Linear => "Straight segment on its side (both ends linear: a straight line)",
                        PointMode::Corner => "Sharp tangent break; manual handles move independently",
                    });
                }
            });
            let label = match p.tangent {
                None => "Legacy (1.1)",
                Some(Tangent::Auto) => "Automatic",
                Some(Tangent::Manual) => "Manual handles",
            };
            egui::ComboBox::from_id_salt("point_tangent").selected_text(label).show_ui(ui, |ui| {
                if ui.selectable_label(p.tangent == Some(Tangent::Auto), "Automatic").clicked() {
                    p.tangent = Some(Tangent::Auto);
                }
                if ui.selectable_label(p.tangent == Some(Tangent::Manual), "Manual handles").clicked() && p.tangent != Some(Tangent::Manual) {
                    p.tangent = Some(Tangent::Manual);
                }
                if p.tangent.is_none() {
                    let _ = ui.selectable_label(true, "Legacy (1.1)");
                }
            });
        });
        let manual = edited.points[k].tangent == Some(Tangent::Manual) || (edited.points[k].tangent.is_none() && (edited.points[k].handle_in.is_some() || edited.points[k].handle_out.is_some()));
        if manual && edited.points[k].mode != PointMode::Linear {
            if edited.points[k].handle_in.is_none() && edited.points[k].handle_out.is_none() {
                let (i, o) = default_handles(&edited.points, k);
                edited.points[k].handle_in = Some(i);
                edited.points[k].handle_out = Some(o);
            }
            for (label, out_side) in [("In", false), ("Out", true)] {
                let cur = if out_side { edited.points[k].handle_out } else { edited.points[k].handle_in };
                let mut h = cur.unwrap_or([0.0; 3]);
                let mut changed = false;
                ui.horizontal(|ui| {
                    ui.label(label);
                    for v in h.iter_mut() {
                        changed |= ui.add(egui::DragValue::new(v).speed(0.5).max_decimals(2)).changed();
                    }
                });
                if changed {
                    // Smooth points keep the opposite handle collinear (§5.1 editor constraint).
                    edited.set_handle(k, out_side, h);
                }
            }
        } else if edited.points[k].tangent == Some(Tangent::Auto) {
            edited.points[k].handle_in = None;
            edited.points[k].handle_out = None;
        }
    }
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        if app.placing == Some(sid) {
            if ui.button("Finish").on_hover_text("Enter or double-click").clicked() {
                cmd = Some(Cmd::Finish);
            }
        } else if ui.button("Add points").on_hover_text("Click the terrain to append points to this spline").clicked() {
            cmd = Some(Cmd::Extend);
        }
        if ui.button("Reverse").on_hover_text("Reverse the direction of travel").clicked() {
            cmd = Some(Cmd::Reverse);
        }
        if ui.button("Duplicate").clicked() {
            cmd = Some(Cmd::Duplicate);
        }
        if kind.is_water() && ui.button("Make downhill").on_hover_text("Lower each point to at most the previous elevation").clicked() {
            cmd = Some(Cmd::Downhill);
        }
        if kind.is_water() && ui.button("Correct downhill (0.25 studs/point)").on_hover_text("Make downhill, then lower each point at least 0.25 studs below the previous one; never raises a point").clicked() {
            cmd = Some(Cmd::CorrectDownhill);
        }
        if ui.button("Snap to terrain").on_hover_text("Set every point's elevation to the terrain under it (without this spline)").clicked() {
            cmd = Some(Cmd::Snap);
        }
        if ui.button("Bake into layer").on_hover_text("Write this spline's terrain change into the active layer and remove the spline").clicked() {
            cmd = Some(Cmd::Bake);
        }
        if ui.button("Delete spline").clicked() {
            cmd = Some(Cmd::Delete);
        }
    });
    if cmd.is_none() && edited != sp && edited.validate().is_ok() {
        app.live(&format!("Edit {}", sp.name), |d| {
            if let Some(s) = d.splines.iter_mut().find(|s| s.id == sid) {
                *s = edited;
            }
        });
    }
    match cmd {
        Some(Cmd::Reverse) => app.modify_spline(sid, "Reverse spline", Spline::reverse),
        Some(Cmd::Duplicate) => app.duplicate_spline(sid),
        Some(Cmd::Downhill) => app.modify_spline(sid, "Make river downhill", Spline::make_downhill),
        Some(Cmd::CorrectDownhill) => app.modify_spline(sid, "Correct river downhill", |s| s.correct_downhill(0.25)),
        Some(Cmd::Snap) => app.snap_spline_to_terrain(sid),
        Some(Cmd::Bake) => app.bake_spline(sid),
        Some(Cmd::Extend) => {
            app.placing = Some(sid);
            app.selected_point = None;
        }
        Some(Cmd::Finish) => app.finish_spline(false),
        Some(Cmd::Delete) => {
            app.selected_spline = None;
            app.selected_point = None;
            app.placing = None;
            app.edit("Delete spline", |d| d.splines.retain(|s| s.id != sid));
        }
        None => {}
    }
}
