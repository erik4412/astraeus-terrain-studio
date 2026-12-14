//! Object placement properties (schema 1.2 §9: Roblox asset id, kind, layer, tags, pivot,
//! flags, placeholder), placeholder-only objects, and the placeholder boxes drawn in the
//! viewport for objects without a loaded mesh.

use astraeus_core::objects::{AssetKind, Pivot, clean_name, valid_asset_id};
use astraeus_core::MeshObject;
use astraeus_render::ColorVertex;
use eframe::egui::{self, RichText};
use glam::{EulerRot, Mat4, Vec3};

use crate::app::EditorApp;
use crate::theme;

impl EditorApp {
    /// A Roblox-asset or placeholder object (no OBJ file) at the view centre, on the terrain.
    pub fn add_placeholder_object(&mut self) {
        let t = self.camera.target;
        let y = self.comp_height_world(t.x, t.z).unwrap_or(t.y);
        let mut new_id = 0;
        self.edit("Add object", |d| {
            new_id = d.alloc_id();
            let n = d.meshes.len() + 1;
            let mut o = MeshObject::new(new_id, format!("Object {n}"), "", [t.x, y, t.z]);
            o.pivot = Pivot::Bottom;
            d.meshes.push(o);
        });
        self.selected_mesh = Some(new_id);
    }
}

/// Edits the placement fields of `e` (applied by the caller with the transform).
pub fn placement_props(ui: &mut egui::Ui, e: &mut MeshObject) {
    ui.separator();
    theme::section_label(ui, "Roblox placement");
    let key = egui::Id::NULL.with(("asset_text", e.id));
    let mut text = ui.data(|d| d.get_temp::<String>(key)).unwrap_or_else(|| e.roblox_asset_id.clone().unwrap_or_default());
    egui::Grid::new("placement").num_columns(2).min_col_width(theme::LABEL_W).spacing([8.0, 4.0]).show(ui, |ui| {
        ui.label("Asset id");
        if ui.text_edit_singleline(&mut text).on_hover_text("Roblox asset id (digits only). Empty: WorldForger places a placeholder part").changed() {
            let t = text.trim();
            if t.is_empty() {
                e.roblox_asset_id = None;
            } else if valid_asset_id(t) {
                e.roblox_asset_id = Some(t.into());
            }
        }
        ui.end_row();
        ui.label("Asset kind");
        egui::ComboBox::from_id_salt("asset_kind").selected_text(e.asset_kind.slug()).show_ui(ui, |ui| {
            for k in AssetKind::ALL {
                ui.selectable_value(&mut e.asset_kind, k, k.slug()).on_hover_text(match k {
                    AssetKind::Mesh => "MeshPart from the asset (AssetService)",
                    _ => "Model loaded with InsertService (first child)",
                });
            }
        });
        ui.end_row();
        ui.label("Layer");
        ui.text_edit_singleline(&mut e.layer).on_hover_text("Folder under Objects in WorldForger (≤ 64 characters)");
        ui.end_row();
        ui.label("Tags");
        let mut tags = e.tags.join(", ");
        if ui.text_edit_singleline(&mut tags).on_hover_text("Comma separated, at most 16 of up to 64 characters").changed() {
            e.tags = tags.split(',').map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect();
        }
        ui.end_row();
        ui.label("Pivot");
        ui.horizontal(|ui| {
            ui.radio_value(&mut e.pivot, Pivot::Origin, "Asset pivot");
            ui.radio_value(&mut e.pivot, Pivot::Bottom, "Bottom centre");
        });
        ui.end_row();
        ui.label("Flags");
        ui.horizontal(|ui| {
            ui.checkbox(&mut e.anchored, "Anchored");
            ui.checkbox(&mut e.can_collide, "Collide");
            ui.checkbox(&mut e.cast_shadow, "Shadow");
        });
        ui.end_row();
        ui.label("Placeholder");
        ui.horizontal(|ui| {
            for v in e.placeholder_size.iter_mut() {
                ui.add(egui::DragValue::new(v).range(0.05..=4096.0).speed(0.1).max_decimals(2));
            }
            ui.color_edit_button_rgb(&mut e.placeholder_color);
        });
        ui.end_row();
    });
    let t = text.trim();
    if !t.is_empty() && !valid_asset_id(t) {
        ui.label(RichText::new("Asset ids are 1–16 digits without a leading zero (for example 1234567890).").color(theme::warn()));
    }
    ui.data_mut(|d| d.insert_temp(key, text));
    e.name = clean_name(&e.name);
    ui.label(
        RichText::new(if e.roblox_asset_id.is_some() {
            "Exported as object.placement: WorldForger loads the asset (YXZ rotation, scale as set)."
        } else {
            "No asset id: WorldForger creates an anchored placeholder part of the placeholder size × scale and reports a missing asset."
        })
        .small()
        .color(theme::text_dim()),
    );
}

/// Placeholder boxes (12 edges) for visible objects whose mesh is not loaded (no OBJ, or it failed).
pub fn placeholder_lines(app: &EditorApp, lines: &mut Vec<ColorVertex>) {
    for m in app.doc.meshes.iter().filter(|m| m.visible) {
        if app.mesh_assets.get(&m.path).is_some_and(|a| a.data.is_some()) {
            continue;
        }
        let r = m.rotation_deg.map(f32::to_radians);
        let size = Vec3::from(m.placeholder_size) * Vec3::from(m.scale);
        let lift = if m.pivot == Pivot::Bottom { size.y * 0.5 } else { 0.0 };
        let model = Mat4::from_translation(Vec3::from(m.position) + Vec3::Y * lift) * Mat4::from_euler(EulerRot::YXZ, r[1], r[0], r[2]);
        let c = m.placeholder_color;
        let col = if Some(m.id) == app.selected_mesh { [1.0, 0.85, 0.4, 1.0] } else { [c[0], c[1], c[2], 0.9] };
        let h = size * 0.5;
        let corner = |i: u32| model.transform_point3(Vec3::new(if i & 1 == 0 { -h.x } else { h.x }, if i & 2 == 0 { -h.y } else { h.y }, if i & 4 == 0 { -h.z } else { h.z }));
        for (a, b) in [(0, 1), (2, 3), (4, 5), (6, 7), (0, 2), (1, 3), (4, 6), (5, 7), (0, 4), (1, 5), (2, 6), (3, 7)] {
            lines.push(ColorVertex { pos: corner(a).into(), color: col });
            lines.push(ColorVertex { pos: corner(b).into(), color: col });
        }
    }
}
