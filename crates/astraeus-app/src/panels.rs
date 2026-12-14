//! Window chrome, all floating over the full-window 3D view: menus, workflow tabs and actions along the top,
//! the tool strip, the settings / layers / scene panel, the status line, the welcome card, the view toolbar
//! and the History / Performance windows.

use astraeus_core::document::{BlendMode, MaskCombine};
use astraeus_core::material::{Material, MaterialRule, RuleMask};
use astraeus_core::ops::OperationSpec;
use astraeus_core::spline::SplineKind;
use astraeus_core::{BrushSettings, Falloff, FlattenTarget, Tool};
use astraeus_render::ColorMode;
use eframe::egui::{self, Align2, Color32, RichText, Sense, Stroke as UiStroke, pos2, vec2};

use crate::app::{Command, EditorApp};
use crate::jobs::Kind;
use crate::theme;
use crate::tools::{Group, ToolId, Workspace};

fn tip(label: &str, ctx: &egui::Context, cmd: &Command) -> String {
    let sc = crate::app::commands().into_iter().find(|c| &c.cmd == cmd).and_then(|c| c.shortcut);
    match sc {
        Some(s) => format!("{label} ({})", ctx.format_shortcut(&s)),
        None => label.to_owned(),
    }
}

/// Floating chrome over the full-window 3D view: menus, workflow tabs and actions along the top,
/// the tool strip on the left, settings on the right and the status line at the bottom.
pub fn chrome(app: &mut EditorApp, ctx: &egui::Context) {
    let screen = ctx.content_rect();
    let g = theme::GAP;
    let area = |id: &str| egui::Area::new(egui::Id::unique(id)).order(egui::Order::Middle);
    let menu = area("chrome_menu").fixed_pos(screen.min + vec2(g, g)).show(ctx, |ui| theme::floating().show(ui, |ui| menu_bar(app, ui))).response.rect;
    let actions = area("chrome_actions")
        .pivot(Align2::RIGHT_TOP)
        .fixed_pos(screen.right_top() + vec2(-g, g))
        .show(ctx, |ui| theme::floating().show(ui, |ui| top_actions(app, ui)))
        .response
        .rect;
    // Centre the tabs; drop them to a second row when the window is too narrow for one.
    let tabs_id = egui::Id::unique("chrome_tabs");
    let tabs_w = ctx.memory(|m| m.area_rect(tabs_id)).map_or(440.0, |r| r.width());
    let mut tabs_pos = pos2((screen.center().x - tabs_w / 2.0).max(menu.right() + g), screen.top() + g);
    if tabs_pos.x + tabs_w > actions.left() - g {
        tabs_pos = pos2((screen.center().x - tabs_w / 2.0).max(screen.left() + g), menu.bottom() + g * 0.6);
    }
    let tabs = egui::Area::new(tabs_id).order(egui::Order::Middle).fixed_pos(tabs_pos).show(ctx, |ui| theme::floating().show(ui, |ui| workflow_tabs(app, ui))).response.rect;
    let top = menu.bottom().max(tabs.bottom()).max(actions.bottom()) + g;
    let bottom = screen.bottom() - g - STATUS_HEIGHT - g;
    if app.settings.left_panel && !app.workspace.tools().is_empty() {
        area("chrome_tools").fixed_pos(pos2(screen.left() + g, top)).show(ctx, |ui| {
            theme::floating().show(ui, |ui| {
                // Fit the tools (38 px each plus group gaps); scroll only when the window is too short.
                let needed = app.workspace.tools().len() as f32 * 38.0 + 24.0;
                let h = needed.min(bottom - top - 12.0);
                egui::ScrollArea::vertical().id_salt("tool_strip").auto_shrink([true, false]).max_height(h).min_scrolled_height(h).show(ui, |ui| tool_strip(app, ui))
            })
        });
    }
    if app.settings.right_panel {
        area("chrome_props").pivot(Align2::RIGHT_TOP).fixed_pos(pos2(screen.right() - g, top)).show(ctx, |ui| {
            theme::floating().inner_margin(egui::Margin::same(12)).show(ui, |ui| {
                ui.set_width(PROPS_WIDTH);
                ui.set_max_width(PROPS_WIDTH);
                ui.set_height((bottom - top - 24.0).max(160.0));
                right_panel(app, ui);
            })
        });
    }
    area("chrome_status").fixed_pos(pos2(screen.left() + g, screen.bottom() - g - STATUS_HEIGHT)).show(ctx, |ui| {
        theme::floating().inner_margin(egui::Margin::symmetric(10, 0)).corner_radius(8.0).show(ui, |ui| {
            ui.set_width(screen.width() - 2.0 * g - 20.0);
            ui.set_height(STATUS_HEIGHT);
            status_bar(app, ui);
        })
    });
}

/// Width of the floating settings panel (the view toolbar centres itself in the space left over).
pub const PROPS_WIDTH: f32 = 320.0;
pub const STATUS_HEIGHT: f32 = 26.0;

fn menu_bar(app: &mut EditorApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let queued = std::cell::RefCell::new(Vec::<Command>::new());
    let idle = app.op.is_none();
    let file_busy = app.jobs.busy(Kind::File);
    ui.horizontal(|ui| {
        ui.add_space(4.0);
        ui.label(RichText::new("ASTRAEUS").color(theme::accent()).strong().size(13.0));
        let ed = app.edition();
        let chip = RichText::new(ed.label()).small().strong().color(if ed.is_pro() { theme::ON_ACCENT } else { theme::text_dim() });
        let chip = egui::Button::new(chip).fill(if ed.is_pro() { theme::accent_fill() } else { theme::card_bg() }).corner_radius(4.0).small();
        ui.add(chip).on_hover_text(if ed.is_pro() { "Pro: every feature unlocked" } else { "Free edition. Features marked 🔒 Pro are Pro only." });
        ui.add_space(2.0);
        // Flat menu titles, like a menu bar.
        ui.style_mut().visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
        ui.style_mut().visuals.widgets.inactive.bg_stroke = UiStroke::NONE;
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
                    ui.label(RichText::new("No recent projects").color(theme::text_dim()));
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
            item(ui, "Export Link package…", Command::ExportLink, idle);
            ui.separator();
            item(ui, "Share project…", Command::ShareProject, idle && !file_busy);
            item(ui, "Open shared project…", Command::OpenShared, idle && !file_busy);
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
            ui.checkbox(&mut app.view.show_protection, "Protection overlay");
            ui.checkbox(&mut app.view.show_selection, "Selection overlay");
            ui.separator();
            ui.checkbox(&mut app.settings.left_panel, "Tool strip");
            ui.checkbox(&mut app.settings.right_panel, "Settings panel");
            ui.checkbox(&mut app.settings.layers_panel, "Layers & scene");
            ui.checkbox(&mut app.dialogs.history_window, "History window");
            ui.checkbox(&mut app.dialogs.performance_window, "Performance window");
        });
        let layers_full = ed.check_layers(app.doc.layers.len() + 1).is_err();
        let hydro_locked = !ed.is_pro() && !astraeus_core::limits::FREE_HYDRAULIC_EROSION;
        ui.menu_button("Terrain", |ui| {
            item(ui, "Procedural noise…", Command::Noise, idle);
            item(ui, "Thermal erosion…", Command::Thermal, idle);
            item(ui, &theme::pro("Hydraulic erosion…", hydro_locked), Command::Hydraulic, idle);
            ui.separator();
            item(ui, &theme::pro("Add layer", layers_full), Command::AddLayer, idle);
            item(ui, "Merge layer down", Command::MergeDown, idle);
            item(ui, "Bake all layers into base", Command::BakeLayers, idle);
        });
        ui.menu_button("Help", |ui| {
            item(ui, "User guide", Command::Help, true);
            item(ui, "Keyboard shortcuts", Command::Shortcuts, true);
            item(ui, "Command palette", Command::Palette, true);
            ui.separator();
            ui.label(RichText::new(format!("Astraeus Terrain Studio {} · {}", env!("CARGO_PKG_VERSION"), ed.label())).small().color(theme::text_dim()));
        });
    });
    for c in queued.into_inner() {
        app.request(c);
    }
}

/// Segmented control: one button per workflow tab.
fn workflow_tabs(app: &mut EditorApp, ui: &mut egui::Ui) {
    let idle = app.op.is_none();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for w in Workspace::ALL {
            let sel = app.workspace == w;
            let text = RichText::new(w.label()).color(if sel { theme::ON_ACCENT } else { theme::text_dim() });
            let b = egui::Button::new(if sel { text.strong() } else { text })
                .fill(if sel { theme::accent_fill() } else { Color32::TRANSPARENT })
                .stroke(UiStroke::NONE)
                .corner_radius(6.0)
                .min_size(vec2(0.0, 26.0));
            if ui.add_enabled(idle || sel, b).on_hover_text(w.hint()).clicked() && !sel {
                app.request(Command::Workspace(w));
            }
        }
    });
}

fn top_actions(app: &mut EditorApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let idle = app.op.is_none();
    ui.horizontal(|ui| {
        let name = app.project_path.as_ref().and_then(|p| p.file_name()).map_or("Untitled".into(), |n| n.to_string_lossy().into_owned());
        let dirty = app.is_dirty();
        ui.add_space(4.0);
        ui.label(RichText::new(if dirty { format!("{name} *") } else { name }).color(if dirty { theme::accent() } else { theme::text_dim() }))
            .on_hover_text(if dirty { "Unsaved changes (Ctrl+S saves)" } else { "All changes saved" });
        ui.separator();
        let u = app.history.undo_label().map(|l| format!("Undo {l}")).unwrap_or("Nothing to undo".into());
        if ui.add_enabled(app.history.can_undo() && idle, egui::Button::new("Undo").frame(false)).on_hover_text(tip(&u, &ctx, &Command::Undo)).clicked() {
            app.request(Command::Undo);
        }
        let r = app.history.redo_label().map(|l| format!("Redo {l}")).unwrap_or("Nothing to redo".into());
        if ui.add_enabled(app.history.can_redo() && idle, egui::Button::new("Redo").frame(false)).on_hover_text(tip(&r, &ctx, &Command::Redo)).clicked() {
            app.request(Command::Redo);
        }
        ui.separator();
        if ui
            .add(egui::Button::new("Roblox preview").selected(app.roblox_preview))
            .on_hover_text(tip("Show the terrain at Roblox resolution (approximation: 4-stud cells, 16-bit heights)", &ctx, &Command::ToggleRobloxPreview))
            .clicked()
        {
            app.request(Command::ToggleRobloxPreview);
        }
        if ui.add_enabled(idle, theme::primary_button("Export").min_size(vec2(72.0, 26.0))).on_hover_text(tip("Export for Roblox", &ctx, &Command::Export)).clicked() {
            app.request(Command::Export);
        }
    });
}

/// Left strip: the current tab's tools as icon buttons, grouped; names and shortcuts in tooltips.
fn tool_strip(app: &mut EditorApp, ui: &mut egui::Ui) {
    ui.spacing_mut().item_spacing.y = 2.0;
    let mut last_group: Option<Group> = None;
    for t in app.workspace.tools() {
        if last_group.is_some_and(|g| g != t.group()) {
            ui.add_space(3.0);
            let (r, _) = ui.allocate_exact_size(vec2(36.0, 1.0), Sense::hover());
            ui.painter().line_segment([r.left_center() + vec2(6.0, 0.0), r.right_center() - vec2(6.0, 0.0)], UiStroke::new(1.0, theme::border()));
            ui.add_space(3.0);
        }
        last_group = Some(t.group());
        tool_button(app, ui, t);
    }
}

fn tool_button(app: &mut EditorApp, ui: &mut egui::Ui, t: ToolId) {
    let (rect, resp) = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::click());
    let selected = app.tool == t;
    let enabled = app.op.is_none();
    let p = ui.painter();
    let bg = if selected { theme::selected() } else if resp.hovered() { theme::hover() } else { Color32::TRANSPARENT };
    p.rect_filled(rect, 7.0, bg);
    if selected {
        let bar = egui::Rect::from_center_size(pos2(rect.left() + 1.5, rect.center().y), vec2(3.0, 16.0));
        p.rect_filled(bar, 1.5, theme::accent());
    }
    if resp.has_focus() {
        p.rect_stroke(rect.expand(1.0), 7.0, UiStroke::new(1.5, Color32::WHITE), egui::StrokeKind::Outside);
    }
    let col = if !enabled {
        theme::text_dim()
    } else if selected {
        theme::accent()
    } else if resp.hovered() {
        Color32::WHITE
    } else {
        theme::text()
    };
    draw_icon(p, egui::Rect::from_center_size(rect.center(), vec2(18.0, 18.0)), t, col);
    let resp = resp.on_hover_text(format!("{} ({})\n{}", t.label(), t.key_label(), t.help()));
    if resp.clicked() && enabled {
        app.request(Command::Tool(t));
    }
}

/// One-off actions that belong to a tab (shown under its tool settings).
fn tab_actions(app: &mut EditorApp, ui: &mut egui::Ui) {
    let workspace = app.workspace;
    let idle = app.op.is_none();
    let file_busy = app.jobs.busy(Kind::File);
    let hydro_locked = !app.edition().is_pro() && !astraeus_core::limits::FREE_HYDRAULIC_EROSION;
    let mut preset_pick: Option<astraeus_core::presets::TerrainPreset> = None;
    let mut map_pick: Option<bool> = None;
    let app_maps_locked = app.edition().check_feature(astraeus_core::Feature::FlowMaps).is_err();
    let mut action =|ui: &mut egui::Ui, label: &str, cmd: Command, enabled: bool, hint: &str| {
        if ui.add_enabled(enabled, egui::Button::new(label).min_size(vec2(ui.available_width(), 26.0))).on_hover_text(hint).clicked() {
            app.request(cmd);
        }
    };
    match workspace {
        Workspace::Shape => {
            theme::section_label(ui, "Generate");
            action(ui, "Procedural noise…", Command::Noise, idle, "Add a noise layer (regenerable)");
            action(ui, "Thermal erosion…", Command::Thermal, idle, "Crumble steep slopes into talus");
            action(ui, &theme::pro("Hydraulic erosion…", hydro_locked), Command::Hydraulic, idle, "Carve water-worn channels");
            // Terrain presets (F50): a noise layer + material rules + sea level in one undo step.
            let mut pick = None;
            egui::ComboBox::from_id_salt("terrain_preset").selected_text("Environment preset…").width(ui.available_width() - 8.0).show_ui(ui, |ui| {
                for p in astraeus_core::presets::terrain_presets() {
                    if ui.selectable_label(false, p.name).on_hover_text(p.subtitle).clicked() {
                        pick = Some(p);
                    }
                }
            });
            if idle {
                preset_pick = pick;
            }
            // Flow and sediment maps (F52, Pro) become saved masks (Selection settings › Saved masks).
            let maps_locked = app_maps_locked;
            ui.horizontal(|ui| {
                if ui.button(theme::pro("Flow map", maps_locked)).on_hover_text("Saves where water collects (D8 flow accumulation) as a saved mask").clicked() {
                    map_pick = Some(true);
                }
                if ui.button(theme::pro("Sediment map", maps_locked)).on_hover_text("Saves the deposits of the hydraulic-erosion layers as a saved mask").clicked() {
                    map_pick = Some(false);
                }
            });
            theme::section_label(ui, "Heightmaps");
            action(ui, "Import as layer…", Command::ImportHeightmapLayer, idle && !file_busy, "Add a heightmap image as a new layer");
            action(ui, "Replace base terrain…", Command::ReplaceBaseFromHeightmap, idle && !file_busy, "Replace the base terrain from a heightmap image");
        }
        Workspace::Paint => {
            ui.label(RichText::new("Press I over the terrain to pick up the material under the cursor.").small().color(theme::text_dim()));
        }
        Workspace::Objects => {
            action(ui, "Import OBJ mesh…", Command::ImportMesh, idle && !file_busy, "Add a supporting mesh from an OBJ file");
        }
        _ => {}
    }
    if let Some(p) = preset_pick {
        app.apply_terrain_preset(&p);
    }
    if let Some(flow) = map_pick {
        app.save_analysis_mask(flow);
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
        ToolId::Sculpt(Tool::Sharpen) => {
            line(vec![at(0.0, 0.9), at(0.25, 0.75), at(0.5, 0.05), at(0.75, 0.75), at(1.0, 0.9)]);
        }
        ToolId::Sculpt(Tool::Erode) => {
            line(vec![at(0.0, 0.15), at(0.3, 0.15), at(0.55, 0.65), at(1.0, 0.9)]);
            for (x, y) in [(0.62, 0.92), (0.8, 0.98), (0.45, 0.95)] {
                p.circle_filled(at(x, y), 1.3, col);
            }
        }
        ToolId::Sculpt(Tool::Hydro) => {
            line(vec![at(0.0, 0.3), at(0.35, 0.55), at(0.5, 0.85), at(0.65, 0.55), at(1.0, 0.3)]);
            line(vec![at(0.45, 0.05), at(0.45, 0.25)]);
            line(vec![at(0.6, 0.0), at(0.6, 0.2)]);
        }
        ToolId::Sculpt(Tool::Rocks) => {
            line(vec![at(0.0, 0.9), at(0.1, 0.6), at(0.3, 0.55), at(0.4, 0.9)]);
            line(vec![at(0.45, 0.9), at(0.55, 0.4), at(0.8, 0.35), at(0.95, 0.9)]);
        }
        ToolId::Sculpt(Tool::Dunes) => {
            line(vec![at(0.0, 0.8), at(0.3, 0.45), at(0.38, 0.8), at(0.68, 0.45), at(0.76, 0.8), at(1.0, 0.55)]);
        }
        ToolId::Sculpt(Tool::Slope) => {
            line(vec![at(0.0, 0.9), at(1.0, 0.25)]);
            line(vec![at(0.6, 0.9), at(1.0, 0.9), at(1.0, 0.55)]);
        }
        ToolId::Sculpt(Tool::Pinch) => {
            line(vec![at(0.0, 0.9), at(0.42, 0.7), at(0.5, 0.1), at(0.58, 0.7), at(1.0, 0.9)]);
            line(vec![at(0.05, 0.4), at(0.3, 0.4)]);
            line(vec![at(0.95, 0.4), at(0.7, 0.4)]);
        }
        ToolId::Sculpt(Tool::Plateau) => {
            line(vec![at(0.0, 0.9), at(0.25, 0.3), at(0.75, 0.3), at(1.0, 0.9)]);
            line(vec![at(0.0, 0.3), at(0.12, 0.3)]);
            line(vec![at(0.88, 0.3), at(1.0, 0.3)]);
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
        ToolId::Spline(SplineKind::Road) => {
            line(vec![at(0.0, 1.0), at(0.35, 0.5), at(0.45, 0.0)]);
            line(vec![at(0.55, 1.0), at(0.9, 0.5), at(1.0, 0.0)]);
        }
        ToolId::Spline(SplineKind::Path) => {
            line(vec![at(0.1, 1.0), at(0.4, 0.6), at(0.3, 0.3), at(0.7, 0.0)]);
            p.circle_filled(at(0.1, 1.0), 2.0, col);
            p.circle_filled(at(0.7, 0.0), 2.0, col);
        }
        ToolId::Spline(SplineKind::River) => {
            line((0..=20).map(|k| {
                let y = k as f32 / 20.0;
                at(0.5 + 0.3 * (y * std::f32::consts::TAU).sin(), y)
            }).collect());
        }
        ToolId::Spline(SplineKind::Stream) => {
            line((0..=20).map(|k| {
                let y = k as f32 / 20.0;
                at(0.5 + 0.15 * (y * std::f32::consts::TAU * 1.5).sin(), y)
            }).collect());
            p.circle_filled(at(0.5, 0.0), 2.0, col);
        }
        ToolId::Spline(SplineKind::Ridge) => {
            line(vec![at(0.0, 0.9), at(0.5, 0.1), at(1.0, 0.9)]);
            line(vec![at(0.5, 0.1), at(0.5, 0.9)]);
        }
        ToolId::Spline(SplineKind::Valley) => {
            line(vec![at(0.0, 0.1), at(0.5, 0.9), at(1.0, 0.1)]);
            line(vec![at(0.5, 0.9), at(0.5, 0.1)]);
        }
        ToolId::Spline(SplineKind::Custom) => {
            line((0..=20).map(|k| {
                let x = k as f32 / 20.0;
                at(x, 0.5 - 0.35 * (x * std::f32::consts::TAU).sin())
            }).collect());
            p.circle_filled(at(0.0, 0.5), 2.0, col);
            p.circle_filled(at(1.0, 0.5), 2.0, col);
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
        ToolId::Marker => {
            line(vec![at(0.3, 1.0), at(0.3, 0.0), at(0.95, 0.22), at(0.3, 0.44)]);
        }
        ToolId::Pad => {
            line(vec![at(0.0, 0.9), at(0.2, 0.55), at(0.8, 0.55), at(1.0, 0.9)]);
            line(vec![at(0.3, 0.55), at(0.3, 0.2), at(0.7, 0.2), at(0.7, 0.55)]);
        }
        ToolId::Crater => {
            line(vec![at(0.0, 0.6), at(0.2, 0.45), at(0.3, 0.75), at(0.7, 0.75), at(0.8, 0.45), at(1.0, 0.6)]);
        }
        ToolId::Grab => {
            line(vec![at(0.1, 0.85), at(0.3, 0.55), at(0.5, 0.75), at(0.9, 0.75)]);
            line(vec![at(0.55, 0.35), at(0.9, 0.35)]);
            line(vec![at(0.78, 0.22), at(0.9, 0.35), at(0.78, 0.48)]);
        }
        ToolId::Biome => {
            line(vec![at(0.5, 0.05), at(0.2, 0.6), at(0.8, 0.6), at(0.5, 0.05)]);
            line(vec![at(0.5, 0.6), at(0.5, 0.95)]);
            line(vec![at(0.0, 0.95), at(1.0, 0.95)]);
        }
        ToolId::PathPaint => {
            line(vec![at(0.05, 0.95), at(0.3, 0.6), at(0.65, 0.5), at(0.95, 0.1)]);
            line(vec![at(0.2, 1.0), at(0.45, 0.7), at(0.75, 0.62), at(1.0, 0.3)]);
        }
        ToolId::Profile => {
            line(vec![at(0.0, 0.9), at(0.25, 0.5), at(0.45, 0.65), at(0.7, 0.2), at(1.0, 0.6)]);
            line(vec![at(0.0, 1.0), at(1.0, 1.0)]);
        }
        ToolId::Sight => {
            line(vec![at(0.0, 0.5), at(0.5, 0.2), at(1.0, 0.5), at(0.5, 0.8), at(0.0, 0.5)]);
            p.circle_filled(at(0.5, 0.5), 2.5, col);
        }
        ToolId::Route => {
            line(vec![at(0.1, 0.9), at(0.35, 0.55), at(0.6, 0.65), at(0.9, 0.1)]);
            line(vec![at(0.05, 0.85), at(0.15, 0.95)]);
            line(vec![at(0.85, 0.05), at(0.95, 0.15)]);
        }
    }
}

pub fn status_bar(app: &mut EditorApp, ui: &mut egui::Ui) {
    ui.style_mut().override_text_style = Some(egui::TextStyle::Small);
    let s = app.doc.spec;
    let (w, l) = s.footprint();
    ui.horizontal_centered(|ui| {
        ui.label(format!("{w} × {l} studs · {}×{} samples @ {} studs", s.columns, s.rows, s.spacing));
        ui.separator();
        match app.hover {
            Some(p) => ui.label(format!("X {:.1}  Z {:.1}  Elevation {:.2}", p.x, p.z, p.y - s.origin[1])),
            None => ui.label(RichText::new("Cursor off terrain").color(theme::text_dim())),
        };
        ui.separator();
        let brush = match app.tool {
            _ if app.workspace.tools().is_empty() => format!("{} · the view only navigates here", app.workspace.label()),
            ToolId::Sculpt(t) => format!("{} · radius {:.1} · {:.1}{}", t.label(), app.brush.radius, app.brush.strength(t), t.strength_unit()),
            ToolId::Stamp => format!("Stamp · radius {:.1} · {:.0}° · {:.1} studs", app.brush.radius, app.stamp_rotation, app.stamp_intensity),
            ToolId::Protect | ToolId::SelectBrush => format!("{} · radius {:.1} · {:.0}%", app.tool.label(), app.brush.radius, app.mask_opacity * 100.0),
            ToolId::Material => format!("{} · radius {:.1}", app.paint_material.display_name(), app.brush.radius),
            ToolId::PathPaint => format!("Path painter · width {:.1} · softness {:.1}", app.path_paint.width, app.path_paint.softness),
            t => t.label().to_owned(),
        };
        ui.label(brush);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(app.stats.summary()).color(theme::text_dim()));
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
                    ui.add(egui::ProgressBar::new(p as f32 / 1000.0).desired_width(110.0));
                } else {
                    ui.add(egui::Spinner::new().size(13.0));
                }
                ui.label(format!("{}… {:.0} s", j.label, j.started.elapsed().as_secs_f32()));
            }
            if let Some((msg, err, until)) = &app.status
                && ui.ctx().input(|i| i.time) < *until {
                    ui.separator();
                    let short: String = if msg.chars().count() > 90 { format!("{}…", msg.chars().take(89).collect::<String>()) } else { msg.clone() };
                    ui.label(RichText::new(short).color(if *err { theme::warn() } else { theme::ok() })).on_hover_text(msg.as_str());
                }
        });
    });
}

