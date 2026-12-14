//! Viewport: input routing per tool, picking, overlays and the 3D render call.

use astraeus_core::document::{Document, MaskCombine, SelectShape, ellipse_polygon, simplify_lasso};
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
    /// Rectangle or ellipse drag (F20 shape select).
    RectSelect { start: Vec3, end: Vec3, combine: MaskCombine, ellipse: bool },
    /// Freehand lasso: world x/z points while dragging.
    Lasso { points: Vec<[f32; 2]>, combine: MaskCombine },
    /// Grab / lift brush (F18): the document and composite when the drag began; every move rebuilds the change.
    Grab { start: Vec3, start_screen: [f32; 2], before: Box<Document>, orig: Box<astraeus_core::Heightfield>, lift: bool, layer: u64 },
    DragPoint { spline: u64, index: usize, before: Box<Document> },
    DragMesh { id: u64, before: Box<Document>, offset: Vec3 },
    /// Path painter (F81): world x/z points of the stroke so far.
    PathPaint { points: Vec<[f32; 2]> },
}

impl ActiveOp {
    pub fn is_none(&self) -> bool {
        matches!(self, ActiveOp::None)
    }
}

/// Path painter settings (F81): strip width, falloff beyond it, and the material painted on the strip.
#[derive(Clone, Copy)]
pub struct PathPaint {
    pub width: f32,
    pub softness: f32,
    pub material: Option<astraeus_core::Material>,
}

impl Default for PathPaint {
    fn default() -> Self {
        Self { width: 6.0, softness: 4.0, material: Some(astraeus_core::Material::Ground) }
    }
}

/// Line of sight tool (F91): viewer and target points (on the ground), eye and target heights above the ground,
/// and the last result: `Some(None)` visible, `Some(Some(p))` blocked at p (world).
#[derive(Clone)]
pub struct SightCheck {
    pub a: Option<Vec3>,
    pub b: Option<Vec3>,
    pub eye: f32,
    pub target: f32,
    pub result: Option<Option<Vec3>>,
}

impl Default for SightCheck {
    fn default() -> Self {
        Self { a: None, b: None, eye: 5.0, target: 3.0, result: None }
    }
}

/// Runs the line-of-sight check between the two points on the current composite.
pub fn check_sight(app: &mut EditorApp) {
    let (Some(a), Some(b)) = (app.sight.a, app.sight.b) else { return };
    let oy = app.doc.spec.origin[1];
    let (ea, eb) = ([a.x, a.y - oy + app.sight.eye, a.z], [b.x, b.y - oy + app.sight.target, b.z]);
    app.sight.result = Some(astraeus_core::route::line_of_sight(&app.comp, ea, eb).map(|p| Vec3::new(p[0], p[1] + oy, p[2])));
}

fn paint_profile_line(app: &EditorApp, painter: &egui::Painter) {
    if app.tool != ToolId::Profile {
        return;
    }
    let pts: Vec<Pos2> = app.profile_line.iter().flatten().filter_map(|p| project(app, *p)).collect();
    if pts.len() == 2 {
        painter.line_segment([pts[0], pts[1]], UiStroke::new(2.5, theme::accent()));
    }
    for (q, label) in pts.iter().zip(["A", "B"]) {
        painter.circle(*q, 7.0, theme::accent(), UiStroke::new(1.5, Color32::from_rgb(20, 20, 24)));
        painter.text(*q, Align2::CENTER_CENTER, label, FontId::proportional(10.0), Color32::from_rgb(20, 20, 24));
    }
}

fn paint_sight(app: &EditorApp, painter: &egui::Painter) {
    if app.tool != ToolId::Sight {
        return;
    }
    let (ea, eb) = (app.sight.a.map(|p| p + Vec3::Y * app.sight.eye), app.sight.b.map(|p| p + Vec3::Y * app.sight.target));
    if let (Some(a), Some(b), Some(r)) = (ea, eb, &app.sight.result) {
        let (green, red) = (Color32::from_rgb(80, 220, 120), theme::warn());
        let mid = r.unwrap_or(b);
        if let (Some(p), Some(q)) = (project(app, a), project(app, mid)) {
            painter.line_segment([p, q], UiStroke::new(3.0, green));
        }
        if let Some(m) = r
            && let (Some(p), Some(q)) = (project(app, *m), project(app, b))
        {
            painter.line_segment([p, q], UiStroke::new(3.0, red));
            painter.circle_filled(p, 5.0, red);
        }
    }
    for (p, label) in [(ea, "Eye"), (eb, "Target")] {
        if let Some(q) = p.and_then(|p| project(app, p)) {
            painter.circle(q, 6.0, theme::accent(), UiStroke::new(1.5, Color32::from_rgb(20, 20, 24)));
            painter.text(q + egui::vec2(0.0, -14.0), Align2::CENTER_CENTER, label, FontId::proportional(11.0), theme::accent());
        }
    }
}

/// Route check tool (F8): two clicked points, the slope limit, and the last result (route in world space and its
/// length), or `Some(None)` when no walkable route exists.
#[derive(Clone)]
pub struct RouteCheck {
    pub a: Option<Vec3>,
    pub b: Option<Vec3>,
    pub max_slope_deg: f32,
    pub result: Option<Option<(Vec<Vec3>, f32)>>,
}

impl Default for RouteCheck {
    fn default() -> Self {
        Self { a: None, b: None, max_slope_deg: 40.0, result: None }
    }
}

