//! Astraeus visual identity: dark neutral surfaces with a restrained amber accent.

use eframe::egui::{self, Color32, CornerRadius, FontId, Stroke, TextStyle};

pub const ACCENT: Color32 = Color32::from_rgb(232, 163, 61);
pub const TEXT: Color32 = Color32::from_rgb(214, 214, 218);
pub const TEXT_DIM: Color32 = Color32::from_rgb(140, 142, 150);
pub const WARN: Color32 = Color32::from_rgb(235, 120, 90);
pub const OK: Color32 = Color32::from_rgb(120, 200, 150);
pub const BAR: Color32 = Color32::from_rgb(22, 23, 26);
pub const PANEL: Color32 = Color32::from_rgb(27, 28, 31);

pub fn apply(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    let r = CornerRadius::same(4);
    v.panel_fill = Color32::from_rgb(27, 28, 31);
    v.window_fill = Color32::from_rgb(33, 34, 38);
    v.extreme_bg_color = Color32::from_rgb(18, 19, 21);
    v.faint_bg_color = Color32::from_rgb(31, 32, 36);
    v.window_stroke = Stroke::new(1.0, Color32::from_rgb(52, 54, 60));
    v.window_corner_radius = CornerRadius::same(6);
    v.override_text_color = None;
    v.hyperlink_color = ACCENT;
    v.selection.bg_fill = Color32::from_rgb(94, 68, 30);
    v.selection.stroke = Stroke::new(1.0, ACCENT);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = v.panel_fill;
    w.noninteractive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(44, 46, 51));
    w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_DIM);
    w.inactive.bg_fill = Color32::from_rgb(42, 43, 48);
    w.inactive.weak_bg_fill = Color32::from_rgb(38, 39, 44);
    w.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    w.hovered.bg_fill = Color32::from_rgb(54, 56, 62);
    w.hovered.weak_bg_fill = Color32::from_rgb(52, 54, 60);
    w.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgb(90, 92, 100));
    w.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    w.active.bg_fill = Color32::from_rgb(66, 68, 75);
    w.active.weak_bg_fill = Color32::from_rgb(66, 68, 75);
    w.active.bg_stroke = Stroke::new(1.0, ACCENT);
    w.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    w.open.weak_bg_fill = Color32::from_rgb(48, 50, 56);
    for s in [&mut w.noninteractive, &mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
        s.corner_radius = r;
    }
    // Visible keyboard focus.
    v.widgets.hovered.expansion = 0.5;
    v.selection.stroke = Stroke::new(1.5, ACCENT);
    ctx.set_visuals_of(egui::Theme::Dark, v);
    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |s| {
        s.text_styles.insert(TextStyle::Body, FontId::proportional(13.5));
        s.text_styles.insert(TextStyle::Button, FontId::proportional(13.5));
        s.text_styles.insert(TextStyle::Small, FontId::proportional(11.0));
        s.text_styles.insert(TextStyle::Heading, FontId::proportional(15.0));
        s.text_styles.insert(TextStyle::Monospace, FontId::monospace(12.5));
        s.spacing.item_spacing = egui::vec2(6.0, 5.0);
        s.spacing.button_padding = egui::vec2(7.0, 3.0);
        s.spacing.interact_size.y = 22.0;
    });
}