/// Right column: the settings of the current tab (or tool), with Layers & Scene below.
pub fn right_panel(app: &mut EditorApp, ui: &mut egui::Ui) {
    let mut lp = app.settings.layers_panel;
    egui::Panel::bottom("layers_scene")
        .resizable(true)
        .default_size(320.0)
        .size_range(140.0..=720.0)
        .frame(egui::Frame::new().inner_margin(egui::Margin { left: 0, right: 0, top: 10, bottom: 2 }))
        .show_collapsible(ui, &mut lp, |ui| {
            let top = ui.max_rect().top() - 5.0;
            ui.painter().hline(ui.max_rect().x_range(), top, UiStroke::new(1.0, theme::border_subtle()));
            egui::ScrollArea::vertical().id_salt("layers_scroll").show(ui, |ui| {
                layers(app, ui);
                ui.add_space(10.0);
                scene(app, ui);
            });
        });
    app.settings.layers_panel = lp;
    // Fixed width: wide rows clip instead of widening the panel, so it keeps one size on every tab.
    egui::ScrollArea::vertical().id_salt("props_scroll").max_width(ui.available_width()).auto_shrink([false, true]).show(ui, |ui| {
        let (title, hint) = match app.workspace {
            w @ (Workspace::Water | Workspace::Plants | Workspace::Export) => (w.label().to_owned(), w.hint().to_owned()),
            _ => (app.tool.label().to_owned(), app.tool.help().to_owned()),
        };
        ui.horizontal(|ui| {
            ui.label(RichText::new(title).heading());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let on = app.settings.layers_panel;
                let b = egui::Button::new(RichText::new("Layers").small().color(if on { theme::accent() } else { theme::text_dim() }))
                    .fill(if on { theme::selected() } else { Color32::TRANSPARENT })
                    .stroke(UiStroke::new(1.0, if on { theme::selected() } else { theme::border_subtle() }))
                    .corner_radius(12.0)
                    .min_size(vec2(0.0, 22.0));
                if ui.add(b).on_hover_text("Show or hide layers and scene").clicked() {
                    app.settings.layers_panel = !on;
                }
            });
        });
        ui.add_space(2.0);
        ui.label(theme::hint(hint));
        ui.add_space(10.0);
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        ui.painter().hline(r.x_range(), r.center().y, UiStroke::new(1.0, theme::border_subtle()));
        ui.add_space(10.0);
        match app.workspace {
            Workspace::Water => crate::water_ui::panel(app, ui),
            Workspace::Plants => crate::vegetation_ui::panel(app, ui),
            Workspace::Export => export_panel(app, ui),
            _ => {
                theme::card(ui, |ui| match app.tool {
                    ToolId::Sculpt(t) => sculpt_props(app, ui, t),
                    ToolId::Pad => {
                        active_layer_line(app, ui);
                        let p = &mut app.pad;
                        egui::Grid::new("pad").num_columns(2).min_col_width(theme::LABEL_W).spacing([8.0, 6.0]).show(ui, |ui| {
                            ui.label("Width");
                            ui.add(egui::DragValue::new(&mut p.width).range(4.0..=2048.0).speed(0.5).suffix(" studs"));
                            ui.end_row();
                            ui.label("Length");
                            ui.add(egui::DragValue::new(&mut p.length).range(4.0..=2048.0).speed(0.5).suffix(" studs"));
                            ui.end_row();
                            ui.label("Rotation");
                            ui.add(egui::DragValue::new(&mut p.rotation_deg).range(-180.0..=180.0).speed(1.0).suffix("°"));
                            ui.end_row();
                            ui.label("Softness").on_hover_text("Distance from the pad edge back to the ground");
                            ui.add(egui::DragValue::new(&mut p.softness).range(0.0..=256.0).speed(0.5).suffix(" studs"));
                            ui.end_row();
                        });
                        ui.label(RichText::new("Click: pad at the ground height under the cursor · Ctrl+click: at the Flatten elevation.").small().color(theme::text_dim()));
                    }
                    ToolId::Crater => {
                        active_layer_line(app, ui);
                        let locked = app.edition().check_feature(astraeus_core::Feature::CraterTool).is_err();
                        ui.label(RichText::new(theme::pro("Crater", locked)).strong());
                        let c = &mut app.crater;
                        egui::Grid::new("crater").num_columns(2).min_col_width(theme::LABEL_W).spacing([8.0, 6.0]).show(ui, |ui| {
                            ui.label("Radius");
                            ui.add(egui::DragValue::new(&mut app.brush.radius).range(2.0..=2048.0).speed(0.5).suffix(" studs"));
                            ui.end_row();
                            ui.label("Depth");
                            ui.add(egui::DragValue::new(&mut c.depth).range(0.0..=1000.0).speed(0.25).suffix(" studs"));
                            ui.end_row();
                            ui.label("Rim height");
                            ui.add(egui::DragValue::new(&mut c.rim).range(0.0..=500.0).speed(0.25).suffix(" studs"));
                            ui.end_row();
                            ui.label("Rim width");
                            ui.add(egui::Slider::new(&mut c.rim_width, 0.05..=1.0).text("of radius"));
                            ui.end_row();
                            ui.label("Roughness");
                            ui.add(egui::Slider::new(&mut c.roughness, 0.0..=1.0));
                            ui.end_row();
                        });
                    }
                    ToolId::Grab => {
                        active_layer_line(app, ui);
                        brush_common(app, ui);
                        ui.label(RichText::new("Drag to pull terrain along; Ctrl+drag lifts (one brush radius per 200 px). Symmetry does not apply to Grab.").small().color(theme::text_dim()));
                    }
                    ToolId::Ramp => ramp_props(app, ui),
                    ToolId::Stamp => stamp_props(app, ui),
                    ToolId::SelectRect | ToolId::SelectBrush | ToolId::Protect => mask_props(app, ui),
                    ToolId::Spline(_) => crate::spline_ui::spline_props(app, ui),
                    ToolId::Material => material_props(app, ui),
                    ToolId::Biome => biome_props(app, ui),
                    ToolId::Objects => object_props(app, ui),
                    ToolId::Marker => marker_props(app, ui),
                    ToolId::Route => route_props(app, ui),
                    ToolId::Sight => sight_props(app, ui),
                    ToolId::Profile => profile_props(app, ui),
                    ToolId::PathPaint => path_paint_props(app, ui),
                });
                tab_actions(app, ui);
                if app.workspace == Workspace::Shape {
                    ui.add_space(8.0);
                    theme::collapsing("Terrain size and range").default_open(false).show(ui, |ui| terrain_props(app, ui));
                    cut_fill_section(app, ui);
                    stylise_section(app, ui);
                    terrace_section(app, ui);
                    autofix_section(app, ui);
                    sketch_section(app, ui);
                }
            }
        }
    });
}

/// The Export tab: the three outputs, each with what it is for.
fn export_panel(app: &mut EditorApp, ui: &mut egui::Ui) {
    use crate::dialogs::ExportTarget;
    let idle = app.op.is_none();
    let package_locked = app.edition().check_worldforger_export().is_err();
    let outputs = [
        (ExportTarget::Package, if package_locked { "Worldforger world package  🔒 Pro" } else { "Worldforger world package" }, "One .wfgworld file with terrain, paint, water, roads and rivers, objects and plants. Import it in the World Forger plugin's Import tab; importing it again updates the world and keeps your Studio edits.", true),
        (ExportTarget::Link, "Astraeus Link package", "One .astlink file with heights and paint. The free Astraeus Link plugin writes it into your place in one undo step, with progress and Cancel.", false),
        (ExportTarget::Standard, "Roblox heightmap + colormap", "PNG files for Studio's Terrain Editor › Import. Heights and materials only: no water, splines, objects or plants.", false),
        (ExportTarget::Luau, "Generated Luau module", "A script that rebuilds the terrain in any place without the plugin.", false),
    ];
    for (target, title, desc, primary) in outputs {
        theme::card(ui, |ui| {
            ui.label(RichText::new(title).size(16.0).strong());
            ui.label(RichText::new(desc).small().color(theme::text_dim()));
            ui.add_space(2.0);
            let b = if primary { theme::primary_button("Export…") } else { egui::Button::new("Export…") };
            if ui.add_enabled(idle, b.min_size(vec2(120.0, 32.0))).clicked() {
                app.dialogs.open_export(&app.comp);
                if let Some(f) = app.dialogs.export.as_mut() {
                    f.target = target;
                }
            }
        });
        ui.add_space(8.0);
    }
    // F129 (Pro): other engines.
    let eng = app.edition().check_feature(astraeus_core::Feature::EngineExport);
    theme::card(ui, |ui| {
        ui.label(RichText::new(theme::pro("Other engines", eng.is_err())).size(16.0).strong());
        ui.label(RichText::new("Unity: 16-bit RAW · Unreal and Godot: 16-bit PNG · each with an _info.txt of the sizes to enter. OBJ: the terrain as a mesh in studs.").small().color(theme::text_dim()));
        let id = egui::Id::unique("obj_step");
        let mut step = ui.ctx().data(|d| d.get_temp::<u32>(id)).unwrap_or(1);
        ui.horizontal_wrapped(|ui| {
            for e in astraeus_project::engines::Engine::ALL {
                if ui.add_enabled(idle, egui::Button::new(e.label())).clicked() && app.dialogs.allow(eng) {
                    app.spawn_engine_export(e, step);
                }
            }
            ui.label("OBJ every");
            ui.add(egui::DragValue::new(&mut step).range(1..=64).suffix(" samples"));
        });
        ui.ctx().data_mut(|d| d.insert_temp(id, step));
    });
    ui.add_space(8.0);
    // F123 (Pro): several projects in one go.
    let batch = app.edition().check_feature(astraeus_core::Feature::BatchExport);
    theme::card(ui, |ui| {
        ui.label(RichText::new(theme::pro("Batch export", batch.is_err())).size(16.0).strong());
        ui.label(RichText::new("Choose several .astraeus projects and a folder: each gets its Roblox heightmap + colormap and an Astraeus Link package. Files with the same names are replaced.").small().color(theme::text_dim()));
        if ui.add_enabled(idle, egui::Button::new("Choose projects…")).clicked() && app.dialogs.allow(batch) {
            app.spawn_batch_export();
        }
    });
    ui.add_space(8.0);
    theme::section_label(ui, "This terrain");
    terrain_props(app, ui);
    terrain_stats_section(app, ui);
    critique_section(app, ui);
    perf_section(app, ui);
}

/// Terrain critique (F152, Free): rule-based feedback, computed on request.
fn critique_section(app: &mut EditorApp, ui: &mut egui::Ui) {
    theme::collapsing("Terrain critique").id_salt("critique").default_open(false).show(ui, |ui| {
        let id = egui::Id::unique("critique_value");
        if ui.button("Review terrain").on_hover_text("Plain checks with stated thresholds; changes nothing").clicked() {
            let mats = app.resolved_materials();
            let f = astraeus_core::critique::critique(&app.doc, &app.comp, &mats, app.view.walk_deg, app.view.hard_deg);
            ui.ctx().data_mut(|d| d.insert_temp(id, f));
        }
        let Some(list) = ui.ctx().data(|d| d.get_temp::<Vec<astraeus_core::critique::Finding>>(id)) else { return };
        for f in &list {
            use astraeus_core::critique::Level;
            let (mark, col) = match f.level {
                Level::Warn => ("⚠", theme::warn()),
                Level::Note => ("•", theme::text_dim()),
                Level::Good => ("✔", theme::ok()),
            };
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(mark).color(col));
                ui.label(&f.text);
            });
        }
        ui.label(RichText::new("Thresholds are rules of thumb (gameplay limits from the Gameplay shading). No AI is used.").small().color(theme::text_dim()));
    });
}

/// Roblox performance estimate (F94, Pro), computed on request.
fn perf_section(app: &mut EditorApp, ui: &mut egui::Ui) {
    let check = app.edition().check_feature(astraeus_core::Feature::PerfEstimate);
    theme::collapsing(theme::pro("Roblox performance estimate", check.is_err())).id_salt("perf_estimate").default_open(false).show(ui, |ui| {
        let id = egui::Id::unique("perf_estimate_value");
        if ui.button(theme::pro("Estimate", check.is_err())).on_hover_text("Reads the current terrain; changes nothing").clicked() && app.dialogs.allow(check) {
            let t = &app.veg.totals;
            let instances = (app.doc.meshes.len() + app.doc.markers.len() + t.roblox_instances) as u64;
            let e = astraeus_project::checks::performance_estimate(&app.doc.spec, app.comp.heights(), app.doc.water_level, instances, t.triangles);
            ui.ctx().data_mut(|d| d.insert_temp(id, e));
        }
        let Some(e) = ui.ctx().data(|d| d.get_temp::<astraeus_project::checks::PerfEstimate>(id)) else { return };
        let col = |l: astraeus_project::checks::Load| match l {
            astraeus_project::checks::Load::Light => theme::ok(),
            astraeus_project::checks::Load::Moderate => theme::accent(),
            astraeus_project::checks::Load::Heavy => theme::warn(),
        };
        ui.label(RichText::new(format!("Overall: {}", e.overall().label())).strong().color(col(e.overall())));
        egui::Grid::new("perf_grid").num_columns(3).spacing([10.0, 3.0]).show(ui, |ui| {
            for (k, v, l) in [
                ("Terrain voxels", format!("{:.1} M solid + {:.1} M water", e.solid_voxels as f64 / 1e6, e.water_voxels as f64 / 1e6), e.terrain),
                ("Instances", format!("{} (objects, markers, plants)", e.instances), e.parts),
                ("Plant triangles", format!("{:.2} M", e.triangles as f64 / 1e6), e.geometry),
            ] {
                ui.label(k);
                ui.label(v);
                ui.label(RichText::new(l.label()).color(col(l)));
                ui.end_row();
            }
        });
        for t in &e.tips {
            ui.label(RichText::new(format!("• {t}")).small());
        }
        ui.label(RichText::new("Plants count only after the Plants tab preview has run. Ratings use rough rules of thumb, not Roblox limits.").small().color(theme::text_dim()));
    });
}

