use std::collections::VecDeque;
use std::path::Path;

use eframe::egui::{self, FontFamily, FontId, RichText, ScrollArea, Ui};

use crate::{logging::format_timestamp, models::LogEntry, ui::widgets};

pub struct LogsResponse {
    pub copy_requested: bool,
    pub export_requested: bool,
    pub clear_requested: bool,
}

pub fn show_full(
    ui: &mut Ui,
    entries: &VecDeque<LogEntry>,
    auto_scroll: &mut bool,
    log_path: Option<&Path>,
) -> LogsResponse {
    ui.add_space(18.0);
    show_with_height(ui, entries, auto_scroll, log_path, ui.available_height() - 88.0)
}

fn show_with_height(
    ui: &mut Ui,
    entries: &VecDeque<LogEntry>,
    auto_scroll: &mut bool,
    log_path: Option<&Path>,
    max_height: f32,
) -> LogsResponse {
    let mut response =
        LogsResponse { copy_requested: false, export_requested: false, clear_requested: false };
    ui.horizontal(|ui| {
        widgets::selectable_rich_label(
            ui,
            "Journal d'exécution",
            RichText::new("Journal d'exécution").size(24.0).strong().color(crate::ui::theme::TEXT),
        );
        let count_label = format!("{} événements", entries.len());
        widgets::selectable_rich_label(
            ui,
            count_label.clone(),
            RichText::new(format!("{} événements", entries.len()))
                .small()
                .color(crate::ui::theme::MUTED),
        );
        let auto_scroll_response = ui.checkbox(auto_scroll, "Défilement automatique");
        widgets::with_text_context_menu(&auto_scroll_response, "Défilement automatique");
        if ui.button("Copier").clicked() {
            response.copy_requested = true;
        }
        if ui.button("Exporter").clicked() {
            response.export_requested = true;
        }
        if ui.button("Vider").clicked() {
            response.clear_requested = true;
        }
    });
    ui.add_space(3.0);
    ui.horizontal(|ui| {
        widgets::selectable_rich_label(
            ui,
            "Fichier journal",
            RichText::new("Fichier journal").small().weak(),
        );
        let log_path_text = log_path
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "Indisponible".to_owned());
        widgets::selectable_rich_label(
            ui,
            log_path_text.clone(),
            RichText::new(log_path_text).small().color(crate::ui::theme::TEXT_SECONDARY),
        );
    });
    ui.add_space(8.0);

    egui::Frame::new()
        .fill(crate::ui::theme::LOG_BG)
        .stroke(egui::Stroke::new(1.0, crate::ui::theme::BORDER))
        .corner_radius(egui::CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(10, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ScrollArea::vertical()
                .max_height(max_height.max(120.0))
                .stick_to_bottom(*auto_scroll)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let start = entries.len().saturating_sub(400);
                    if entries.is_empty() {
                        widgets::selectable_rich_label(
                            ui,
                            "Aucun événement enregistré.",
                            RichText::new("Aucun événement enregistré.")
                                .color(crate::ui::theme::MUTED)
                                .font(FontId::new(12.0, FontFamily::Monospace)),
                        );
                    }
                    for entry in entries.iter().skip(start) {
                        let color = match entry.level {
                            crate::models::LogLevel::Info => crate::ui::theme::LOG_TEXT,
                            crate::models::LogLevel::Success => crate::ui::theme::SUCCESS,
                            crate::models::LogLevel::Warning => crate::ui::theme::ALERT,
                            crate::models::LogLevel::Error => egui::Color32::from_rgb(180, 35, 24),
                        };
                        let line = format!(
                            "{}  [{:>5}] {:>7}  {}",
                            format_timestamp(entry.timestamp),
                            entry.level.label(),
                            entry.source.label(),
                            entry.message
                        );
                        widgets::selectable_rich_label(
                            ui,
                            line.clone(),
                            RichText::new(format!("{}", line))
                                .color(color)
                                .font(FontId::new(12.0, FontFamily::Monospace)),
                        );
                    }
                });
        });
    response
}
