//! Top bar, tool strip, right-hand properties / layers / scene, and status bar.

use astraeus_core::document::{BlendMode, MaskCombine};
use astraeus_core::material::{Material, MaterialRule, RuleMask};
use astraeus_core::ops::OperationSpec;
use astraeus_core::spline::{ControlPoint, SplineKind};
use astraeus_core::{BrushSettings, Falloff, FlattenTarget, Tool};
use astraeus_render::ColorMode;
use eframe::egui::{self, Align2, Color32, FontId, RichText, Sense, Stroke as UiStroke, pos2, vec2};

use crate::app::{Command, EditorApp};
use crate::jobs::Kind;
use crate::theme;
use crate::tools::{self, Group, ToolId};

fn tip(label: &str, ctx: &egui::Context, cmd: &Command) -> String {
    let sc = crate::app::commands().into_iter().find(|c| &c.cmd == cmd).and_then(|c| c.shortcut);
    match sc {
        Some(s) => format!("{label} ({})", ctx.format_shortcut(&s)),
        None => label.to_owned(),
    }
}

pub fn top_bar(app: &mut EditorApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let queued = std::cell::RefCell::new(Vec::<Command>::new());
    let idle = app.op.is_none();
    let file_busy = app.jobs.busy(Kind::File);
    egui::MenuBar::new().ui(ui, |ui| {
        ui.label(RichText::new("ASTRAEUS").color(theme::ACCENT).strong().size(13.0));
        ui.add_space(4.0);
        let item = |ui: &mut egui::Ui, label: &str, cmd: Command, enabled: bool| {
            let sc = crate::app::commands().into_iter().find(|c| c.cmd == cmd).and_then(|c| c.shortcut);
            let mut b = egui::Button::new(label);
            if let Some(s) = sc {
                b = b.shortcut_text(ctx.format_shortcut(&s));
            }
            if ui.add_enabled(enabled, b).clicked() {
                queued.borrow_mut().push(cmd);
                ui.close();
            }
        };
        ui.menu_button("File", |ui| {
            item(ui, "New terrain…", Command::New, idle);
            item(ui, "Open…", Command::Open, idle && !file_busy);
            ui.menu_button("Open recent", |ui| {
                if app.settings.recent.is_empty() {
                    ui.label(RichText::new("No recent projects").color(theme::TEXT_DIM));
                }
                for p in app.settings.recent.clone() {
                    let exists = std::path::Path::new(&p).exists();
                    let r = ui.add_enabled(exists, egui::Button::new(&p));
                    let r = r.on_disabled_hover_text("File not found");
                    if r.clicked() {
                        app.request(Command::OpenPath(p.clone().into()));
                        ui.close();
                    }
                }
            });
            ui.separator();
            item(ui, "Save", Command::Save, idle && !file_busy);
            item(ui, "Save as…", Command::SaveAs, idle && !file_busy);
            item(ui, "Export for Roblox…", Command::Export, idle);
            ui.separator();
            item(ui, "New project from heightmap…", Command::NewFromHeightmap, idle && !file_busy);
            item(ui, "Import heightmap as layer…", Command::ImportHeightmapLayer, idle && !file_busy);
            item(ui, "Replace base terrain from heightmap…", Command::ReplaceBaseFromHeightmap, idle && !file_busy);
            item(ui, "Import mesh (OBJ)…", Command::ImportMesh, idle && !file_busy);
            item(ui, "Load stamp image (PNG)…", Command::LoadStamp, !file_busy);
            ui.separator();
            item(ui, "Settings…", Command::Settings, true);
            item(ui, "Quit", Command::Quit, true);
        });
        ui.menu_button("Edit", |ui| {
            let u = app.history.undo_label().map(|l| format!("Undo {l}")).unwrap_or("Undo".into());
            let r = app.history.redo_label().map(|l| format!("Redo {l}")).unwrap_or("Redo".into());
            item(ui, &u, Command::Undo, app.history.can_undo() && idle);
            item(ui, &r, Command::Redo, app.history.can_redo() && idle);
            ui.separator();
            item(ui, "Select all", Command::SelectAll, idle);
            item(ui, "Deselect", Command::SelectNone, idle && app.doc.selection_active);
            item(ui, "Invert selection", Command::InvertSelection, idle);
            item(ui, "Protect selection", Command::ProtectSelection, idle && app.doc.selection_active);
            item(ui, "Clear protection", Command::ClearProtection, idle);
            item(ui, "Invert protection", Command::InvertProtection, idle);
            ui.separator();
            item(ui, "Delete selected", Command::DeleteSelected, idle);
            item(ui, "Command palette…", Command::Palette, true);
        });
        ui.menu_button("View", |ui| {
            item(ui, "Frame terrain", Command::FrameAll, true);
            item(ui, "Frame selection", Command::FrameSelection, true);
            item(ui, "Top", Command::ViewTop, true);
            item(ui, "Front", Command::ViewFront, true);
            item(ui, "Side", Command::ViewSide, true);
            item(ui, if app.camera.ortho { "Perspective" } else { "Orthographic" }, Command::ToggleOrtho, true);
            ui.separator();
            for m in ColorMode::ALL {
                item(ui, &format!("{}{}", if app.view.color_mode == m { "> " } else { "   " }, m.label()), Command::ColorMode(m), true);
            }
            ui.separator();
            ui.checkbox(&mut app.view.grid, "Ground grid and axes");
            ui.checkbox(&mut app.view.wireframe, "Wireframe overlay");
            let mut contours = app.view.contour_interval > 0.0;
            if ui.checkbox(&mut contours, "Contour lines").changed() {
                app.request(Command::ToggleContours);
            }
            ui.checkbox(&mut app.view.show_protection, "Protection overlay");
            ui.checkbox(&mut app.view.show_selection, "Selection overlay");
            ui.checkbox(&mut app.view.water, "Water preview");
            let mut rp = app.roblox_preview;
            if ui.checkbox(&mut rp, "Roblox-resolution preview (approx.)").changed() {
                app.request(Command::ToggleRobloxPreview);
            }
            ui.separator();
            ui.checkbox(&mut app.settings.left_panel, "Tool strip");
            ui.checkbox(&mut app.settings.right_panel, "Properties, layers and scene");
        });
        ui.menu_button("Terrain", |ui| {
            item(ui, "Procedural noise…", Command::Noise, idle);
            item(ui, "Thermal erosion…", Command::Thermal, idle);
            item(ui, "Hydraulic erosion…", Command::Hydraulic, idle);
            ui.separator();
            item(ui, "Add layer", Command::AddLayer, idle);
            item(ui, "Merge layer down", Command::MergeDown, idle);
            item(ui, "Bake all layers into base", Command::BakeLayers, idle);
        });
        ui.menu_button("Help", |ui| {
            item(ui, "Keyboard shortcuts", Command::Shortcuts, true);
            ui.label(RichText::new(format!("Astraeus Terrain Studio {} · development build (all features)", env!("CARGO_PKG_VERSION"))).small().color(theme::TEXT_DIM));
        });
        ui.separator();
        let u = app.history.undo_label().map(|l| format!("Undo {l}")).unwrap_or("Nothing to undo".into());
        if ui.add_enabled(app.history.can_undo() && idle, egui::Button::new("Undo")).on_hover_text(tip(&u, &ctx, &Command::Undo)).clicked() {
            app.request(Command::Undo);
        }
        let r = app.history.redo_label().map(|l| format!("Redo {l}")).unwrap_or("Nothing to redo".into());
        if ui.add_enabled(app.history.can_redo() && idle, egui::Button::new("Redo")).on_hover_text(tip(&r, &ctx, &Command::Redo)).clicked() {
            app.request(Command::Redo);
        }
        ui.separator();
        for m in ColorMode::ALL {
            if ui.selectable_label(app.view.color_mode == m, m.label()).on_hover_text(tip(&format!("{} shading", m.label()), &ctx, &Command::ColorMode(m))).clicked() {
                app.request(Command::ColorMode(m));
            }
        }
        ui.separator();
        ui.toggle_value(&mut app.view.wireframe, "Wire").on_hover_text(tip("Wireframe overlay", &ctx, &Command::ToggleWire));
        let mut contours = app.view.contour_interval > 0.0;
        if ui.toggle_value(&mut contours, "Contours").on_hover_text(tip("Contour lines (interval in View panel)", &ctx, &Command::ToggleContours)).changed() {
            app.request(Command::ToggleContours);
        }
        let mut rp = app.roblox_preview;
        if ui.toggle_value(&mut rp, "Roblox").on_hover_text(tip("Roblox-resolution preview (approximation: 4-stud cells, 16-bit heights)", &ctx, &Command::ToggleRobloxPreview)).changed() {
            app.request(Command::ToggleRobloxPreview);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let name = app.project_path.as_ref().and_then(|p| p.file_name()).map_or("Untitled".into(), |n| n.to_string_lossy().into_owned());
            let dirty = app.is_dirty();
            ui.label(RichText::new(if dirty { format!("* {name}") } else { name }).color(if dirty { theme::ACCENT } else { theme::TEXT_DIM }))
                .on_hover_text(if dirty { "Unsaved changes" } else { "All changes saved" });
            if ui.small_button("Commands").on_hover_text(tip("Command palette", &ctx, &Command::Palette)).clicked() {
                app.request(Command::Palette);
            }
        });
    });
    for c in queued.into_inner() {
        app.request(c);
    }
}

