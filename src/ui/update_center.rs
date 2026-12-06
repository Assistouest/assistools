use std::{collections::HashSet, time::SystemTime};

use eframe::egui::{self, Align, Layout, RichText, ScrollArea, Ui};

use crate::{
    logging::format_timestamp,
    maintenance::update_model::{UpdateItem, UpdateKind},
    ui::{icons, theme, widgets},
};

pub struct UpdatesResponse {
    pub refresh_requested: bool,
    pub run_requested: bool,
}

pub fn show(
    ui: &mut Ui,
    items: &[UpdateItem],
    selected_ids: &mut HashSet<String>,
    search: &mut String,
    busy: bool,
    can_start: bool,
    operation_message: &str,
    result_message: &str,
    last_checked: Option<SystemTime>,
) -> UpdatesResponse {
    let mut response = UpdatesResponse { refresh_requested: false, run_requested: false };
    let visible = items.iter().filter(|item| !item.is_unverifiable()).collect::<Vec<_>>();
    let selected = visible
        .iter()
        .filter(|item| item.can_update() && selected_ids.contains(&item.selection_key()))
        .count();
    let actionable = visible.iter().filter(|item| item.can_update()).count();

    ui.add_space(5.0);
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            widgets::selectable_rich_label(
                ui,
                "Mise à jour",
                RichText::new("Mise à jour").size(25.0).strong().color(theme::NAVY),
            );
            ui.add_space(2.0);
            selectable_wrapped_label(
                ui,
                "Logiciels installés et mises à jour proposées par WinGet.",
                RichText::new("Logiciels installés et mises à jour proposées par WinGet.")
                    .size(13.0)
                    .color(theme::TEXT_SECONDARY),
            );
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let label = if selected == 1 {
                "Mettre à jour la sélection".to_owned()
            } else {
                format!("Mettre à jour la sélection ({selected})")
            };
            if ui
                .add_enabled(
                    !busy && can_start && selected > 0,
                    egui::Button::new(RichText::new(label).strong().color(egui::Color32::WHITE))
                        .fill(theme::ACCENT)
                        .corner_radius(egui::CornerRadius::same(4))
                        .min_size(egui::vec2(210.0, 38.0)),
                )
                .clicked()
            {
                response.run_requested = true;
            }
            if ui
                .add_enabled(
                    !busy && can_start,
                    egui::Button::new("Rechercher les mises à jour")
                        .fill(theme::CARD)
                        .stroke(egui::Stroke::new(1.0, theme::BORDER))
                        .corner_radius(egui::CornerRadius::same(4))
                        .min_size(egui::vec2(190.0, 38.0)),
                )
                .clicked()
            {
                response.refresh_requested = true;
            }
        });
    });
    ui.add_space(10.0);

    ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        if busy {
            status_card(ui, operation_message, theme::TEXT_SECONDARY);
        } else if !result_message.is_empty() {
            status_card(ui, result_message, theme::TEXT_SECONDARY);
        } else if let Some(last_checked) = last_checked {
            status_card(ui, &format!("Dernière recherche : {}", format_timestamp(last_checked)), theme::MUTED);
        } else {
            status_card(ui, "Aucune recherche effectuée. WinGet comparera les logiciels installés avec la source winget.", theme::TEXT_SECONDARY);
        }
        ui.add_space(7.0);
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(search).hint_text("Nom ou ID WinGet").desired_width(300.0));
            widgets::selectable_rich_label(ui, format!("{selected} sélectionnée(s)"), RichText::new(format!("{selected} sélectionnée(s)")).small().color(theme::TEXT_SECONDARY));
            if !busy && selected > 0 && ui.small_button("Désélectionner").clicked() { selected_ids.clear(); }
        });
        ui.add_space(8.0);
        if visible.is_empty() {
            status_card(ui, "Aucune mise à jour disponible.", theme::TEXT_SECONDARY);
            return;
        }

        let pending = visible.iter().filter(|item| item.has_update()).count();
        ui.columns(3, |columns| {
            metric_card(&mut columns[0], "ENTRÉES", visible.len());
            metric_card(&mut columns[1], "MISES À JOUR", pending);
            metric_card(
                &mut columns[2],
                "À JOUR",
                visible.iter().filter(|item| item.is_comparable()).count(),
            );
        });
        ui.add_space(9.0);
        let matches = |item: &&&UpdateItem| {
            let term = search.trim().to_lowercase();
            term.is_empty()
                || item.name.to_lowercase().contains(&term)
                || item.id.to_lowercase().contains(&term)
                || item.provider.label().to_lowercase().contains(&term)
                || item.detail.as_deref().is_some_and(|value| value.to_lowercase().contains(&term))
        };
        let mut updates = visible.iter().filter(|item| item.has_update()).filter(matches).copied().collect::<Vec<_>>();
        sort_by_last_updated(&mut updates);
        egui::Frame::new().fill(theme::CARD).stroke(egui::Stroke::new(1.0, theme::BORDER)).corner_radius(egui::CornerRadius::same(6)).inner_margin(egui::Margin::symmetric(13, 10)).show(ui, |ui| {
            ui.horizontal(|ui| {
                widgets::selectable_rich_label(ui, format!("Mises à jour disponibles · {}", updates.len()), RichText::new(format!("Mises à jour disponibles · {}", updates.len())).size(15.0).strong().color(theme::TEXT));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add_enabled(!busy && can_start && actionable > 0, egui::Button::new("Tout sélectionner")).clicked() {
                        selected_ids.extend(updates.iter().filter(|item| item.can_update()).map(|item| item.selection_key()));
                    }
                });
            });
            ui.add_space(5.0);
            for item in updates { update_row(ui, item, selected_ids, busy); }
        });
        ui.add_space(7.0);
        let mut current = visible.iter().filter(|item| item.is_comparable()).filter(matches).copied().collect::<Vec<_>>();
        sort_by_last_updated(&mut current);
        current_updates_card(ui, &current);
    });
    response
}

