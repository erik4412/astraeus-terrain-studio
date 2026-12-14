//! Astraeus visual identity, in the spirit of modern CAD modellers: a full-bleed 3D view with compact,
//! translucent floating panels, small quiet type and one dusk-violet accent. Every panel draws its chrome from here.
//! Colours follow Palette 2 ("dusk over terrain") of the Astraeus design system: warm ink neutrals from the logo,
//! violet because it never occurs in terrain. Token names are noted on each colour.

use eframe::egui::{self, Color32, CornerRadius, FontId, RichText, Stroke, TextStyle};

/// Text drawn on an `accent_fill()` (on-accent).
pub const ON_ACCENT: Color32 = Color32::from_rgb(255, 255, 255);
static LIGHT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the light theme is active (F116).
pub fn is_light() -> bool {
    LIGHT.load(std::sync::atomic::Ordering::Relaxed)
}

fn pick(dark: Color32, light: Color32) -> Color32 {
    if is_light() { light } else { dark }
}

/// Accent as a fill (accent): primary button, active tab, Pro chip. Only under `ON_ACCENT` text.
pub fn accent_fill() -> Color32 {
    pick(Color32::from_rgb(100, 87, 230), Color32::from_rgb(90, 75, 216))
}
/// Accent as text, lines and markers on panels and over the 3D view (accent-text).
pub fn accent() -> Color32 {
    pick(Color32::from_rgb(170, 161, 255), Color32::from_rgb(78, 64, 204))
}
/// Keyboard focus ring and selection stroke (focus).
pub fn focus() -> Color32 {
    pick(Color32::from_rgb(170, 161, 255), Color32::from_rgb(90, 75, 216))
}
/// text-primary.
pub fn text() -> Color32 {
    pick(Color32::from_rgb(244, 237, 228), Color32::from_rgb(31, 28, 24))
}
/// text-secondary.
pub fn text_dim() -> Color32 {
    pick(Color32::from_rgb(184, 175, 164), Color32::from_rgb(92, 85, 77))
}
/// error.
pub fn warn() -> Color32 {
    pick(Color32::from_rgb(255, 140, 120), Color32::from_rgb(176, 52, 30))
}
/// success.
pub fn ok() -> Color32 {
    pick(Color32::from_rgb(134, 207, 152), Color32::from_rgb(23, 103, 46))
}
/// text-muted: hints and captions, one step quieter than `text_dim` but still readable.
pub fn text_muted() -> Color32 {
    pick(Color32::from_rgb(150, 142, 132), Color32::from_rgb(110, 102, 93))
}
/// Floating panels, translucent over the 3D view (surface-glass, premultiplied).
pub fn panel_bg() -> Color32 {
    pick(Color32::from_rgba_premultiplied(27, 25, 22, 246), Color32::from_rgba_premultiplied(246, 243, 238, 248))
}
/// Grouped controls inside panels (surface-secondary): one quiet step above the panel.
pub fn card_bg() -> Color32 {
    pick(Color32::from_rgb(35, 32, 29), Color32::from_rgb(238, 233, 225))
}
/// border: control outlines (≥3:1 against the panel where it marks a control's edge).
pub fn border() -> Color32 {
    pick(Color32::from_rgb(64, 59, 53), Color32::from_rgb(210, 200, 186))
}
/// border-subtle: card and panel edges, separators.
pub fn border_subtle() -> Color32 {
    pick(Color32::from_rgb(48, 44, 40), Color32::from_rgb(222, 214, 202))
}
/// Outer gap between floating panels and the window edge.
pub const GAP: f32 = 10.0;
/// Minimum width of both columns in the side panel's two-column settings grids, so labels and values line up.
pub const LABEL_W: f32 = 92.0;
/// Font family of headings and section labels (Segoe UI Semibold when installed).
pub fn semibold() -> egui::FontFamily {
    egui::FontFamily::Name("semibold".into())
}

/// Uses Windows' Segoe UI (regular + semibold) when present; egui's bundled fonts stay as fallbacks for
/// symbols and other scripts. shortcut: reads the system fonts at run time, bundle a font if we ship off Windows.
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let dir = std::path::PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into())).join("Fonts");
    let mut load = |name: &str, file: &str| match std::fs::read(dir.join(file)) {
        Ok(bytes) => {
            fonts.font_data.insert(name.into(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
            true
        }
        Err(_) => false,
    };
    let regular = load("segoe", "segoeui.ttf");
    let semi = load("segoe-semibold", "seguisb.ttf");
    let prop = fonts.families.get(&egui::FontFamily::Proportional).cloned().unwrap_or_default();
    if regular {
        fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "segoe".into());
    }
    let mut heading = prop;
    heading.insert(0, if semi { "segoe-semibold" } else if regular { "segoe" } else { "Ubuntu-Light" }.into());
    heading.retain(|f| fonts.font_data.contains_key(f));
    fonts.families.insert(semibold(), heading);
    ctx.set_fonts(fonts);
}
/// Selected rows / active tool background, accent at low strength (selected).
pub fn selected() -> Color32 {
    pick(Color32::from_rgb(48, 42, 94), Color32::from_rgb(227, 223, 255))
}
/// Row hover (hover).
pub fn hover() -> Color32 {
    pick(Color32::from_rgb(49, 45, 41), Color32::from_rgb(233, 225, 213))
}