pub fn tool_strip(app: &mut EditorApp, ui: &mut egui::Ui) {
    let mut last_group: Option<Group> = None;
    for t in tools::ALL {
        if last_group != Some(t.group()) {
            if last_group.is_some() {
                ui.add_space(3.0);
                ui.separator();
            }
            ui.label(RichText::new(t.group().label().to_uppercase()).size(8.5).color(theme::TEXT_DIM));
            last_group = Some(t.group());
        }
        let (rect, resp) = ui.allocate_exact_size(vec2(44.0, 34.0), Sense::click());
        let selected = app.tool == t;
        let enabled = app.op.is_none();
        let p = ui.painter();
        let bg = if selected {
            Color32::from_rgb(70, 54, 30)
        } else if resp.hovered() {
            Color32::from_rgb(48, 50, 56)
        } else {
            Color32::TRANSPARENT
        };
        p.rect_filled(rect, 5.0, bg);
        if selected {
            p.rect_stroke(rect, 5.0, UiStroke::new(1.0, theme::ACCENT), egui::StrokeKind::Inside);
        }
        if resp.has_focus() {
            p.rect_stroke(rect.expand(1.0), 5.0, UiStroke::new(1.5, Color32::WHITE), egui::StrokeKind::Outside);
        }
        let col = if !enabled {
            theme::TEXT_DIM
        } else if selected {
            theme::ACCENT
        } else if resp.hovered() {
            Color32::WHITE
        } else {
            theme::TEXT
        };
        draw_icon(p, egui::Rect::from_center_size(rect.center() - vec2(3.0, 0.0), vec2(20.0, 20.0)), t, col);
        p.text(rect.right_bottom() - vec2(3.0, 2.0), Align2::RIGHT_BOTTOM, t.key_label(), FontId::proportional(9.0), theme::TEXT_DIM);
        let resp = resp.on_hover_text(format!("{} ({})\n{}", t.label(), t.key_label(), t.help()));
        if resp.clicked() && enabled {
            app.request(Command::Tool(t));
        }
    }
}

fn draw_icon(p: &egui::Painter, r: egui::Rect, t: ToolId, col: Color32) {
    let s = UiStroke::new(1.7, col);
    let at = |x: f32, y: f32| pos2(r.left() + x * r.width(), r.top() + y * r.height());
    let line = |pts: Vec<egui::Pos2>| p.add(egui::Shape::line(pts, s));
    match t {
        ToolId::Sculpt(Tool::RaiseLower) => {
            line(vec![at(0.0, 0.9), at(0.32, 0.45), at(0.5, 0.62), at(0.72, 0.15), at(1.0, 0.9)]);
        }
        ToolId::Sculpt(Tool::Smooth) => {
            line((0..=20).map(|k| {
                let x = k as f32 / 20.0;
                at(x, 0.55 - 0.22 * (x * std::f32::consts::TAU).sin() * (1.0 - x))
            }).collect());
        }
        ToolId::Sculpt(Tool::Flatten) => {
            line(vec![at(0.0, 0.9), at(0.22, 0.45), at(0.78, 0.45), at(1.0, 0.9)]);
        }
        ToolId::Sculpt(Tool::Clay) => {
            line(vec![at(0.0, 0.9), at(0.2, 0.6), at(0.8, 0.6), at(1.0, 0.9)]);
            line(vec![at(0.25, 0.4), at(0.75, 0.4)]);
            line(vec![at(0.3, 0.2), at(0.7, 0.2)]);
        }
        ToolId::Sculpt(Tool::Scrape) => {
            line(vec![at(0.0, 0.9), at(0.3, 0.5), at(0.7, 0.5), at(1.0, 0.9)]);
            line(vec![at(0.2, 0.2), at(0.8, 0.5)]);
        }
        ToolId::Sculpt(Tool::Terrace) => {
            line(vec![at(0.0, 0.9), at(0.3, 0.9), at(0.3, 0.6), at(0.6, 0.6), at(0.6, 0.3), at(1.0, 0.3)]);
        }
        ToolId::Sculpt(Tool::Noise) => {
            line(vec![at(0.0, 0.7), at(0.15, 0.4), at(0.3, 0.75), at(0.45, 0.3), at(0.6, 0.65), at(0.75, 0.2), at(0.9, 0.6), at(1.0, 0.45)]);
        }
        ToolId::Ramp => {
            line(vec![at(0.0, 0.9), at(1.0, 0.2)]);
            p.circle_stroke(at(0.0, 0.9), 2.5, s);
            p.circle_stroke(at(1.0, 0.2), 2.5, s);
        }
        ToolId::Stamp => {
            p.rect_stroke(egui::Rect::from_min_max(at(0.1, 0.1), at(0.9, 0.9)), 2.0, s, egui::StrokeKind::Middle);
            line(vec![at(0.2, 0.8), at(0.5, 0.3), at(0.8, 0.8)]);
        }
        ToolId::SelectRect => {
            for (a, b) in [((0.0, 0.0), (0.4, 0.0)), ((0.6, 0.0), (1.0, 0.0)), ((0.0, 1.0), (0.4, 1.0)), ((0.6, 1.0), (1.0, 1.0)), ((0.0, 0.0), (0.0, 0.4)), ((0.0, 0.6), (0.0, 1.0)), ((1.0, 0.0), (1.0, 0.4)), ((1.0, 0.6), (1.0, 1.0))] {
                line(vec![at(a.0, a.1), at(b.0, b.1)]);
            }
        }
        ToolId::SelectBrush => {
            p.circle_stroke(r.center(), r.width() * 0.45, UiStroke::new(1.2, col));
            p.circle_filled(r.center(), r.width() * 0.18, col);
        }
        ToolId::Protect => {
            line(vec![at(0.5, 0.0), at(0.95, 0.2), at(0.85, 0.7), at(0.5, 1.0), at(0.15, 0.7), at(0.05, 0.2), at(0.5, 0.0)]);
        }
        ToolId::Road => {
            line(vec![at(0.0, 1.0), at(0.35, 0.5), at(0.45, 0.0)]);
            line(vec![at(0.55, 1.0), at(0.9, 0.5), at(1.0, 0.0)]);
        }
        ToolId::River => {
            line((0..=20).map(|k| {
                let y = k as f32 / 20.0;
                at(0.5 + 0.3 * (y * std::f32::consts::TAU).sin(), y)
            }).collect());
        }
        ToolId::Material => {
            for (k, c) in [Color32::from_rgb(106, 127, 63), Color32::from_rgb(102, 108, 111), Color32::from_rgb(195, 199, 218), Color32::from_rgb(143, 126, 95)].iter().enumerate() {
                let (x, y) = ((k % 2) as f32 * 0.5, (k / 2) as f32 * 0.5);
                p.rect_filled(egui::Rect::from_min_max(at(x + 0.04, y + 0.04), at(x + 0.46, y + 0.46)), 1.5, *c);
            }
        }
        ToolId::Objects => {
            line(vec![at(0.5, 0.0), at(1.0, 0.25), at(1.0, 0.75), at(0.5, 1.0), at(0.0, 0.75), at(0.0, 0.25), at(0.5, 0.0)]);
            line(vec![at(0.0, 0.25), at(0.5, 0.5), at(1.0, 0.25)]);
            line(vec![at(0.5, 0.5), at(0.5, 1.0)]);
        }
    }
}

