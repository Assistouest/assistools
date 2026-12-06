use eframe::egui::{self, Color32, FontFamily, FontId, Stroke, Visuals};

use super::icons;

pub const BACKGROUND: Color32 = Color32::from_rgb(250, 250, 250);
pub const SIDEBAR: Color32 = Color32::from_rgb(244, 244, 244);
pub const CARD: Color32 = Color32::from_rgb(255, 255, 255);
pub const BORDER: Color32 = Color32::from_rgb(224, 224, 224);
pub const TEXT: Color32 = Color32::from_rgb(30, 30, 30);
pub const NAVY: Color32 = Color32::from_rgb(24, 24, 24);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(92, 92, 92);
pub const MUTED: Color32 = Color32::from_rgb(132, 132, 132);
pub const ACCENT: Color32 = Color32::from_rgb(16, 16, 16);
pub const ACCENT_SOFT: Color32 = Color32::from_rgb(234, 234, 234);
pub const HOVER: Color32 = Color32::from_rgb(238, 238, 238);
pub const WARNING: Color32 = Color32::from_rgb(92, 92, 92);
pub const ALERT: Color32 = Color32::from_rgb(214, 112, 24);
pub const SUCCESS: Color32 = Color32::from_rgb(16, 124, 16);
pub const SUCCESS_SOFT: Color32 = Color32::from_rgb(241, 248, 241);
pub const SUCCESS_BORDER: Color32 = Color32::from_rgb(207, 230, 207);
pub const REPAIR: Color32 = Color32::from_rgb(70, 70, 70);
pub const LOG_BG: Color32 = Color32::from_rgb(248, 248, 248);
pub const LOG_TEXT: Color32 = Color32::from_rgb(62, 62, 62);

pub fn apply(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    if let Some(proportional) = fonts.families.get_mut(&FontFamily::Proportional) {
        proportional.retain(|name| name != "Ubuntu-Light");
        proportional.insert(0, "Ubuntu-Light".to_owned());
    }
    if let Some(monospace) = fonts.families.get_mut(&FontFamily::Monospace) {
        monospace.retain(|name| name != "Hack");
        monospace.insert(0, "Hack".to_owned());
    }
    icons::register(&mut fonts);
    ctx.set_fonts(fonts);

    let mut visuals = Visuals::light();
    visuals.override_text_color = Some(TEXT);
    visuals.window_fill = BACKGROUND;
    visuals.panel_fill = BACKGROUND;
    visuals.faint_bg_color = Color32::from_gray(242);
    visuals.extreme_bg_color = CARD;
    visuals.widgets.noninteractive.bg_fill = CARD;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_SECONDARY);
    visuals.widgets.inactive.bg_fill = CARD;
    visuals.widgets.hovered.bg_fill = HOVER;
    visuals.widgets.active.bg_fill = ACCENT;
    visuals.selection.bg_fill = ACCENT_SOFT;
    ctx.set_visuals(visuals);

    ctx.set_theme(egui::Theme::Light);
    ctx.style_mut_of(egui::Theme::Light, |style| {
        style.spacing.item_spacing = egui::vec2(8.0, 7.0);
        style.spacing.button_padding = egui::vec2(14.0, 9.0);
        style.interaction.selectable_labels = true;
        style.visuals.selection.bg_fill = ACCENT_SOFT;
        style
            .text_styles
            .insert(egui::TextStyle::Small, FontId::new(12.0, FontFamily::Proportional));
        style
            .text_styles
            .insert(egui::TextStyle::Body, FontId::new(14.0, FontFamily::Proportional));
        style
            .text_styles
            .insert(egui::TextStyle::Button, FontId::new(14.0, FontFamily::Proportional));
        style
            .text_styles
            .insert(egui::TextStyle::Heading, FontId::new(20.0, FontFamily::Proportional));
        style
            .text_styles
            .insert(egui::TextStyle::Monospace, FontId::new(12.0, FontFamily::Monospace));
    });
}