/// Applies the dark or light theme (F116). Colours above follow the choice.
pub fn apply(ctx: &egui::Context, light: bool) {
    LIGHT.store(light, std::sync::atomic::Ordering::Relaxed);
    let (theme, mut v) = if light { (egui::Theme::Light, egui::Visuals::light()) } else { (egui::Theme::Dark, egui::Visuals::dark()) };
    // (r, g, b) by mode: dark value, light value.
    let c = |d: (u8, u8, u8), l: (u8, u8, u8)| if light { Color32::from_rgb(l.0, l.1, l.2) } else { Color32::from_rgb(d.0, d.1, d.2) };
    let r = CornerRadius::same(6);
    v.panel_fill = panel_bg();
    v.window_fill = c((30, 27, 24), (248, 245, 240)); // background
    v.extreme_bg_color = c((19, 17, 15), (255, 255, 255)); // surface-deep: text fields, slider rails
    v.faint_bg_color = card_bg();
    v.window_stroke = Stroke::new(1.0, border_subtle());
    v.window_corner_radius = CornerRadius::same(12);
    v.window_shadow = egui::Shadow { offset: [0, 12], blur: 40, spread: 0, color: Color32::from_black_alpha(if light { 50 } else { 150 }) };
    v.popup_shadow = egui::Shadow { offset: [0, 6], blur: 20, spread: 0, color: Color32::from_black_alpha(if light { 40 } else { 120 }) };
    v.menu_corner_radius = CornerRadius::same(8);
    v.override_text_color = None;
    v.weak_text_color = Some(text_muted());
    v.hyperlink_color = accent();
    v.selection.bg_fill = selected();
    v.selection.stroke = Stroke::new(1.5, focus());
    v.slider_trailing_fill = true;
    v.handle_shape = egui::style::HandleShape::Circle;
    v.indent_has_left_vline = false;
    v.collapsing_header_frame = false;
    v.striped = false;
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = card_bg();
    w.noninteractive.bg_stroke = Stroke::new(1.0, border_subtle());
    w.noninteractive.fg_stroke = Stroke::new(1.0, text_dim());
    // control / control-hover / control-active: a quiet fill with a hairline, brighter on hover.
    w.inactive.bg_fill = c((46, 42, 38), (231, 224, 213));
    w.inactive.weak_bg_fill = c((42, 39, 35), (234, 228, 218));
    w.inactive.bg_stroke = Stroke::new(1.0, c((56, 52, 47), (216, 207, 194)));
    w.inactive.fg_stroke = Stroke::new(1.0, text());
    w.hovered.bg_fill = c((58, 54, 49), (222, 213, 200));
    w.hovered.weak_bg_fill = c((54, 50, 45), (225, 217, 205));
    w.hovered.bg_stroke = Stroke::new(1.0, c((96, 89, 81), (176, 166, 152)));
    w.hovered.fg_stroke = Stroke::new(1.0, c((255, 255, 255), (0, 0, 0)));
    w.active.bg_fill = c((68, 63, 57), (210, 200, 186));
    w.active.weak_bg_fill = c((68, 63, 57), (210, 200, 186));
    w.active.bg_stroke = Stroke::new(1.0, focus());
    w.active.fg_stroke = Stroke::new(1.0, c((255, 255, 255), (0, 0, 0)));
    w.open.weak_bg_fill = c((54, 50, 45), (225, 217, 205));
    w.open.bg_stroke = Stroke::new(1.0, c((96, 89, 81), (176, 166, 152)));
    for s in [&mut w.noninteractive, &mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
        s.corner_radius = r;
        s.expansion = 0.0;
    }
    ctx.set_visuals_of(theme, v);
    ctx.set_theme(theme);
    ctx.style_mut_of(theme, |s| {
        s.text_styles.insert(TextStyle::Body, FontId::proportional(13.5));
        s.text_styles.insert(TextStyle::Button, FontId::proportional(13.5));
        s.text_styles.insert(TextStyle::Small, FontId::proportional(12.0));
        s.text_styles.insert(TextStyle::Heading, FontId::new(17.0, semibold()));
        s.text_styles.insert(TextStyle::Monospace, FontId::monospace(12.5));
        s.spacing.item_spacing = egui::vec2(6.0, 6.0);
        s.spacing.button_padding = egui::vec2(10.0, 4.0);
        s.spacing.interact_size.y = 26.0;
        s.spacing.slider_width = 130.0;
        s.spacing.slider_rail_height = 4.0;
        s.spacing.combo_width = 120.0;
        s.spacing.indent = 10.0;
        s.spacing.icon_width = 14.0;
        s.spacing.icon_width_inner = 8.0;
        s.spacing.icon_spacing = 6.0;
        s.spacing.window_margin = egui::Margin::same(18);
        s.spacing.menu_margin = egui::Margin::same(6);
        s.spacing.scroll = egui::style::ScrollStyle { bar_width: 8.0, floating_width: 3.0, floating_allocated_width: 8.0, ..egui::style::ScrollStyle::thin() };
    });
}