pub fn status_bar(app: &mut EditorApp, ui: &mut egui::Ui) {
    let s = app.doc.spec;
    let (w, l) = s.footprint();
    ui.horizontal_centered(|ui| {
        ui.label(format!("{w} × {l} studs · {}×{} @ {} studs", s.columns, s.rows, s.spacing));
        ui.separator();
        match app.hover {
            Some(p) => ui.label(format!("X {:.1}  Z {:.1}  Elev {:.3}", p.x, p.z, p.y - s.origin[1])),
            None => ui.label(RichText::new("Cursor off terrain").color(theme::TEXT_DIM)),
        };
        ui.separator();
        let brush = match app.tool {
            ToolId::Sculpt(t) => format!("{} · r {:.1} · {:.1}{}", t.label(), app.brush.radius, app.brush.strength(t), t.strength_unit()),
            ToolId::Stamp => format!("Stamp · r {:.1} · {:.0}° · {:.1} studs", app.brush.radius, app.stamp_rotation, app.stamp_intensity),
            ToolId::Protect | ToolId::SelectBrush => format!("{} · r {:.1} · {:.0}%", app.tool.label(), app.brush.radius, app.mask_opacity * 100.0),
            ToolId::Material => format!("{} · r {:.1}", app.paint_material.display_name(), app.brush.radius),
            t => t.label().to_owned(),
        };
        ui.label(brush);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(app.stats.summary()).color(theme::TEXT_DIM));
            for j in &app.jobs.running {
                if j.kind == Kind::Mesh {
                    continue;
                }
                ui.separator();
                if j.cancellable && ui.small_button("Cancel").clicked() {
                    j.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                let p = j.progress.load(std::sync::atomic::Ordering::Relaxed);
                if p > 0 {
                    ui.add(egui::ProgressBar::new(p as f32 / 1000.0).desired_width(90.0));
                } else {
                    ui.add(egui::Spinner::new().size(12.0));
                }
                ui.label(format!("{}… {:.0} s", j.label, j.started.elapsed().as_secs_f32()));
            }
            if let Some((msg, err, until)) = &app.status
                && ui.ctx().input(|i| i.time) < *until {
                    ui.separator();
                    let short: String = if msg.chars().count() > 90 { format!("{}…", msg.chars().take(89).collect::<String>()) } else { msg.clone() };
                    ui.label(RichText::new(short).color(if *err { theme::WARN } else { theme::OK })).on_hover_text(msg.as_str());
                }
        });
    });
}

pub fn right_panel(app: &mut EditorApp, ui: &mut egui::Ui) {
    let mut lp = app.settings.layers_panel;
    egui::Panel::bottom("layers_scene")
        .resizable(true)
        .default_size(300.0)
        .size_range(120.0..=700.0)
        .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(0, 6)))
        .show_collapsible(ui, &mut lp, |ui| {
            egui::ScrollArea::vertical().id_salt("layers_scroll").show(ui, |ui| {
                layers(app, ui);
                ui.add_space(8.0);
                scene(app, ui);
            });
        });
    app.settings.layers_panel = lp;
    egui::ScrollArea::vertical().id_salt("props_scroll").show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.heading(app.tool.label());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.toggle_value(&mut app.settings.layers_panel, "Layers").on_hover_text("Show or hide layers and scene");
            });
        });
        ui.label(RichText::new(app.tool.help()).small().color(theme::TEXT_DIM));
        ui.add_space(4.0);
        match app.tool {
            ToolId::Sculpt(t) => sculpt_props(app, ui, t),
            ToolId::Ramp => ramp_props(app, ui),
            ToolId::Stamp => stamp_props(app, ui),
            ToolId::SelectRect | ToolId::SelectBrush | ToolId::Protect => mask_props(app, ui),
            ToolId::Road | ToolId::River => spline_props(app, ui),
            ToolId::Material => material_props(app, ui),
            ToolId::Objects => object_props(app, ui),
        }
        ui.add_space(10.0);
        egui::CollapsingHeader::new("View").default_open(false).show(ui, |ui| view_props(app, ui));
        egui::CollapsingHeader::new("Terrain").default_open(false).show(ui, |ui| terrain_props(app, ui));
        egui::CollapsingHeader::new("History").default_open(false).show(ui, |ui| {
            let (labels, idx) = app.history.labels();
            ui.label(RichText::new(format!("{:.1} MB of {} MB budget", app.history.byte_size() as f64 / 1e6, app.history.budget() / (1 << 20))).small().color(theme::TEXT_DIM));
            for (k, l) in labels.iter().enumerate().rev().take(30) {
                let t = if k == idx { RichText::new(format!("> {l}")).color(theme::ACCENT) } else if k > idx { RichText::new(*l).color(theme::TEXT_DIM) } else { RichText::new(*l) };
                ui.label(t);
            }
        });
        egui::CollapsingHeader::new("Performance").default_open(false).show(ui, |ui| app.stats.ui(ui));
    });
}

fn brush_common(app: &mut EditorApp, ui: &mut egui::Ui) {
    egui::Grid::new("brush_common").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
        ui.label("Radius").on_hover_text("Brush radius in studs ( [ and ] )");
        let (lo, hi) = astraeus_core::brush::limits::RADIUS;
        ui.add(egui::DragValue::new(&mut app.brush.radius).range(lo..=hi).speed(0.25).suffix(" studs").max_decimals(2));
        ui.end_row();
        ui.label("Falloff");
        egui::ComboBox::from_id_salt("falloff").selected_text(app.brush.falloff.label()).show_ui(ui, |ui| {
            for f in Falloff::ALL {
                ui.selectable_value(&mut app.brush.falloff, f, f.label());
            }
        });
        ui.end_row();
    });
    falloff_preview(ui, app.brush.falloff);
}