/// Resample (F121): new sample spacing for the same footprint; clears undo history, so it asks twice.
fn resample_row(app: &mut EditorApp, ui: &mut egui::Ui) {
    let id = egui::Id::unique("resample");
    let (mut spacing, mut confirm) = ui.ctx().data(|d| d.get_temp::<(f32, bool)>(id)).unwrap_or((app.doc.spec.spacing, false));
    let (w, l) = app.doc.spec.footprint();
    let target = astraeus_core::TerrainSpec::from_footprint(w, l, spacing);
    ui.horizontal(|ui| {
        ui.label("Resample to");
        ui.add(egui::DragValue::new(&mut spacing).range(0.5..=64.0).speed(0.25).suffix(" studs"));
        match &target {
            Ok(t) => ui.label(RichText::new(format!("{} × {} samples", t.columns, t.rows)).small().color(theme::text_dim())),
            Err(e) => ui.label(RichText::new(e.to_string()).small().color(theme::warn())),
        };
    });
    let ok = target.as_ref().is_ok_and(|t| t.spacing != app.doc.spec.spacing);
    if !confirm {
        if ui.add_enabled(ok, egui::Button::new("Resample…")).on_hover_text("Every layer, mask and painted material is resampled to the new grid; splines, objects and markers keep their places").clicked() {
            confirm = true;
        }
    } else {
        ui.label(RichText::new("This clears the undo history; detail finer than the new spacing is lost. The file on disk is unchanged until you save.").small().color(theme::warn()));
        ui.horizontal(|ui| {
            if ui.add_enabled(ok, theme::primary_button("Resample")).clicked() {
                confirm = false;
                if let Ok(t) = &target
                    && app.dialogs.allow(app.edition().check_size(t.columns, t.rows))
                {
                    match app.doc.resampled(spacing) {
                        Ok(d) => app.replace_keep_path(d, format!("Resampled to {spacing} studs per sample.")),
                        Err(e) => app.notify(e, true),
                    }
                }
            }
            if ui.button("Cancel").clicked() {
                confirm = false;
            }
        });
    }
    ui.ctx().data_mut(|d| d.insert_temp(id, (spacing, confirm)));
}

/// Crop and stitch (F122, Pro). Both clear the undo history (the file on disk is unchanged until saved).
fn crop_stitch_row(app: &mut EditorApp, ui: &mut egui::Ui) {
    use astraeus_core::document::Side;
    let check = app.edition().check_feature(astraeus_core::Feature::CropStitch);
    let id = egui::Id::unique("stitch_side");
    let mut side = ui.ctx().data(|d| d.get_temp::<u8>(id)).unwrap_or(2);
    ui.horizontal_wrapped(|ui| {
        let sel = app.doc.bounding_rect_of_selection();
        let b = ui.add_enabled(sel.is_some(), egui::Button::new(theme::pro("Crop to selection", check.is_err())));
        if b.on_hover_text("Keeps the selection's bounding box (clears the undo history)").on_disabled_hover_text("Select an area first").clicked() && app.dialogs.allow(check)
            && let Some(r) = sel
        {
            match app.doc.cropped(r) {
                Ok(d) => app.replace_keep_path(d, format!("Cropped to {} × {} samples.", r.width(), r.height())),
                Err(e) => app.notify(e, true),
            }
        }
        egui::ComboBox::from_id_salt("stitch_side_combo").selected_text(Side::ALL[side as usize].label()).show_ui(ui, |ui| {
            for (k, s) in Side::ALL.iter().enumerate() {
                ui.selectable_value(&mut side, k as u8, s.label());
            }
        });
        if ui.button(theme::pro("Stitch project…", check.is_err())).on_hover_text("Joins another project's terrain heights and materials onto this side (same spacing and edge length; its splines, objects and plants are not copied; clears the undo history)").clicked() && app.dialogs.allow(check) {
            app.spawn_stitch(Side::ALL[side as usize]);
        }
    });
    ui.ctx().data_mut(|d| d.insert_temp(id, side));
}

/// Blender OBJ as terrain (F128, Pro): a mesh's top surface becomes a new height layer.
fn obj_terrain_row(app: &mut EditorApp, ui: &mut egui::Ui) {
    let check = app.edition().check_feature(astraeus_core::Feature::ObjTerrain);
    let id = egui::Id::unique("obj_terrain");
    let (mut scale, mut fit) = ui.ctx().data(|d| d.get_temp::<(f32, bool)>(id)).unwrap_or((3.57, false));
    ui.horizontal_wrapped(|ui| {
        if ui.button(theme::pro("Import OBJ terrain…", check.is_err())).on_hover_text("The mesh's top surface (centred on the terrain) becomes a new layer; samples it does not cover are unchanged").clicked() && app.dialogs.allow(check) {
            app.spawn_obj_terrain(scale, fit);
        }
        ui.checkbox(&mut fit, "fit to terrain");
        ui.add_enabled(!fit, egui::DragValue::new(&mut scale).range(0.01..=1000.0).speed(0.05).suffix(" studs/unit")).on_hover_text("Blender metres: about 3.57 studs per unit (1 stud ≈ 0.28 m)");
    });
    ui.ctx().data_mut(|d| d.insert_temp(id, (scale, fit)));
}

/// Project notes and tags (F124), saved in the project. Edits are committed when the field loses focus.
fn notes_section(app: &mut EditorApp, ui: &mut egui::Ui) {
    theme::collapsing("Notes and tags").id_salt("notes_tags").default_open(!app.doc.notes.is_empty() || !app.doc.tags.is_empty()).show(ui, |ui| {
        let id = egui::Id::unique("notes_draft");
        let (mut notes, mut tag) = ui.ctx().data(|d| d.get_temp::<(String, String)>(id)).unwrap_or((app.doc.notes.clone(), String::new()));
        let r = ui.add(egui::TextEdit::multiline(&mut notes).desired_rows(4).desired_width(f32::INFINITY).hint_text("Notes for this project (saved in the file)"));
        if r.lost_focus() && notes != app.doc.notes {
            let n: String = notes.chars().take(astraeus_core::document::MAX_NOTES_CHARS).collect();
            app.edit("Edit notes", |d| d.notes = n);
        }
        if !r.has_focus() && !r.lost_focus() {
            notes = app.doc.notes.clone(); // follow undo / redo
        }
        ui.horizontal_wrapped(|ui| {
            let mut remove = None;
            for (k, t) in app.doc.tags.iter().enumerate() {
                if ui.small_button(format!("{t} ✖")).on_hover_text("Remove tag").clicked() {
                    remove = Some(k);
                }
            }
            if let Some(k) = remove {
                app.edit("Remove tag", |d| {
                    d.tags.remove(k);
                });
            }
            let te = ui.add(egui::TextEdit::singleline(&mut tag).desired_width(110.0).hint_text("Add tag"));
            if te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !tag.trim().is_empty() {
                let tags = astraeus_core::document::clean_tags(app.doc.tags.iter().cloned().chain(std::iter::once(tag.clone())));
                if tags != app.doc.tags {
                    app.edit("Add tag", |d| d.tags = tags);
                }
                tag.clear();
            }
        });
        ui.ctx().data_mut(|d| d.insert_temp(id, (notes, tag)));
        // F128: source and licence of each imported elevation dataset.
        if !app.doc.imports.is_empty() {
            ui.label(RichText::new("Elevation sources (type the source and licence of each)").small().color(theme::text_dim()));
            let mut set = None;
            for (k, r) in app.doc.imports.iter().enumerate() {
                let lid = egui::Id::unique(("licence", r.id));
                let mut text = ui.ctx().data(|d| d.get_temp::<String>(lid)).unwrap_or_else(|| r.licence.clone());
                ui.horizontal(|ui| {
                    ui.label(&r.file_name);
                    let te = ui.add(egui::TextEdit::singleline(&mut text).hint_text("e.g. SRTM, public domain").desired_width(220.0));
                    if te.lost_focus() && text != r.licence {
                        set = Some((k, text.chars().take(300).collect::<String>()));
                    }
                });
                ui.ctx().data_mut(|d| d.insert_temp(lid, text));
            }
            if let Some((k, t)) = set {
                app.edit("Edit elevation source licence", |d| d.imports[k].licence = t);
            }
        }
    });
}

/// Terrain statistics (F93), computed on request.
fn terrain_stats_section(app: &mut EditorApp, ui: &mut egui::Ui) {
    theme::collapsing("Terrain statistics").id_salt("terrain_stats").default_open(false).show(ui, |ui| {
        let id = egui::Id::unique("terrain_stats_value");
        if ui.button("Compute").on_hover_text("Reads the current terrain; changes nothing").clicked() {
            let mats = app.resolved_materials();
            let st = astraeus_core::ops::terrain_stats(&app.comp, &mats, app.doc.water_level);
            let shares = astraeus_core::ops::gameplay_slope_shares(&app.comp, app.view.walk_deg, app.view.hard_deg);
            ui.ctx().data_mut(|d| d.insert_temp(id, (st, shares)));
        }
        let Some((st, [w, hd, b])) = ui.ctx().data(|d| d.get_temp::<(astraeus_core::ops::TerrainStats, [f32; 3])>(id)) else { return };
        let s = app.doc.spec;
        let (fw, fl) = s.footprint();
        let oy = s.origin[1];
        let d = &app.doc;
        egui::Grid::new("terrain_stats_grid").num_columns(2).min_col_width(theme::LABEL_W).spacing([10.0, 3.0]).striped(true).show(ui, |ui| {
            let mut row = |k: &str, v: String| {
                ui.label(k);
                ui.label(v);
                ui.end_row();
            };
            row("Area", format!("{fw:.0} × {fl:.0} studs ({:.2} km² at 0.28 m/stud)", fw * fl * 0.28 * 0.28 / 1e6));
            row("Samples", format!("{} × {} @ {} studs", s.columns, s.rows, s.spacing));
            row("Elevation", format!("{:.1} to {:.1}, mean {:.1} studs", st.min - oy, st.max - oy, st.mean - oy));
            row("Slope", format!("mean {:.1}°, steepest {:.0}°", st.mean_slope_deg, st.max_slope_deg));
            row("Gameplay", format!("{:.0}% walkable · {:.0}% hard · {:.0}% blocked (limits {:.0}° / {:.0}°)", w * 100.0, hd * 100.0, b * 100.0, app.view.walk_deg, app.view.hard_deg));
            if d.water_level.is_some() {
                row("Below sea level", format!("{:.0}%", st.below_water * 100.0));
            }
            let mats: Vec<String> = st.materials.iter().take(5).map(|(m, f)| format!("{} {:.0}%", astraeus_core::Material::from_index(*m).map_or("?", |m| m.display_name()), f * 100.0)).collect();
            row("Materials", mats.join(" · "));
            if !d.imports.is_empty() {
                let src: Vec<String> = d.imports.iter().map(|r| format!("{} ({})", r.file_name, if r.licence.is_empty() { "licence not given" } else { &r.licence })).collect();
                row("Elevation sources", src.join(" · "));
            }
            row("Contents", format!("{} layers · {} splines · {} lakes · {} objects · {} plant layers · {} markers", d.layers.len(), d.splines.len(), d.lakes.len(), d.meshes.len(), d.vegetation.len(), d.markers.len()));
        });
        ui.label(RichText::new("Computed when you press Compute; press it again after editing.").small().color(theme::text_dim()));
    });
}

/// Welcome card over the untouched start terrain.
pub fn welcome(app: &mut EditorApp, ctx: &egui::Context) {
    if !app.welcome {
        return;
    }
    if app.project_path.is_some() || app.is_dirty() {
        app.welcome = false;
        return;
    }
    if app.script.is_some() || app.import.is_some() || app.dialogs.blocks_viewport() || app.viewport.width() < 100.0 {
        return;
    }
    let mut go: Option<Command> = None;
    let mut dismiss = false;
    egui::Area::new(egui::Id::unique("welcome")).order(egui::Order::Foreground).pivot(Align2::CENTER_CENTER).fixed_pos(app.viewport.center()).show(ctx, |ui| {
        egui::Frame::window(ui.style()).inner_margin(egui::Margin::same(28)).corner_radius(12.0).show(ui, |ui| {
            ui.set_width(420.0);
            ui.label(RichText::new("Start a terrain").size(24.0).strong());
            ui.label(RichText::new("Sculpt by hand, start from a heightmap image, or open a saved project.").color(theme::text_dim()));
            ui.add_space(10.0);
            let full = vec2(ui.available_width(), 38.0);
            if ui.add(theme::primary_button("New terrain…").min_size(full)).clicked() {
                go = Some(Command::New);
            }
            if ui.add(egui::Button::new("New from heightmap…").min_size(full)).clicked() {
                go = Some(Command::NewFromHeightmap);
            }
            if ui.add(egui::Button::new("Open project…").min_size(full)).clicked() {
                go = Some(Command::Open);
            }
            let recent: Vec<String> = app.settings.recent.iter().filter(|p| std::path::Path::new(p).exists()).take(5).cloned().collect();
            if !recent.is_empty() {
                theme::section_label(ui, "Recent");
                for p in recent {
                    let path = std::path::Path::new(&p);
                    let name = path.file_name().map_or(p.clone(), |n| n.to_string_lossy().into_owned());
                    let folder = path.parent().map_or(String::new(), |f| f.to_string_lossy().into_owned());
                    ui.horizontal(|ui| {
                        if ui.add(egui::Button::new(name).frame(false)).on_hover_text(&p).clicked() {
                            go = Some(Command::OpenPath(p.clone().into()));
                        }
                        ui.add(egui::Label::new(RichText::new(folder).small().color(theme::text_dim())).truncate());
                    });
                }
            }
            ui.add_space(8.0);
            if ui.link(RichText::new("Or start sculpting on this blank 1024 × 1024 terrain").small()).clicked() {
                dismiss = true;
            }
        });
    });
    if let Some(c) = go {
        app.welcome = false;
        app.request(c);
    }
    if dismiss {
        app.welcome = false;
    }
}

/// Floating History and Performance windows (View menu).
pub fn tool_windows(app: &mut EditorApp, ctx: &egui::Context) {
    let mut open = app.dialogs.history_window;
    if open {
        egui::Window::new("History").open(&mut open).default_size([320.0, 440.0]).show(ctx, |ui| {
            ui.label(RichText::new(format!("{:.1} MB of {} MB budget", app.history.byte_size() as f64 / 1e6, app.history.budget() / (1 << 20))).small().color(theme::text_dim()));
            // Named snapshots (F16): kept for this session; restoring one is a new, undoable step.
            ui.label(RichText::new("Snapshots").strong());
            let id = egui::Id::unique("snapshot_name");
            let mut name = ui.ctx().data_mut(|d| d.get_temp::<String>(id)).unwrap_or_default();
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut name).hint_text("Name").desired_width(150.0));
                let full = app.history.snapshots().len() >= astraeus_core::history::MAX_SNAPSHOTS;
                if ui.add_enabled(!full, egui::Button::new("Take snapshot")).on_disabled_hover_text("At most 16 snapshots; delete one first").clicked() {
                    let n = if name.trim().is_empty() { format!("Snapshot {}", app.history.snapshots().len() + 1) } else { name.trim().to_string() };
                    app.history.take_snapshot(&n);
                    name.clear();
                }
            });
            ui.ctx().data_mut(|d| d.insert_temp(id, name));
            let mut restore = None;
            let mut remove = None;
            for (k, s) in app.history.snapshots().iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(&s.name);
                    if ui.small_button("Restore").on_hover_text("Go back to this state as a new step (Undo returns here)").clicked() {
                        restore = Some(k);
                    }
                    if ui.small_button("✖").clicked() {
                        remove = Some(k);
                    }
                });
            }
            if let Some(k) = remove {
                app.history.remove_snapshot(k);
            }
            if let Some(k) = restore
                && app.op.is_none()
                && app.preview.is_none()
            {
                let s = &app.history.snapshots()[k];
                let (label, doc) = (format!("Restore {}", s.name), s.doc.clone());
                app.edit(&label, |d| *d = doc);
            }
            ui.separator();
            ui.label(RichText::new("Steps (click to jump; later steps stay available for redo)").small().color(theme::text_dim()));
            let (labels, idx) = app.history.labels();
            let labels: Vec<String> = labels.iter().map(|l| l.to_string()).collect();
            let mut jump = None;
            egui::ScrollArea::vertical().show(ui, |ui| {
                for (k, l) in labels.iter().enumerate().rev().take(60) {
                    let t = if k == idx { RichText::new(format!("> {l}")).color(theme::accent()) } else if k > idx { RichText::new(l).color(theme::text_dim()) } else { RichText::new(l) };
                    if ui.add(egui::Label::new(t).sense(Sense::click())).clicked() {
                        jump = Some(k);
                    }
                }
            });
            if let Some(k) = jump {
                app.jump_history(k);
            }
        });
    }
    app.dialogs.history_window = open;
    let mut open = app.dialogs.performance_window;
    if open {
        egui::Window::new("Performance").open(&mut open).default_size([340.0, 300.0]).show(ctx, |ui| app.stats.ui(ui));
    }
    app.dialogs.performance_window = open;
}

