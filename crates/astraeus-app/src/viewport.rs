//! Viewport: input routing per tool, picking, overlays and the 3D render call.

use astraeus_core::document::{Document, MaskCombine, rect_mask_value};
use astraeus_core::ops::{RampParams, ramp_change, stamp_change};
use astraeus_core::spline::{ControlPoint, IssueKind, Spline, SplineKind, world_rect};
use astraeus_core::stamp::StampPlacement;
use astraeus_core::{DabOp, Falloff, PaintTarget, Stroke, StrokeKind};
use astraeus_render::{BrushVisual, ColorVertex, FrameInputs, HeightBounds, MeshInstance, pick};
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Sense, Stroke as UiStroke, pos2, vec2};
use glam::{EulerRot, Mat4, Quat, Vec3};

use crate::app::EditorApp;
use crate::interaction::{Action, Mode};
use crate::theme;
use crate::tools::ToolId;

pub struct ActiveStroke {
    pub stroke: Stroke,
    last_pos: Option<[f32; 2]>,
    last_xz: Option<(f32, f32)>,
    lazy: Option<(f32, f32)>,
}

pub enum ActiveOp {
    None,
    Stroke(Box<ActiveStroke>),
    RectSelect { start: Vec3, end: Vec3, combine: MaskCombine },
    DragPoint { spline: u64, index: usize, before: Box<Document> },
    DragMesh { id: u64, before: Box<Document>, offset: Vec3 },
}

impl ActiveOp {
    pub fn is_none(&self) -> bool {
        matches!(self, ActiveOp::None)
    }
}

#[derive(Default, Clone, Copy)]
pub struct RampState {
    pub start: Option<[f32; 3]>,
    pub end: Option<[f32; 3]>,
    pub width: f32,
    pub falloff: f32,
}

impl RampState {
    pub fn params(&self) -> Option<RampParams> {
        Some(RampParams {
            start: self.start?,
            end: self.end?,
            width: if self.width > 0.0 { self.width } else { 24.0 },
            falloff: if self.falloff >= 0.0 && self.width > 0.0 { self.falloff } else { 16.0 },
        })
    }
}

fn ndc(app: &EditorApp, at: [f32; 2]) -> (f32, f32, f32) {
    let r = app.viewport;
    (at[0] / r.width() * 2.0 - 1.0, 1.0 - at[1] / r.height() * 2.0, r.width() / r.height().max(1.0))
}

pub fn pick_at(app: &EditorApp, at: [f32; 2]) -> Option<Vec3> {
    let (x, y, a) = ndc(app, at);
    let (o, d) = app.camera.ray(x, y, a);
    pick(&app.comp, app.bounds, o, d)
}

/// Screen position (viewport points) of a world point, if in front of the camera.
pub fn project(app: &EditorApp, p: Vec3) -> Option<Pos2> {
    let r = app.viewport;
    let vp = app.camera.view_proj(r.width() / r.height().max(1.0));
    let c = vp * p.extend(1.0);
    if c.w <= 1e-6 {
        return None;
    }
    let n = c.truncate() / c.w;
    Some(pos2(r.left() + (n.x + 1.0) * 0.5 * r.width(), r.top() + (1.0 - n.y) * 0.5 * r.height()))
}

fn rel(app: &EditorApp, p: Vec3) -> f32 {
    p.y - app.doc.spec.origin[1]
}

fn mesh_model(m: &astraeus_core::MeshObject) -> Mat4 {
    let r = m.rotation_deg;
    Mat4::from_scale_rotation_translation(
        Vec3::from(m.scale),
        Quat::from_euler(EulerRot::YXZ, r[1].to_radians(), r[0].to_radians(), r[2].to_radians()),
        Vec3::from(m.position),
    )
}

/// Nearest mesh hit along the ray through `at`: (id, distance).
fn pick_mesh(app: &EditorApp, at: [f32; 2]) -> Option<(u64, f32)> {
    let (x, y, a) = ndc(app, at);
    let (o, d) = app.camera.ray(x, y, a);
    let mut best: Option<(u64, f32)> = None;
    for m in app.doc.meshes.iter().filter(|m| m.visible) {
        let Some(data) = app.mesh_assets.get(&m.path).and_then(|a| a.data.as_ref()) else { continue };
        let inv = mesh_model(m).inverse();
        let (lo, ld) = (inv.transform_point3(o), inv.transform_vector3(d));
        // Slab test on local bounds first.
        let (mut t0, mut t1) = (0.0f32, f32::INFINITY);
        let mut hit_box = true;
        for k in 0..3 {
            if ld[k].abs() < 1e-12 {
                if lo[k] < data.min[k] || lo[k] > data.max[k] {
                    hit_box = false;
                }
            } else {
                let (a, b) = ((data.min[k] - lo[k]) / ld[k], (data.max[k] - lo[k]) / ld[k]);
                t0 = t0.max(a.min(b));
                t1 = t1.min(a.max(b));
            }
        }
        if !hit_box || t0 > t1 {
            continue;
        }
        for t in data.positions.as_chunks::<3>().0 {
            if let Some(tt) = ray_tri(lo, ld, Vec3::from(t[0]), Vec3::from(t[1]), Vec3::from(t[2])) {
                // Local t equals world t because the direction was transformed linearly.
                if best.is_none_or(|b| tt < b.1) {
                    best = Some((m.id, tt));
                }
            }
        }
    }
    best
}