fn sculpt_props(app: &mut EditorApp, ui: &mut egui::Ui, t: Tool) {
    active_layer_line(app, ui);
    brush_common(app, ui);
    egui::Grid::new("sculpt").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
        ui.label("Strength").on_hover_text("- and = adjust");
        let (lo, hi) = BrushSettings::strength_range(t);
        let mut v = app.brush.strength(t);
        if ui.add(egui::DragValue::new(&mut v).range(lo..=hi).speed(0.2).suffix(t.strength_unit()).max_decimals(2)).changed() {
            app.brush.set_strength(t, v);
        }
        ui.end_row();
        match t {
            Tool::Clay => {
                ui.label("Build depth");
                ui.add(egui::DragValue::new(&mut app.brush.clay_depth).range(0.0..=500.0).speed(0.1).suffix(" studs"));
                ui.end_row();
            }
            Tool::Terrace => {
                ui.label("Step height");
                ui.add(egui::DragValue::new(&mut app.brush.terrace_step).range(0.5..=1000.0).speed(0.1).suffix(" studs"));
                ui.end_row();
                ui.label("Offset");
                ui.add(egui::DragValue::new(&mut app.brush.terrace_offset).speed(0.1).suffix(" studs"));
                ui.end_row();
                ui.label("Riser");
                ui.add(egui::Slider::new(&mut app.brush.terrace_riser, 0.0..=1.0).text("of step"));
                ui.end_row();
            }
            Tool::Noise => {
                ui.label("Feature size");
                ui.add(egui::DragValue::new(&mut app.brush.noise_size).range(0.5..=1000.0).speed(0.25).suffix(" studs"));
                ui.end_row();
                ui.label("Seed");
                ui.add(egui::DragValue::new(&mut app.brush.noise_seed));
                ui.end_row();
            }
            _ => {}
        }
    });
    if t == Tool::Flatten {
        ui.label("Target elevation");
        ui.radio_value(&mut app.brush.flatten_mode, FlattenTarget::StrokeStart, "Height under cursor at stroke start");
        ui.radio_value(&mut app.brush.flatten_mode, FlattenTarget::Fixed, "Fixed elevation (Ctrl+click samples)");
        ui.horizontal(|ui| {
            ui.add_enabled(app.brush.flatten_mode == FlattenTarget::Fixed, egui::DragValue::new(&mut app.brush.flatten_elevation).speed(0.1).suffix(" studs").max_decimals(3));
            if ui.add_enabled(app.hover.is_some(), egui::Button::new("Sample")).clicked()
                && let Some(p) = app.hover {
                    app.brush.flatten_elevation = p.y - app.doc.spec.origin[1];
                    app.brush.flatten_mode = FlattenTarget::Fixed;
                }
        });
        ui.label(RichText::new("The teal disc and white contour show the target before you apply it.").small().color(theme::TEXT_DIM));
    }
    ui.label(RichText::new(match t {
        Tool::RaiseLower => "Strength: studs per second at the centre.",
        Tool::Smooth => "Strength: relaxation passes per second at the centre.",
        Tool::Flatten | Tool::Terrace => "Strength: share of the remaining gap removed per second at the centre.",
        Tool::Clay | Tool::Scrape => "Strength: studs per second, limited by the reference plane.",
        Tool::Noise => "Strength: studs per second at the centre, times seeded noise in -1…1.",
    }).small().color(theme::TEXT_DIM));
    ui.collapsing("Stroke", |ui| {
        egui::Grid::new("stroke").num_columns(2).show(ui, |ui| {
            ui.label("Dab spacing");
            ui.add(egui::DragValue::new(&mut app.brush.spacing_pct).range(2.0..=50.0).suffix(" % of radius"));
            ui.end_row();
            ui.label("Stabilize");
            ui.add(egui::DragValue::new(&mut app.brush.stabilize).range(0.0..=500.0).speed(0.25).suffix(" studs")).on_hover_text("Lazy-mouse distance; 0 = off");
            ui.end_row();
        });
        ui.checkbox(&mut app.brush.pressure_strength, "Pen pressure scales strength");
        ui.checkbox(&mut app.brush.pressure_radius, "Pen pressure scales radius");
        ui.label(RichText::new("A mouse always reports full pressure.").small().color(theme::TEXT_DIM));
    });
    app.brush = app.brush.sanitized();
}

fn active_layer_line(app: &mut EditorApp, ui: &mut egui::Ui) {
    match app.doc.editable_layer(app.doc.active_layer) {
        Ok(l) => ui.label(RichText::new(format!("Writes to layer '{}'", l.name)).small().color(theme::OK)),
        Err(e) => ui.label(RichText::new(e.to_string()).small().color(theme::WARN)),
    };
    if app.doc.selection_active {
        ui.label(RichText::new("Limited to the selection").small().color(theme::TEXT_DIM));
    }
}

fn ramp_props(app: &mut EditorApp, ui: &mut egui::Ui) {
    active_layer_line(app, ui);
    if app.ramp.width <= 0.0 {
        app.ramp.width = 24.0;
        app.ramp.falloff = 16.0;
    }
    egui::Grid::new("ramp").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
        ui.label("Width");
        ui.add(egui::DragValue::new(&mut app.ramp.width).range(1.0..=4096.0).suffix(" studs"));
        ui.end_row();
        ui.label("Falloff");
        ui.add(egui::DragValue::new(&mut app.ramp.falloff).range(0.0..=4096.0).suffix(" studs"));
        ui.end_row();
        for (name, p) in [("Start", &mut app.ramp.start), ("End", &mut app.ramp.end)] {
            ui.label(name);
            match p {
                Some(v) => {
                    ui.horizontal(|ui| {
                        ui.label(format!("{:.0}, {:.0}", v[0], v[1]));
                        ui.add(egui::DragValue::new(&mut v[2]).speed(0.1).prefix("elev ").suffix(" studs"));
                    });
                }
                None => {
                    ui.label(RichText::new("click the terrain").color(theme::TEXT_DIM));
                }
            }
            ui.end_row();
        }
    });
    if let (Some(a), Some(b)) = (app.ramp.start, app.ramp.end) {
        let run = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
        ui.label(format!("Grade {:.1}% over {:.1} studs", (b[2] - a[2]).abs() / run.max(1e-3) * 100.0, run));
    }
    ui.horizontal(|ui| {
        if ui.add_enabled(app.ramp.params().is_some(), egui::Button::new("Apply ramp")).on_hover_text("Enter").clicked() {
            app.request(Command::ApplyRamp);
        }
        if ui.button("Clear").clicked() {
            app.ramp.start = None;
            app.ramp.end = None;
        }
    });
}

fn stamp_props(app: &mut EditorApp, ui: &mut egui::Ui) {
    active_layer_line(app, ui);
    egui::Grid::new("stamp").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
        ui.label("Stamp");
        egui::ComboBox::from_id_salt("stamp").selected_text(app.stamps.get(app.stamp_index).map_or("", |s| &s.name)).show_ui(ui, |ui| {
            for (k, s) in app.stamps.iter().enumerate() {
                ui.selectable_value(&mut app.stamp_index, k, &s.name);
            }
        });
        ui.end_row();
        ui.label("Radius");
        ui.add(egui::DragValue::new(&mut app.brush.radius).range(0.5..=2048.0).speed(0.5).suffix(" studs"));
        ui.end_row();
        ui.label("Rotation");
        ui.add(egui::DragValue::new(&mut app.stamp_rotation).range(0.0..=360.0).suffix("°"));
        ui.end_row();
        ui.label("Intensity");
        ui.add(egui::DragValue::new(&mut app.stamp_intensity).range(0.1..=5000.0).speed(0.25).suffix(" studs"));
        ui.end_row();
    });
    if let Some(s) = app.stamps.get(app.stamp_index) {
        let (rect, _) = ui.allocate_exact_size(vec2(96.0, 96.0), Sense::hover());
        let n = 24;
        let cell = rect.width() / n as f32;
        for j in 0..n {
            for i in 0..n {
                let v = s.sample((i as f32 + 0.5) / n as f32 * 2.0 - 1.0, (j as f32 + 0.5) / n as f32 * 2.0 - 1.0);
                let g = ((v * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0) as u8;
                ui.painter().rect_filled(egui::Rect::from_min_size(rect.min + vec2(i as f32 * cell, j as f32 * cell), vec2(cell + 0.5, cell + 0.5)), 0.0, Color32::from_gray(g));
            }
        }
    }
    if ui.button("Load stamp PNG…").clicked() {
        app.request(Command::LoadStamp);
    }
    ui.label(RichText::new("Change = intensity × stamp value (-1…1). Ctrl+click subtracts. Each click is one undo step.").small().color(theme::TEXT_DIM));
}