/// Runs the route search between the two points on the current composite.
pub fn check_route(app: &mut EditorApp) {
    let (Some(a), Some(b)) = (app.route.a, app.route.b) else { return };
    let s = app.doc.spec;
    let cell = |p: Vec3| {
        let (gx, gz) = s.world_to_grid(p.x, p.z);
        ((gx.round().max(0.0) as u32).min(s.columns - 1), (gz.round().max(0.0) as u32).min(s.rows - 1))
    };
    // shortcut: runs on the UI thread (≈ tens of ms at 512², seconds at 4096²); move to a job if large maps stall.
    let h = app.comp.heights();
    let found = astraeus_core::route::find_route(&s, h, cell(a), cell(b), app.route.max_slope_deg);
    let oy = s.origin[1];
    app.route.result = Some(found.map(|r| {
        let len = astraeus_core::route::route_length(&s, h, &r);
        let pts = r.iter().map(|&(i, j)| {
            let (x, z) = s.sample_xz(i, j);
            Vec3::new(x, h[(j * s.columns + i) as usize] + oy + 0.3, z)
        });
        (pts.collect(), len)
    }));
}

fn paint_route(app: &EditorApp, painter: &egui::Painter) {
    if app.tool != ToolId::Route {
        return;
    }
    let ok = matches!(app.route.result, Some(Some(_)));
    if let Some(Some((pts, _))) = &app.route.result {
        let line: Vec<Pos2> = pts.iter().filter_map(|p| project(app, *p)).collect();
        painter.add(egui::Shape::line(line, UiStroke::new(3.0, Color32::from_rgb(80, 220, 120))));
    }
    for (p, label) in [(app.route.a, "A"), (app.route.b, "B")] {
        if let Some(q) = p.and_then(|p| project(app, p)) {
            let c = if app.route.result.is_some() && !ok { theme::warn() } else { theme::accent() };
            painter.circle(q, 7.0, c, UiStroke::new(1.5, Color32::from_rgb(20, 20, 24)));
            painter.text(q, Align2::CENTER_CENTER, label, FontId::proportional(10.0), Color32::from_rgb(20, 20, 24));
        }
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
    let blend = app.stamp_blend;
    if (stamp.pro || blend != astraeus_core::stamp::StampBlend::Add) && !app.dialogs.allow(app.edition().check_feature(astraeus_core::Feature::StampLibrary)) {
        return;
    }
    let place = StampPlacement { x: at.x, z: at.z, radius: app.brush.radius, rotation_deg: app.stamp_rotation, intensity: app.stamp_intensity };
    let (rect, change) = stamp_change(&app.doc, &app.comp, &stamp, &place, sign, blend);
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
            if tool == astraeus_core::Tool::Dunes && !shift && !app.dialogs.allow(app.edition().check_feature(astraeus_core::Feature::DuneBrush)) {
                return;
            }
            if tool == astraeus_core::Tool::Hydro && !shift && !app.dialogs.allow(app.edition().check_feature(astraeus_core::Feature::HydraulicErosion)) {
                return;
            }
            let mut op = DabOp::resolve(tool, shift, ctrl, &app.brush, rel(app, p));
            if tool == astraeus_core::Tool::Slope && !shift {
                // Anchor the slope plane at the start point, falling along the local downhill direction (F30).
                let sp = app.doc.spec.spacing;
                let h = |x: f32, z: f32| app.comp.surface_height(x, z);
                let grad = match (h(p.x + sp, p.z), h(p.x - sp, p.z), h(p.x, p.z + sp), h(p.x, p.z - sp)) {
                    (Some(e), Some(w), Some(n), Some(s)) => ((e - w) / (2.0 * sp), (n - s) / (2.0 * sp)),
                    _ => (0.0, 0.0),
                };
                op = DabOp::slope(&app.brush, ctrl, p.x, p.z, rel(app, p), grad);
            }
            start_stroke(app, StrokeKind::Height { op, layer: app.doc.active_layer }, p, at, now);
        }
        ToolId::Biome => {
            let Some(p) = hit else { return };
            if !app.dialogs.allow(app.edition().check_feature(astraeus_core::Feature::Biomes)) {
                return;
            }
            let b = app.biome;
            if !b.is_set_up(&app.doc) {
                let seed = app.doc.next_id as u32;
                app.edit(&format!("Add {} biome", b.label()), |d| b.set_up(d, seed));
                app.notify(format!("{} biome added: its material rules (Paint tab) and plant layers (Plants tab) apply inside what you paint.", b.label()), false);
            }
            start_stroke(app, StrokeKind::Paint { target: PaintTarget::Biome(b), erase: ctrl, opacity: 1.0 }, p, at, now);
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
            let Some(p) = hit else { return };
            let combine = match (shift, ctrl) {
                (true, true) => MaskCombine::Intersect,
                (true, false) => MaskCombine::Union,
                (false, true) => MaskCombine::Subtract,
                _ => app.select_combine,
            };
            match app.select_shape {
                SelectShape::Rectangle | SelectShape::Ellipse => {
                    app.op = ActiveOp::RectSelect { start: p, end: p, combine, ellipse: app.select_shape == SelectShape::Ellipse };
                }
                SelectShape::Lasso => app.op = ActiveOp::Lasso { points: vec![[p.x, p.z]], combine },
                SelectShape::Magic => {
                    let s = app.doc.spec;
                    let (gx, gz) = s.world_to_grid(p.x, p.z);
                    let seed = ((gx.round().max(0.0) as u32).min(s.columns - 1), (gz.round().max(0.0) as u32).min(s.rows - 1));
                    let m = app.magic;
                    let values = astraeus_core::document::magic_mask(&app.comp, seed, m.by_slope, m.tolerance, m.soft, m.contiguous);
                    app.edit("Magic selection", |d| d.combine_selection(&values, combine));
                }
                SelectShape::Polygon => {
                    let close = app.polygon_select.as_ref().is_some_and(|(pts, _)| {
                        let oy = p.y;
                        pts.len() >= 3 && project(app, Vec3::new(pts[0][0], oy, pts[0][1])).is_some_and(|q| q.distance(pos2(at[0], at[1])) <= 10.0)
                    });
                    match &mut app.polygon_select {
                        _ if close => finish_polygon(app),
                        Some((pts, _)) => pts.push([p.x, p.z]),
                        None => app.polygon_select = Some((vec![[p.x, p.z]], combine)),
                    }
                }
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
                        (SplineKind::River | SplineKind::Stream, Some(last)) => ControlPoint { y: cp.y.min(last.y), ..cp },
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
            let ed = app.edition();
            if !app.dialogs.allow(ed.check_splines(app.doc.splines.len() + 1)) {
                return;
            }
            let mut id = 0;
            app.edit(&format!("New {}", kind.slug()), |d| {
                id = d.alloc_id();
                let n = d.splines.iter().filter(|s| s.kind == kind).count() + 1;
                let _ = d.add_spline(ed, Spline::new(id, kind, format!("{} {n}", kind.label()), cp));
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
        ToolId::Pad => {
            let Some(p) = hit else { return };
            let layer = app.doc.active_layer;
            if let Err(e) = app.doc.editable_layer(layer) {
                app.notify(e.to_string(), true);
                return;
            }
            let level = if ctrl { app.brush.flatten_elevation } else { rel(app, p) };
            let (rect, change) = astraeus_core::ops::pad_change(&app.comp, p.x, p.z, level, &app.pad);
            let before = app.doc.clone();
            let (_, w) = astraeus_core::ops::pad_weights(&app.doc.spec, p.x, p.z, &app.pad);
            app.doc.mark_clearing(rect, &w); // F101: plant layers with clearings skip the pad
            let _ = app.doc.apply_height_change(layer, rect, &change); // editable checked above
            {
                app.after_change(&before);
                app.commit("Building pad");
            }
        }
        ToolId::Crater => {
            let Some(p) = hit else { return };
            if !app.dialogs.allow(app.edition().check_feature(astraeus_core::Feature::CraterTool)) {
                return;
            }
            let layer = app.doc.active_layer;
            if let Err(e) = app.doc.editable_layer(layer) {
                app.notify(e.to_string(), true);
                return;
            }
            let (rect, change) = astraeus_core::ops::crater_change(&app.comp, p.x, p.z, app.brush.radius, &app.crater);
            app.crater.seed = app.crater.seed.wrapping_add(1);
            let before = app.doc.clone();
            if app.doc.apply_height_change(layer, rect, &change).unwrap_or(false) {
                app.after_change(&before);
                app.commit("Crater");
            }
        }
        ToolId::Grab => {
            let Some(p) = hit else { return };
            let layer = app.doc.active_layer;
            if let Err(e) = app.doc.editable_layer(layer) {
                app.notify(e.to_string(), true);
                return;
            }
            app.op = ActiveOp::Grab { start: p, start_screen: at, before: Box::new(app.doc.clone()), orig: Box::new(app.comp.clone()), lift: ctrl, layer };
        }
        ToolId::PathPaint => {
            let Some(p) = hit else { return };
            if let Err(e) = app.doc.editable_layer(app.doc.active_layer) {
                app.notify(e.to_string(), true);
                return;
            }
            app.op = ActiveOp::PathPaint { points: vec![[p.x, p.z]] };
        }
        ToolId::Profile => {
            let Some(p) = hit else { return };
            app.profile_line = match app.profile_line {
                [Some(a), None] => [Some(a), Some(p)],
                _ => [Some(p), None],
            };
        }
        ToolId::Sight => {
            let Some(p) = hit else { return };
            if !app.dialogs.allow(app.edition().check_feature(astraeus_core::Feature::LineOfSight)) {
                return;
            }
            if app.sight.a.is_none() || app.sight.b.is_some() {
                app.sight = SightCheck { a: Some(p), eye: app.sight.eye, target: app.sight.target, ..Default::default() };
            } else {
                app.sight.b = Some(p);
                check_sight(app);
            }
        }
        ToolId::Route => {
            let Some(p) = hit else { return };
            if app.route.a.is_none() || app.route.b.is_some() {
                app.route = crate::viewport::RouteCheck { a: Some(p), max_slope_deg: app.route.max_slope_deg, ..Default::default() };
            } else {
                app.route.b = Some(p);
                check_route(app);
            }
        }
        ToolId::Marker => {
            if let Some(id) = pick_marker(app, at) {
                app.selected_marker = Some(id);
                return;
            }
            let Some(p) = hit else { return };
            if !app.dialogs.allow(app.edition().check_feature(astraeus_core::Feature::Markers)) {
                return;
            }
            if app.doc.markers.len() >= astraeus_core::markers::MAX_MARKERS {
                app.notify(format!("A project holds at most {} markers.", astraeus_core::markers::MAX_MARKERS), true);
                return;
            }
            let kind = app.marker_kind;
            let mut id = 0;
            app.edit(&format!("Place {} marker", kind.label().to_lowercase()), |d| {
                id = d.alloc_id();
                let name = astraeus_core::markers::next_name(&d.markers, kind);
                d.markers.push(astraeus_core::markers::Marker::new(id, kind, name, [p.x, p.y - oy, p.z]));
            });
            app.selected_marker = Some(id);
        }
    }
}

/// Lake filler (F44): a lake seeded at the click, its surface just under the basin's spill level.
fn fill_basin_at(app: &mut EditorApp, at: [f32; 2]) {
    let Some(p) = pick_at(app, at) else { return };
    let s = app.doc.spec;
    let seed = astraeus_core::water::nearest_sample(&s, p.x as f64, p.z as f64);
    let Some(level) = astraeus_core::water::spill_level(&s, app.comp.heights(), seed) else {
        app.notify("That spot is not in a basin: water would run off. Click inside a hollow.", true);
        return;
    };
    let surface = level - 0.1; // just under the rim, so the fill stays in this basin
    app.edit("Fill basin with a lake", |d| {
        let id = d.alloc_id();
        let n = d.lakes.len() + 1;
        d.lakes.push(astraeus_core::water::Lake::new(id, format!("Lake {n}"), [p.x, p.z], surface));
    });
    app.notify(format!("Lake filled to {surface:.2} studs (the basin overflows at {level:.2}). Adjust the surface in the Lakes list."), false);
}

/// Cut/fill heat overlay (F36, Pro): translucent quads on a grid of at most 128 × 128 cells just above the terrain,
/// red where ground was removed and blue where it was added, opacity ∝ |change| / largest change (≥ 1 stud).
fn cut_fill_overlay(app: &EditorApp, tris: &mut Vec<ColorVertex>) {
    let Some(reference) = app.cut_fill_ref.as_ref().filter(|_| app.cut_fill_show) else { return };
    let s = app.doc.spec;
    let h = app.comp.heights();
    if reference.len() != h.len() || app.edition().check_feature(astraeus_core::Feature::CutFill).is_err() {
        return;
    }
    let (c, r) = (s.columns as usize, s.rows as usize);
    let step = c.max(r).div_ceil(128).max(1);
    let scale = h.iter().zip(reference).map(|(a, b)| (a - b).abs()).fold(1.0f32, f32::max);
    let oy = s.origin[1];
    for j in (0..r.saturating_sub(1)).step_by(step) {
        for i in (0..c.saturating_sub(1)).step_by(step) {
            let k = j * c + i;
            let d = h[k] - reference[k];
            if d.abs() < 0.05 {
                continue;
            }
            let a = (d.abs() / scale).sqrt().clamp(0.15, 0.75);
            let col = if d < 0.0 { [0.95, 0.25, 0.2, a] } else { [0.2, 0.45, 0.95, a] };
            let (i1, j1) = ((i + step).min(c - 1), (j + step).min(r - 1));
            let v = |i: usize, j: usize| {
                let (x, z) = s.sample_xz(i as u32, j as u32);
                ColorVertex { pos: [x, h[j * c + i] + oy + 0.4, z], color: col }
            };
            let (p00, p10, p11, p01) = (v(i, j), v(i1, j), v(i1, j1), v(i, j1));
            tris.extend_from_slice(&[p00, p10, p11, p00, p11, p01]);
        }
    }
}

/// Symmetry centre (F10): the middle of the terrain footprint.
/// shortcut: fixed at the terrain centre; add a draggable axis if users need off-centre symmetry.
pub fn symmetry_centre(app: &EditorApp) -> [f32; 2] {
    let s = app.doc.spec;
    let (w, l) = s.footprint();
    [s.origin[0] + w * 0.5, s.origin[2] + l * 0.5]
}

/// Applies the polygon being clicked (F20; Enter, or a click on the first point). Fewer than 3 points: discarded.
pub fn finish_polygon(app: &mut EditorApp) {
    let Some((pts, combine)) = app.polygon_select.take() else { return };
    if pts.len() >= 3 {
        let feather = app.selection_feather;
        app.edit("Polygon selection", |d| d.select_polygon(&pts, feather, combine));
    }
}

/// The marker drawn within 10 px of the pointer, nearest first.
fn pick_marker(app: &EditorApp, at: [f32; 2]) -> Option<u64> {
    let oy = app.doc.spec.origin[1];
    let at = pos2(at[0], at[1]);
    app.doc
        .markers
        .iter()
        .filter_map(|m| project(app, Vec3::new(m.position[0], m.position[1] + oy, m.position[2])).map(|q| (m.id, q.distance(at))))
        .filter(|(_, d)| *d <= 10.0)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, _)| id)
}

/// Markers as coloured pins with their names (always shown; they are few and matter for gameplay).
fn paint_markers(app: &EditorApp, painter: &egui::Painter) {
    let oy = app.doc.spec.origin[1];
    for m in &app.doc.markers {
        let Some(q) = project(app, Vec3::new(m.position[0], m.position[1] + oy, m.position[2])) else { continue };
        let [r, g, b] = m.kind.color();
        let selected = app.selected_marker == Some(m.id);
        if let Some(e) = m.span.as_ref().and_then(|s| project(app, Vec3::new(s.end[0], s.end[1] + oy, s.end[2]))) {
            painter.line_segment([q, e], UiStroke::new(if selected { 5.0 } else { 3.5 }, Color32::from_rgba_unmultiplied(r, g, b, 200)));
            painter.circle_filled(e, 3.5, Color32::from_rgb(r, g, b));
        }
        painter.line_segment([q, q - vec2(0.0, 14.0)], UiStroke::new(2.0, Color32::from_rgb(r, g, b)));
        painter.circle(q - vec2(0.0, 14.0), if selected { 6.0 } else { 4.5 }, Color32::from_rgb(r, g, b), UiStroke::new(if selected { 2.0 } else { 1.0 }, if selected { Color32::WHITE } else { Color32::from_rgb(20, 20, 24) }));
        painter.text(q + vec2(8.0, -14.0), Align2::LEFT_CENTER, &m.name, FontId::proportional(11.0), theme::text());
    }
}

fn start_stroke(app: &mut EditorApp, kind: StrokeKind, p: Vec3, at: [f32; 2], now: f64) {
    match Stroke::begin(&app.doc, kind, app.brush, p.x, p.z, now) {
        Ok(mut stroke) => {
            stroke.set_pressure(app.pressure);
            stroke.set_symmetry(app.symmetry, symmetry_centre(app));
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
        Grab,
        None,
    }
    let k = match &app.op {
        ActiveOp::Stroke(_) => K::Stroke,
        ActiveOp::RectSelect { .. } | ActiveOp::Lasso { .. } | ActiveOp::PathPaint { .. } => K::Rect,
        ActiveOp::Grab { .. } => K::Grab,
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
            if let Some(p) = pick_at(app, at) {
                match &mut app.op {
                    ActiveOp::RectSelect { end, .. } => *end = p,
                    ActiveOp::Lasso { points, .. } | ActiveOp::PathPaint { points } => points.push([p.x, p.z]),
                    _ => {}
                }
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
        K::Grab => grab_moved(app, at),
        K::None => {}
    }
}

/// Grab / lift (F18): restores the document from the drag start and applies the change for the current pointer.
/// Drag: the cursor is tracked on the horizontal plane through the start point (not the moving surface).
/// Ctrl (lift): screen-vertical movement raises or lowers, scaled by the brush radius (one radius per 200 px).
fn grab_moved(app: &mut EditorApp, at: [f32; 2]) {
    let ActiveOp::Grab { start, start_screen, before, orig, lift, layer } = &app.op else { return };
    let (start, start_screen, lift, layer) = (*start, *start_screen, *lift, *layer);
    let (x, y, a) = ndc(app, at);
    let (o, d) = app.camera.ray(x, y, a);
    let (delta, up) = if lift {
        ([0.0, 0.0], (start_screen[1] - at[1]) / 200.0 * app.brush.radius)
    } else if d.y.abs() > 1e-4 {
        let t = (start.y - o.y) / d.y;
        let p = o + d * t.max(0.0);
        ([p.x - start.x, p.z - start.z], 0.0)
    } else {
        return;
    };
    let r = app.brush.radius;
    let reach = r + delta[0].abs().max(delta[1].abs());
    let rect = world_rect(&app.doc.spec, start.x - reach, start.z - reach, start.x + reach, start.z + reach);
    let change = astraeus_core::ops::grab_change(orig, rect, [start.x, start.z], delta, up, r, app.brush.falloff);
    let mut doc = (**before).clone();
    let _ = doc.apply_height_change(layer, rect, &change);
    let cur = std::mem::replace(&mut app.doc, doc);
    app.after_change(&cur);
}

fn finish(app: &mut EditorApp) {
    match std::mem::replace(&mut app.op, ActiveOp::None) {
        ActiveOp::Stroke(s) => {
            if let Some((label, _)) = s.stroke.finish() {
                app.commit(&label);
            }
        }
        ActiveOp::RectSelect { start, end, combine, ellipse } => {
            let (x0, x1) = (start.x.min(end.x), start.x.max(end.x));
            let (z0, z1) = (start.z.min(end.z), start.z.max(end.z));
            let feather = app.selection_feather;
            if (x1 - x0) < app.doc.spec.spacing && (z1 - z0) < app.doc.spec.spacing {
                // A click without a drag clears the selection (Replace) or does nothing.
                if combine == MaskCombine::Replace {
                    app.run(crate::app::Command::SelectNone);
                }
                return;
            }
            let poly = if ellipse { ellipse_polygon([x0, z0], [x1, z1]) } else { vec![[x0, z0], [x1, z0], [x1, z1], [x0, z1]] };
            app.edit(if ellipse { "Ellipse selection" } else { "Rectangle selection" }, |d| d.select_polygon(&poly, feather, combine));
        }
        ActiveOp::Lasso { points, combine } => {
            let poly = simplify_lasso(&points, app.doc.spec.spacing, 256);
            if poly.len() >= 3 {
                let feather = app.selection_feather;
                app.edit("Lasso selection", |d| d.select_polygon(&poly, feather, combine));
            }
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
        ActiveOp::Grab { before, lift, .. } => {
            if app.doc.changed_region(&before).is_some() {
                app.commit(if lift { "Lift" } else { "Grab" });
            }
        }
        ActiveOp::PathPaint { points } => {
            let before = app.doc.clone();
            let (layer, pp) = (app.doc.active_layer, app.path_paint);
            match app.doc.paint_path(layer, &app.comp, &points, pp.width, pp.softness, pp.material) {
                Ok(true) => {
                    app.after_change(&before);
                    app.commit("Paint path");
                }
                Ok(false) => {}
                Err(e) => app.notify(e.to_string(), true),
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
            // Settings-only tabs (Water, Plants, Export) have no tool: clicks there only navigate.
            Action::StrokeBegin { at, shift, ctrl } if !app.workspace.tools().is_empty() => begin(app, at, shift, ctrl, now),
            Action::StrokeBegin { at, .. } if app.workspace == crate::tools::Workspace::Water && app.lake_click => fill_basin_at(app, at),
            Action::StrokeBegin { .. } => {}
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
        app.polygon_select = None;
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
    let (lines, mut tris) = overlay_geometry(app);
    // Product shots show the terrain only: no boundary, axes or spline guide lines.
    let lines = if app.clean_view { Vec::new() } else { lines };
    // Roblox material colours (seasons F62, tints F66) recolour the material view, as Studio would.
    let overrides = app.doc.roblox_settings.as_ref().map(|r| r.effective_colors());
    let overrides = overrides.as_ref();
    // The view shows how each material looks rendered in Roblox (not the duller colormap key).
    let palette: Vec<[f32; 4]> = astraeus_core::Material::ALL
        .iter()
        .map(|m| {
            let c = m.display_linear(overrides.and_then(|o| o.get(m.enum_name())).copied());
            [c[0], c[1], c[2], m.variation()]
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
    // Roblox water preview (§8.2) replaces the flat water plane: ocean, lakes and river channels.
    if app.view.water {
        tris.extend_from_slice(crate::water_ui::water_mesh(app));
    }
    cut_fill_overlay(app, &mut tris);
    let water: Option<f32> = None;
    // [wave2:B] begin
    crate::vegetation_ui::prepare(app);
    // [wave2:B] end
    // F119: a playing flythrough moves the camera first; a recording saves every frame.
    if let Some(frame) = app.flythrough_tick() {
        app.capture.shot = Some(frame);
    }
    let fi = FrameInputs {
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
    };
    let recreated = app.renderer.render(&app.rs.device, &app.rs.queue, fi);
    // F114: capture the 3D view; another background is drawn into a second render, then the normal frame again.
    let capture = app.capture.due(app.history.state_id());
    let mut shot = None;
    if capture.is_some() {
        let bg = app.capture.background.clear();
        // Clean capture: no brush, editor masks or spline/tool lines; no ground grid over a custom background.
        let mut cap_fi = fi;
        cap_fi.brush = None;
        cap_fi.lines = &[];
        cap_fi.view = astraeus_render::ViewOptions { show_protection: false, show_selection: false, show_layer_mask: false, grid: fi.view.grid && bg.is_none(), ..fi.view };
        if let Some(c) = bg {
            app.renderer.clear = c;
        }
        app.renderer.render(&app.rs.device, &app.rs.queue, cap_fi);
        shot = app.renderer.read_view(&app.rs.device, &app.rs.queue);
        app.renderer.clear = astraeus_render::DEFAULT_CLEAR;
        app.renderer.render(&app.rs.device, &app.rs.queue, fi);
    }
    // F140: the share file's thumbnail is a clean capture of this frame.
    let share_path = app.share_export.take();
    let mut share_shot = None;
    if share_path.is_some() {
        let mut cap_fi = fi;
        cap_fi.brush = None;
        cap_fi.lines = &[];
        cap_fi.view = astraeus_render::ViewOptions { show_protection: false, show_selection: false, show_layer_mask: false, ..fi.view };
        app.renderer.render(&app.rs.device, &app.rs.queue, cap_fi);
        share_shot = app.renderer.read_view(&app.rs.device, &app.rs.queue);
        app.renderer.render(&app.rs.device, &app.rs.queue, fi);
    }
    // F120: render the before snapshot and the current terrain for the HTML slider page (while `fi` is alive).
    let ba_path = app.ba_export.take();
    let mut ba_views = None;
    if ba_path.is_some() {
        let full = app.doc.spec.full_rect();
        if let Some(before) = app.compare.as_ref().filter(|c| *c.spec() == app.doc.spec) {
            let mut cap_fi = fi;
            cap_fi.brush = None;
            cap_fi.lines = &[];
            cap_fi.view = astraeus_render::ViewOptions { show_protection: false, show_selection: false, show_layer_mask: false, ..fi.view };
            app.renderer.upload_heights(&app.rs.queue, before, full);
            app.renderer.render(&app.rs.device, &app.rs.queue, cap_fi);
            let a = app.renderer.read_view(&app.rs.device, &app.rs.queue);
            app.renderer.upload_heights(&app.rs.queue, &app.comp, full);
            app.renderer.render(&app.rs.device, &app.rs.queue, cap_fi);
            let b = app.renderer.read_view(&app.rs.device, &app.rs.queue);
            app.renderer.render(&app.rs.device, &app.rs.queue, fi);
            ba_views = Some((a, b));
        }
        app.dirty = Some(full); // restores the Roblox preview or Before view if one is on
    }
    if let (Some(path), Some((size, rgba))) = (capture, shot) {
        crate::capture::save_png_async(app, path, size, rgba);
    }
    if let Some(path) = share_path {
        let doc = app.doc.clone();
        std::thread::spawn(move || {
            let thumb = share_shot.map(|(size, px)| crate::capture::thumbnail_png(size, &px, 512)).unwrap_or_default();
            if let Err(e) = astraeus_project::share::encode_share(&doc, &thumb).and_then(|b| std::fs::write(&path, b).map_err(|e| e.to_string())) {
                eprintln!("share {}: {e}", path.display());
            }
        });
        app.notify("Shared project file saved (project + thumbnail).", false);
    }
    if let Some(path) = ba_path {
        match ba_views {
            None => app.notify("Take a before snapshot first (View … › Take before snapshot).", true),
            Some((a, b)) => {
                if let (Some((size, a)), Some((_, b))) = (a, b) {
                    let title = app.project_path.as_ref().and_then(|p| p.file_stem()).map_or("Terrain".to_string(), |s| s.to_string_lossy().into_owned());
                    std::thread::spawn(move || {
                        let r = crate::capture::encode_png(size, &a).and_then(|pa| crate::capture::encode_png(size, &b).map(|pb| (pa, pb))).and_then(|(pa, pb)| {
                            std::fs::write(&path, crate::capture::before_after_html(&format!("{title}: before and after"), &pa, &pb, size)).map_err(|e| e.into())
                        });
                        if let Err(e) = r {
                            eprintln!("before/after {}: {e}", path.display());
                        }
                    });
                    app.notify("Before/after page saved.", false);
                }
            }
        }
    }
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
    if app.clean_view {
        return;
    }
    paint_control_points(app, &painter);
    paint_markers(app, &painter);
    paint_route(app, &painter);
    paint_sight(app, &painter);
    paint_profile_line(app, &painter);
    if let Some((_, pts, _)) = &app.autofix {
        for q in pts.iter().filter_map(|p| project(app, *p)) {
            painter.circle_stroke(q, 5.0, UiStroke::new(2.0, theme::warn()));
        }
    }
    paint_gizmo(app, &painter, rect);
    paint_hud(app, &painter, rect);
    // Bottom centre of the space between the tool strip and the settings panel.
    let left = rect.left() + if app.settings.left_panel && !app.workspace.tools().is_empty() { 66.0 } else { 0.0 };
    let right = rect.right() - if app.settings.right_panel { crate::panels::PROPS_WIDTH + 44.0 } else { 0.0 };
    let at = pos2((left + right) / 2.0, rect.bottom() - theme::GAP * 2.0 - crate::panels::STATUS_HEIGHT);
    egui::Area::new(egui::Id::unique("view_toolbar")).order(egui::Order::Middle).pivot(Align2::CENTER_BOTTOM).fixed_pos(at).show(&ctx, |ui| {
        theme::floating().show(ui, |ui| crate::panels::view_toolbar(app, ui));
    });
    if response.hovered() && app.op.is_none() {
        ctx.set_cursor_icon(match app.controller.mode() {
            Mode::Orbit | Mode::Pan => egui::CursorIcon::Grabbing,
            _ if app.tool == ToolId::Objects || app.workspace.tools().is_empty() => egui::CursorIcon::Default,
            _ => egui::CursorIcon::Crosshair,
        });
    }
}


fn brush_visual(app: &EditorApp, pf: &crate::interaction::PointerFrame) -> Option<BrushVisual> {
    if app.workspace.tools().is_empty() {
        return None;
    }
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
                DabOp::Plateau { target, sign } => (if sign < 0.0 { [0.20, 0.55, 1.0] } else { [0.25, 0.85, 0.75] }, Some(oy + target)),
                DabOp::Sharpen => ([0.95, 0.85, 0.35], None),
                DabOp::Erode => ([0.80, 0.60, 0.40], None),
                DabOp::Terrace => ([0.75, 0.55, 0.95], None),
                _ => ([0.95, 0.55, 0.12], None),
            };
            (c, fy, app.brush.radius, falloff(app.brush.falloff))
        }
        ToolId::Protect => (if pf.ctrl { [0.6, 0.6, 0.6] } else { [0.90, 0.25, 0.20] }, None, app.brush.radius, falloff(app.brush.falloff)),
        ToolId::SelectBrush => (if pf.ctrl { [0.6, 0.6, 0.6] } else { [0.95, 0.75, 0.30] }, None, app.brush.radius, falloff(app.brush.falloff)),
        ToolId::Material => {
            (app.paint_material.display_linear(None), None, app.brush.radius, 3)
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
    let tris = Vec::new();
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
    crate::objects_ui::placeholder_lines(app, &mut lines);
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
        }
    }
    // Ramp preview.
    if app.tool == ToolId::Ramp
        && let Some(a) = app.ramp.start {
            let b = app.ramp.end.or_else(|| app.hover.map(|h| [h.x, h.z, h.y - oy])).unwrap_or(a);
            let (pa, pb) = (Vec3::new(a[0], a[2] + oy, a[1]), Vec3::new(b[0], b[2] + oy, b[1]));
            push_line(&mut lines, pa, pb, [0.55, 0.5, 1.0, 1.0]);
            let p = app.ramp.params().unwrap_or(RampParams { start: a, end: b, width: 24.0, falloff: 16.0 });
            let dir = (pb - pa).with_y(0.0).normalize_or_zero();
            let side = Vec3::new(-dir.z, 0.0, dir.x);
            for (w, al) in [(p.width * 0.5, 0.8), (p.width * 0.5 + p.falloff, 0.35)] {
                for sgn in [-1.0, 1.0] {
                    push_line(&mut lines, pa + side * w * sgn, pb + side * w * sgn, [0.55, 0.5, 1.0, al]);
                }
            }
        }
    // Shape selection preview (rectangle, ellipse, lasso, polygon in progress), drawn just above the terrain.
    let outline: Option<(Vec<[f32; 2]>, bool)> = match &app.op {
        ActiveOp::RectSelect { start, end, ellipse, .. } => Some((
            if *ellipse { ellipse_polygon([start.x, start.z], [end.x, end.z]) } else { vec![[start.x, start.z], [end.x, start.z], [end.x, end.z], [start.x, end.z]] },
            true,
        )),
        ActiveOp::Lasso { points, .. } | ActiveOp::PathPaint { points } => Some((points.clone(), false)),
        _ => app.polygon_select.as_ref().map(|(p, _)| {
            let mut p = p.clone();
            p.extend(app.hover.map(|h| [h.x, h.z]));
            (p, false)
        }),
    };
    // Symmetry axes (F10) while a brush tool is active.
    let brush_tool = matches!(app.tool, ToolId::Sculpt(_) | ToolId::Protect | ToolId::SelectBrush | ToolId::Material);
    if brush_tool && app.symmetry != astraeus_core::stroke::Symmetry::Off {
        use astraeus_core::stroke::Symmetry;
        let c = symmetry_centre(app);
        let (w, l) = app.doc.spec.footprint();
        let reach = w.max(l) * 0.75;
        let dirs: Vec<f32> = match app.symmetry {
            Symmetry::MirrorX => vec![90.0],
            Symmetry::MirrorZ => vec![0.0],
            Symmetry::MirrorXZ => vec![0.0, 90.0],
            Symmetry::Radial(n) => (0..n.clamp(2, 16)).map(|k| k as f32 * 360.0 / n.clamp(2, 16) as f32).collect(),
            Symmetry::Off => vec![],
        };
        let radial = matches!(app.symmetry, Symmetry::Radial(_));
        for d in dirs {
            let (s, co) = d.to_radians().sin_cos();
            let a = if radial { [c[0], c[1]] } else { [c[0] - co * reach, c[1] - s * reach] };
            let b = [c[0] + co * reach, c[1] + s * reach];
            // Drawn in short pieces so the line follows the terrain.
            let steps = 64;
            let pt = |t: f32| {
                let (x, z) = (a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t);
                Vec3::new(x, app.comp_height_world(x, z).unwrap_or(0.0) + 1.5, z)
            };
            for k in 0..steps {
                push_line(&mut lines, pt(k as f32 / steps as f32), pt((k + 1) as f32 / steps as f32), [0.45, 0.8, 1.0, 1.0]);
            }
        }
    }
    if let Some((pts, closed)) = outline {
        let y = |p: [f32; 2]| app.comp_height_world(p[0], p[1]).unwrap_or(0.0) + 1.0;
        let n = pts.len();
        for k in 0..n.saturating_sub(if closed { 0 } else { 1 }) {
            let (a, b) = (pts[k], pts[(k + 1) % n]);
            push_line(&mut lines, Vec3::new(a[0], y(a), a[1]), Vec3::new(b[0], y(b), b[1]), [0.95, 0.75, 0.3, 1.0]);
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
                let fill = if outside { theme::warn() } else if active { theme::accent() } else if selected { Color32::from_rgb(235, 235, 240) } else { Color32::from_rgb(150, 155, 165) };
                painter.circle(p, r, fill, UiStroke::new(1.0, Color32::from_rgb(20, 20, 24)));
                if active {
                    for h in c.handle_in.iter().chain(c.handle_out.iter()) {
                        if let Some(q) = project(app, Vec3::new(c.x + h[0], c.y + h[1] + oy, c.z + h[2])) {
                            painter.line_segment([p, q], UiStroke::new(1.0, theme::accent()));
                            painter.circle_filled(q, 3.5, theme::accent());
                        }
                    }
                }
                if selected && k == 0 {
                    painter.text(p + vec2(8.0, -8.0), Align2::LEFT_BOTTOM, &s.name, FontId::proportional(11.0), theme::text());
                }
            }
        }
    }
}

fn paint_gizmo(app: &EditorApp, painter: &egui::Painter, rect: egui::Rect) {
    // Above the floating status line.
    let c = pos2(rect.left() + 46.0, rect.bottom() - 46.0 - crate::panels::STATUS_HEIGHT - theme::GAP);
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

/// HUD text starts right of the floating tool strip.
const HUD_X: f32 = 72.0;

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
    let mut line = format!("{proj}{view}");
    if app.roblox_preview {
        line += " · Roblox preview (approx.)";
    }
    painter.text(rect.min + vec2(HUD_X, 70.0), Align2::LEFT_TOP, line, FontId::proportional(13.0), theme::text_dim());
    let layer = app.doc.layer(app.doc.active_layer).map_or("none".to_string(), |l| l.name.clone());
    if app.show_before {
        painter.text(rect.min + vec2(HUD_X, 88.0), Align2::LEFT_TOP, "Showing the BEFORE snapshot (edits still apply to the current terrain)", FontId::proportional(13.0), theme::warn());
    }
    let target = match app.tool {
        _ if app.workspace.tools().is_empty() => "Navigate: drag with the middle mouse button to orbit, scroll to zoom".into(),
        ToolId::Sculpt(_) | ToolId::Grab | ToolId::Crater | ToolId::Pad | ToolId::Ramp | ToolId::Stamp | ToolId::PathPaint => format!("Editing layer: {layer}"),
        ToolId::Protect if app.mask_to_layer => format!("Painting mask of layer: {layer}"),
        ToolId::Protect => "Painting protection mask".into(),
        ToolId::SelectBrush | ToolId::SelectRect => "Editing selection".into(),
        ToolId::Spline(_) => "Editing splines (modifiers above all layers)".into(),
        ToolId::Material => format!("Painting material: {}", app.paint_material.display_name()),
        ToolId::Biome => format!("Painting biome: {}", app.biome.label()),
        ToolId::Objects => "Editing supporting meshes".into(),
        ToolId::Marker => format!("Placing {} markers", app.marker_kind.label().to_lowercase()),
        ToolId::Route => "Checking a walkable route (read only)".into(),
        ToolId::Sight => "Checking line of sight (read only)".into(),
        ToolId::Profile => "Measuring (read only)".into(),
    };
    painter.text(rect.min + vec2(HUD_X, 88.0), Align2::LEFT_TOP, target, FontId::proportional(13.0), theme::text_dim());
    if !app.op.is_none() {
        painter.text(rect.min + vec2(HUD_X, 106.0), Align2::LEFT_TOP, "Esc cancels", FontId::proportional(13.0), theme::accent());
    }
    if app.placing.is_some() {
        painter.text(rect.center_top() + vec2(0.0, 64.0), Align2::CENTER_TOP, "Click to add points · Enter or double-click finishes · Esc cancels", FontId::proportional(14.0), theme::accent());
    }
    if app.tool == ToolId::Ramp {
        let msg = match (app.ramp.start, app.ramp.end) {
            (None, _) => "Click the ramp start",
            (Some(_), None) => "Click the ramp end",
            _ => "Enter or Apply builds the ramp · Esc clears",
        };
        painter.text(rect.center_top() + vec2(0.0, 64.0), Align2::CENTER_TOP, msg, FontId::proportional(14.0), theme::accent());
    }
}