fn ray_tri(o: Vec3, d: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Option<f32> {
    let (e1, e2) = (b - a, c - a);
    let p = d.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let s = o - a;
    let u = s.dot(p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = d.dot(q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = e2.dot(q) * inv;
    (t > 0.0).then_some(t)
}

/// Control point under the cursor (within 10 px): (spline id, point index).
fn pick_control_point(app: &EditorApp, at: [f32; 2]) -> Option<(u64, usize)> {
    let p = pos2(app.viewport.left() + at[0], app.viewport.top() + at[1]);
    let oy = app.doc.spec.origin[1];
    let mut best: Option<(u64, usize, f32)> = None;
    for s in &app.doc.splines {
        for (k, c) in s.points.iter().enumerate() {
            if let Some(q) = project(app, Vec3::new(c.x, c.y + oy, c.z)) {
                let d = q.distance(p);
                if d < 10.0 && best.is_none_or(|b| d < b.2) {
                    best = Some((s.id, k, d));
                }
            }
        }
    }
    best.map(|b| (b.0, b.1))
}

/// Point of the selected spline's curve nearest the cursor within 8 px: (index to insert at, elevation there).
fn pick_segment(app: &EditorApp, spline: &Spline, at: [f32; 2]) -> Option<(usize, f32)> {
    let p = pos2(app.viewport.left() + at[0], app.viewport.top() + at[1]);
    let oy = app.doc.spec.origin[1];
    let (pl, seg) = spline.polyline_segments();
    let mut best: Option<(usize, f32, f32)> = None;
    for (i, w) in pl.windows(2).enumerate() {
        let (Some(pa), Some(pb)) = (project(app, Vec3::new(w[0][0], w[0][2] + oy, w[0][1])), project(app, Vec3::new(w[1][0], w[1][2] + oy, w[1][1]))) else { continue };
        let ab = pb - pa;
        let t = ((p - pa).dot(ab) / ab.length_sq().max(1e-6)).clamp(0.0, 1.0);
        let d = (pa + ab * t).distance(p);
        if d < 8.0 && best.is_none_or(|bb| d < bb.2) {
            best = Some((seg[i] + 1, w[0][2] + (w[1][2] - w[0][2]) * t, d));
        }
    }
    best.map(|b| (b.0, b.1))
}

pub fn apply_ramp(app: &mut EditorApp) {
    let Some(p) = app.ramp.params() else {
        app.notify("Click the ramp start and end on the terrain first.", true);
        return;
    };
    let layer = app.doc.active_layer;
    if let Err(e) = app.doc.editable_layer(layer) {
        app.notify(e.to_string(), true);
        return;
    }
    let (rect, change) = ramp_change(&app.doc, &app.comp, &p);
    let before = app.doc.clone();
    if app.doc.apply_height_change(layer, rect, &change).unwrap_or(false) {
        app.after_change(&before);
        app.commit("Ramp");
    }
    app.ramp = super::viewport::RampState { width: app.ramp.width, falloff: app.ramp.falloff, ..Default::default() };
}

fn place_stamp(app: &mut EditorApp, at: Vec3, sign: f32) {
    let layer = app.doc.active_layer;
    if let Err(e) = app.doc.editable_layer(layer) {
        app.notify(e.to_string(), true);
        return;
    }
    let Some(stamp) = app.stamps.get(app.stamp_index).cloned() else { return };
    let place = StampPlacement { x: at.x, z: at.z, radius: app.brush.radius, rotation_deg: app.stamp_rotation, intensity: app.stamp_intensity };
    let (rect, change) = stamp_change(&app.doc, &stamp, &place, sign);
    let before = app.doc.clone();
    if app.doc.apply_height_change(layer, rect, &change).unwrap_or(false) {
        app.after_change(&before);
        app.commit(&format!("Stamp {}", stamp.name));
    }
}

fn begin(app: &mut EditorApp, at: [f32; 2], shift: bool, ctrl: bool, now: f64) {
    let hit = pick_at(app, at);
    let oy = app.doc.spec.origin[1];
    match app.tool {
        ToolId::Sculpt(tool) => {
            let Some(p) = hit else { return };
            let op = DabOp::resolve(tool, shift, ctrl, &app.brush, rel(app, p));
            start_stroke(app, StrokeKind::Height { op, layer: app.doc.active_layer }, p, at, now);
        }
        ToolId::Protect | ToolId::SelectBrush | ToolId::Material => {
            let Some(p) = hit else { return };
            let target = match app.tool {
                ToolId::Protect if app.mask_to_layer => PaintTarget::LayerMask(app.doc.active_layer),
                ToolId::Protect => PaintTarget::Protection,
                ToolId::SelectBrush => PaintTarget::Selection,
                _ => PaintTarget::Material(app.paint_material),
            };
            start_stroke(app, StrokeKind::Paint { target, erase: ctrl, opacity: app.mask_opacity }, p, at, now);
        }
        ToolId::SelectRect => {
            if let Some(p) = hit {
                let combine = if shift { MaskCombine::Union } else if ctrl { MaskCombine::Subtract } else { MaskCombine::Replace };
                app.op = ActiveOp::RectSelect { start: p, end: p, combine };
            }
        }
        ToolId::Ramp => {
            if let Some(p) = hit {
                let q = [p.x, p.z, rel(app, p)];
                if app.ramp.start.is_none() || app.ramp.end.is_some() {
                    app.ramp = RampState { start: Some(q), end: None, ..app.ramp };
                } else {
                    app.ramp.end = Some(q);
                }
            }
        }
        ToolId::Stamp => {
            if let Some(p) = hit {
                place_stamp(app, p, if ctrl { -1.0 } else { 1.0 });
            }
        }
        ToolId::Spline(kind) => {
            if let Some((sid, k)) = pick_control_point(app, at) {
                if let Some(other) = app.doc.splines.iter().find(|s| s.id == sid).map(|s| s.kind).filter(|o| *o != kind) {
                    app.tool = ToolId::Spline(other);
                    app.placing = None;
                }
                app.selected_spline = Some(sid);
                app.selected_point = Some(k);
                app.op = ActiveOp::DragPoint { spline: sid, index: k, before: Box::new(app.doc.clone()) };
                return;
            }
            let Some(p) = hit else { return };
            let sel = app.selected_spline.and_then(|id| app.doc.splines.iter().find(|s| s.id == id)).filter(|s| s.kind == kind).cloned();
            let cp = ControlPoint::new(p.x, p.z, p.y - oy);
            if let Some(s) = sel {
                if let Some((idx, y)) = pick_segment(app, &s, at) {
                    let ins = ControlPoint { y, ..cp };
                    app.edit("Insert control point", |d| {
                        if let Some(t) = d.splines.iter_mut().find(|t| t.id == s.id) {
                            t.points.insert(idx, ins);
                        }
                    });
                    app.selected_point = Some(idx);
                    app.op = ActiveOp::DragPoint { spline: s.id, index: idx, before: Box::new(app.doc.clone()) };
                    return;
                }
                if app.placing == Some(s.id) {
                    // Rivers keep flowing downhill by default: never place a new point above the previous one.
                    let cp = match (kind, s.points.last()) {
                        (SplineKind::River, Some(last)) => ControlPoint { y: cp.y.min(last.y), ..cp },
                        _ => cp,
                    };
                    app.edit(&format!("Add {} point", kind.slug()), |d| {
                        if let Some(t) = d.splines.iter_mut().find(|t| t.id == s.id) {
                            t.points.push(cp);
                        }
                    });
                    app.selected_point = Some(s.points.len());
                    return;
                }
            }
            let mut id = 0;
            app.edit(&format!("New {}", kind.slug()), |d| {
                id = d.alloc_id();
                let n = d.splines.iter().filter(|s| s.kind == kind).count() + 1;
                d.splines.push(Spline::new(id, kind, format!("{} {n}", kind.label()), cp));
            });
            app.selected_spline = Some(id);
            app.selected_point = Some(0);
            app.placing = Some(id);
        }
        ToolId::Objects => match pick_mesh(app, at) {
            Some((id, _)) => {
                app.selected_mesh = Some(id);
                let pos = app.doc.meshes.iter().find(|m| m.id == id).map(|m| Vec3::from(m.position)).unwrap_or_default();
                let offset = hit.map_or(Vec3::ZERO, |h| pos - h);
                app.op = ActiveOp::DragMesh { id, before: Box::new(app.doc.clone()), offset };
            }
            None => app.selected_mesh = None,
        },
    }
}

fn start_stroke(app: &mut EditorApp, kind: StrokeKind, p: Vec3, at: [f32; 2], now: f64) {
    match Stroke::begin(&app.doc, kind, app.brush, p.x, p.z, now) {
        Ok(mut stroke) => {
            stroke.set_pressure(app.pressure);
            app.op = ActiveOp::Stroke(Box::new(ActiveStroke { stroke, last_pos: Some(at), last_xz: Some((p.x, p.z)), lazy: Some((p.x, p.z)) }));
        }
        Err(e) => app.notify(e.to_string(), true),
    }
}

fn moved(app: &mut EditorApp, at: Option<[f32; 2]>, now: f64) {
    let Some(at) = at else { return };
    #[derive(Clone, Copy)]
    enum K {
        Stroke,
        Rect,
        Point(u64, usize),
        Mesh(u64, Vec3),
        None,
    }
    let k = match &app.op {
        ActiveOp::Stroke(_) => K::Stroke,
        ActiveOp::RectSelect { .. } => K::Rect,
        ActiveOp::DragPoint { spline, index, .. } => K::Point(*spline, *index),
        ActiveOp::DragMesh { id, offset, .. } => K::Mesh(*id, *offset),
        ActiveOp::None => K::None,
    };
    match k {
        K::Stroke => {
            let t0 = std::time::Instant::now();
            let reuse = match &app.op {
                ActiveOp::Stroke(s) if s.last_pos == Some(at) => s.last_xz,
                _ => None,
            };
            // A stationary cursor keeps its anchor: re-picking a rising surface would creep toward the camera.
            let xz = reuse.or_else(|| pick_at(app, at).map(|p| (p.x, p.z)));
            let stabilize = app.brush.stabilize;
            let pressure = app.pressure;
            let ActiveOp::Stroke(s) = &mut app.op else { return };
            if let Some((x, z)) = xz {
                let (x, z) = match (stabilize > 0.0, s.lazy) {
                    (true, Some((lx, lz))) => {
                        let (dx, dz) = (x - lx, z - lz);
                        let d = (dx * dx + dz * dz).sqrt();
                        if d > stabilize {
                            let k = (d - stabilize) / d;
                            (lx + dx * k, lz + dz * k)
                        } else {
                            (lx, lz)
                        }
                    }
                    _ => (x, z),
                };
                s.lazy = Some((x, z));
                s.stroke.set_pressure(pressure);
                s.stroke.add_sample(&mut app.doc, &mut app.comp, x, z, now, &app.polylines);
                s.last_pos = Some(at);
                s.last_xz = Some((x, z));
            }
            let err = s.stroke.error.take();
            let r = s.stroke.take_dirty();
            if let Some(e) = err {
                app.notify(e.to_string(), true);
            }
            app.stats.brush_ms += t0.elapsed().as_secs_f64() * 1000.0;
            if let Some(r) = r {
                app.bounds.include(&app.comp, r);
                let full = app.doc.spec.full_rect();
                let g = astraeus_core::Rect { x0: r.x0.saturating_sub(1), y0: r.y0.saturating_sub(1), x1: (r.x1 + 1).min(full.x1), y1: (r.y1 + 1).min(full.y1) };
                app.dirty = Some(app.dirty.map_or(g, |d| d.union(g)));
                app.masks_dirty = Some(app.masks_dirty.map_or(g, |d| d.union(g)));
            }
        }
        K::Rect => {
            if let Some(p) = pick_at(app, at)
                && let ActiveOp::RectSelect { end, .. } = &mut app.op {
                    *end = p;
                }
        }
        K::Point(sid, k) => {
            if let Some(p) = pick_at(app, at) {
                let follow = app.spline_follow_terrain;
                let oy = app.doc.spec.origin[1];
                app.live_untracked(|d| {
                    if let Some(c) = d.splines.iter_mut().find(|s| s.id == sid).and_then(|s| s.points.get_mut(k)) {
                        c.x = p.x;
                        c.z = p.z;
                        if follow {
                            c.y = p.y - oy;
                        }
                    }
                });
            }
        }
        K::Mesh(id, offset) => {
            if let Some(p) = pick_at(app, at) {
                let snap = app.mesh_snap;
                let np = p + offset;
                let y = if snap { app.comp_height_world(np.x, np.z).unwrap_or(np.y) } else { np.y };
                app.live_untracked(|d| {
                    if let Some(m) = d.meshes.iter_mut().find(|m| m.id == id) {
                        m.position = [np.x, if snap { y } else { m.position[1] }, np.z];
                    }
                });
            }
        }
        K::None => {}
    }
}

fn finish(app: &mut EditorApp) {
    match std::mem::replace(&mut app.op, ActiveOp::None) {
        ActiveOp::Stroke(s) => {
            if let Some((label, _)) = s.stroke.finish() {
                app.commit(&label);
            }
        }
        ActiveOp::RectSelect { start, end, combine } => {
            let (x0, x1) = (start.x.min(end.x), start.x.max(end.x));
            let (z0, z1) = (start.z.min(end.z), start.z.max(end.z));
            let feather = app.selection_feather;
            let spec = app.doc.spec;
            let combine = if (x1 - x0) < spec.spacing && (z1 - z0) < spec.spacing && combine == MaskCombine::Replace {
                // A click without a drag clears the selection.
                app.run(crate::app::Command::SelectNone);
                return;
            } else {
                combine
            };
            app.edit("Rectangle selection", |d| {
                if !d.selection_active || combine == MaskCombine::Replace {
                    d.selection.fill(0.0);
                }
                // Outside the feathered rectangle the new value is 0: Replace, Add and Subtract leave it as is.
                let area = if combine == MaskCombine::Intersect {
                    d.spec.full_rect()
                } else {
                    world_rect(&d.spec, x0 - feather, z0 - feather, x1 + feather, z1 + feather)
                };
                let combine = if combine == MaskCombine::Replace { MaskCombine::Union } else { combine };
                d.selection.update_rect(area, |i, j, v| {
                    let (x, z) = spec.sample_xz(i, j);
                    *v = combine.apply(*v, rect_mask_value(x, z, x0, z0, x1, z1, feather));
                });
                d.selection_active = true;
            });
        }
        ActiveOp::DragPoint { before, .. } => {
            if app.doc.splines != before.splines {
                app.commit("Move control point");
            }
        }
        ActiveOp::DragMesh { before, .. } => {
            if app.doc.meshes != before.meshes {
                app.commit("Move mesh");
            }
        }
        ActiveOp::None => {}
    }
}

impl EditorApp {
    /// Changes the document for an in-progress drag without recording history.
    pub fn live_untracked(&mut self, f: impl FnOnce(&mut Document)) {
        let before = self.doc.clone();
        f(&mut self.doc);
        self.after_change(&before);
    }
}

pub fn viewport_ui(app: &mut EditorApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let rect = ui.available_rect_before_wrap();
    let response = ui.allocate_rect(rect, Sense::click_and_drag());
    app.viewport = rect;
    if app.frame_pending && rect.width() > 1.0 {
        app.frame_terrain();
        app.frame_pending = false;
    }
    let now = ctx.input(|i| i.time);
    let modal = app.dialogs.blocks_viewport();
    let mut pf = ctx.input(|i| {
        let p = &i.pointer;
        let force = i.events.iter().rev().find_map(|e| match e {
            egui::Event::Touch { force, .. } => *force,
            _ => None,
        });
        crate::interaction::PointerFrame {
            pos: p.latest_pos().map(|q| [q.x - rect.min.x, q.y - rect.min.y]),
            hovered: response.hovered() && !modal,
            primary_pressed: p.button_pressed(egui::PointerButton::Primary),
            primary_down: p.button_down(egui::PointerButton::Primary),
            middle_pressed: p.button_pressed(egui::PointerButton::Middle),
            middle_down: p.button_down(egui::PointerButton::Middle),
            secondary_pressed: p.button_pressed(egui::PointerButton::Secondary),
            secondary_down: p.button_down(egui::PointerButton::Secondary),
            delta: [p.delta().x, p.delta().y],
            scroll: i.smooth_scroll_delta.y,
            shift: i.modifiers.shift,
            ctrl: i.modifiers.ctrl,
            alt: i.modifiers.alt,
            focused: i.focused,
            escape: i.key_pressed(egui::Key::Escape),
            double_click: p.button_double_clicked(egui::PointerButton::Primary),
            pressure: force,
        }
    });
    if let Some(mut s) = app.script.take() {
        pf = s.pointer(pf, rect.size());
        app.script = Some(s);
    }
    if let Some(p) = pf.pressure {
        app.pressure = p;
    } else if pf.primary_pressed {
        app.pressure = 1.0;
    }
    let samples = app.tool == ToolId::Sculpt(astraeus_core::Tool::Flatten) && !pf.shift;
    let actions = app.controller.update(&pf, samples);
    let mut orbit_pivot: Option<Vec3> = None;
    for a in actions {
        match a {
            Action::NavStart { at, orbit } => {
                if orbit && app.settings.orbit_around_cursor {
                    orbit_pivot = pick_at(app, at);
                    app.dialogs.orbit_pivot = orbit_pivot;
                }
            }
            Action::Orbit(d) => match app.dialogs.orbit_pivot {
                Some(p) => app.camera.orbit_about(p, d[0], d[1]),
                None => app.camera.orbit(d[0], d[1]),
            },
            Action::Pan(d) => app.camera.pan(d[0], d[1], rect.height()),
            Action::Zoom { factor, at } => {
                let pivot = pick_at(app, at).unwrap_or_else(|| {
                    let (x, y, a) = ndc(app, at);
                    let (o, d) = app.camera.ray(x, y, a);
                    let t = if d.y.abs() > 1e-4 { (app.camera.target.y - o.y) / d.y } else { -1.0 };
                    if t > 0.0 { o + d * t } else { app.camera.target }
                });
                app.camera.zoom_about(pivot, factor);
            }
            Action::SampleElevation { at } => {
                if let Some(p) = pick_at(app, at) {
                    app.brush.flatten_elevation = rel(app, p);
                    app.brush.flatten_mode = astraeus_core::FlattenTarget::Fixed;
                    app.notify(format!("Flatten target {:.3} studs", app.brush.flatten_elevation), false);
                }
            }
            Action::StrokeBegin { at, shift, ctrl } => begin(app, at, shift, ctrl, now),
            Action::StrokeMove { at } => moved(app, at, now),
            Action::StrokeEnd => finish(app),
            Action::StrokeCancel => {
                app.cancel_op();
                if app.tool == ToolId::Ramp {
                    app.ramp = RampState { width: app.ramp.width, falloff: app.ramp.falloff, ..Default::default() };
                }
            }
        }
    }
    let _ = orbit_pivot;
    if app.controller.mode() == Mode::Idle {
        app.dialogs.orbit_pivot = None;
    }
    // Escape without an active operation cancels the ramp or point selection.
    if pf.escape && app.op.is_none() && !modal {
        app.ramp = RampState { width: app.ramp.width, falloff: app.ramp.falloff, ..Default::default() };
        app.selected_point = None;
        app.cancel_spline();
    }
    if pf.double_click && !modal && app.op.is_none() && app.placing.is_some() {
        app.finish_spline(true);
    }
    if !app.op.is_none() || app.controller.mode() != Mode::Idle {
        ctx.request_repaint();
    }
    app.hover = if pf.hovered || !app.op.is_none() { pf.pos.and_then(|p| pick_at(app, p)) } else { None };
    if let ActiveOp::Stroke(s) = &app.op
        && let Some((x, z)) = s.last_xz {
            let y = app.comp_height_world(x, z).unwrap_or(0.0);
            app.hover = Some(Vec3::new(x, y, z));
        }
    app.status_pf = pf;

    // ---- render ----
    app.flush_gpu();
    let ppp = ctx.pixels_per_point();
    let px = [(rect.width() * ppp).round() as u32, (rect.height() * ppp).round() as u32];
    let brush = brush_visual(app, &pf);
    let (lines, tris) = overlay_geometry(app);
    let palette: Vec<[f32; 3]> = astraeus_core::Material::ALL
        .iter()
        .map(|m| {
            let c = m.colormap_rgb();
            [srgb(c[0]), srgb(c[1]), srgb(c[2])]
        })
        .collect();
    let meshes: Vec<(String, Mat4, [f32; 3])> = app
        .doc
        .meshes
        .iter()
        .filter(|m| m.visible)
        .map(|m| (m.path.clone(), mesh_model(m), if Some(m.id) == app.selected_mesh { [0.95, 0.70, 0.35] } else { [0.62, 0.62, 0.66] }))
        .collect();
    let instances: Vec<MeshInstance> = meshes.iter().map(|(k, m, c)| MeshInstance { key: k, model: *m, color: *c }).collect();
    let range = (app.bounds.lo, app.bounds.hi.max(app.bounds.lo + 1.0));
    let water = app.doc.water_level.map(|w| w + app.doc.spec.origin[1]);
    // [wave2:B] begin
    crate::vegetation_ui::prepare(app);
    // [wave2:B] end
    let recreated = app.renderer.render(
        &app.rs.device,
        &app.rs.queue,
        FrameInputs {
            size: px,
            camera: &app.camera,
            field: &app.comp,
            color_range: range,
            brush,
            view: astraeus_render::ViewOptions { show_selection: app.view.show_selection && app.doc.selection_active, ..app.view },
            water_y: water,
            lines: &lines,
            triangles: &tris,
            meshes: &instances,
            palette: &palette,
        },
    );
    if let Some(view) = app.renderer.output_view() {
        let mut r = app.rs.renderer.write();
        match app.texture {
            Some(id) if recreated => r.update_egui_texture_from_wgpu_texture(&app.rs.device, view, egui_wgpu::wgpu::FilterMode::Linear, id),
            None => app.texture = Some(r.register_native_texture(&app.rs.device, view, egui_wgpu::wgpu::FilterMode::Linear)),
            _ => {}
        }
    }
    let painter = ui.painter_at(rect);
    if let Some(id) = app.texture {
        painter.image(id, rect, egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    }
    paint_control_points(app, &painter);
    paint_gizmo(app, &painter, rect);
    paint_hud(app, &painter, rect);
    if response.hovered() && app.op.is_none() {
        ctx.set_cursor_icon(match app.controller.mode() {
            Mode::Orbit | Mode::Pan => egui::CursorIcon::Grabbing,
            _ if app.tool == ToolId::Objects => egui::CursorIcon::Default,
            _ => egui::CursorIcon::Crosshair,
        });
    }
}

fn srgb(c: u8) -> f32 {
    let c = c as f32 / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn brush_visual(app: &EditorApp, pf: &crate::interaction::PointerFrame) -> Option<BrushVisual> {
    let p = app.hover?;
    let falloff = |f: Falloff| Falloff::ALL.iter().position(|x| *x == f).unwrap_or(0) as u32;
    let oy = app.doc.spec.origin[1];
    let (color, flatten_y, radius, fall) = match app.tool {
        ToolId::Sculpt(tool) => {
            let op = match &app.op {
                ActiveOp::Stroke(s) => match s.stroke.kind() {
                    StrokeKind::Height { op, .. } => op,
                    _ => DabOp::Smooth,
                },
                _ => DabOp::resolve(tool, pf.shift, pf.ctrl, &app.brush, rel(app, p)),
            };
            let (c, fy) = match op {
                DabOp::Raise { sign } | DabOp::Clay { sign } | DabOp::Noise { sign } if sign < 0.0 => ([0.20, 0.55, 1.0], None),
                DabOp::Scrape { sign } if sign > 0.0 => ([0.20, 0.55, 1.0], None),
                DabOp::Smooth => ([0.80, 0.82, 0.86], None),
                DabOp::Flatten { target } => ([0.25, 0.85, 0.75], Some(oy + target)),
                DabOp::Terrace => ([0.75, 0.55, 0.95], None),
                _ => ([0.95, 0.55, 0.12], None),
            };
            (c, fy, app.brush.radius, falloff(app.brush.falloff))
        }
        ToolId::Protect => (if pf.ctrl { [0.6, 0.6, 0.6] } else { [0.90, 0.25, 0.20] }, None, app.brush.radius, falloff(app.brush.falloff)),
        ToolId::SelectBrush => (if pf.ctrl { [0.6, 0.6, 0.6] } else { [0.95, 0.75, 0.30] }, None, app.brush.radius, falloff(app.brush.falloff)),
        ToolId::Material => {
            let c = app.paint_material.colormap_rgb();
            ([srgb(c[0]), srgb(c[1]), srgb(c[2])], None, app.brush.radius, 3)
        }
        ToolId::Stamp => ([0.95, 0.55, 0.12], None, app.brush.radius, 3),
        _ => return None,
    };
    Some(BrushVisual { x: p.x, z: p.z, radius, color, falloff: fall, flatten_y })
}

fn push_line(v: &mut Vec<ColorVertex>, a: Vec3, b: Vec3, c: [f32; 4]) {
    v.push(ColorVertex { pos: a.into(), color: c });
    v.push(ColorVertex { pos: b.into(), color: c });
}

fn overlay_geometry(app: &EditorApp) -> (Vec<ColorVertex>, Vec<ColorVertex>) {
    let s = app.doc.spec;
    let oy = s.origin[1];
    let mut lines = Vec::new();
    let mut tris = Vec::new();
    let surf = |x: f32, z: f32| app.comp_height_world(x, z).unwrap_or(oy);
    // Terrain boundary: edge profile plus footprint at the datum.
    let dim = [0.55, 0.58, 0.64, 0.55];
    let step = ((s.columns.max(s.rows)) / 256).max(1);
    let edge = |i: u32, j: u32| {
        let (x, z) = s.sample_xz(i, j);
        Vec3::new(x, app.comp.get(i, j) + oy, z)
    };
    let mut ring: Vec<Vec3> = Vec::new();
    let (c1, r1) = (s.columns - 1, s.rows - 1);
    for i in (0..c1).step_by(step as usize).chain([c1]) {
        ring.push(edge(i, 0));
    }
    for j in (0..r1).step_by(step as usize).chain([r1]) {
        ring.push(edge(c1, j));
    }
    for i in (0..c1).rev().step_by(step as usize).chain([0]) {
        ring.push(edge(i, r1));
    }
    for j in (0..r1).rev().step_by(step as usize).chain([0]) {
        ring.push(edge(0, j));
    }
    for w in ring.windows(2) {
        push_line(&mut lines, w[0], w[1], dim);
    }
    let (fw, fl) = s.footprint();
    let corners = [
        Vec3::new(s.origin[0], oy, s.origin[2]),
        Vec3::new(s.origin[0] + fw, oy, s.origin[2]),
        Vec3::new(s.origin[0] + fw, oy, s.origin[2] + fl),
        Vec3::new(s.origin[0], oy, s.origin[2] + fl),
    ];
    for k in 0..4 {
        push_line(&mut lines, corners[k], corners[(k + 1) % 4], [0.45, 0.47, 0.52, 0.5]);
        let top = edge(if k == 1 || k == 2 { c1 } else { 0 }, if k >= 2 { r1 } else { 0 });
        push_line(&mut lines, corners[k], top, [0.45, 0.47, 0.52, 0.35]);
    }
    // World axes through the origin.
    if app.view.grid {
        let l = fw.max(fl) * 0.75;
        push_line(&mut lines, Vec3::new(-l, oy, 0.0), Vec3::new(l, oy, 0.0), [0.85, 0.30, 0.28, 0.55]);
        push_line(&mut lines, Vec3::new(0.0, oy, -l), Vec3::new(0.0, oy, l), [0.30, 0.50, 0.90, 0.55]);
    }
    // Splines.
    for sp in &app.doc.splines {
        let Some((_, pl)) = app.polylines.iter().find(|(id, _)| *id == sp.id) else { continue };
        let selected = Some(sp.id) == app.selected_spline;
        let alpha = if !sp.enabled { 0.35 } else if selected { 1.0 } else { 0.75 };
        let base = match sp.kind {
            SplineKind::Road => [0.92, 0.92, 0.95, alpha],
            SplineKind::Path => [0.88, 0.78, 0.58, alpha],
            SplineKind::River => [0.40, 0.75, 1.0, alpha],
            SplineKind::Stream => [0.45, 0.88, 0.95, alpha],
            SplineKind::Ridge => [0.90, 0.62, 0.42, alpha],
            SplineKind::Valley => [0.55, 0.82, 0.45, alpha],
            SplineKind::Custom => [0.82, 0.58, 0.92, alpha],
        };
        let issues = app.diags.iter().find(|(id, _)| *id == sp.id).map(|(_, d)| &d.issues);
        for (k, w) in pl.windows(2).enumerate() {
            let issue = issues.and_then(|v| v.iter().find(|(i, _)| *i == k)).map(|i| i.1);
            let c = match issue {
                Some(IssueKind::SteepGrade) | Some(IssueKind::Uphill) => [0.95, 0.25, 0.20, 1.0],
                Some(IssueKind::TightBend) => [1.0, 0.65, 0.15, 1.0],
                Some(IssueKind::SelfIntersection) => [1.0, 0.20, 0.80, 1.0],
                None => base,
            };
            let (a, b) = (Vec3::new(w[0][0], w[0][2] + oy, w[0][1]), Vec3::new(w[1][0], w[1][2] + oy, w[1][1]));
            push_line(&mut lines, a, b, c);
            let dir = Vec3::new(w[1][0] - w[0][0], 0.0, w[1][1] - w[0][1]).normalize_or_zero();
            let side_a = Vec3::new(-dir.z, 0.0, dir.x) * (w[0][3] * 0.5);
            let side_b = Vec3::new(-dir.z, 0.0, dir.x) * (w[1][3] * 0.5);
            if selected {
                let e = [c[0], c[1], c[2], 0.45];
                for sg in [1.0f32, -1.0] {
                    let (pa, pb) = (a + side_a * sg, b + side_b * sg);
                    push_line(&mut lines, Vec3::new(pa.x, surf(pa.x, pa.z), pa.z), Vec3::new(pb.x, surf(pb.x, pb.z), pb.z), e);
                }
            }
            if sp.kind == SplineKind::River && app.view.water && sp.enabled {
                let wc = [0.08, 0.35, 0.55, 0.55];
                let (a1, a2, b1, b2) = (a + side_a, a - side_a, b + side_b, b - side_b);
                for p in [a1, a2, b1, a2, b2, b1] {
                    tris.push(ColorVertex { pos: p.into(), color: wc });
                }
            }
        }
    }
    // Ramp preview.
    if app.tool == ToolId::Ramp
        && let Some(a) = app.ramp.start {
            let b = app.ramp.end.or_else(|| app.hover.map(|h| [h.x, h.z, h.y - oy])).unwrap_or(a);
            let (pa, pb) = (Vec3::new(a[0], a[2] + oy, a[1]), Vec3::new(b[0], b[2] + oy, b[1]));
            push_line(&mut lines, pa, pb, [0.95, 0.65, 0.2, 1.0]);
            let p = app.ramp.params().unwrap_or(RampParams { start: a, end: b, width: 24.0, falloff: 16.0 });
            let dir = (pb - pa).with_y(0.0).normalize_or_zero();
            let side = Vec3::new(-dir.z, 0.0, dir.x);
            for (w, al) in [(p.width * 0.5, 0.8), (p.width * 0.5 + p.falloff, 0.35)] {
                for sgn in [-1.0, 1.0] {
                    push_line(&mut lines, pa + side * w * sgn, pb + side * w * sgn, [0.95, 0.65, 0.2, al]);
                }
            }
        }
    // Rectangle selection preview.
    if let ActiveOp::RectSelect { start, end, .. } = &app.op {
        let y = start.y.max(end.y) + 1.0;
        let c = [
            Vec3::new(start.x, y, start.z),
            Vec3::new(end.x, y, start.z),
            Vec3::new(end.x, y, end.z),
            Vec3::new(start.x, y, end.z),
        ];
        for k in 0..4 {
            push_line(&mut lines, c[k], c[(k + 1) % 4], [0.95, 0.75, 0.3, 1.0]);
        }
    }
    // Stamp footprint.
    if app.tool == ToolId::Stamp
        && let Some(h) = app.hover {
            let r = app.brush.radius;
            let (sn, cs) = app.stamp_rotation.to_radians().sin_cos();
            let pts: Vec<Vec3> = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
                .iter()
                .map(|(u, v)| {
                    let (x, z) = (h.x + (u * cs - v * sn) * r, h.z + (u * sn + v * cs) * r);
                    Vec3::new(x, surf(x, z), z)
                })
                .collect();
            for k in 0..4 {
                push_line(&mut lines, pts[k], pts[(k + 1) % 4], [0.95, 0.55, 0.12, 0.9]);
            }
        }
    // Selected mesh bounds.
    if let Some(m) = app.selected_mesh.and_then(|id| app.doc.meshes.iter().find(|m| m.id == id))
        && let Some(d) = app.mesh_assets.get(&m.path).and_then(|a| a.data.as_ref()) {
            let mm = mesh_model(m);
            let c: Vec<Vec3> = (0..8)
                .map(|k| mm.transform_point3(Vec3::new(if k & 1 == 0 { d.min[0] } else { d.max[0] }, if k & 2 == 0 { d.min[1] } else { d.max[1] }, if k & 4 == 0 { d.min[2] } else { d.max[2] })))
                .collect();
            for (a, b) in [(0, 1), (2, 3), (4, 5), (6, 7), (0, 2), (1, 3), (4, 6), (5, 7), (0, 4), (1, 5), (2, 6), (3, 7)] {
                push_line(&mut lines, c[a], c[b], [0.95, 0.70, 0.35, 1.0]);
            }
        }
    let _ = world_rect;
    let _ = HeightBounds::of;
    (lines, tris)
}

fn paint_control_points(app: &EditorApp, painter: &egui::Painter) {
    let oy = app.doc.spec.origin[1];
    let spline_tool = matches!(app.tool, ToolId::Spline(_));
    for s in &app.doc.splines {
        let selected = Some(s.id) == app.selected_spline;
        if !spline_tool && !selected {
            continue;
        }
        for (k, c) in s.points.iter().enumerate() {
            if let Some(p) = project(app, Vec3::new(c.x, c.y + oy, c.z)) {
                let active = selected && Some(k) == app.selected_point;
                let r = if active { 6.0 } else if selected { 5.0 } else { 3.5 };
                let outside = app.diags.iter().find(|(id, _)| *id == s.id).is_some_and(|(_, d)| d.outside.contains(&k));
                let fill = if outside { theme::WARN } else if active { theme::ACCENT } else if selected { Color32::from_rgb(235, 235, 240) } else { Color32::from_rgb(150, 155, 165) };
                painter.circle(p, r, fill, UiStroke::new(1.0, Color32::from_rgb(20, 20, 24)));
                if active {
                    for h in c.handle_in.iter().chain(c.handle_out.iter()) {
                        if let Some(q) = project(app, Vec3::new(c.x + h[0], c.y + h[1] + oy, c.z + h[2])) {
                            painter.line_segment([p, q], UiStroke::new(1.0, theme::ACCENT));
                            painter.circle_filled(q, 3.5, theme::ACCENT);
                        }
                    }
                }
                if selected && k == 0 {
                    painter.text(p + vec2(8.0, -8.0), Align2::LEFT_BOTTOM, &s.name, FontId::proportional(11.0), theme::TEXT);
                }
            }
        }
    }
}

fn paint_gizmo(app: &EditorApp, painter: &egui::Painter, rect: egui::Rect) {
    let c = pos2(rect.left() + 46.0, rect.bottom() - 46.0);
    painter.circle_filled(c, 34.0, Color32::from_rgba_unmultiplied(20, 21, 24, 170));
    let (r, u, f) = (app.camera.right(), app.camera.up(), app.camera.forward());
    let mut axes = [(Vec3::X, "X", Color32::from_rgb(230, 90, 80)), (Vec3::Y, "Y", Color32::from_rgb(130, 200, 90)), (Vec3::Z, "Z", Color32::from_rgb(80, 140, 235))];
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

fn paint_hud(app: &EditorApp, painter: &egui::Painter, rect: egui::Rect) {
    let proj = if app.camera.ortho { "Orthographic" } else { "Perspective" };
    let view = if app.camera.pitch > 89.0f32.to_radians() {
        " · Top"
    } else if app.camera.pitch.abs() < 1e-4 && app.camera.yaw.abs() < 1e-4 {
        " · Front"
    } else if app.camera.pitch.abs() < 1e-4 && (app.camera.yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-4 {
        " · Side"
    } else {
        ""
    };
    let mut line = format!("{proj}{view} · {}", app.view.color_mode.label());
    if app.roblox_preview {
        line += " · Roblox preview (approx.)";
    }
    painter.text(rect.min + vec2(12.0, 10.0), Align2::LEFT_TOP, line, FontId::proportional(12.5), theme::TEXT_DIM);
    let layer = app.doc.layer(app.doc.active_layer).map_or("none".to_string(), |l| l.name.clone());
    let target = match app.tool {
        ToolId::Sculpt(_) | ToolId::Ramp | ToolId::Stamp => format!("Editing layer: {layer}"),
        ToolId::Protect if app.mask_to_layer => format!("Painting mask of layer: {layer}"),
        ToolId::Protect => "Painting protection mask".into(),
        ToolId::SelectBrush | ToolId::SelectRect => "Editing selection".into(),
        ToolId::Spline(_) => "Editing splines (modifiers above all layers)".into(),
        ToolId::Material => format!("Painting material: {}", app.paint_material.display_name()),
        ToolId::Objects => "Editing supporting meshes".into(),
    };
    painter.text(rect.min + vec2(12.0, 28.0), Align2::LEFT_TOP, target, FontId::proportional(12.0), theme::TEXT_DIM);
    if !app.op.is_none() {
        painter.text(rect.min + vec2(12.0, 46.0), Align2::LEFT_TOP, "Esc cancels", FontId::proportional(12.0), theme::ACCENT);
    }
    if app.placing.is_some() {
        painter.text(rect.center_top() + vec2(0.0, 12.0), Align2::CENTER_TOP, "Click to add points · Enter or double-click finishes · Esc cancels", FontId::proportional(13.0), theme::ACCENT);
    }
    if app.tool == ToolId::Ramp {
        let msg = match (app.ramp.start, app.ramp.end) {
            (None, _) => "Click the ramp start",
            (Some(_), None) => "Click the ramp end",
            _ => "Enter or Apply builds the ramp · Esc clears",
        };
        painter.text(rect.center_top() + vec2(0.0, 12.0), Align2::CENTER_TOP, msg, FontId::proportional(13.0), theme::ACCENT);
    }
}