fn mask_props(app: &mut EditorApp, ui: &mut egui::Ui) {
    let protect = app.tool == ToolId::Protect;
    if app.tool != ToolId::SelectRect {
        brush_common(app, ui);
        ui.horizontal(|ui| {
            ui.label("Opacity");
            ui.add(egui::Slider::new(&mut app.mask_opacity, 0.05..=1.0));
        });
    } else {
        ui.horizontal(|ui| {
            ui.label("Feather");
            ui.add(egui::DragValue::new(&mut app.selection_feather).range(0.0..=1000.0).suffix(" studs"));
        });
    }
    if protect {
        ui.horizontal(|ui| {
            ui.label("Paint into");
            let had = app.mask_to_layer;
            ui.radio_value(&mut app.mask_to_layer, false, "Protection");
            ui.radio_value(&mut app.mask_to_layer, true, "Active layer mask");
            if had != app.mask_to_layer {
                app.view.show_layer_mask = app.mask_to_layer;
                if app.mask_to_layer && app.doc.layer(app.doc.active_layer).is_some_and(|l| l.mask.is_none()) {
                    app.request(Command::AddLayerMask);
                }
            }
        });
        if app.mask_to_layer {
            ui.label(RichText::new("Painting reveals the layer; Ctrl+paint hides it. Blue tint = hidden.").small().color(theme::TEXT_DIM));
        }
    }
    ui.separator();
    ui.label(RichText::new("Generate from terrain").strong());
    let mut gen_state = ui.ctx().data_mut(|d| d.get_temp::<(bool, f32, f32, f32, u8)>(egui::Id::unique("maskgen")).unwrap_or((false, 0.0, 50.0, 4.0, 1)));
    egui::Grid::new("maskgen").num_columns(2).spacing([8.0, 5.0]).show(ui, |ui| {
        ui.label("Measure");
        ui.horizontal(|ui| {
            ui.radio_value(&mut gen_state.0, false, "Height");
            ui.radio_value(&mut gen_state.0, true, "Slope");
        });
        ui.end_row();
        let unit = if gen_state.0 { "°" } else { " studs" };
        ui.label("From");
        ui.add(egui::DragValue::new(&mut gen_state.1).speed(0.5).suffix(unit));
        ui.end_row();
        ui.label("To");
        ui.add(egui::DragValue::new(&mut gen_state.2).speed(0.5).suffix(unit));
        ui.end_row();
        ui.label("Soft edge");
        ui.add(egui::DragValue::new(&mut gen_state.3).range(0.0..=1000.0).speed(0.25).suffix(unit));
        ui.end_row();
        ui.label("Combine");
        egui::ComboBox::from_id_salt("combine").selected_text(MaskCombine::ALL[gen_state.4 as usize].label()).show_ui(ui, |ui| {
            for (k, c) in MaskCombine::ALL.iter().enumerate() {
                ui.selectable_value(&mut gen_state.4, k as u8, c.label());
            }
        });
        ui.end_row();
    });
    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("maskgen"), gen_state));
    let combine = MaskCombine::ALL[gen_state.4 as usize];
    let to_sel = !protect;
    if ui.button(if protect { "Generate protection" } else { "Generate selection" }).clicked() {
        app.generate_mask(to_sel, gen_state.0, gen_state.1.min(gen_state.2), gen_state.1.max(gen_state.2), gen_state.3, combine);
    }
    ui.label(RichText::new("Combine: Replace = new · Add = max(old, new) · Subtract = min(old, 1 - new) · Intersect = min(old, new).").small().color(theme::TEXT_DIM));
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        if protect {
            if ui.button("Protect selection").clicked() {
                app.request(Command::ProtectSelection);
            }
            if ui.button("Invert").clicked() {
                app.request(Command::InvertProtection);
            }
            if ui.button("Clear").clicked() {
                app.request(Command::ClearProtection);
            }
        } else {
            if ui.button("Select all").clicked() {
                app.request(Command::SelectAll);
            }
            if ui.button("Invert").clicked() {
                app.request(Command::InvertSelection);
            }
            if ui.button("Deselect").clicked() {
                app.request(Command::SelectNone);
            }
        }
    });
    ui.label(RichText::new("Edit weight = falloff × selection (when active) × (1 - protection). Protected terrain is never changed by sculpting, splines or procedural operations.").small().color(theme::TEXT_DIM));
}