/// Legend for the analysis shadings (F90) and the gameplay slope map settings (F84). Colours mirror terrain.wgsl.
fn shading_legend(app: &mut EditorApp, ui: &mut egui::Ui) {
    let rgb = |c: [f32; 3]| Color32::from_rgb((c[0].powf(1.0 / 2.2) * 255.0) as u8, (c[1].powf(1.0 / 2.2) * 255.0) as u8, (c[2].powf(1.0 / 2.2) * 255.0) as u8);
    let swatch = |ui: &mut egui::Ui, c: [f32; 3], label: String| {
        let (r, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
        ui.painter().rect_filled(r, 2.0, rgb(c));
        ui.label(RichText::new(label).small());
    };
    let oy = app.doc.spec.origin[1];
    ui.horizontal(|ui| match app.view.color_mode {
        ColorMode::Elevation => {
            let (lo, hi) = (app.bounds.lo - oy, app.bounds.hi - oy);
            for (k, c) in [[0.035, 0.09, 0.13], [0.10, 0.24, 0.20], [0.42, 0.36, 0.20], [0.80, 0.78, 0.74]].into_iter().enumerate() {
                swatch(ui, c, format!("{:.0}", lo + (hi - lo) * [0.0, 0.33, 0.66, 1.0][k]));
            }
            ui.label(RichText::new("studs").small().color(theme::text_dim()));
        }
        ColorMode::Slope => {
            for (c, l) in [([0.10, 0.32, 0.14], "0°"), ([0.55, 0.55, 0.10], "15°"), ([0.75, 0.30, 0.06], "35°"), ([0.70, 0.06, 0.08], "55°+")] {
                swatch(ui, c, l.into());
            }
        }
        ColorMode::Curvature => {
            for (c, l) in [([0.10, 0.30, 0.75], "Hollow"), ([0.40, 0.40, 0.40], "Flat"), ([0.80, 0.42, 0.10], "Ridge")] {
                swatch(ui, c, l.into());
            }
        }
        ColorMode::Gameplay => {
            swatch(ui, [0.14, 0.45, 0.16], "Walkable ≤".into());
            ui.add(egui::DragValue::new(&mut app.view.walk_deg).range(1.0..=89.0).speed(0.5).suffix("°"));
            swatch(ui, [0.78, 0.55, 0.06], "Hard ≤".into());
            let lo = app.view.walk_deg;
            ui.add(egui::DragValue::new(&mut app.view.hard_deg).range(lo..=89.0).speed(0.5).suffix("°"));
            swatch(ui, [0.62, 0.08, 0.07], "Blocked".into());
            let id = egui::Id::unique("gameplay_shares");
            if ui.small_button("Count").on_hover_text("Share of the terrain in each class").clicked() {
                let s = astraeus_core::ops::gameplay_slope_shares(&app.comp, app.view.walk_deg, app.view.hard_deg);
                ui.ctx().data_mut(|d| d.insert_temp(id, s));
            }
            if let Some([w, h, b]) = ui.ctx().data(|d| d.get_temp::<[f32; 3]>(id)) {
                ui.label(RichText::new(format!("{:.0}% · {:.0}% · {:.0}%", w * 100.0, h * 100.0, b * 100.0)).small());
            }
        }
        ColorMode::Clay | ColorMode::Material => {}
    });
}

/// Floating view toolbar in the top-left corner of the 3D view.
pub fn view_toolbar(app: &mut EditorApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    ui.horizontal(|ui| {
        for m in ColorMode::ALL {
            if ui.add(egui::Button::new(m.label()).selected(app.view.color_mode == m)).on_hover_text(tip(&format!("{} shading", m.label()), &ctx, &Command::ColorMode(m))).clicked() {
                app.request(Command::ColorMode(m));
            }
        }
        ui.separator();
        ui.toggle_value(&mut app.view.wireframe, "Wire").on_hover_text(tip("Wireframe overlay", &ctx, &Command::ToggleWire));
        let mut contours = app.view.contour_interval > 0.0;
        if ui.toggle_value(&mut contours, "Contours").on_hover_text(tip("Contour lines", &ctx, &Command::ToggleContours)).changed() {
            app.request(Command::ToggleContours);
        }
        ui.toggle_value(&mut app.view.grid, "Grid").on_hover_text(tip("Ground grid and axes", &ctx, &Command::ToggleGrid));
        ui.toggle_value(&mut app.view.water, "Water").on_hover_text("Water preview");
        if app.compare.is_some() {
            let mut b = app.show_before;
            if ui.toggle_value(&mut b, "Before").on_hover_text("Show the terrain as it was at the before snapshot (materials stay current)").changed() {
                app.set_show_before(b);
            }
        }
        ui.menu_button("View…", |ui| {
            for (label, cmd) in [("Frame terrain", Command::FrameAll), ("Top", Command::ViewTop), ("Front", Command::ViewFront), ("Side", Command::ViewSide)] {
                if ui.button(tip(label, &ctx, &cmd)).clicked() {
                    app.request(cmd);
                    ui.close();
                }
            }
            if ui.button(if app.camera.ortho { "Perspective" } else { "Orthographic" }).clicked() {
                app.request(Command::ToggleOrtho);
                ui.close();
            }
            ui.separator();
            // F114 (Pro): clean captures of the 3D view.
            let rec = app.edition().check_feature(astraeus_core::Feature::Recorder);
            ui.menu_button(theme::pro("Capture", rec.is_err()), |ui| {
                use crate::capture::Background;
                ui.label("Background");
                let bg = &mut app.capture.background;
                ui.horizontal(|ui| {
                    ui.radio_value(bg, Background::Default, "View");
                    ui.radio_value(bg, Background::Transparent, "Transparent");
                    let mut c = if let Background::Color(c) = *bg { c } else { [1.0, 1.0, 1.0] };
                    if ui.radio(matches!(*bg, Background::Color(_)), "Colour").clicked() {
                        *bg = Background::Color(c);
                    }
                    if ui.color_edit_button_rgb(&mut c).changed() {
                        *bg = Background::Color(c);
                    }
                });
                if ui.button("Screenshot…").clicked() && app.dialogs.allow(rec) {
                    app.spawn_capture_path(false);
                    ui.close();
                }
                ui.separator();
                match app.capture.timelapse.as_ref().map(|t| t.frames) {
                    Some(n) => {
                        ui.label(format!("Recording: {n} frame(s)"));
                        if ui.button("Stop timelapse").clicked() {
                            app.capture.timelapse = None;
                            app.notify(format!("Timelapse stopped after {n} frame(s)."), false);
                        }
                    }
                    None => {
                        ui.horizontal(|ui| {
                            ui.label("Every");
                            ui.add(egui::DragValue::new(&mut app.capture.every_s).range(0.2..=600.0).speed(0.1).suffix(" s"));
                        });
                        if ui.button("Start timelapse…").on_hover_text("Saves frame_00001.png, … into a folder while the terrain changes").clicked() && app.dialogs.allow(rec) {
                            app.spawn_capture_path(true);
                            ui.close();
                        }
                    }
                }
            });
            // F125 (Pro): reference image draped over the terrain.
            let refc = app.edition().check_feature(astraeus_core::Feature::ReferenceImage);
            ui.menu_button(theme::pro("Reference image", refc.is_err()), |ui| {
                if ui.button("Load image…").on_hover_text("PNG, JPEG or BMP, stretched over the whole terrain (top of the image = −Z, as heightmaps). View only: not saved or exported.").clicked() && app.dialogs.allow(refc) {
                    app.spawn_reference_image();
                    ui.close();
                }
                if let Some(name) = app.reference.clone() {
                    ui.label(RichText::new(name).small());
                    ui.add(egui::Slider::new(&mut app.view.reference_opacity, 0.0..=1.0).text("opacity"));
                    if ui.button("Remove").clicked() {
                        (app.reference, app.view.reference_opacity) = (None, 0.0);
                    }
                }
            });
            // F118: sun preview (lighting direction only; the renderer casts no shadows).
            ui.menu_button("Sun", |ui| {
                ui.add(egui::Slider::new(&mut app.view.sun_azimuth, 0.0..=360.0).suffix("°").text("direction"));
                ui.add(egui::Slider::new(&mut app.view.sun_elevation, 1.0..=90.0).suffix("°").text("height"));
                ui.horizontal(|ui| {
                    for (label, az, el) in [("Morning", 90.0, 15.0), ("Noon", 180.0, 70.0), ("Evening", 270.0, 12.0)] {
                        if ui.button(label).clicked() {
                            (app.view.sun_azimuth, app.view.sun_elevation) = (az, el);
                        }
                    }
                    if ui.button("Default").clicked() {
                        (app.view.sun_azimuth, app.view.sun_elevation) = astraeus_render::DEFAULT_SUN;
                    }
                });
                ui.label(RichText::new("Preview only: light direction, no cast shadows. 0° = light from +Z, 90° = from +X.").small().color(theme::text_dim()));
            });
            // F119 (Pro): flythrough camera path through saved keys.
            let rec = app.edition().check_feature(astraeus_core::Feature::Recorder);
            ui.menu_button(theme::pro("Flythrough", rec.is_err()), |ui| {
                let n = app.doc.flythrough.len();
                ui.label(format!("{n} key(s) · {:.0} s", app.doc.flythrough_seconds));
                let mut remove = None;
                for k in 0..n {
                    ui.horizontal(|ui| {
                        ui.label(format!("Key {}", k + 1));
                        if ui.small_button("✖").clicked() {
                            remove = Some(k);
                        }
                    });
                }
                if let Some(k) = remove {
                    app.edit("Remove flythrough key", |d| {
                        d.flythrough.remove(k);
                    });
                }
                if ui.add_enabled(n < astraeus_core::document::MAX_CAMERA_BOOKMARKS, egui::Button::new("Add current view as key")).clicked() && app.dialogs.allow(rec) {
                    let c = &app.camera;
                    let b = astraeus_core::document::CameraBookmark { name: String::new(), target: c.target.into(), yaw: c.yaw, pitch: c.pitch, distance: c.distance, ortho: c.ortho };
                    app.edit("Add flythrough key", |d| d.flythrough.push(b));
                }
                let mut secs = app.doc.flythrough_seconds;
                if ui.add(egui::Slider::new(&mut secs, 1.0..=600.0).suffix(" s").text("duration")).drag_stopped() || (ui.input(|i| !i.pointer.any_down()) && secs != app.doc.flythrough_seconds) {
                    app.edit("Flythrough duration", |d| d.flythrough_seconds = secs);
                }
                ui.horizontal(|ui| {
                    let can = n >= 2 && app.fly.is_none();
                    if ui.add_enabled(can, egui::Button::new("▶ Play")).clicked() && app.dialogs.allow(rec) {
                        app.fly = Some((std::time::Instant::now(), None));
                        ui.close();
                    }
                    if ui.add_enabled(can, egui::Button::new("Record frames…")).on_hover_text("30 frames per second as fly_00001.png… (Capture background applies)").clicked() && app.dialogs.allow(rec) {
                        app.spawn_flythrough_dir();
                        ui.close();
                    }
                    if app.fly.is_some() && ui.button("■ Stop").clicked() {
                        app.fly = None;
                    }
                });
            });
            // F117: camera bookmarks (saved in the project).
            ui.menu_button("Camera bookmarks", |ui| {
                let mut go = None;
                let mut remove = None;
                for (k, b) in app.doc.camera_bookmarks.iter().enumerate() {
                    ui.horizontal(|ui| {
                        if ui.button(&b.name).on_hover_text("Go to this view").clicked() {
                            go = Some(k);
                        }
                        if ui.small_button("✖").on_hover_text("Delete bookmark").clicked() {
                            remove = Some(k);
                        }
                    });
                }
                if let Some(b) = go.map(|k| app.doc.camera_bookmarks[k].clone()) {
                    app.camera.target = glam::Vec3::from(b.target);
                    (app.camera.yaw, app.camera.pitch, app.camera.distance, app.camera.ortho) = (b.yaw, b.pitch, b.distance, b.ortho);
                    ui.close();
                }
                if let Some(k) = remove {
                    let name = app.doc.camera_bookmarks[k].name.clone();
                    app.edit(&format!("Delete bookmark {name}"), |d| {
                        d.camera_bookmarks.remove(k);
                    });
                }
                ui.separator();
                let full = app.doc.camera_bookmarks.len() >= astraeus_core::document::MAX_CAMERA_BOOKMARKS;
                if ui.add_enabled(!full, egui::Button::new("Bookmark this view")).clicked() {
                    let c = &app.camera;
                    let b = astraeus_core::document::CameraBookmark { name: format!("View {}", app.doc.camera_bookmarks.len() + 1), target: c.target.into(), yaw: c.yaw, pitch: c.pitch, distance: c.distance, ortho: c.ortho };
                    app.edit("Bookmark view", |d| d.camera_bookmarks.push(b));
                    ui.close();
                }
            });
            if ui.button("Take before snapshot").on_hover_text("Keep the current heights to compare with later edits").clicked() {
                app.take_compare_snapshot();
                ui.close();
            }
            let rec = app.edition().check_feature(astraeus_core::Feature::Recorder);
            if app.compare.is_some() && ui.button(theme::pro("Export before/after slider…", rec.is_err())).on_hover_text("A web page with both views and a draggable divider").clicked() && app.dialogs.allow(rec) {
                app.spawn_before_after_path();
                ui.close();
            }
            if app.compare.is_some() && ui.button("Drop before snapshot").clicked() {
                app.set_show_before(false);
                app.compare = None;
                ui.close();
            }
            ui.separator();
            view_props(app, ui);
        });
    });
    shading_legend(app, ui);
}

fn brush_common(app: &mut EditorApp, ui: &mut egui::Ui) {
    use astraeus_core::stroke::Symmetry;
    egui::Grid::new("brush_common").num_columns(2).min_col_width(theme::LABEL_W).spacing([8.0, 6.0]).show(ui, |ui| {
        ui.label("Symmetry").on_hover_text("Repeat every dab mirrored or rotated about the terrain centre (blue axis lines in the view)");
        ui.horizontal(|ui| {
            let n = if let Symmetry::Radial(n) = app.symmetry { n } else { 6 };
            egui::ComboBox::from_id_salt("symmetry").selected_text(app.symmetry.label()).show_ui(ui, |ui| {
                for s in [Symmetry::Off, Symmetry::MirrorX, Symmetry::MirrorZ, Symmetry::MirrorXZ, Symmetry::Radial(n)] {
                    let label = if matches!(s, Symmetry::Radial(_)) { "Radial".to_string() } else { s.label() };
                    ui.selectable_value(&mut app.symmetry, s, label);
                }
            });
            if let Symmetry::Radial(mut k) = app.symmetry
                && ui.add(egui::DragValue::new(&mut k).range(2..=16).suffix(" segments")).changed()
            {
                app.symmetry = Symmetry::Radial(k);
            }
        });
        ui.end_row();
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
    // Brush presets (F11): built-ins, and .astbrush files to save, load and share.
    egui::Grid::new("brush_preset_row").num_columns(2).min_col_width(theme::LABEL_W).spacing([8.0, 6.0]).show(ui, |ui| {
        ui.label("Preset");
        ui.horizontal(|ui| {
        let mut pick = None;
        egui::ComboBox::from_id_salt("brush_preset").selected_text("Choose…").width(100.0).show_ui(ui, |ui| {
            for p in astraeus_core::brush::builtin_presets() {
                if ui.selectable_label(false, format!("{}  ·  {}", p.name, p.tool.label())).clicked() {
                    pick = Some(p);
                }
            }
        });
        if let Some(p) = pick {
            app.apply_preset(&p);
            app.notify(format!("Preset {}", p.name), false);
        }
        if ui.small_button("Save…").on_hover_text("Save this tool and its brush settings as a .astbrush file to reuse or share").clicked() {
            app.spawn_preset(Some(astraeus_core::brush::BrushPreset::new(t.label(), t, app.brush)));
        }
        if ui.small_button("Load…").on_hover_text("Load a .astbrush preset file (values are checked and clamped)").clicked() {
            app.spawn_preset(None);
        }
        });
        ui.end_row();
    });
    brush_common(app, ui);
    egui::Grid::new("sculpt").num_columns(2).min_col_width(theme::LABEL_W).spacing([8.0, 6.0]).show(ui, |ui| {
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
            Tool::Rocks => {
                ui.label("Largest rock");
                ui.add(egui::DragValue::new(&mut app.brush.rock_size).range(1.0..=200.0).speed(0.25).suffix(" studs across"));
                ui.end_row();
                ui.label("Seed");
                ui.add(egui::DragValue::new(&mut app.brush.noise_seed));
                ui.end_row();
            }
            Tool::Dunes => {
                let locked = app.edition().check_feature(astraeus_core::Feature::DuneBrush).is_err();
                ui.label(theme::pro("Crest spacing", locked));
                ui.add(egui::DragValue::new(&mut app.brush.dune_wavelength).range(4.0..=2000.0).speed(0.5).suffix(" studs"));
                ui.end_row();
                ui.label("Wind toward").on_hover_text("Direction the wind blows toward: 0° = +X, 90° = +Z. Lee faces point this way.");
                ui.add(egui::DragValue::new(&mut app.brush.dune_wind_deg).range(-360.0..=360.0).speed(1.0).suffix("°"));
                ui.end_row();
            }
            Tool::Slope => {
                ui.label("Target angle");
                ui.add(egui::DragValue::new(&mut app.brush.slope_deg).range(0.0..=80.0).speed(0.25).suffix("°"));
                ui.end_row();
            }
            Tool::Smooth => {
                ui.label("Preserve features").on_hover_text("Smart smoothing: height differences well above the threshold (ridges, cliff edges) are kept while small bumps are smoothed");
                ui.horizontal(|ui| {
                    let mut on = app.brush.smooth_feature > 0.0;
                    if ui.checkbox(&mut on, "").changed() {
                        app.brush.smooth_feature = if on { 2.0 } else { 0.0 };
                    }
                    ui.add_enabled(on, egui::DragValue::new(&mut app.brush.smooth_feature).range(0.1..=500.0).speed(0.05).suffix(" studs threshold"));
                });
                ui.end_row();
            }
            Tool::Terrace => {
                ui.label("Step height");
                ui.add(egui::DragValue::new(&mut app.brush.terrace_step).range(0.5..=1000.0).speed(0.1).suffix(" studs"));
                ui.end_row();
                ui.label("Offset");
                ui.add(egui::DragValue::new(&mut app.brush.terrace_offset).speed(0.1).suffix(" studs"));
                ui.end_row();
                ui.label("Riser").on_hover_text("Sharpness: 0 = vertical cliff faces, 1 = no flats");
                ui.add(egui::Slider::new(&mut app.brush.terrace_riser, 0.0..=1.0).text("of step"));
                ui.end_row();
                // F13: N steps between two elevations sets step height and offset.
                let id = egui::Id::unique("terrace_count");
                let (mut lo, mut hi, mut n) = ui.ctx().data_mut(|d| d.get_temp::<(f32, f32, u32)>(id)).unwrap_or((0.0, 80.0, 8));
                ui.label("Step count");
                ui.horizontal(|ui| {
                    ui.add(egui::DragValue::new(&mut n).range(1..=200).suffix(" steps"));
                    ui.label("from");
                    ui.add(egui::DragValue::new(&mut lo).speed(0.5));
                    ui.label("to");
                    ui.add(egui::DragValue::new(&mut hi).speed(0.5));
                    if ui.small_button("Set").on_hover_text("Step height = (to − from) / steps, offset = from").clicked() && hi > lo {
                        app.brush.terrace_step = ((hi - lo) / n as f32).clamp(0.5, 1000.0);
                        app.brush.terrace_offset = lo;
                    }
                });
                ui.ctx().data_mut(|d| d.insert_temp(id, (lo, hi, n)));
                ui.end_row();
                ui.label("Cliff mode").on_hover_text("Only step ground at least this steep, so slopes become stepped cliffs and gentle ground stays smooth");
                ui.horizontal(|ui| {
                    let mut on = app.brush.terrace_cliff_deg > 0.0;
                    if ui.checkbox(&mut on, "").changed() {
                        app.brush.terrace_cliff_deg = if on { 35.0 } else { 0.0 };
                    }
                    ui.add_enabled(on, egui::DragValue::new(&mut app.brush.terrace_cliff_deg).range(1.0..=85.0).suffix("° and steeper"));
                });
                ui.end_row();
            }
            Tool::Erode => {
                ui.label("Talus angle").on_hover_text("Slopes steeper than this slump; gentler ones are left alone");
                ui.add(egui::DragValue::new(&mut app.brush.erode_talus_deg).range(1.0..=85.0).speed(0.25).suffix("°"));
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
    if matches!(t, Tool::Flatten | Tool::Plateau) {
        ui.label(if t == Tool::Plateau { "Plateau level (shared with Flatten)" } else { "Target elevation" });
        ui.radio_value(&mut app.brush.flatten_mode, FlattenTarget::StrokeStart, "Height under cursor at stroke start");
        ui.radio_value(&mut app.brush.flatten_mode, FlattenTarget::Fixed, if t == Tool::Flatten { "Fixed elevation (Ctrl+click samples)" } else { "Fixed elevation (Sample picks it up)" });
        ui.horizontal(|ui| {
            ui.add_enabled(app.brush.flatten_mode == FlattenTarget::Fixed, egui::DragValue::new(&mut app.brush.flatten_elevation).speed(0.1).suffix(" studs").max_decimals(3));
            if ui.add_enabled(app.hover.is_some(), egui::Button::new("Sample")).clicked()
                && let Some(p) = app.hover {
                    app.brush.flatten_elevation = p.y - app.doc.spec.origin[1];
                    app.brush.flatten_mode = FlattenTarget::Fixed;
                }
        });
        ui.label(RichText::new("The teal disc and white contour show the target before you apply it.").small().color(theme::text_dim()));
        // Level to height (F31): the whole selection to the typed elevation in one step.
        let h = app.brush.flatten_elevation;
        if ui.add_enabled(app.doc.selection_active, egui::Button::new(format!("Level selection to {h:.2} studs"))).on_hover_text("Sets every selected sample to this elevation (soft selection edges blend; protection holds). One undo step.").on_disabled_hover_text("Make a selection first (Shape select)").clicked() {
            app.level_selection(h);
        }
    }
    ui.label(RichText::new(match t {
        Tool::RaiseLower => "Strength: studs per second at the centre.",
        Tool::Smooth => "Strength: relaxation passes per second at the centre.",
        Tool::Flatten | Tool::Terrace => "Strength: share of the remaining gap removed per second at the centre.",
        Tool::Clay | Tool::Scrape => "Strength: studs per second, limited by the reference plane.",
        Tool::Noise => "Strength: studs per second at the centre, times seeded noise in -1…1.",
        Tool::Sharpen => "Strength: sharpening passes per second at the centre. Small values go a long way.",
        Tool::Erode => "Strength: slumping passes per second at the centre. Material moves downhill; none is added.",
        Tool::Plateau => "Strength: share of the gap to the level closed per second. Ctrl carves down instead of raising.",
        Tool::Pinch => "Strength: share of the way toward the brush centre per second. Ctrl raises a sharp ridge at the Raise rate.",
        Tool::Slope => "Strength: share of the gap to the slope plane closed per second.",
        Tool::Dunes => "Strength: studs per second at the centre, times the dune pattern in -1…1.",
        Tool::Rocks => "Strength: boulders dropped per second while you paint.",
        Tool::Hydro => "Strength: rain droplets per second for each sample under the brush (Pro).",
    }).small().color(theme::text_dim()));
    theme::collapsing("Stroke").show(ui, |ui| {
        egui::Grid::new("stroke").num_columns(2).min_col_width(theme::LABEL_W).show(ui, |ui| {
            ui.label("Dab spacing");
            ui.add(egui::DragValue::new(&mut app.brush.spacing_pct).range(2.0..=50.0).suffix(" % of radius"));
            ui.end_row();
            ui.label("Stabilize");
            ui.add(egui::DragValue::new(&mut app.brush.stabilize).range(0.0..=500.0).speed(0.25).suffix(" studs")).on_hover_text("Lazy-mouse distance; 0 = off");
            ui.end_row();
        });
        ui.checkbox(&mut app.brush.pressure_strength, "Pen pressure scales strength");
        ui.checkbox(&mut app.brush.pressure_radius, "Pen pressure scales radius");
        // Pressure curve (F17) with a small plot: pen pressure (x) → applied pressure (y).
        ui.horizontal(|ui| {
            ui.label("Pressure curve").on_hover_text("Below 1: soft, light touches count more. Above 1: firm, you have to press harder.");
            ui.add(egui::Slider::new(&mut app.brush.pressure_gamma, 0.2..=5.0).logarithmic(true));
            let (rect, _) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::hover());
            let p = ui.painter();
            p.rect_stroke(rect, 2.0, UiStroke::new(1.0, theme::text_dim()), egui::StrokeKind::Inside);
            let g = app.brush.pressure_gamma;
            let pts: Vec<egui::Pos2> = (0..=20).map(|k| {
                let x = k as f32 / 20.0;
                pos2(rect.left() + x * rect.width(), rect.bottom() - x.powf(g) * rect.height())
            }).collect();
            p.add(egui::Shape::line(pts, UiStroke::new(1.5, theme::accent())));
        });
        ui.label(RichText::new(format!("A mouse always reports full pressure. Live pen pressure: {:.2}", app.pressure)).small().color(theme::text_dim()));
    });
    app.brush = app.brush.sanitized();
}

fn active_layer_line(app: &mut EditorApp, ui: &mut egui::Ui) {
    match app.doc.editable_layer(app.doc.active_layer) {
        Ok(l) => ui.label(RichText::new(format!("Writes to layer '{}'", l.name)).small().color(theme::ok())),
        Err(e) => ui.label(RichText::new(e.to_string()).small().color(theme::warn())),
    };
    if app.doc.selection_active {
        ui.label(RichText::new("Limited to the selection").small().color(theme::text_dim()));
    }
}

fn ramp_props(app: &mut EditorApp, ui: &mut egui::Ui) {
    active_layer_line(app, ui);
    if app.ramp.width <= 0.0 {
        app.ramp.width = 24.0;
        app.ramp.falloff = 16.0;
    }
    egui::Grid::new("ramp").num_columns(2).min_col_width(theme::LABEL_W).spacing([8.0, 6.0]).show(ui, |ui| {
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
                    ui.label(RichText::new("click the terrain").color(theme::text_dim()));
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
    let locked = app.edition().check_feature(astraeus_core::Feature::StampLibrary).is_err();
    egui::Grid::new("stamp").num_columns(2).min_col_width(theme::LABEL_W).spacing([8.0, 6.0]).show(ui, |ui| {
        ui.label("Stamp");
        let current = app.stamps.get(app.stamp_index).map_or(String::new(), |s| theme::pro(&s.name, s.pro && locked));
        egui::ComboBox::from_id_salt("stamp").selected_text(current).show_ui(ui, |ui| {
            for (k, s) in app.stamps.iter().enumerate() {
                ui.selectable_value(&mut app.stamp_index, k, theme::pro(&s.name, s.pro && locked));
            }
        });
        ui.end_row();
        ui.label("Blend");
        egui::ComboBox::from_id_salt("stamp_blend").selected_text(theme::pro(app.stamp_blend.label(), locked && app.stamp_blend != astraeus_core::stamp::StampBlend::Add)).show_ui(ui, |ui| {
            for b in astraeus_core::stamp::StampBlend::ALL {
                ui.selectable_value(&mut app.stamp_blend, b, theme::pro(b.label(), locked && b != astraeus_core::stamp::StampBlend::Add));
            }
        })
        .response
        .on_hover_text("Add: adds the stamp. Raise to / Lower to shape: builds the stamp on the height under its centre and only raises (lowers) terrain toward it.");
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
    ui.horizontal(|ui| {
        if ui.button("Load stamp PNG…").clicked() {
            app.request(Command::LoadStamp);
        }
        let user = app.stamps.get(app.stamp_index).is_some_and(|s| !astraeus_core::stamp::Stamp::builtins().iter().any(|b| b.name == s.name));
        if ui.add_enabled(user, egui::Button::new(theme::pro("Save to library", locked))).on_hover_text("Keep this stamp for future sessions").on_disabled_hover_text("Load a stamp PNG first; built-in stamps are always there").clicked() {
            app.save_stamp_to_library();
        }
    });
    ui.label(RichText::new("Change = intensity × stamp value (-1…1). Ctrl+click subtracts. Each click is one undo step.").small().color(theme::text_dim()));
}

/// Warp selection (F37, Pro): noise domain warp of the selected terrain into the active layer.
fn warp_section(app: &mut EditorApp, ui: &mut egui::Ui) {
    let locked = app.edition().check_feature(astraeus_core::Feature::Warp).is_err();
    theme::collapsing(RichText::new(theme::pro("Warp selection", locked)).strong()).id_salt("warp").show(ui, |ui| {
        let w = &mut app.warp;
        egui::Grid::new("warp_grid").num_columns(2).min_col_width(theme::LABEL_W).spacing([8.0, 4.0]).show(ui, |ui| {
            ui.label("Amount");
            ui.add(egui::DragValue::new(&mut w.amplitude).range(0.0..=500.0).speed(0.25).suffix(" studs"));
            ui.end_row();
            ui.label("Swirl size");
            ui.add(egui::DragValue::new(&mut w.feature_size).range(4.0..=4000.0).speed(1.0).suffix(" studs"));
            ui.end_row();
            ui.label("Seed");
            ui.add(egui::DragValue::new(&mut w.seed));
            ui.end_row();
        });
        if ui.add_enabled(app.doc.selection_active, theme::primary_button(&theme::pro("Apply warp", locked))).on_disabled_hover_text("Select terrain first").clicked() {
            if !app.dialogs.allow(app.edition().check_feature(astraeus_core::Feature::Warp)) {
                return;
            }
            let layer = app.doc.active_layer;
            if let Err(e) = app.doc.editable_layer(layer) {
                app.notify(e.to_string(), true);
                return;
            }
            let Some(change) = astraeus_core::transform::warp_change(&app.doc, &app.comp, &app.warp) else { return };
            let full = app.doc.spec.full_rect();
            app.edit("Warp selection", |d| {
                let _ = d.apply_height_change(layer, full, &change);
            });
        }
    });
}

/// Cut & fill (F36, Pro): volumes against a reference terrain and the heat overlay toggle.
fn cut_fill_section(app: &mut EditorApp, ui: &mut egui::Ui) {
    let locked = app.edition().check_feature(astraeus_core::Feature::CutFill).is_err();
    theme::collapsing(theme::pro("Cut & fill", locked)).id_salt("cut_fill").default_open(false).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            if ui.button("Reference = terrain now").on_hover_text("Keep the current terrain to compare against (this session only)").clicked()
                && app.dialogs.allow(app.edition().check_feature(astraeus_core::Feature::CutFill))
            {
                app.cut_fill_ref = Some(app.comp.heights().to_vec());
            }
            if ui.button("Reference = base layer").on_hover_text("Compare against the base terrain under all layers and splines").clicked()
                && app.dialogs.allow(app.edition().check_feature(astraeus_core::Feature::CutFill))
            {
                app.cut_fill_ref = Some(app.doc.base.to_vec());
            }
        });
        let Some(reference) = app.cut_fill_ref.as_ref().filter(|r| r.len() == app.comp.heights().len()) else {
            ui.label(RichText::new("Choose a reference first.").small().color(theme::text_dim()));
            return;
        };
        let r = astraeus_core::analysis::cut_fill(reference, app.comp.heights(), app.doc.spec.spacing);
        let vol = |v: f64| if v >= 1e6 { format!("{:.2} M studs³", v / 1e6) } else { format!("{v:.0} studs³") };
        egui::Grid::new("cut_fill_grid").num_columns(2).min_col_width(theme::LABEL_W).show(ui, |ui| {
            ui.label(RichText::new("Cut").color(Color32::from_rgb(240, 90, 80)));
            ui.label(format!("{} (deepest {:.1} studs)", vol(r.cut), r.max_cut));
            ui.end_row();
            ui.label(RichText::new("Fill").color(Color32::from_rgb(90, 140, 240)));
            ui.label(format!("{} (highest {:.1} studs)", vol(r.fill), r.max_fill));
            ui.end_row();
            ui.label("Net");
            ui.label(format!("{}{} · {} samples changed", if r.net() >= 0.0 { "+" } else { "−" }, vol(r.net().abs()), r.changed));
            ui.end_row();
        });
        ui.checkbox(&mut app.cut_fill_show, "Heat overlay in the view (red = cut, blue = fill)");
        if ui.small_button("Clear reference").clicked() {
            app.cut_fill_ref = None;
        }
    });
}

/// Stylise filter (F74, Pro): low-poly, terraced or smooth, into the active layer (selection and protection apply).
fn stylise_section(app: &mut EditorApp, ui: &mut egui::Ui) {
    use astraeus_core::ops::{StyleKind, StyleParams};
    let check = app.edition().check_feature(astraeus_core::Feature::Stylise);
    theme::collapsing(theme::pro("Stylise", check.is_err())).id_salt("stylise").default_open(false).show(ui, |ui| {
        let id = egui::Id::unique("stylise_params");
        let mut p = ui.ctx().data(|d| d.get_temp::<StyleParams>(id)).unwrap_or_default();
        ui.horizontal(|ui| {
            for k in StyleKind::ALL {
                if ui.selectable_label(p.kind == k, k.label()).clicked() && p.kind != k {
                    p.kind = k;
                    p.size = match k {
                        StyleKind::LowPoly => 8.0,
                        StyleKind::Terraced => 8.0,
                        StyleKind::Smooth => 4.0,
                    };
                }
            }
        });
        egui::Grid::new("stylise_grid").num_columns(2).min_col_width(theme::LABEL_W).spacing([8.0, 4.0]).show(ui, |ui| {
            let (label, range, suffix) = match p.kind {
                StyleKind::LowPoly => ("Facet size", 2.0..=512.0, " samples"),
                StyleKind::Terraced => ("Step height", 0.5..=1000.0, " studs"),
                StyleKind::Smooth => ("Radius", 1.0..=64.0, " samples"),
            };
            ui.label(label);
            ui.add(egui::DragValue::new(&mut p.size).range(range).speed(0.25).suffix(suffix));
            ui.end_row();
            ui.label("Strength");
            ui.add(egui::Slider::new(&mut p.strength, 0.0..=1.0));
            ui.end_row();
        });
        ui.ctx().data_mut(|d| d.insert_temp(id, p));
        let scope = if app.doc.selection_active { "the selection" } else { "the whole terrain" };
        if ui.add(theme::primary_button(&theme::pro(&format!("Apply to {scope}"), check.is_err()))).on_hover_text("Into the active layer; protected terrain is kept; undoable").clicked() {
            if !app.dialogs.allow(check) {
                return;
            }
            let layer = app.doc.active_layer;
            if let Err(e) = app.doc.editable_layer(layer) {
                app.notify(e.to_string(), true);
                return;
            }
            let change = astraeus_core::ops::stylise_change(&app.comp, &p);
            let full = app.doc.spec.full_rect();
            app.edit(&format!("Stylise: {}", p.kind.label()), |d| {
                let _ = d.apply_height_change(layer, full, &change);
            });
        }
    });
}

/// Sketch to terrain (F151): the selection is the sketch; a new layer holds the generated relief.
fn sketch_section(app: &mut EditorApp, ui: &mut egui::Ui) {
    theme::collapsing("Sketch to terrain").id_salt("sketch").default_open(false).show(ui, |ui| {
        ui.label(RichText::new("Paint or lasso a selection where the mountains (or valleys) should go, then Generate. The result is a new layer you can edit, hide or delete.").small().color(theme::text_dim()));
        let id = egui::Id::unique("sketch_params");
        let mut p = ui.ctx().data(|d| d.get_temp::<astraeus_core::ops::SketchParams>(id)).unwrap_or_default();
        ui.horizontal(|ui| {
            ui.radio_value(&mut p.raise, true, "Mountains");
            ui.radio_value(&mut p.raise, false, "Valleys");
        });
        egui::Grid::new("sketch_grid").num_columns(2).min_col_width(theme::LABEL_W).spacing([8.0, 4.0]).show(ui, |ui| {
            ui.label(if p.raise { "Height" } else { "Depth" });
            ui.add(egui::DragValue::new(&mut p.relief).range(1.0..=4000.0).speed(0.5).suffix(" studs"));
            ui.end_row();
            ui.label("Spread");
            ui.add(egui::DragValue::new(&mut p.softness).range(4.0..=1024.0).speed(0.5).suffix(" studs"));
            ui.end_row();
            ui.label("Roughness");
            ui.add(egui::Slider::new(&mut p.roughness, 0.0..=1.0));
            ui.end_row();
        });
        let has = app.doc.selection_active && app.doc.bounding_rect_of_selection().is_some();
        if ui.add_enabled(has, theme::primary_button("Generate")).on_disabled_hover_text("Make a selection first (Shape › Shape select or Brush select)").clicked() {
            let s = app.doc.spec;
            let protect = app.doc.protect.to_vec();
            let delta: Vec<f32> = astraeus_core::ops::sketch_change(&s, &app.doc.selection.to_vec(), &p).iter().zip(&protect).map(|(d, k)| d * (1.0 - k.clamp(0.0, 1.0))).collect();
            let ed = app.edition();
            let name = if p.raise { "Sketch: mountains" } else { "Sketch: valleys" };
            let mut res = Ok(0);
            app.edit(name, |d| {
                res = d.add_user_layer(ed, name, astraeus_core::LayerSource::Sculpt, Some(d.active_layer));
                if let Ok(lid) = res
                    && let Some(l) = d.layer_mut(lid)
                {
                    l.delta = astraeus_core::tiles::TiledRaster::from_slice(s.columns, s.rows, &delta);
                    d.active_layer = lid;
                }
            });
            if let Err(l) = res {
                app.dialogs.allow(Err(l));
            }
            p.seed = p.seed.wrapping_add(1);
        }
        ui.ctx().data_mut(|d| d.insert_temp(id, p));
    });
}

/// Auto-fix (F95, Pro): preview the removal of spikes, pits and border jumps, then Accept or Discard.
fn autofix_section(app: &mut EditorApp, ui: &mut egui::Ui) {
    let check = app.edition().check_feature(astraeus_core::Feature::AutoFix);
    theme::collapsing(theme::pro("Auto-fix spikes, pits and edges", check.is_err())).id_salt("autofix").default_open(false).show(ui, |ui| {
        let id = egui::Id::unique("autofix_params");
        let (mut t, mut spikes, mut edges) = ui.ctx().data(|d| d.get_temp::<(f32, bool, bool)>(id)).unwrap_or((8.0, true, true));
        ui.horizontal(|ui| {
            ui.label("Threshold");
            ui.add(egui::DragValue::new(&mut t).range(0.5..=500.0).speed(0.25).suffix(" studs"));
        });
        ui.horizontal(|ui| {
            ui.checkbox(&mut spikes, "Spikes and pits");
            ui.checkbox(&mut edges, "Border jumps");
        });
        ui.ctx().data_mut(|d| d.insert_temp(id, (t, spikes, edges)));
        if let Some((_, pts, _)) = &app.autofix {
            ui.label(RichText::new(format!("Preview: {} spot(s) fixed (marked red in the view).", pts.len())).color(theme::accent()));
            ui.horizontal(|ui| {
                let (labels, idx) = app.history.labels();
                let now = (idx, labels.len());
                let untouched = app.autofix.as_ref().is_some_and(|a| a.2 == now);
                if ui.add(theme::primary_button("Accept")).clicked() {
                    app.autofix = None;
                    if untouched {
                        app.commit("Auto-fix");
                    }
                }
                if ui.button("Discard").clicked()
                    && let Some((before, _, _)) = app.autofix.take()
                {
                    if untouched {
                        let cur = std::mem::replace(&mut app.doc, *before);
                        app.after_change(&cur);
                    } else {
                        // Another edit was committed on top of the preview: restoring would lose it.
                        app.notify("The terrain was edited after the preview, so the fix was kept with that edit; use Undo to remove it.", true);
                    }
                }
            });
            return;
        }
        if ui.button(theme::pro("Find and preview", check.is_err())).on_hover_text("Into the active layer; nothing is kept until you press Accept").clicked() {
            if !app.dialogs.allow(check) {
                return;
            }
            let layer = app.doc.active_layer;
            if let Err(e) = app.doc.editable_layer(layer) {
                app.notify(e.to_string(), true);
                return;
            }
            let (change, fixed) = astraeus_core::ops::autofix_change(&app.comp, t, spikes, edges);
            if fixed.is_empty() {
                app.notify("No spikes, pits or border jumps above the threshold.", false);
                return;
            }
            let s = app.doc.spec;
            let pts = fixed.iter().take(4000).map(|&(i, j)| {
                let (x, z) = s.sample_xz(i, j);
                glam::Vec3::new(x, app.comp.get(i, j) + s.origin[1], z)
            }).collect();
            let before = app.doc.clone();
            let (labels, idx) = app.history.labels();
            let at = (idx, labels.len());
            let _ = app.doc.apply_height_change(layer, s.full_rect(), &change);
            app.after_change(&before);
            app.autofix = Some((Box::new(before), pts, at));
        }
    });
}

/// Terrace generator (F83, Pro): flat building terraces on slopes, into the active layer (selection and protection apply).
fn terrace_section(app: &mut EditorApp, ui: &mut egui::Ui) {
    let check = app.edition().check_feature(astraeus_core::Feature::TerraceGenerator);
    theme::collapsing(theme::pro("Terrace generator", check.is_err())).id_salt("terrace_gen").default_open(false).show(ui, |ui| {
        let id = egui::Id::unique("terrace_params");
        let mut p = ui.ctx().data(|d| d.get_temp::<astraeus_core::ops::TerraceParams>(id)).unwrap_or_default();
        egui::Grid::new("terrace_grid").num_columns(2).min_col_width(theme::LABEL_W).spacing([8.0, 4.0]).show(ui, |ui| {
            ui.label("Step height");
            ui.add(egui::DragValue::new(&mut p.step).range(0.5..=1000.0).speed(0.25).suffix(" studs"));
            ui.end_row();
            ui.label("Bank share").on_hover_text("Share of each step taken by the sloped retaining bank; the rest is flat");
            ui.add(egui::Slider::new(&mut p.riser, 0.02..=0.9));
            ui.end_row();
            ui.label("Level offset").on_hover_text("An elevation one terrace lines up with");
            ui.add(egui::DragValue::new(&mut p.offset).speed(0.25).suffix(" studs"));
            ui.end_row();
            ui.label("Only slopes over").on_hover_text("Flatter ground keeps its shape");
            ui.add(egui::DragValue::new(&mut p.min_slope_deg).range(0.0..=89.0).speed(0.5).suffix("°"));
            ui.end_row();
        });
        ui.ctx().data_mut(|d| d.insert_temp(id, p));
        let scope = if app.doc.selection_active { "the selection" } else { "the whole terrain" };
        if ui.add(theme::primary_button(&theme::pro(&format!("Terrace {scope}"), check.is_err()))).on_hover_text("Into the active layer; protected terrain is kept; undoable").clicked() {
            if !app.dialogs.allow(check) {
                return;
            }
            let layer = app.doc.active_layer;
            if let Err(e) = app.doc.editable_layer(layer) {
                app.notify(e.to_string(), true);
                return;
            }
            let change = astraeus_core::ops::terrace_change(&app.comp, &p);
            let full = app.doc.spec.full_rect();
            app.edit("Terrace generator", |d| {
                let _ = d.apply_height_change(layer, full, &change);
            });
        }
    });
}

/// Selection transform (F25, Pro): move / rotate / scale / lift the selected terrain into the active layer.
fn transform_section(app: &mut EditorApp, ui: &mut egui::Ui) {
    let locked = app.edition().check_feature(astraeus_core::Feature::SelectionTransform).is_err();
    theme::collapsing(RichText::new(theme::pro("Transform selection", locked)).strong()).id_salt("sel_transform").show(ui, |ui| {
        let t = &mut app.sel_transform;
        egui::Grid::new("sel_transform_grid").num_columns(2).min_col_width(theme::LABEL_W).spacing([8.0, 4.0]).show(ui, |ui| {
            ui.label("Move X / Z");
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut t.offset[0]).speed(1.0).suffix(" studs"));
                ui.add(egui::DragValue::new(&mut t.offset[1]).speed(1.0).suffix(" studs"));
            });
            ui.end_row();
            ui.label("Rotate");
            ui.add(egui::DragValue::new(&mut t.rotation_deg).range(-360.0..=360.0).speed(1.0).suffix("°"));
            ui.end_row();
            ui.label("Scale");
            ui.add(egui::DragValue::new(&mut t.scale).range(0.1..=10.0).speed(0.01));
            ui.end_row();
            ui.label("Lift");
            ui.add(egui::DragValue::new(&mut t.lift).speed(0.25).suffix(" studs"));
            ui.end_row();
        });
        ui.checkbox(&mut t.copy, "Copy (keep the original)").on_hover_text("Off: the original area is filled from the ground around it");
        ui.label(RichText::new("The selection's soft edge blends the borders. Written to the active layer; protection holds; the selection follows.").small().color(theme::text_dim()));
        ui.horizontal(|ui| {
            if ui.add_enabled(app.doc.selection_active, theme::primary_button(&theme::pro("Apply", locked))).on_disabled_hover_text("Select terrain first").clicked() {
                if !app.dialogs.allow(app.edition().check_feature(astraeus_core::Feature::SelectionTransform)) {
                    return;
                }
                let layer = app.doc.active_layer;
                if let Err(e) = app.doc.editable_layer(layer) {
                    app.notify(e.to_string(), true);
                    return;
                }
                let (comp, t) = (app.comp.clone(), app.sel_transform);
                app.edit("Transform selection", |d| {
                    let _ = d.transform_selection(layer, &comp, &t);
                });
            }
            if ui.button("Reset").clicked() {
                app.sel_transform = Default::default();
            }
        });
    });
}

/// Saved masks (F24): save the selection under a name, combine saved masks into the selection
/// (Replace / Add / Subtract / Multiply), or copy one into protection. Every action is one undo step.
fn saved_masks(app: &mut EditorApp, ui: &mut egui::Ui, protect: bool) {
    theme::collapsing(RichText::new(format!("Saved masks ({})", app.doc.named_masks.len())).strong()).id_salt("saved_masks").show(ui, |ui| {
        let id = egui::Id::unique("save_mask_name");
        let mut name = ui.ctx().data_mut(|d| d.get_temp::<String>(id)).unwrap_or_default();
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut name).hint_text("Name").desired_width(140.0));
            let full = app.doc.named_masks.len() >= astraeus_core::document::MAX_NAMED_MASKS;
            if ui.add_enabled(app.doc.selection_active && !full, egui::Button::new("Save selection")).on_disabled_hover_text("Make a selection first (at most 64 saved masks)").clicked() {
                let n = if name.trim().is_empty() { format!("Mask {}", app.doc.named_masks.len() + 1) } else { name.trim().to_string() };
                app.edit(&format!("Save mask {n}"), |d| {
                    d.save_selection_as(&n);
                });
                name.clear();
            }
        });
        ui.ctx().data_mut(|d| d.insert_temp(id, name));
        let rows: Vec<(u64, String)> = app.doc.named_masks.iter().map(|m| (m.id, m.name.clone())).collect();
        for (mid, mname) in rows {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(&mname).strong());
                if protect {
                    if ui.small_button("Use as protection").clicked() {
                        app.edit(&format!("Protection from {mname}"), |d| {
                            if let Some(v) = d.named_masks.iter().find(|m| m.id == mid).map(|m| m.values.clone()) {
                                d.protect = v;
                            }
                        });
                    }
                } else {
                    for (label, c) in [("Replace", MaskCombine::Replace), ("Add", MaskCombine::Union), ("Subtract", MaskCombine::Subtract), ("Multiply", MaskCombine::Multiply)] {
                        if ui.small_button(label).on_hover_text(c.label()).clicked() {
                            app.edit(&format!("{label} {mname}"), |d| d.combine_named_into_selection(mid, c));
                        }
                    }
                }
                if ui.small_button("✖").on_hover_text("Delete this saved mask").clicked() {
                    app.edit(&format!("Delete mask {mname}"), |d| d.named_masks.retain(|m| m.id != mid));
                }
            });
        }
    });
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
        ui.horizontal_wrapped(|ui| {
            for s in astraeus_core::document::SelectShape::ALL {
                if ui.selectable_value(&mut app.select_shape, s, s.label()).changed() {
                    app.polygon_select = None;
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label("Mode");
            egui::ComboBox::from_id_salt("select_combine").selected_text(app.select_combine.label()).show_ui(ui, |ui| {
                for c in MaskCombine::ALL {
                    ui.selectable_value(&mut app.select_combine, c, c.label());
                }
            });
        });
        ui.horizontal(|ui| {
            ui.label("Feather");
            ui.add(egui::DragValue::new(&mut app.selection_feather).range(0.0..=1000.0).suffix(" studs"));
        });
        if app.select_shape == astraeus_core::document::SelectShape::Magic {
            let m = &mut app.magic;
            let unit = if m.by_slope { "°" } else { " studs" };
            ui.horizontal(|ui| {
                ui.label("By");
                ui.radio_value(&mut m.by_slope, false, "Height");
                ui.radio_value(&mut m.by_slope, true, "Slope");
            });
            ui.horizontal(|ui| {
                ui.label("Tolerance ±");
                ui.add(egui::DragValue::new(&mut m.tolerance).range(0.0..=1000.0).speed(0.25).suffix(unit));
                ui.label("Soft");
                ui.add(egui::DragValue::new(&mut m.soft).range(0.0..=1000.0).speed(0.25).suffix(unit));
            });
            ui.checkbox(&mut m.contiguous, "Connected area only").on_hover_text("Off: every sample within the tolerance, anywhere on the terrain");
        }
        let how = match app.select_shape {
            astraeus_core::document::SelectShape::Magic => "Click the terrain: selects ground of similar height or slope.",
            astraeus_core::document::SelectShape::Lasso => "Drag a freehand outline.",
            astraeus_core::document::SelectShape::Polygon => "Click corners; Enter or a click on the first corner closes it; Esc cancels.",
            _ => "Drag to draw; a click without dragging deselects.",
        };
        ui.label(RichText::new(format!("{how} Shift: add · Ctrl: subtract · Shift+Ctrl: intersect.")).small().color(theme::text_dim()));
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
            ui.label(RichText::new("Painting reveals the layer; Ctrl+paint hides it. Blue tint = hidden.").small().color(theme::text_dim()));
        }
    }
    ui.separator();
    theme::section_label(ui, "Generate from terrain");
    use astraeus_core::document::MaskMeasure;
    let mut gen_state = ui.ctx().data_mut(|d| d.get_temp::<(u8, f32, f32, f32, u8)>(egui::Id::unique("maskgen")).unwrap_or((0, 0.0, 50.0, 4.0, 1)));
    egui::Grid::new("maskgen").num_columns(2).min_col_width(theme::LABEL_W).spacing([8.0, 5.0]).show(ui, |ui| {
        ui.label("Measure");
        ui.horizontal(|ui| {
            for (k, m) in MaskMeasure::ALL.iter().enumerate() {
                ui.radio_value(&mut gen_state.0, k as u8, m.label());
            }
        });
        ui.end_row();
        let unit = MaskMeasure::ALL[gen_state.0 as usize].unit();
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
        app.generate_mask(to_sel, MaskMeasure::ALL[gen_state.0 as usize], gen_state.1.min(gen_state.2), gen_state.1.max(gen_state.2), gen_state.3, combine);
    }
    if gen_state.0 == 2 {
        ui.label(RichText::new("Curvature = mean of the 4 neighbours − the sample, in studs: positive in hollows and valleys, negative on ridges.").small().color(theme::text_dim()));
    }
    ui.label(RichText::new("Combine: Replace = new · Add = max(old, new) · Subtract = min(old, 1 - new) · Intersect = min(old, new).").small().color(theme::text_dim()));
    saved_masks(app, ui, protect);
    if !protect {
        // Select by material (F26): resolved materials as shown in the view, combined with the current Mode.
        ui.horizontal(|ui| {
            ui.label("Material");
            let id = egui::Id::unique("select_material");
            let mut m = ui.ctx().data_mut(|d| d.get_temp::<astraeus_core::Material>(id)).unwrap_or(astraeus_core::Material::Grass);
            egui::ComboBox::from_id_salt("select_material").selected_text(m.display_name()).show_ui(ui, |ui| {
                for x in astraeus_core::Material::ALL {
                    ui.selectable_value(&mut m, x, x.display_name());
                }
            });
            ui.ctx().data_mut(|d| d.insert_temp(id, m));
            if ui.button("Select").on_hover_text("Every sample showing this material (paint, rules and default), combined with Mode").clicked() {
                let values: Vec<f32> = app.mats.iter().map(|v| if *v == m.index() { 1.0 } else { 0.0 }).collect();
                let combine = app.select_combine;
                app.edit(&format!("Select {}", m.display_name()), |d| d.combine_selection(&values, combine));
            }
        });
        transform_section(app, ui);
        warp_section(app, ui);
    }
    if ui.button(if protect { "Load protection from image…" } else { "Load selection from image…" }).on_hover_text("Grayscale PNG, TIFF, EXR or PGM: black = 0, white = 1, resampled to the terrain grid; row 0 = min Z (north at the top as in heightmaps). Replaces the current mask; undoable.").clicked() {
        app.spawn_mask_image(!protect);
    }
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
    ui.label(RichText::new("Edit weight = falloff × selection (when active) × (1 - protection). Protected terrain is never changed by sculpting, splines or procedural operations.").small().color(theme::text_dim()));
}