/// Small upper-case label that names a group of controls, with room above it to start a new group.
pub fn section_label(ui: &mut egui::Ui, text: &str) {
    ui.add_space(10.0);
    ui.label(RichText::new(text.to_uppercase()).family(semibold()).size(11.0).extra_letter_spacing(0.6).color(text_muted()));
    ui.add_space(1.0);
}

/// Title of a card or panel, semibold.
pub fn title(s: impl Into<String>) -> RichText {
    RichText::new(s).family(semibold()).size(14.0).color(text())
}

/// Helper text under a control: small and muted.
pub fn hint(s: impl Into<String>) -> RichText {
    RichText::new(s).small().color(text_muted())
}

/// A rounded card that groups related controls.
pub fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::new()
        .fill(card_bg())
        .stroke(Stroke::new(1.0, border_subtle()))
        .corner_radius(8.0)
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// The single most important action in a view.
pub fn primary_button(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_owned()).family(semibold()).color(ON_ACCENT)).fill(accent_fill()).stroke(Stroke::NONE).corner_radius(6.0)
}

/// A collapsible settings group with a chevron and a semibold title.
pub fn collapsing(text: impl Into<egui::WidgetText>) -> egui::CollapsingHeader {
    let text: egui::WidgetText = text.into();
    let text = match text {
        egui::WidgetText::Text(s) => egui::WidgetText::RichText(RichText::new(s).family(semibold()).color(text_dim()).into()),
        egui::WidgetText::RichText(r) => egui::WidgetText::RichText(std::sync::Arc::new((*r).clone().family(semibold()))),
        other => other,
    };
    egui::CollapsingHeader::new(text).icon(chevron)
}

/// Chevron that turns from › (closed) to ⌄ (open).
fn chevron(ui: &mut egui::Ui, openness: f32, resp: &egui::Response) {
    let c = resp.rect.center();
    let col = if resp.hovered() { text() } else { text_muted() };
    let a = openness * std::f32::consts::FRAC_PI_2;
    let rot = |x: f32, y: f32| c + egui::vec2(x * a.cos() - y * a.sin(), x * a.sin() + y * a.cos());
    let s = 3.2;
    ui.painter().line(vec![rot(-s * 0.5, -s), rot(s * 0.5, 0.0), rot(-s * 0.5, s)], Stroke::new(1.5, col));
}

/// A translucent floating panel over the 3D view.
pub fn floating() -> egui::Frame {
    egui::Frame::new()
        .fill(panel_bg())
        .stroke(Stroke::new(1.0, border_subtle()))
        .corner_radius(12.0)
        .inner_margin(egui::Margin::same(6))
        .shadow(egui::Shadow { offset: [0, 8], blur: 28, spread: 0, color: Color32::from_black_alpha(if is_light() { 36 } else { 120 }) })
}

/// Label of a control whose action needs Pro: the control stays where it is, with a lock badge.
pub fn pro(label: &str, locked: bool) -> String {
    if locked { format!("{label}  🔒 Pro") } else { label.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn light_and_dark_themes_switch_visuals_and_colours() {
        let ctx = egui::Context::default();
        apply(&ctx, true);
        assert!(is_light() && ctx.theme() == egui::Theme::Light && !ctx.global_style().visuals.dark_mode);
        let (lt, lw) = (text(), warn());
        apply(&ctx, false);
        assert!(!is_light() && ctx.theme() == egui::Theme::Dark && ctx.global_style().visuals.dark_mode);
        assert!(text().r() > 200 && lt.r() < 60, "light text on dark, dark text on light");
        assert!(lw.r() < warn().r(), "a darker warning colour on the light theme");
    }
}