fn spline_props(app: &mut EditorApp, ui: &mut egui::Ui) {
    let kind_is_river = app.tool == ToolId::River;
    ui.checkbox(&mut app.spline_follow_terrain, "Dragged points take the terrain elevation");
    let ids: Vec<(u64, String, bool)> = app
        .doc
        .splines
        .iter()
        .filter(|s| matches!(s.kind, SplineKind::River(_)) == kind_is_river)
        .map(|s| (s.id, s.name.clone(), s.enabled))
        .collect();
    ui.horizontal_wrapped(|ui| {
        for (id, name, _) in &ids {
            if ui.selectable_label(app.selected_spline == Some(*id), name).clicked() {
                app.selected_spline = Some(*id);
                app.selected_point = None;
            }
        }
        if ui.button("+ New").on_hover_text("Deselect, then click the terrain to start a new spline").clicked() {
            app.selected_spline = None;
            app.selected_point = None;
        }
    });
    let Some(sid) = app.selected_spline else {
        ui.label(RichText::new("Click the terrain to start a new spline.").color(theme::TEXT_DIM));
        return;
    };
    let Some(sp) = app.doc.splines.iter().find(|s| s.id == sid).cloned() else { return };
    let mut edited = sp.clone();
    ui.horizontal(|ui| {
        ui.label("Name");
        ui.text_edit_singleline(&mut edited.name);
    });
    ui.checkbox(&mut edited.enabled, "Affects terrain");
    egui::Grid::new("spline").num_columns(2).spacing([8.0, 5.0]).show(ui, |ui| match &mut edited.kind {
        SplineKind::Road(r) => {
            ui.label("Width");
            ui.add(egui::DragValue::new(&mut r.width).range(1.0..=4096.0).speed(0.25).suffix(" studs"));
            ui.end_row();
            ui.label("Shoulder");
            ui.add(egui::DragValue::new(&mut r.shoulder).range(0.0..=4096.0).speed(0.25).suffix(" studs"));
            ui.end_row();
            ui.label("Max grade");
            ui.add(egui::DragValue::new(&mut r.max_grade_pct).range(0.0..=200.0).speed(0.1).suffix(" %"));
            ui.end_row();
            ui.label("Min bend radius");
            ui.add(egui::DragValue::new(&mut r.min_radius).range(0.0..=10_000.0).speed(0.5).suffix(" studs"));
            ui.end_row();
        }
        SplineKind::River(r) => {
            ui.label("Channel width");
            ui.add(egui::DragValue::new(&mut r.width).range(1.0..=4096.0).speed(0.25).suffix(" studs"));
            ui.end_row();
            ui.label("Depth");
            ui.add(egui::DragValue::new(&mut r.depth).range(0.0..=1000.0).speed(0.1).suffix(" studs"));
            ui.end_row();
            ui.label("Bank");
            ui.add(egui::DragValue::new(&mut r.bank).range(0.0..=4096.0).speed(0.25).suffix(" studs"));
            ui.end_row();
        }
    });
    let d = sp.diagnostics();
    ui.label(format!("Length {:.1} studs · max grade {:.1}%{}", d.length, d.max_grade_pct, if d.min_radius.is_finite() { format!(" · tightest bend {:.0} studs", d.min_radius) } else { String::new() }));
    let steep = d.issues.iter().filter(|i| i.1 == astraeus_core::spline::IssueKind::SteepGrade).count();
    let bends = d.issues.iter().filter(|i| i.1 == astraeus_core::spline::IssueKind::TightBend).count();
    let uphill = d.issues.iter().filter(|i| i.1 == astraeus_core::spline::IssueKind::Uphill).count();
    if steep > 0 {
        ui.label(RichText::new(format!("{steep} segment(s) steeper than the max grade (red)")).color(theme::WARN));
    }
    if bends > 0 {
        ui.label(RichText::new(format!("{bends} sample(s) in bends tighter than the minimum radius (orange)")).color(theme::WARN));
    }
    if uphill > 0 {
        ui.label(RichText::new(format!("{uphill} segment(s) flow uphill (red); lower downstream elevations")).color(theme::WARN));
    }
    ui.label(RichText::new(if kind_is_river { "Elevation = water surface; flow runs from the first point to the last." } else { "Elevation = road surface (grade profile)." }).small().color(theme::TEXT_DIM));
    egui::Grid::new("points").num_columns(5).striped(true).spacing([6.0, 3.0]).show(ui, |ui| {
        ui.label("#");
        ui.label("X");
        ui.label("Z");
        ui.label("Elevation");
        ui.label("");
        ui.end_row();
        let mut remove = None;
        for (k, p) in edited.points.iter_mut().enumerate() {
            let sel = app.selected_point == Some(k);
            if ui.selectable_label(sel, format!("{k}")).clicked() {
                app.selected_point = Some(k);
            }
            ui.add(egui::DragValue::new(&mut p.x).speed(0.5).max_decimals(2));
            ui.add(egui::DragValue::new(&mut p.z).speed(0.5).max_decimals(2));
            ui.add(egui::DragValue::new(&mut p.y).speed(0.1).max_decimals(3));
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
    ui.horizontal_wrapped(|ui| {
        if ui.button("Snap elevations to terrain").clicked() {
            let oy = app.doc.spec.origin[1];
            for p in &mut edited.points {
                if let Some(h) = app.comp_height_world(p.x, p.z) {
                    p.y = h - oy;
                }
            }
        }
        if kind_is_river && ui.button("Make downhill").on_hover_text("Lower each point to at most the previous elevation").clicked() {
            for k in 1..edited.points.len() {
                edited.points[k].y = edited.points[k].y.min(edited.points[k - 1].y);
            }
        }
        if ui.button("Bake into layer").on_hover_text("Write this spline's terrain change into the active layer and remove the spline").clicked() {
            bake_spline(app, sid);
            return;
        }
        if ui.button("Delete spline").clicked() {
            app.selected_spline = None;
            app.selected_point = None;
            app.edit("Delete spline", |d| d.splines.retain(|s| s.id != sid));
        }
    });
    if edited != sp && edited.validate().is_ok() {
        app.live(&format!("Edit {}", sp.name), |d| {
            if let Some(s) = d.splines.iter_mut().find(|s| s.id == sid) {
                *s = edited;
            }
        });
    }
    let _ = ControlPoint { x: 0.0, z: 0.0, y: 0.0 };
}

fn bake_spline(app: &mut EditorApp, sid: u64) {
    let layer = app.doc.active_layer;
    if let Err(e) = app.doc.editable_layer(layer) {
        app.notify(e.to_string(), true);
        return;
    }
    let Some(sp) = app.doc.splines.iter().find(|s| s.id == sid).cloned() else { return };
    let Some(rect) = sp.bounds(&app.doc.spec) else { return };
    let with = app.comp.read_rect(rect);
    let mut without_doc = app.doc.clone();
    without_doc.splines.retain(|s| s.id != sid);
    let mut tmp = app.comp.clone();
    without_doc.evaluate(rect, &mut tmp, &[]);
    let without = tmp.read_rect(rect);
    let change: Vec<f32> = with.iter().zip(&without).map(|(a, b)| a - b).collect();
    app.edit(&format!("Bake {}", sp.name), |d| {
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
    app.selected_spline = None;
    app.selected_point = None;
}

fn material_props(app: &mut EditorApp, ui: &mut egui::Ui) {
    brush_common(app, ui);
    ui.label(RichText::new("Roblox materials").strong());
    let mut clicked = None;
    egui::Grid::new("palette").num_columns(2).spacing([4.0, 3.0]).show(ui, |ui| {
        for (k, m) in Material::ALL.iter().enumerate() {
            let c = m.colormap_rgb();
            let sel = app.paint_material == *m;
            ui.horizontal(|ui| {
                let (r, resp) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::click());
                ui.painter().rect_filled(r, 3.0, Color32::from_rgb(c[0], c[1], c[2]));
                if sel {
                    ui.painter().rect_stroke(r.expand(1.5), 3.0, UiStroke::new(1.5, theme::ACCENT), egui::StrokeKind::Outside);
                }
                let l = ui.selectable_label(sel, m.display_name());
                if l.clicked() || resp.clicked() {
                    clicked = Some(*m);
                }
            });
            if k % 2 == 1 {
                ui.end_row();
            }
        }
    });
    if let Some(m) = clicked {
        app.paint_material = m;
    }
    ui.horizontal(|ui| {
        if ui.button("Sample (I)").clicked() {
            app.request(Command::SampleMaterial);
        }
        if ui.button("Clear painted overrides").clicked() {
            app.edit("Clear painted materials", |d| d.material_paint.fill(astraeus_core::material::NO_OVERRIDE));
        }
    });
    ui.label(RichText::new("Order: painted override -> first matching rule (top to bottom) -> default. Colormap export uses Roblox's documented colour key.").small().color(theme::TEXT_DIM));
    ui.separator();
    ui.label(RichText::new("Rules").strong());
    let mut rules = app.doc.material_rules.clone();
    let mut default = app.doc.default_material;
    ui.horizontal(|ui| {
        ui.label("Default");
        material_combo(ui, "default_mat", &mut default);
    });
    let mut action: Option<(usize, i32)> = None;
    for (k, r) in rules.iter_mut().enumerate() {
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.checkbox(&mut r.enabled, "");
                material_combo(ui, &format!("rule{k}"), &mut r.material);
                if ui.small_button("Up").clicked() {
                    action = Some((k, -1));
                }
                if ui.small_button("Dn").clicked() {
                    action = Some((k, 1));
                }
                if ui.small_button("x").on_hover_text("Delete rule").clicked() {
                    action = Some((k, 0));
                }
            });
            ui.horizontal(|ui| {
                ui.label("Elev");
                ui.add(egui::DragValue::new(&mut r.min_elevation).speed(0.5).range(-1.0e6..=1.0e6));
                ui.label("…");
                ui.add(egui::DragValue::new(&mut r.max_elevation).speed(0.5).range(-1.0e6..=1.0e6));
            });
            ui.horizontal(|ui| {
                ui.label("Slope");
                ui.add(egui::DragValue::new(&mut r.min_slope_deg).range(0.0..=90.0).suffix("°"));
                ui.label("…");
                ui.add(egui::DragValue::new(&mut r.max_slope_deg).range(0.0..=90.0).suffix("°"));
                egui::ComboBox::from_id_salt(format!("rm{k}")).selected_text(r.mask.label()).show_ui(ui, |ui| {
                    for m in RuleMask::ALL {
                        ui.selectable_value(&mut r.mask, m, m.label());
                    }
                });
            });
        });
    }
    if let Some((k, d)) = action {
        match d {
            0 => {
                rules.remove(k);
            }
            -1 if k > 0 => rules.swap(k, k - 1),
            1 if k + 1 < rules.len() => rules.swap(k, k + 1),
            _ => {}
        }
    }
    ui.horizontal(|ui| {
        if ui.button("+ Rule").clicked() {
            rules.push(MaterialRule::new(Material::Rock));
        }
        if ui.button("Preset: grass / rock / snow").clicked() {
            let hi = app.bounds.lo + (app.bounds.hi - app.bounds.lo) * 0.8;
            rules = vec![
                MaterialRule { min_slope_deg: 38.0, ..MaterialRule::new(Material::Rock) },
                MaterialRule { min_elevation: hi, ..MaterialRule::new(Material::Snow) },
                MaterialRule { min_slope_deg: 22.0, ..MaterialRule::new(Material::Ground) },
            ];
            default = Material::Grass;
        }
    });
    if rules != app.doc.material_rules || default != app.doc.default_material {
        app.live("Edit material rules", |d| {
            d.material_rules = rules;
            d.default_material = default;
        });
        if app.view.color_mode != ColorMode::Material {
            app.view.color_mode = ColorMode::Material;
        }
    }
}