/// On-screen colour of a material (as in the material view), optionally under a Roblox MaterialColor tint.
fn material_swatch(m: Material, tint: Option<[f32; 3]>) -> Color32 {
    let c = m.display_linear(tint);
    egui::Rgba::from_rgb(c[0], c[1], c[2]).into()
}

fn material_props(app: &mut EditorApp, ui: &mut egui::Ui) {
    brush_common(app, ui);
    theme::section_label(ui, "Roblox materials");
    let mut clicked = None;
    let slot_list = app.doc.roblox_settings.as_ref().map(|r| r.material_slots.clone()).unwrap_or_default();
    let tints = app.doc.roblox_settings.as_ref().map(|r| r.effective_colors());
    egui::Grid::new("palette").num_columns(2).min_col_width(theme::LABEL_W).spacing([4.0, 3.0]).show(ui, |ui| {
        for (k, m) in Material::ALL.iter().enumerate() {
            let sel = app.paint_material == *m;
            ui.horizontal(|ui| {
                // The swatch matches the material view, season tints included.
                let c = material_swatch(*m, tints.as_ref().and_then(|t| t.get(m.enum_name())).copied());
                let (r, resp) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
                ui.painter().rect_filled(r, 4.0, c);
                ui.painter().rect_stroke(r, 4.0, UiStroke::new(1.0, Color32::from_black_alpha(70)), egui::StrokeKind::Inside);
                if sel {
                    ui.painter().rect_stroke(r.expand(2.0), 5.0, UiStroke::new(1.5, theme::accent()), egui::StrokeKind::Outside);
                }
                let l = ui.selectable_label(sel, astraeus_core::material::slot_label(&slot_list, *m));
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
    custom_slots(app, ui);
    ui.horizontal(|ui| {
        if ui.button("Sample (I)").clicked() {
            app.request(Command::SampleMaterial);
        }
        if ui.button("Clear painted overrides").clicked() {
            app.edit("Clear painted materials", |d| d.material_paint.fill(astraeus_core::material::NO_OVERRIDE));
        }
    });
    ui.label(RichText::new("Order: painted override -> first matching rule (top to bottom) -> default. The view shows each material as it looks in Roblox; the colormap export still uses Roblox's documented colour key.").small().color(theme::text_dim()));
    // Material blend softness (F64): view only; Roblox blends materials itself in Studio.
    ui.horizontal(|ui| {
        ui.label("Blend softness").on_hover_text("How softly neighbouring materials blend in the material view (view only, not exported)");
        ui.add(egui::Slider::new(&mut app.view.material_softness, 0.0..=1.0));
    });
    // Season palettes (F62): Roblox material colours for grass and ground, exported with the package.
    ui.horizontal(|ui| {
        ui.label("Season");
        for s in astraeus_core::water::Season::ALL {
            if ui.small_button(s.label()).on_hover_text("Recolours Grass, LeafyGrass and Ground (Roblox material colours, exported in the Worldforger package). Summer = Roblox's own colours.").clicked() {
                app.edit(&format!("{} colours", s.label()), |d| s.apply(d.roblox_settings.get_or_insert_with(Default::default)));
                app.view.color_mode = ColorMode::Material;
            }
        }
    });
    // Material presets (F69, Pro): swap several materials at once (paint, rules, default) and set their colours.
    let check = app.edition().check_feature(astraeus_core::Feature::MaterialPresets);
    ui.horizontal_wrapped(|ui| {
        ui.label(theme::pro("Preset", check.is_err()));
        let presets = astraeus_core::material::builtin_material_presets();
        for p in &presets {
            let swaps: Vec<String> = p.remap.iter().map(|(a, b)| format!("{} → {}", a.display_name(), b.display_name())).collect();
            if ui.small_button(&p.name).on_hover_text(format!("{} (painted, rules and default; undoable)", swaps.join(", "))).clicked() && app.dialogs.allow(check) {
                app.apply_material_preset(p);
            }
        }
        if ui.small_button("Load…").on_hover_text("Apply a shared .astmatset preset (checked; undoable)").clicked() && app.dialogs.allow(check) {
            app.spawn_material_preset_file(None);
        }
        egui::ComboBox::from_id_salt("save_matset").selected_text("Save…").show_ui(ui, |ui| {
            for p in presets {
                if ui.selectable_label(false, &p.name).on_hover_text("Save as an .astmatset file to edit and share").clicked() && app.dialogs.allow(check) {
                    app.spawn_material_preset_file(Some(p));
                }
            }
        });
    });
    ui.separator();
    theme::section_label(ui, "Rules");
    let mut rules = app.doc.material_rules.clone();
    let mut default = app.doc.default_material;
    let slots = app.doc.roblox_settings.as_ref().map(|r| r.material_slots.clone()).unwrap_or_default();
    ui.horizontal(|ui| {
        ui.label("Default");
        material_combo(ui, "default_mat", &mut default, &slots);
    });
    height_gradient(app, ui, &slots);
    altitude_lines(app, ui);
    let mut action: Option<(usize, i32)> = None;
    for (k, r) in rules.iter_mut().enumerate() {
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.checkbox(&mut r.enabled, "");
                material_combo(ui, &format!("rule{k}"), &mut r.material, &slots);
                if ui.small_button("⬆").on_hover_text("Move up").clicked() {
                    action = Some((k, -1));
                }
                if ui.small_button("⬇").on_hover_text("Move down").clicked() {
                    action = Some((k, 1));
                }
                if ui.small_button("✖").on_hover_text("Delete rule").clicked() {
                    action = Some((k, 0));
                }
            });
            ui.horizontal(|ui| {
                ui.label("Elev");
                // ±1e6 is the "no limit" default; show it as "any" (typing "any" restores it).
                fn bound(v: &mut f32, unlimited: f64) -> egui::DragValue<'_> {
                    egui::DragValue::new(v)
                        .speed(0.5)
                        .range(-1.0e6..=1.0e6)
                        .custom_formatter(|x, _| if x.abs() >= 1.0e6 { "any".into() } else { format!("{x:.1}") })
                        .custom_parser(move |t| if t.trim().eq_ignore_ascii_case("any") { Some(unlimited) } else { t.trim().parse().ok() })
                }
                ui.add(bound(&mut r.min_elevation, -1.0e6));
                ui.label("…");
                ui.add(bound(&mut r.max_elevation, 1.0e6));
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
            // F60: distance to water (ocean, lakes, filling rivers); "any" = no limit.
            ui.horizontal(|ui| {
                ui.label("Water").on_hover_text("Distance to the nearest water (ocean, lakes, filling rivers) in studs");
                ui.add(egui::DragValue::new(&mut r.min_water_dist).range(0.0..=1.0e6).speed(0.5).suffix(" studs"));
                ui.label("…");
                ui.add(
                    egui::DragValue::new(&mut r.max_water_dist)
                        .range(0.0..=1.0e6)
                        .speed(0.5)
                        .custom_formatter(|x, _| if x >= 1.0e6 { "any".into() } else { format!("{x:.1} studs") })
                        .custom_parser(|t| if t.trim().eq_ignore_ascii_case("any") { Some(1.0e6) } else { t.trim().trim_end_matches("studs").trim().parse().ok() }),
                );
            });
            // F70: noise mix of a second material inside this rule's area.
            ui.horizontal(|ui| {
                let mut on = r.mix.is_some();
                if ui.checkbox(&mut on, "Mix").on_hover_text("Scatter a second material through this rule's area with noise").changed() {
                    r.mix = on.then(|| astraeus_core::material::MaterialMix::new(if r.material == Material::Grass { Material::LeafyGrass } else { Material::Grass }));
                }
                if let Some(m) = &mut r.mix {
                    material_combo(ui, &format!("mix{k}"), &mut m.material, &slots);
                    ui.add(egui::Slider::new(&mut m.amount, 0.0..=1.0).text("amount").fixed_decimals(2));
                }
            });
            if let Some(m) = &mut r.mix {
                ui.horizontal(|ui| {
                    ui.label("Noise size");
                    ui.add(egui::DragValue::new(&mut m.scale).range(1.0..=4096.0).speed(0.5).suffix(" studs"));
                    ui.label("Seed");
                    ui.add(egui::DragValue::new(&mut m.seed));
                });
            }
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
    // F73: mud and damp ground near water, as two editable rules at the top.
    ui.horizontal(|ui| {
        let id = egui::Id::unique("wet_shore_width");
        let mut w = ui.ctx().data(|d| d.get_temp::<f32>(id)).unwrap_or(8.0);
        if ui.button("+ Wet shore").on_hover_text("Adds two rules at the top: Mud within this distance of water (ocean, lakes, filling rivers), then damp Ground out to twice it, mixed with noise").clicked() {
            let mut v = astraeus_core::material::wet_shore_rules(w);
            v.append(&mut rules);
            rules = v;
        }
        ui.add(egui::DragValue::new(&mut w).range(1.0..=1000.0).speed(0.5).suffix(" studs"));
        ui.ctx().data_mut(|d| d.insert_temp(id, w));
    });
    ui.horizontal(|ui| {
        if ui.button("+ Rule").clicked() {
            rules.push(MaterialRule::new(Material::Rock));
        }
        // Rule presets (F60): built-ins fitted to this terrain's height range, and .astrules files.
        egui::ComboBox::from_id_salt("rule_preset").selected_text("Preset…").show_ui(ui, |ui| {
            for set in astraeus_core::material::builtin_rule_sets(app.bounds.lo, app.bounds.hi) {
                if ui.selectable_label(false, &set.name).clicked() {
                    rules = set.rules;
                    default = set.default_material;
                }
            }
        });
        if ui.small_button("Save…").on_hover_text("Save these rules and the default material as a .astrules file to reuse or share").clicked() {
            app.spawn_rules_file(Some(astraeus_core::material::RuleSet::new("Rules", default, rules.clone())));
        }
        if ui.small_button("Load…").on_hover_text("Replace the rules with a .astrules file (values are checked and clamped); undoable").clicked() {
            app.spawn_rules_file(None);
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

/// Height gradient (F71): materials by height where no rule matches (before the default). The bar spans the terrain's
/// height range; click it to add a stop with the paint material, drag a handle to move it, right-click to remove it.
fn height_gradient(app: &mut EditorApp, ui: &mut egui::Ui, slots: &[astraeus_core::material::MaterialSlot]) {
    use astraeus_core::material::{tidy_gradient, GradientStop, MAX_GRADIENT_STOPS};
    ui.label("Height gradient").on_hover_text("Materials by height where no rule matches, used instead of the default material");
    let (lo, hi) = (app.bounds.lo, app.bounds.hi.max(app.bounds.lo + 1.0));
    let mut g = app.doc.material_gradient.clone();
    let sel_id = egui::Id::unique("height_gradient_sel");
    let mut sel: Option<usize> = ui.ctx().data(|d| d.get_temp(sel_id)).flatten();
    let w = ui.available_width().min(320.0);
    let (bar, bar_resp) = ui.allocate_exact_size(vec2(w, 18.0), Sense::click());
    let x_of = |h: f32| (bar.left() + (h - lo) / (hi - lo) * bar.width()).clamp(bar.left(), bar.right());
    let h_of = |x: f32| lo + (x - bar.left()) / bar.width() * (hi - lo);
    ui.painter().rect_filled(bar, 3.0, theme::card_bg());
    for (k, s) in g.iter().enumerate() {
        let x0 = if k == 0 { bar.left() } else { x_of(s.height) };
        let x1 = g.get(k + 1).map_or(bar.right(), |n| x_of(n.height));
        ui.painter().rect_filled(egui::Rect::from_x_y_ranges(x0..=x1, bar.y_range()), 0.0, material_swatch(s.material, None));
    }
    let (handles, _) = ui.allocate_exact_size(vec2(w, 10.0), Sense::hover());
    let mut remove = None;
    for (k, s) in g.iter_mut().enumerate() {
        let x = x_of(s.height);
        let hr = ui.interact(egui::Rect::from_center_size(egui::pos2(x, handles.center().y), vec2(12.0, 12.0)), sel_id.with(k), Sense::click_and_drag());
        if hr.dragged() {
            if let Some(p) = hr.interact_pointer_pos() {
                s.height = h_of(p.x.clamp(bar.left(), bar.right()));
            }
            sel = Some(k);
        }
        if hr.clicked() {
            sel = Some(k);
        }
        if hr.secondary_clicked() {
            remove = Some(k);
        }
        let col = if sel == Some(k) { theme::accent() } else { theme::text() };
        ui.painter().add(egui::Shape::convex_polygon(vec![egui::pos2(x, handles.top()), egui::pos2(x + 5.0, handles.bottom()), egui::pos2(x - 5.0, handles.bottom())], col, UiStroke::NONE));
        hr.on_hover_text(format!("{} from {:.1} studs · drag to move, right-click to remove", s.material.display_name(), s.height));
    }
    if bar_resp.clicked()
        && g.len() < MAX_GRADIENT_STOPS
        && let Some(p) = bar_resp.interact_pointer_pos()
    {
        g.push(GradientStop { height: h_of(p.x), material: app.paint_material });
        sel = Some(g.len() - 1);
    }
    if let Some(k) = sel.filter(|k| *k < g.len()) {
        ui.horizontal(|ui| {
            ui.label("Stop");
            material_combo(ui, "gradient_mat", &mut g[k].material, slots);
            ui.add(egui::DragValue::new(&mut g[k].height).speed(0.5).suffix(" studs"));
            if ui.small_button("✖").on_hover_text("Remove stop").clicked() {
                remove = Some(k);
            }
        });
    }
    if let Some(k) = remove {
        g.remove(k);
        sel = None;
    }
    // Keep the selected stop selected when sorting moves it.
    let chosen = sel.and_then(|k| g.get(k).copied());
    tidy_gradient(&mut g);
    sel = chosen.and_then(|c| g.iter().position(|s| *s == c));
    ui.ctx().data_mut(|d| d.insert_temp(sel_id, sel));
    if g.is_empty() {
        ui.label(RichText::new("Click the bar to add a stop with the selected paint material.").small().color(theme::text_dim()));
    }
    if g != app.doc.material_gradient {
        app.live("Edit height gradient", |d| d.material_gradient = g);
        app.view.color_mode = ColorMode::Material;
    }
}

/// Snow line and tree line (F72, Pro). The snow line is resolved like a rule (above the rules, below paint and
/// splines); the tree line is each chosen plant layer's maximum elevation, so packages and WorldForger agree.
fn altitude_lines(app: &mut EditorApp, ui: &mut egui::Ui) {
    let check = app.edition().check_feature(astraeus_core::Feature::AltitudeLines);
    let mid = 0.5 * (app.bounds.lo + app.bounds.hi);
    let mut snow = app.doc.snow_line;
    ui.horizontal(|ui| {
        let mut on = snow.is_some();
        if ui.checkbox(&mut on, theme::pro("Snow line", check.is_err())).on_hover_text("Snow above this height on slopes up to the limit; painted and road materials still win").changed() {
            snow = on.then(|| astraeus_core::material::SnowLine::new(app.bounds.lo + 0.75 * (app.bounds.hi - app.bounds.lo)));
        }
        if let Some(s) = &mut snow {
            ui.add(egui::DragValue::new(&mut s.height).speed(0.5).suffix(" studs"));
            ui.label("±");
            ui.add(egui::DragValue::new(&mut s.fuzz).range(0.0..=1000.0).speed(0.2).suffix(" studs")).on_hover_text("Ragged edge: noise moves the line up and down by this much");
            ui.label("≤");
            ui.add(egui::DragValue::new(&mut s.max_slope_deg).range(0.0..=90.0).suffix("°")).on_hover_text("Steeper ground stays bare");
        }
    });
    if snow != app.doc.snow_line && app.dialogs.allow(check) {
        app.live("Edit snow line", |d| d.snow_line = snow);
        app.view.color_mode = ColorMode::Material;
    }
    let mut tree = app.doc.tree_line;
    ui.horizontal(|ui| {
        let mut on = tree.is_some();
        if ui.checkbox(&mut on, theme::pro("Tree line", check.is_err())).on_hover_text("Chosen plant layers stop at this height (their maximum elevation)").changed() {
            tree = on.then_some(mid);
        }
        if let Some(t) = &mut tree {
            ui.add(egui::DragValue::new(t).speed(0.5).suffix(" studs"));
        }
    });
    if tree != app.doc.tree_line && app.dialogs.allow(check) {
        app.live("Edit tree line", |d| d.set_tree_line(tree));
    }
    if app.doc.tree_line.is_some() && !app.doc.vegetation.is_empty() {
        let mut toggle = None;
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Stops at the line:").small().color(theme::text_dim()));
            for (k, l) in app.doc.vegetation.iter().enumerate() {
                let mut on = app.doc.stops_at_tree_line(l);
                if ui.checkbox(&mut on, RichText::new(&l.name).small()).on_hover_text("Off removes this layer's maximum elevation").changed() {
                    toggle = Some((k, on));
                }
            }
        });
        if let Some((k, on)) = toggle
            && app.dialogs.allow(check)
        {
            app.edit("Tree line layers", |d| d.set_stops_at_tree_line(k, on));
        }
    }
}

/// Custom material slots (F65, Pro): a name and colour over a Roblox base material. Painting a slot paints its
/// base; the colour becomes that material's Roblox colour (exported with the Roblox settings).
fn custom_slots(app: &mut EditorApp, ui: &mut egui::Ui) {
    use astraeus_core::material::{shared_bases, MaterialSlot, MAX_MATERIAL_SLOTS};
    let check = app.edition().check_feature(astraeus_core::Feature::MaterialSlots);
    theme::section_label(ui, &theme::pro("Custom materials", check.is_err()));
    let cur = app.doc.roblox_settings.as_ref().map(|r| r.material_slots.clone()).unwrap_or_default();
    let mut slots = cur.clone();
    let mut drop = None;
    for (k, s) in slots.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            ui.color_edit_button_rgb(&mut s.color);
            if ui.selectable_label(app.paint_material == s.base, "🖌").on_hover_text("Paint with this material").clicked() {
                app.paint_material = s.base;
            }
            ui.add(egui::TextEdit::singleline(&mut s.name).desired_width(90.0).char_limit(80));
            material_combo(ui, &format!("slot{k}"), &mut s.base, &[]);
            if ui.small_button("✖").on_hover_text("Delete (painted terrain keeps its base material)").clicked() {
                drop = Some(k);
            }
        });
        // F67 (Pro): references to textures the user uploaded to Roblox; nothing is uploaded from here.
        let tex_locked = app.edition().check_feature(astraeus_core::Feature::MaterialTextures).is_err();
        theme::collapsing(theme::pro("Textures", tex_locked)).id_salt(format!("slottex{k}")).show(ui, |ui| {
            for (label, id) in [("Colour map", &mut s.color_map), ("Normal map", &mut s.normal_map), ("Roughness map", &mut s.roughness_map)] {
                ui.horizontal(|ui| {
                    ui.label(label);
                    let mut text = id.map(|v| v.to_string()).unwrap_or_default();
                    let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(110.0).hint_text("asset id"));
                    if r.changed() {
                        let parsed = astraeus_core::material::parse_asset_id(&text);
                        if parsed.is_some() || text.trim().is_empty() {
                            *id = parsed;
                        }
                    }
                });
            }
            ui.label(RichText::new("Roblox asset ids (or rbxassetid:// links) of images you uploaded yourself; exported as a MaterialVariant.").small().color(theme::text_dim()));
        });
    }
    if let Some(k) = drop {
        slots.remove(k);
    }
    let textures_changed = slots.len() == cur.len() && slots.iter().zip(&cur).any(|(a, b)| (a.color_map, a.normal_map, a.roughness_map) != (b.color_map, b.normal_map, b.roughness_map));
    if textures_changed && !app.dialogs.allow(app.edition().check_feature(astraeus_core::Feature::MaterialTextures)) {
        return;
    }
    if ui
        .add_enabled(slots.len() < MAX_MATERIAL_SLOTS, egui::Button::new("+ Material"))
        .on_hover_text("A named material over the selected Roblox material; its colour becomes that material's Roblox colour")
        .clicked()
    {
        let b = app.paint_material;
        slots.push(MaterialSlot::new(format!("My {}", b.display_name()), b, b.colormap_rgb().map(|v| v as f32 / 255.0)));
    }
    let shared = shared_bases(&slots);
    if !shared.is_empty() {
        let names: Vec<&str> = shared.iter().map(|m| m.display_name()).collect();
        ui.label(RichText::new(format!("⚠ Several slots use {}: Roblox has one colour per material, so only the last one's colour shows.", names.join(", "))).small().color(theme::warn()));
    }
    if slots != cur && app.dialogs.allow(check) {
        app.live("Edit custom materials", |d| d.roblox_settings.get_or_insert_with(Default::default).material_slots = slots);
        app.view.color_mode = ColorMode::Material;
    }
}

/// Biome painting settings (F61, Pro).
fn biome_props(app: &mut EditorApp, ui: &mut egui::Ui) {
    use astraeus_core::biomes::Biome;
    let locked = app.edition().check_feature(astraeus_core::Feature::Biomes).is_err();
    ui.label(RichText::new(theme::pro("Biome", locked)).strong());
    ui.horizontal_wrapped(|ui| {
        for b in Biome::ALL {
            let set = if b.is_set_up(&app.doc) { " ✔" } else { "" };
            ui.selectable_value(&mut app.biome, b, format!("{}{set}", b.label()));
        }
    });
    brush_common(app, ui);
    let b = app.biome;
    if b.is_set_up(&app.doc) {
        let plants = app.doc.vegetation.iter().filter(|l| l.rules.masks.require.iter().any(|m| m.payload == b.mask_id())).count();
        let rules = app.doc.material_rules.iter().filter(|r| r.region.as_deref() == Some(b.mask_id().as_str())).count();
        ui.label(RichText::new(format!("{rules} material rule(s) and {plants} plant layer(s) apply inside the {} region.", b.label())).small().color(theme::text_dim()));
        if ui.button(format!("Remove {} biome", b.label())).on_hover_text("Deletes its painted region, rules and plant layers (undoable)").clicked() {
            app.edit(&format!("Remove {} biome", b.label()), |d| b.remove(d));
        }
    } else {
        ui.label(RichText::new("The first stroke adds this biome's material rules and plant layers; both stay editable in the Paint and Plants tabs.").small().color(theme::text_dim()));
    }
    if app.view.color_mode != ColorMode::Material {
        app.view.color_mode = ColorMode::Material;
    }
}

/// Material picker; custom slots (F65) are listed first and pick their base material.
fn material_combo(ui: &mut egui::Ui, id: &str, m: &mut Material, slots: &[astraeus_core::material::MaterialSlot]) {
    egui::ComboBox::from_id_salt(id).selected_text(astraeus_core::material::slot_label(slots, *m)).show_ui(ui, |ui| {
        for s in slots {
            ui.selectable_value(m, s.base, format!("{} ({})", s.name, s.base.display_name()));
        }
        if !slots.is_empty() {
            ui.separator();
        }
        for x in Material::ALL {
            ui.selectable_value(m, x, x.display_name());
        }
    });
}

/// Route check settings (F8): slope limit and the result.
/// Path painter (F81, Free).
fn path_paint_props(app: &mut EditorApp, ui: &mut egui::Ui) {
    active_layer_line(app, ui);
    let pp = &mut app.path_paint;
    egui::Grid::new("path_paint").num_columns(2).min_col_width(theme::LABEL_W).spacing([8.0, 5.0]).show(ui, |ui| {
        ui.label("Width");
        ui.add(egui::DragValue::new(&mut pp.width).range(1.0..=256.0).speed(0.25).suffix(" studs"));
        ui.end_row();
        ui.label("Softness").on_hover_text("How far beyond the path the terrain blends back to the ground");
        ui.add(egui::DragValue::new(&mut pp.softness).range(0.0..=128.0).speed(0.25).suffix(" studs"));
        ui.end_row();
        ui.label("Material");
        egui::ComboBox::from_id_salt("path_paint_material").selected_text(pp.material.map_or("None (keep materials)", |m| m.display_name())).show_ui(ui, |ui| {
            ui.selectable_value(&mut pp.material, None, "None (keep materials)");
            for m in astraeus_core::Material::ALL {
                ui.selectable_value(&mut pp.material, Some(m), m.display_name());
            }
        });
        ui.end_row();
    });
    ui.label(RichText::new("Drag across the terrain; the path is applied when you release. For a graded path you can edit later, use the Path spline (N).").small().color(theme::text_dim()));
}

/// Elevation profile (F92): chart of the surface along the clicked line.
fn profile_props(app: &mut EditorApp, ui: &mut egui::Ui) {
    let [Some(a), Some(b)] = app.profile_line else {
        ui.label(RichText::new(if app.profile_line[0].is_none() { "Click the start point." } else { "Click the end point." }).color(theme::text_dim()));
        return;
    };
    let oy = app.doc.spec.origin[1];
    let prof = astraeus_core::route::elevation_profile(&app.comp, [a.x, a.z], [b.x, b.z], 256);
    if prof.len() < 2 {
        ui.label(RichText::new("The line is off the terrain.").color(theme::warn()));
        return;
    }
    // F113: straight-line measurements between the clicked surface points.
    let (dh, dy) = ((b.x - a.x).hypot(b.z - a.z), b.y - a.y);
    egui::Grid::new("measure").num_columns(2).min_col_width(theme::LABEL_W).spacing([10.0, 2.0]).show(ui, |ui| {
        for (k, v) in [
            ("Horizontal", format!("{dh:.1} studs")),
            ("3D distance", format!("{:.1} studs", dh.hypot(dy))),
            ("Height difference", format!("{dy:+.1} studs")),
            ("Average slope", format!("{:.1}° ({:.0}%)", dy.abs().atan2(dh.max(1e-3)).to_degrees(), dy.abs() / dh.max(1e-3) * 100.0)),
        ] {
            ui.label(k);
            ui.label(RichText::new(v).strong());
            ui.end_row();
        }
    });
    let (up, down, grade) = astraeus_core::route::profile_stats(&prof);
    let (lo, hi) = prof.iter().fold((f32::MAX, f32::MIN), |(l, h), p| (l.min(p[1]), h.max(p[1])));
    let len = prof.last().map_or(0.0, |p| p[0]).max(1e-3);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width().min(320.0), 120.0), Sense::hover());
    let pt = ui.painter_at(rect);
    pt.rect_filled(rect, 3.0, Color32::from_rgb(24, 26, 30));
    let span = (hi - lo).max(1.0);
    let to = |p: &[f32; 2]| pos2(rect.left() + 4.0 + p[0] / len * (rect.width() - 8.0), rect.bottom() - 14.0 - (p[1] - lo) / span * (rect.height() - 28.0));
    pt.add(egui::Shape::line(prof.iter().map(to).collect(), UiStroke::new(2.0, theme::accent())));
    pt.text(rect.left_top() + vec2(4.0, 2.0), Align2::LEFT_TOP, format!("{:.1}", hi - oy), egui::FontId::proportional(10.0), theme::text_dim());
    pt.text(rect.left_bottom() + vec2(4.0, -2.0), Align2::LEFT_BOTTOM, format!("{:.1}", lo - oy), egui::FontId::proportional(10.0), theme::text_dim());
    pt.text(rect.right_bottom() + vec2(-4.0, -2.0), Align2::RIGHT_BOTTOM, format!("{len:.0} studs"), egui::FontId::proportional(10.0), theme::text_dim());
    ui.label(format!("Length {len:.0} studs · climb {up:.1} · descent {down:.1} · steepest {grade:.0}%"));
    if ui.button("Clear").clicked() {
        app.profile_line = [None, None];
    }
}

/// Line of sight (F91, Pro).
fn sight_props(app: &mut EditorApp, ui: &mut egui::Ui) {
    let locked = app.edition().check_feature(astraeus_core::Feature::LineOfSight).is_err();
    ui.label(RichText::new(theme::pro("Line of sight", locked)).strong());
    let mut changed = false;
    egui::Grid::new("sight").num_columns(2).min_col_width(theme::LABEL_W).spacing([8.0, 5.0]).show(ui, |ui| {
        ui.label("Eye height");
        changed |= ui.add(egui::DragValue::new(&mut app.sight.eye).range(0.0..=500.0).speed(0.1).suffix(" studs")).changed();
        ui.end_row();
        ui.label("Target height");
        changed |= ui.add(egui::DragValue::new(&mut app.sight.target).range(0.0..=500.0).speed(0.1).suffix(" studs")).changed();
        ui.end_row();
    });
    if changed && app.sight.b.is_some() {
        crate::viewport::check_sight(app);
    }
    ui.label(RichText::new("A Roblox character's eyes are about 5 studs above the ground.").small().color(theme::text_dim()));
    match (&app.sight.a, &app.sight.b, &app.sight.result) {
        (None, _, _) => {
            ui.label(RichText::new("Click where the viewer stands.").color(theme::text_dim()));
        }
        (Some(_), None, _) => {
            ui.label(RichText::new("Click the target.").color(theme::text_dim()));
        }
        (_, _, Some(None)) => {
            ui.label(RichText::new("Visible: nothing blocks the view.").color(theme::ok()));
        }
        (Some(a), _, Some(Some(p))) => {
            ui.label(RichText::new(format!("Blocked {:.0} studs from the viewer (red).", (p.x - a.x).hypot(p.z - a.z))).color(theme::warn()));
        }
        _ => {}
    }
    ui.horizontal(|ui| {
        if ui.add_enabled(app.sight.b.is_some(), egui::Button::new("Check again")).on_hover_text("After editing the terrain").clicked() {
            crate::viewport::check_sight(app);
        }
        if ui.button("Clear").clicked() {
            app.sight = crate::viewport::SightCheck { eye: app.sight.eye, target: app.sight.target, ..Default::default() };
        }
    });
}

fn route_props(app: &mut EditorApp, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.label("Max slope");
        if ui.add(egui::DragValue::new(&mut app.route.max_slope_deg).range(1.0..=89.0).speed(0.5).suffix("°")).changed() && app.route.b.is_some() {
            crate::viewport::check_route(app);
        }
    });
    ui.label(RichText::new("Roblox characters climb up to Humanoid.MaxSlopeAngle (89° by default); choose the limit your game wants walkable.").small().color(theme::text_dim()));
    match (&app.route.a, &app.route.b, &app.route.result) {
        (None, _, _) => {
            ui.label(RichText::new("Click the start point.").color(theme::text_dim()));
        }
        (Some(_), None, _) => {
            ui.label(RichText::new("Click the end point.").color(theme::text_dim()));
        }
        (_, _, Some(Some((pts, len)))) => {
            ui.label(RichText::new(format!("Walkable: {:.0} studs over {} samples, no step steeper than {:.0}°.", len, pts.len(), app.route.max_slope_deg)).color(theme::ok()));
        }
        (_, _, Some(None)) => {
            ui.label(RichText::new(format!("No walkable route under {:.0}° between these points.", app.route.max_slope_deg)).color(theme::warn()));
        }
        _ => {}
    }
    ui.horizontal(|ui| {
        if ui.add_enabled(app.route.b.is_some(), egui::Button::new("Check again")).on_hover_text("After editing the terrain").clicked() {
            crate::viewport::check_route(app);
        }
        if ui.button("Clear").clicked() {
            app.route = crate::viewport::RouteCheck { max_slope_deg: app.route.max_slope_deg, ..Default::default() };
        }
    });
}