pub fn show_loading_overlay(ctx: &egui::Context, status: &str) {
    egui::Modal::new(egui::Id::unique("updates-search-overlay"))
        .backdrop_color(egui::Color32::from_black_alpha(105))
        .frame(
            egui::Frame::new()
                .fill(theme::CARD)
                .stroke(egui::Stroke::new(1.0, theme::BORDER))
                .corner_radius(egui::CornerRadius::same(8))
                .inner_margin(egui::Margin::symmetric(24, 20)),
        )
        .show(ctx, |ui| {
            ui.set_min_width(300.0);
            ui.vertical_centered(|ui| {
                ui.spinner();
                ui.add_space(12.0);
                widgets::contextual_label(
                    ui,
                    RichText::new("Recherche des mises à jour").strong().color(theme::TEXT),
                );
                widgets::contextual_label(
                    ui,
                    RichText::new(if status.is_empty() {
                        "Interrogation des sources…"
                    } else {
                        status
                    })
                    .small()
                    .color(theme::TEXT_SECONDARY),
                );
            });
        });
}

fn update_row(ui: &mut Ui, item: &UpdateItem, selected_ids: &mut HashSet<String>, busy: bool) {
    egui::Frame::new()
        .fill(theme::LOG_BG)
        .corner_radius(egui::CornerRadius::same(4))
        .inner_margin(egui::Margin::symmetric(8, 7))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let key = item.selection_key();
                let mut selected = selected_ids.contains(&key);
                if ui
                    .add_enabled(!busy && item.can_update(), egui::Checkbox::new(&mut selected, ""))
                    .changed()
                {
                    if selected {
                        selected_ids.insert(key);
                    } else {
                        selected_ids.remove(&key);
                    }
                }
                ui.vertical(|ui| {
                    widgets::selectable_rich_label(
                        ui,
                        &item.name,
                        RichText::new(&item.name).strong().size(12.5).color(theme::TEXT),
                    );
                    let version = item.available_version.as_deref().unwrap_or("fournisseur");
                    let meta = format!(
                        "{} · {} → {} · Source : WinGet",
                        item.id, item.installed_version, version
                    );
                    ui.horizontal_wrapped(|ui| {
                        let secondary =
                            |text: &str| RichText::new(text).small().color(theme::TEXT_SECONDARY);
                        widgets::selectable_rich_label(ui, &meta, secondary(&item.id));
                        widgets::selectable_rich_label(ui, &meta, secondary("·"));
                        widgets::selectable_rich_label(
                            ui,
                            &meta,
                            secondary(&item.installed_version),
                        );
                        icons::show(ui, icons::Icon::ArrowRight, 13.0, theme::TEXT_SECONDARY);
                        widgets::selectable_rich_label(ui, &meta, secondary(version));
                        widgets::selectable_rich_label(ui, &meta, secondary("· Source : WinGet"));
                    });
                    if let Some(date) = item.last_updated {
                        let updated =
                            format!("Installée ou mise à jour le {}", date.format("%d/%m/%Y"));
                        widgets::selectable_rich_label(
                            ui,
                            &updated,
                            RichText::new(updated.as_str()).small().color(theme::MUTED),
                        );
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    kind_badge(ui, item.kind)
                });
            });
        });
    ui.add_space(4.0);
}

fn current_updates_card(ui: &mut Ui, items: &[&UpdateItem]) {
    if items.is_empty() {
        return;
    }

    egui::Frame::new()
        .fill(theme::CARD)
        .stroke(egui::Stroke::new(1.0, theme::BORDER))
        .corner_radius(egui::CornerRadius::same(7))
        .inner_margin(egui::Margin::symmetric(13, 11))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                icons::show(ui, icons::Icon::CheckCircle, 22.0, theme::SUCCESS);
                ui.vertical(|ui| {
                    widgets::selectable_rich_label(
                        ui,
                        "À jour",
                        RichText::new("À jour").size(15.0).strong().color(theme::TEXT),
                    );
                    let description = format!(
                        "{} logiciel(s) · la date la plus récente apparaît en premier",
                        items.len()
                    );
                    widgets::selectable_rich_label(
                        ui,
                        &description,
                        RichText::new(&description).small().color(theme::TEXT_SECONDARY),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    count_badge(ui, items.len());
                });
            });

            ui.add_space(9.0);
            ui.separator();
            ui.add_space(7.0);
            for item in items {
                current_row(ui, item);
                ui.add_space(6.0);
            }
        });
}