fn material_combo(ui: &mut egui::Ui, id: &str, m: &mut Material) {
    egui::ComboBox::from_id_salt(id).selected_text(m.display_name()).show_ui(ui, |ui| {
        for x in Material::ALL {
            ui.selectable_value(m, x, x.display_name());
        }
    });
}

fn object_props(app: &mut EditorApp, ui: &mut egui::Ui) {
    if ui.button("Import OBJ mesh…").clicked() {
        app.request(Command::ImportMesh);
    }
    ui.label(RichText::new("OBJ (v/f; polygons triangulated; units = studs). Meshes are references for composition and never change terrain heights; they are not exported to the heightmap.").small().color(theme::TEXT_DIM));
    ui.checkbox(&mut app.mesh_snap, "Snap to terrain while dragging");
    let Some(id) = app.selected_mesh else {
        ui.label(RichText::new("Click a mesh in the viewport or the scene list.").color(theme::TEXT_DIM));
        return;
    };
    let Some(m) = app.doc.meshes.iter().find(|m| m.id == id).cloned() else { return };
    let mut e = m.clone();
    ui.horizontal(|ui| {
        ui.label("Name");
        ui.text_edit_singleline(&mut e.name);
    });
    ui.label(RichText::new(&m.path).small().color(theme::TEXT_DIM));
    match app.mesh_assets.get(&m.path) {
        Some(a) if a.error.is_some() => {
            ui.label(RichText::new(format!("Missing: {}", a.error.as_ref().unwrap())).color(theme::WARN));
        }
        Some(a) if a.data.is_some() => {
            ui.label(RichText::new(format!("{} triangles", a.data.as_ref().unwrap().triangle_count())).small().color(theme::TEXT_DIM));
        }
        _ => {
            ui.label(RichText::new("Loading…").small());
        }
    }
    egui::Grid::new("xf").num_columns(4).spacing([6.0, 4.0]).show(ui, |ui| {
        for (name, v, speed) in [("Position", &mut e.position, 0.5), ("Rotation°", &mut e.rotation_deg, 1.0), ("Scale", &mut e.scale, 0.01)] {
            ui.label(name);
            for c in v.iter_mut() {
                ui.add(egui::DragValue::new(c).speed(speed).max_decimals(3));
            }
            ui.end_row();
        }
    });
    ui.checkbox(&mut e.visible, "Visible");
    ui.horizontal(|ui| {
        if ui.button("Snap to terrain").clicked()
            && let Some(h) = app.comp_height_world(e.position[0], e.position[2]) {
                e.position[1] = h;
            }
        if ui.button("Delete").clicked() {
            app.request(Command::DeleteSelected);
        }
    });
    let valid = e.position.iter().chain(&e.rotation_deg).chain(&e.scale).all(|v| v.is_finite()) && e.scale.iter().all(|s| s.abs() > 1e-6);
    if e != m && valid {
        app.live(&format!("Edit {}", m.name), |d| {
            if let Some(x) = d.meshes.iter_mut().find(|x| x.id == id) {
                *x = e;
            }
        });
    }
}

fn view_props(app: &mut EditorApp, ui: &mut egui::Ui) {
    egui::Grid::new("viewprops").num_columns(2).spacing([8.0, 5.0]).show(ui, |ui| {
        ui.label("Contour interval");
        ui.add(egui::DragValue::new(&mut app.view.contour_interval).range(0.0..=10_000.0).speed(0.25).suffix(" studs")).on_hover_text("0 hides contours; every 5th line is major");
        ui.end_row();
        ui.label("Water level");
        let mut has = app.doc.water_level.is_some();
        let mut w = app.doc.water_level.unwrap_or(0.0);
        ui.horizontal(|ui| {
            ui.checkbox(&mut has, "");
            ui.add_enabled(has, egui::DragValue::new(&mut w).speed(0.25).suffix(" studs"));
        });
        let nw = has.then_some(w);
        if nw != app.doc.water_level {
            app.live("Water level", |d| d.water_level = nw);
        }
        ui.end_row();
    });
    ui.label(RichText::new("Water level is exported as metadata; Studio's heightmap import does not create water.").small().color(theme::TEXT_DIM));
    if app.roblox_preview {
        ui.label(RichText::new("Roblox preview assumptions: 4 × 4-stud cells sampled at cell centres, 16-bit quantization over the terrain range, materials from the colormap key. Studio's voxel meshing and the measured -3.6 stud offset are not modelled.").small().color(theme::WARN));
    }
}

fn terrain_props(app: &mut EditorApp, ui: &mut egui::Ui) {
    let s = app.doc.spec;
    let (w, l) = s.footprint();
    egui::Grid::new("terrain").num_columns(2).show(ui, |ui| {
        ui.label("Footprint");
        ui.label(format!("{w} × {l} studs"));
        ui.end_row();
        ui.label("Samples");
        ui.label(format!("{} × {}", s.columns, s.rows));
        ui.end_row();
        ui.label("Spacing");
        ui.label(format!("{} studs", s.spacing));
        ui.end_row();
        ui.label("Origin");
        ui.label(format!("{:.1}, {:.1}, {:.1}", s.origin[0], s.origin[1], s.origin[2]));
        ui.end_row();
        ui.label("Elevation");
        let (lo, hi) = app.comp.min_max();
        ui.label(format!("{lo:.2} … {hi:.2} studs"));
        ui.end_row();
    });
    ui.label(RichText::new("Columns +X · rows +Z · up +Y · cell-centre samples").small().color(theme::TEXT_DIM));
}