/// Markers tool settings (F5): kind for the next click, the list, and the selected marker's fields.
fn marker_props(app: &mut EditorApp, ui: &mut egui::Ui) {
    use astraeus_core::markers::MarkerKind;
    let locked = app.edition().check_feature(astraeus_core::Feature::Markers).is_err();
    ui.label(RichText::new(theme::pro("Markers", locked)).strong());
    ui.horizontal_wrapped(|ui| {
        for k in MarkerKind::POINTS {
            ui.selectable_value(&mut app.marker_kind, k, k.label());
        }
    });
    ui.label(RichText::new("Click the terrain to place one. Bridges and tunnels: select a road or path point in Roads & Rivers › Bridge here / Tunnel here. The Astraeus Link plugin creates each as a named part in Workspace/AstraeusMarkers.").small().color(theme::text_dim()));
    let rows: Vec<(u64, String, MarkerKind)> = app.doc.markers.iter().map(|m| (m.id, m.name.clone(), m.kind)).collect();
    egui::ScrollArea::vertical().id_salt("markers").max_height(160.0).show(ui, |ui| {
        for (id, name, kind) in rows {
            if ui.selectable_label(app.selected_marker == Some(id), format!("{name}  ·  {}", kind.label())).clicked() {
                app.selected_marker = Some(id);
            }
        }
    });
    let Some(m) = app.selected_marker.and_then(|id| app.doc.markers.iter().find(|m| m.id == id)).cloned() else { return };
    let mut e = m.clone();
    ui.separator();
    ui.horizontal(|ui| {
        ui.label("Name");
        ui.text_edit_singleline(&mut e.name);
    });
    let kinds: &[MarkerKind] = if e.kind.is_span() { &[MarkerKind::Bridge, MarkerKind::Tunnel] } else { &MarkerKind::POINTS };
    egui::ComboBox::from_label("Kind").selected_text(e.kind.label()).show_ui(ui, |ui| {
        for k in kinds {
            ui.selectable_value(&mut e.kind, *k, k.label());
        }
    });
    let xyz = |ui: &mut egui::Ui, label: &str, p: &mut [f32; 3]| {
        ui.horizontal(|ui| {
            ui.label(label);
            for (axis, v) in ["X", "Y", "Z"].iter().zip(p.iter_mut()) {
                ui.label(*axis);
                ui.add(egui::DragValue::new(v).speed(0.5).max_decimals(2));
            }
        });
    };
    xyz(ui, if e.span.is_some() { "Start" } else { "Position" }, &mut e.position);
    if let Some(s) = e.span.as_mut() {
        xyz(ui, "End", &mut s.end);
        ui.horizontal(|ui| {
            ui.label("Width");
            ui.add(egui::DragValue::new(&mut s.width).range(1.0..=2048.0).speed(0.25).suffix(" studs"));
            ui.label(if e.kind == MarkerKind::Bridge { "Clearance" } else { "Height" });
            ui.add(egui::DragValue::new(&mut s.height).range(1.0..=2048.0).speed(0.25).suffix(" studs"));
        });
    }
    let ground = app.comp.surface_height(e.position[0], e.position[2]);
    ui.horizontal(|ui| {
        if ui.add_enabled(ground.is_some(), egui::Button::new("Snap to ground")).clicked() {
            e.position[1] = ground.unwrap_or(e.position[1]);
        }
        if ui.button("Delete").clicked() {
            app.request(Command::DeleteSelected);
        }
    });
    if e != m && e.validate().is_ok() {
        app.live("Edit marker", |d| {
            if let Some(t) = d.markers.iter_mut().find(|t| t.id == e.id) {
                *t = e;
            }
        });
    }
}