fn current_row(ui: &mut Ui, item: &UpdateItem) {
    egui::Frame::new()
        .fill(theme::SUCCESS_SOFT)
        .stroke(egui::Stroke::new(1.0, theme::SUCCESS_BORDER))
        .corner_radius(egui::CornerRadius::same(5))
        .inner_margin(egui::Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                icons::show(ui, icons::Icon::CheckCircle, 18.0, theme::SUCCESS);
                ui.add_space(3.0);
                ui.vertical(|ui| {
                    widgets::selectable_rich_label(
                        ui,
                        &item.name,
                        RichText::new(&item.name).size(12.5).strong().color(theme::TEXT),
                    );
                    let meta = format!(
                        "{} · {} · {}",
                        item.id,
                        item.installed_version,
                        item.provider.label()
                    );
                    selectable_wrapped_label(
                        ui,
                        &meta,
                        RichText::new(meta.as_str()).small().color(theme::TEXT_SECONDARY),
                    );
                    if let Some(date) = item.last_updated {
                        ui.horizontal(|ui| {
                            icons::show(ui, icons::Icon::Clock, 12.0, theme::MUTED);
                            let updated =
                                format!("Installée ou mise à jour le {}", date.format("%d/%m/%Y"));
                            selectable_wrapped_label(
                                ui,
                                &updated,
                                RichText::new(updated.as_str()).small().color(theme::MUTED),
                            );
                        });
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    current_status_badge(ui);
                });
            });
        });
}

fn count_badge(ui: &mut Ui, count: usize) {
    egui::Frame::new()
        .fill(theme::SUCCESS_SOFT)
        .stroke(egui::Stroke::new(1.0, theme::SUCCESS_BORDER))
        .corner_radius(egui::CornerRadius::same(12))
        .inner_margin(egui::Margin::symmetric(9, 4))
        .show(ui, |ui| {
            widgets::contextual_label(
                ui,
                RichText::new(count.to_string()).small().strong().color(theme::SUCCESS),
            );
        });
}

fn current_status_badge(ui: &mut Ui) {
    egui::Frame::new()
        .fill(theme::CARD)
        .stroke(egui::Stroke::new(1.0, theme::SUCCESS_BORDER))
        .corner_radius(egui::CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(8, 4))
        .show(ui, |ui| {
            widgets::contextual_label(
                ui,
                RichText::new("À JOUR").size(9.5).strong().color(theme::SUCCESS),
            );
        });
}

fn sort_by_last_updated(items: &mut [&UpdateItem]) {
    items.sort_by(|left, right| {
        right
            .last_updated
            .cmp(&left.last_updated)
            .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
    });
}

fn status_card(ui: &mut Ui, text: &str, color: egui::Color32) {
    egui::Frame::new()
        .fill(theme::CARD)
        .stroke(egui::Stroke::new(1.0, theme::BORDER))
        .corner_radius(egui::CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(12, 9))
        .show(ui, |ui| {
            selectable_wrapped_label(ui, text, RichText::new(text).color(color).size(12.5));
        });
}

fn selectable_wrapped_label(ui: &mut Ui, text: &str, rich_text: RichText) {
    let response = ui.add(egui::Label::new(rich_text).selectable(true).wrap());
    widgets::with_text_context_menu(&response, text);
}

fn metric_card(ui: &mut Ui, title: &str, value: usize) {
    egui::Frame::new()
        .fill(theme::CARD)
        .stroke(egui::Stroke::new(1.0, theme::BORDER))
        .corner_radius(egui::CornerRadius::same(5))
        .inner_margin(egui::Margin::symmetric(11, 8))
        .show(ui, |ui| {
            ui.set_min_height(50.0);
            widgets::selectable_rich_label(
                ui,
                title,
                RichText::new(title).size(9.5).strong().color(theme::MUTED),
            );
            widgets::selectable_rich_label(
                ui,
                value.to_string(),
                RichText::new(value.to_string()).size(19.0).strong().color(theme::TEXT),
            );
        });
}

fn kind_badge(ui: &mut Ui, kind: UpdateKind) {
    let (label, color) = match kind {
        UpdateKind::Major => (kind.label(), theme::ALERT),
        UpdateKind::Minor => (kind.label(), theme::TEXT),
        UpdateKind::Patch => (kind.label(), theme::TEXT_SECONDARY),
        UpdateKind::Other | UpdateKind::Unknown => (kind.label(), theme::MUTED),
    };
    egui::Frame::new()
        .fill(theme::ACCENT_SOFT)
        .corner_radius(egui::CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(8, 4))
        .show(ui, |ui| {
            widgets::selectable_rich_label(ui, label, RichText::new(label).size(10.5).color(color));
        });
}