fn layers(app: &mut EditorApp, ui: &mut egui::Ui) {
    ui.label(RichText::new("LAYERS").size(11.0).strong().color(theme::TEXT_DIM));
    ui.horizontal_wrapped(|ui| {
        let idle = app.op.is_none() && app.preview.is_none();
        if ui.add_enabled(idle, egui::Button::new("Add").small()).on_hover_text("Add a layer above the active one (Ctrl+Shift+N)").clicked() {
            app.request(Command::AddLayer);
        }
        if ui.add_enabled(idle, egui::Button::new("Duplicate").small()).on_hover_text("Duplicate the active layer (Ctrl+Shift+D)").clicked() {
            app.request(Command::DuplicateLayer);
        }
        if ui.add_enabled(idle && app.doc.layers.len() > 1, egui::Button::new("Delete").small()).on_hover_text("Delete the active layer").clicked() {
            app.request(Command::DeleteLayer);
        }
        if ui.add_enabled(idle, egui::Button::new("Merge down").small()).on_hover_text("Merge the active layer into the one below (Ctrl+Shift+M)").clicked() {
            app.request(Command::MergeDown);
        }
        if ui.add_enabled(idle, egui::Button::new("Bake").small()).on_hover_text("Bake all layers into the base terrain (splines stay editable)").clicked() {
            app.request(Command::BakeLayers);
        }
    });
    let n = app.doc.layers.len();
    let mut change: Option<(u64, String, astraeus_core::document::Layer)> = None;
    let mut set_active = None;
    let mut mv: Option<(usize, isize)> = None;
    let mut regen = None;
    for idx in (0..n).rev() {
        let l = app.doc.layers[idx].clone();
        let active = l.id == app.doc.active_layer;
        let preview = app.preview.as_ref().is_some_and(|p| p.layer == l.id);
        let frame = egui::Frame::new()
            .fill(if active { Color32::from_rgb(52, 44, 30) } else { Color32::from_rgb(33, 34, 38) })
            .stroke(UiStroke::new(1.0, if active { theme::ACCENT } else { Color32::from_rgb(44, 46, 51) }))
            .corner_radius(4.0)
            .inner_margin(egui::Margin::symmetric(6, 4));
        frame.show(ui, |ui| {
            let mut e = l.clone();
            ui.horizontal(|ui| {
                ui.checkbox(&mut e.visible, "").on_hover_text("Show / hide (hidden layers cannot be edited)");
                let resp = ui.add(egui::TextEdit::singleline(&mut e.name).desired_width((ui.available_width() - 80.0).max(60.0)).frame(if active { egui::Frame::default() } else { egui::Frame::NONE }));
                if resp.clicked() || resp.gained_focus() {
                    set_active = Some(l.id);
                }
                if ui.small_button("Up").on_hover_text("Move up").clicked() && idx + 1 < n {
                    mv = Some((idx, 1));
                }
                if ui.small_button("Dn").on_hover_text("Move down").clicked() && idx > 0 {
                    mv = Some((idx, -1));
                }
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().slider_width = (ui.available_width() - 150.0).max(50.0);
                ui.add(egui::Slider::new(&mut e.opacity, 0.0..=1.0).show_value(true)).on_hover_text("Layer opacity");
                egui::ComboBox::from_id_salt(("mode", l.id)).width(86.0).selected_text(e.mode.label()).show_ui(ui, |ui| {
                    for m in BlendMode::ALL {
                        ui.selectable_value(&mut e.mode, m, m.label());
                    }
                });
            });
            let mut info = e.source.describe();
            if e.mask.is_some() {
                info += " · masked";
            }
            if preview {
                info = format!("PREVIEW — {info}");
            }
            ui.horizontal(|ui| {
                ui.add(egui::Label::new(RichText::new(info).small().color(if preview { theme::ACCENT } else { theme::TEXT_DIM })).truncate());
                if OperationSpec::from_source(&e.source).is_some() && !preview && ui.small_button("Edit…").on_hover_text("Change parameters and regenerate this layer").clicked() {
                    regen = Some((l.id, OperationSpec::from_source(&e.source).unwrap()));
                }
            });
            let r = ui.interact(ui.min_rect(), egui::Id::unique(("layer", l.id)), Sense::click());
            if r.clicked() {
                set_active = Some(l.id);
            }
            if e.visible != l.visible || e.opacity != l.opacity || e.mode != l.mode || e.name != l.name {
                let label = if e.visible != l.visible { if e.visible { "Show layer" } else { "Hide layer" } } else { "Edit layer" };
                change = Some((l.id, label.to_string(), e));
            }
        });
    }
    if let Some(id) = set_active
        && id != app.doc.active_layer {
            app.edit("Select layer", |d| d.active_layer = id);
        }
    if let Some((id, label, e)) = change {
        let structural = label != "Edit layer";
        let f = move |d: &mut astraeus_core::Document| {
            if let Some(l) = d.layer_mut(id) {
                l.visible = e.visible;
                l.opacity = e.opacity.clamp(0.0, 1.0);
                l.mode = e.mode;
                l.name = e.name;
            }
        };
        if structural { app.edit(&label, f) } else { app.live(&label, f) }
    }
    if let Some((i, d)) = mv {
        app.edit("Reorder layers", |doc| {
            let j = (i as isize + d) as usize;
            doc.layers.swap(i, j);
        });
    }
    if let Some((id, spec)) = regen {
        app.dialogs.open_operation(spec, Some(id));
    }
    let has_mask = app.doc.layer(app.doc.active_layer).is_some_and(|l| l.mask.is_some());
    ui.horizontal(|ui| {
        if !has_mask && ui.small_button("Add mask").on_hover_text("Paint where the active layer applies").clicked() {
            app.request(Command::AddLayerMask);
        }
        if has_mask && ui.small_button("Remove mask").clicked() {
            app.request(Command::RemoveLayerMask);
        }
        ui.label(RichText::new("Base terrain (stable)").small().color(theme::TEXT_DIM));
    });
}

fn scene(app: &mut EditorApp, ui: &mut egui::Ui) {
    ui.label(RichText::new("SCENE").size(11.0).strong().color(theme::TEXT_DIM));
    if app.doc.splines.is_empty() && app.doc.meshes.is_empty() {
        ui.label(RichText::new("No splines or meshes yet.").small().color(theme::TEXT_DIM));
    }
    let mut select_spline = None;
    let mut toggle = None;
    for s in &app.doc.splines {
        ui.horizontal(|ui| {
            let mut en = s.enabled;
            if ui.checkbox(&mut en, "").on_hover_text("Enable / disable terrain effect").changed() {
                toggle = Some(s.id);
            }
            let icon = if matches!(s.kind, SplineKind::River(_)) { "River:" } else { "Road:" };
            if ui.selectable_label(app.selected_spline == Some(s.id), format!("{icon} {} ({} pts)", s.name, s.points.len())).clicked() {
                select_spline = Some(s.id);
            }
        });
    }
    if let Some(id) = toggle {
        app.edit("Toggle spline", |d| {
            if let Some(s) = d.splines.iter_mut().find(|s| s.id == id) {
                s.enabled = !s.enabled;
            }
        });
    }
    if let Some(id) = select_spline {
        let river = app.doc.splines.iter().find(|s| s.id == id).is_some_and(|s| matches!(s.kind, SplineKind::River(_)));
        app.selected_spline = Some(id);
        app.selected_point = None;
        app.request(Command::Tool(if river { ToolId::River } else { ToolId::Road }));
    }
    let mut select_mesh = None;
    let mut vis = None;
    for m in &app.doc.meshes {
        ui.horizontal(|ui| {
            let mut v = m.visible;
            if ui.checkbox(&mut v, "").on_hover_text("Show / hide").changed() {
                vis = Some(m.id);
            }
            let missing = app.mesh_assets.get(&m.path).is_some_and(|a| a.error.is_some());
            let text = if missing { RichText::new(format!("Mesh: {} (missing)", m.name)).color(theme::WARN) } else { RichText::new(format!("Mesh: {}", m.name)) };
            if ui.selectable_label(app.selected_mesh == Some(m.id), text).clicked() {
                select_mesh = Some(m.id);
            }
        });
    }
    if let Some(id) = vis {
        app.edit("Toggle mesh visibility", |d| {
            if let Some(m) = d.meshes.iter_mut().find(|m| m.id == id) {
                m.visible = !m.visible;
            }
        });
    }
    if let Some(id) = select_mesh {
        app.selected_mesh = Some(id);
        app.request(Command::Tool(ToolId::Objects));
    }
}

fn falloff_preview(ui: &mut egui::Ui, f: Falloff) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width().min(240.0), 30.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 3.0, Color32::from_rgb(20, 21, 24));
    let pts: Vec<egui::Pos2> = (0..=48)
        .map(|k| {
            let t = k as f32 / 48.0;
            let w = f.weight((t * 2.0 - 1.0).abs());
            pos2(rect.left() + t * rect.width(), rect.bottom() - 3.0 - w * (rect.height() - 6.0))
        })
        .collect();
    p.add(egui::Shape::line(pts, UiStroke::new(1.5, theme::ACCENT)));
}