fn object_props(app: &mut EditorApp, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        if ui.button("Import OBJ mesh…").clicked() {
            app.request(Command::ImportMesh);
        }
        if ui.button("+ Roblox object").on_hover_text("An object without an OBJ: give it a Roblox asset id, or WorldForger places a placeholder part").clicked() {
            app.add_placeholder_object();
        }
    });
    ui.label(RichText::new("OBJ (v/f; polygons triangulated; units = studs). Objects never change terrain heights; they are exported as object.placement (file name only, never the path).").small().color(theme::text_dim()));
    ui.checkbox(&mut app.mesh_snap, "Snap to terrain while dragging");
    let Some(id) = app.selected_mesh else {
        ui.label(RichText::new("Click a mesh in the viewport or the scene list.").color(theme::text_dim()));
        return;
    };
    let Some(m) = app.doc.meshes.iter().find(|m| m.id == id).cloned() else { return };
    let mut e = m.clone();
    ui.horizontal(|ui| {
        ui.label("Name");
        ui.text_edit_singleline(&mut e.name);
    });
    ui.label(RichText::new(&m.path).small().color(theme::text_dim()));
    match app.mesh_assets.get(&m.path) {
        Some(a) if a.error.is_some() => {
            ui.label(RichText::new(format!("Missing: {}", a.error.as_ref().unwrap())).color(theme::warn()));
        }
        Some(a) if a.data.is_some() => {
            ui.label(RichText::new(format!("{} triangles", a.data.as_ref().unwrap().triangle_count())).small().color(theme::text_dim()));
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
    crate::objects_ui::placement_props(ui, &mut e);
    ui.horizontal(|ui| {
        if ui.button("Snap to terrain").clicked()
            && let Some(h) = app.comp_height_world(e.position[0], e.position[2]) {
                e.position[1] = h;
            }
        if ui.button("Delete").clicked() {
            app.request(Command::DeleteSelected);
        }
    });
    let valid = e.validate().is_ok();
    if let Err(err) = e.validate() {
        ui.label(RichText::new(err).color(theme::warn()));
    }
    if e != m && valid {
        app.live(&format!("Edit {}", m.name), |d| {
            if let Some(x) = d.meshes.iter_mut().find(|x| x.id == id) {
                *x = e;
            }
        });
    }
}

fn view_props(app: &mut EditorApp, ui: &mut egui::Ui) {
    egui::Grid::new("viewprops").num_columns(2).min_col_width(theme::LABEL_W).spacing([8.0, 5.0]).show(ui, |ui| {
        ui.label("Contour interval");
        ui.add(egui::DragValue::new(&mut app.view.contour_interval).range(0.0..=10_000.0).speed(0.25).suffix(" studs")).on_hover_text("0 hides contours; every 5th line is major");
        ui.end_row();
    });
    ui.label(RichText::new("Water (ocean, lakes, rivers) is edited in the Water section; the preview shows Roblox water where the column surface is above the terrain. Studio's heightmap import does not create water; WorldForger does.").small().color(theme::text_dim()));
    if app.roblox_preview {
        ui.label(RichText::new("Roblox preview assumptions: 4 × 4-stud cells sampled at cell centres, 16-bit quantization over the terrain range, materials from the colormap key. Studio's voxel meshing and the measured -3.6 stud offset are not modelled.").small().color(theme::warn()));
    }
}

fn terrain_props(app: &mut EditorApp, ui: &mut egui::Ui) {
    let s = app.doc.spec;
    let (w, l) = s.footprint();
    egui::Grid::new("terrain").num_columns(2).min_col_width(theme::LABEL_W).show(ui, |ui| {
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
    ui.label(RichText::new("Columns +X · rows +Z · up +Y · cell-centre samples").small().color(theme::text_dim()));
    resample_row(app, ui);
    crop_stitch_row(app, ui);
    notes_section(app, ui);
    obj_terrain_row(app, ui);
}

fn layers(app: &mut EditorApp, ui: &mut egui::Ui) {
    theme::section_label(ui, "Layers");
    ui.horizontal_wrapped(|ui| {
        let idle = app.op.is_none() && app.preview.is_none();
        let full = app.edition().check_layers(app.doc.layers.len() + 1).is_err();
        if ui.add_enabled(idle, egui::Button::new(theme::pro("Add", full)).small()).on_hover_text("Add a layer above the active one (Ctrl+Shift+N)").clicked() {
            app.request(Command::AddLayer);
        }
        if ui.add_enabled(idle, egui::Button::new(theme::pro("Duplicate", full)).small()).on_hover_text("Duplicate the active layer (Ctrl+Shift+D)").clicked() {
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
            .fill(if active { theme::selected() } else { theme::card_bg() })
            .stroke(UiStroke::new(1.0, if active { theme::accent_fill() } else { theme::border_subtle() }))
            .corner_radius(8.0)
            .inner_margin(egui::Margin::symmetric(10, 8));
        ui.add_space(2.0);
        frame.show(ui, |ui| {
            // Rows never grow past the panel (the old layout pushed the Edit button off the right edge).
            ui.set_width(ui.available_width());
            let mut e = l.clone();
            ui.horizontal(|ui| {
                ui.checkbox(&mut e.visible, "").on_hover_text("Show / hide (hidden layers cannot be edited)");
                let name_w = (ui.available_width() - 2.0 * 22.0 - 2.0 * ui.spacing().item_spacing.x).max(60.0);
                let name = egui::TextEdit::singleline(&mut e.name).desired_width(name_w).font(egui::FontId::new(13.5, theme::semibold()));
                let resp = ui.add(name.frame(if active { egui::Frame::default() } else { egui::Frame::NONE }));
                if resp.clicked() || resp.gained_focus() {
                    set_active = Some(l.id);
                }
                let arrow = |ui: &mut egui::Ui, up: bool, enabled: bool| {
                    let b = egui::Button::new(RichText::new(if up { "▲" } else { "▼" }).size(9.0).color(theme::text_dim())).frame(false).min_size(vec2(22.0, 22.0));
                    ui.add_enabled(enabled, b).on_hover_text(if up { "Move up" } else { "Move down" }).clicked()
                };
                if arrow(ui, true, idx + 1 < n) {
                    mv = Some((idx, 1));
                }
                if arrow(ui, false, idx > 0) {
                    mv = Some((idx, -1));
                }
            });
            ui.horizontal(|ui| {
                let combo_w = 92.0;
                let value_w = 44.0;
                ui.spacing_mut().slider_width = (ui.available_width() - combo_w - value_w - 3.0 * ui.spacing().item_spacing.x - 8.0).max(40.0);
                ui.add(egui::Slider::new(&mut e.opacity, 0.0..=1.0).show_value(true).max_decimals(2)).on_hover_text("Layer opacity");
                egui::ComboBox::from_id_salt(("mode", l.id)).width(combo_w).selected_text(e.mode.label()).show_ui(ui, |ui| {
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
                let can_edit = OperationSpec::from_source(&e.source).is_some() && !preview;
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if can_edit && ui.link(RichText::new("Edit…").small()).on_hover_text("Change parameters and regenerate this layer").clicked() {
                        regen = Some((l.id, OperationSpec::from_source(&e.source).unwrap()));
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(egui::Label::new(RichText::new(info).small().color(if preview { theme::accent() } else { theme::text_muted() })).truncate());
                    });
                });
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
        ui.label(theme::hint("Base terrain (stable)"));
    });
}

fn scene(app: &mut EditorApp, ui: &mut egui::Ui) {
    theme::section_label(ui, "Scene");
    if app.doc.splines.is_empty() && app.doc.meshes.is_empty() {
        ui.label(RichText::new("No roads, rivers or meshes yet. Add them in the Roads & Rivers and Objects tabs.").small().color(theme::text_dim()));
    }
    let mut select_spline = None;
    let mut toggle = None;
    for s in &app.doc.splines {
        ui.horizontal(|ui| {
            let mut en = s.enabled;
            if ui.checkbox(&mut en, "").on_hover_text("Enable / disable terrain effect").changed() {
                toggle = Some(s.id);
            }
            if ui.selectable_label(app.selected_spline == Some(s.id), format!("{}: {} ({} pts)", s.kind.label(), s.name, s.points.len())).clicked() {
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
        let kind = app.doc.splines.iter().find(|s| s.id == id).map_or(SplineKind::Road, |s| s.kind);
        app.selected_spline = Some(id);
        app.selected_point = None;
        app.request(Command::Tool(ToolId::Spline(kind)));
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
            let text = if missing { RichText::new(format!("Mesh: {} (missing)", m.name)).color(theme::warn()) } else { RichText::new(format!("Mesh: {}", m.name)) };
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
    p.rect_filled(rect, 4.0, Color32::from_rgb(15, 16, 19));
    let pts: Vec<egui::Pos2> = (0..=48)
        .map(|k| {
            let t = k as f32 / 48.0;
            let w = f.weight((t * 2.0 - 1.0).abs());
            pos2(rect.left() + t * rect.width(), rect.bottom() - 3.0 - w * (rect.height() - 6.0))
        })
        .collect();
    p.add(egui::Shape::line(pts, UiStroke::new(1.5, theme::accent())));
}
