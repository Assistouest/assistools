use std::collections::HashSet;

use eframe::egui::{self, Align, Layout, RichText, ScrollArea, Ui};

use crate::{
    maintenance::debloat::{APP_CATALOG, DebloatApp, DebloatConfirmation, InstalledDebloatApp},
    ui::{theme, widgets},
};

#[derive(Default)]
pub struct DebloatResponse {
    pub refresh_requested: bool,
    pub selection_changed: bool,
    pub confirmation_requested: Option<DebloatConfirmation>,
    pub confirmed: Option<DebloatConfirmation>,
    pub cancel_confirmation: bool,
}

pub fn show(
    ui: &mut Ui,
    packages: &[InstalledDebloatApp],
    inventory_loaded: bool,
    scan_pending: bool,
    selected_ids: &mut HashSet<String>,
    search: &mut String,
    busy: bool,
    can_start: bool,
    error: Option<&str>,
    confirmation: Option<DebloatConfirmation>,
) -> DebloatResponse {
    let mut response = DebloatResponse::default();
    let removable_count = APP_CATALOG.iter().filter(|app| app.can_remove(packages)).count();
    let selected_count = APP_CATALOG
        .iter()
        .filter(|app| app.can_remove(packages) && selected_ids.contains(app.id))
        .count();

    ui.add_space(5.0);
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            widgets::selectable_rich_label(
                ui,
                "Debloat",
                RichText::new("Debloat").size(25.0).strong().color(theme::NAVY),
            );
            ui.add_space(2.0);
            widgets::selectable_rich_label(
                ui,
                "Supprimer les applications préinstallées",
                RichText::new("Supprimer les applications préinstallées")
                    .size(13.0)
                    .color(theme::TEXT_SECONDARY),
            );
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .add_enabled(
                    !busy && can_start,
                    egui::Button::new("Réenregistrer les apps UWP")
                        .fill(theme::ACCENT_SOFT)
                        .stroke(egui::Stroke::new(1.0, theme::BORDER))
                        .corner_radius(egui::CornerRadius::same(4))
                        .min_size(egui::vec2(190.0, 38.0)),
                )
                .clicked()
            {
                response.confirmation_requested = Some(DebloatConfirmation::Repair);
            }
            ui.add_space(6.0);
            if ui
                .add_enabled(
                    !busy && can_start && selected_count > 0,
                    egui::Button::new(
                        RichText::new(format!("Désinstaller la sélection ({selected_count})"))
                            .strong()
                            .color(egui::Color32::WHITE),
                    )
                    .fill(theme::ALERT)
                    .corner_radius(egui::CornerRadius::same(4))
                    .min_size(egui::vec2(220.0, 38.0)),
                )
                .clicked()
            {
                response.confirmation_requested = Some(DebloatConfirmation::Remove);
            }
        });
    });
    ui.add_space(10.0);

    ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        if let Some(error) = error {
            status_card(ui, error, theme::ALERT);
        } else if scan_pending {
            status_card(ui, "L’analyse démarrera après l’opération en cours.", theme::TEXT_SECONDARY);
        } else if !inventory_loaded {
            status_card(
                ui,
                "Aucune détection effectuée. Analysez les paquets Appx pour afficher les applications présentes.",
                theme::TEXT_SECONDARY,
            );
        }
        ui.add_space(7.0);
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(search)
                    .hint_text("Rechercher une application ou un paquet")
                    .desired_width(300.0),
            );
            if ui.add_enabled(!busy && can_start, egui::Button::new("Analyser les applications")).clicked() {
                response.refresh_requested = true;
            }
            if !busy && removable_count > 0 && ui.button("Tout sélectionner").on_hover_text("Inclut toutes les applications détectées, y compris Photos et Caméra.").clicked() {
                for app in APP_CATALOG.iter().filter(|app| app.can_remove(packages)) {
                    selected_ids.insert(app.id.to_owned());
                }
                response.selection_changed = true;
            }
            if !busy && selected_count > 0 && ui.small_button("Désélectionner").clicked() {
                selected_ids.clear();
                response.selection_changed = true;
            }
        });
        ui.add_space(7.0);

        widgets::card_frame().show(ui, |ui| {
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    widgets::selectable_rich_label(
                        ui,
                        "Applications reconnues",
                        RichText::new("Applications reconnues").size(15.0).strong().color(theme::TEXT),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        widgets::selectable_rich_label(
                            ui,
                            format!("{selected_count} sélectionnée(s) / {removable_count} supprimable(s)"),
                            RichText::new(format!("{selected_count} sélectionnée(s) / {removable_count} supprimable(s)"))
                                .small()
                                .color(theme::TEXT_SECONDARY),
                        );
                    });
                });
                ui.add_space(6.0);

                let query = search.trim().to_lowercase();
                let mut visible = APP_CATALOG
                    .iter()
                    .filter(|app| {
                        !app.installed_packages(packages).is_empty()
                            && (query.is_empty()
                                || app.name.to_lowercase().contains(&query)
                                || app.category.to_lowercase().contains(&query)
                                || app.description.to_lowercase().contains(&query)
                                || app.package_names.iter().any(|name| name.to_lowercase().contains(&query))
                                || app.installed_packages(packages).iter().any(|package| {
                                package.name.to_lowercase().contains(&query)
                                    || package.version.to_lowercase().contains(&query)
                                }))
                    })
                    .collect::<Vec<_>>();
                visible.sort_by(|left, right| {
                    left.category
                        .cmp(right.category)
                        .then_with(|| left.name.cmp(right.name))
                });

                if visible.is_empty() {
                    widgets::selectable_rich_label(
                        ui,
                        "Aucune application installée ne correspond à la recherche.",
                        RichText::new("Aucune application installée ne correspond à la recherche.")
                            .color(theme::TEXT_SECONDARY),
                    );
                }
                let mut previous_category = None;
                for app in visible {
                    if previous_category != Some(app.category) {
                        previous_category = Some(app.category);
                        ui.add_space(5.0);
                        widgets::selectable_rich_label(
                            ui,
                            app.category,
                            RichText::new(app.category).size(10.0).strong().color(theme::MUTED),
                        );
                    }
                    show_app_row(ui, app, packages, selected_ids, busy, &mut response);
                }
            });
        });
        ui.add_space(8.0);

    });

    if let Some(confirmation) = confirmation {
        let mut answer = None;
        egui::Modal::new(egui::Id::unique("debloat-confirmation"))
            .backdrop_color(egui::Color32::from_black_alpha(92))
            .frame(
                egui::Frame::new()
                    .fill(theme::CARD)
                    .stroke(egui::Stroke::new(1.0, theme::BORDER))
                    .corner_radius(egui::CornerRadius::same(8))
                    .inner_margin(egui::Margin::symmetric(24, 20)),
            )
            .show(ui.ctx(), |ui| {
                ui.set_min_width(420.0);
                let (title, detail, action_label, action_color) = match confirmation {
                    DebloatConfirmation::Remove => (
                        "Confirmer la désinstallation",
                        format!(
                            "Désinstaller {selected_count} application(s) UWP sélectionnée(s) ? Les paquets Appx seront retirés pour tous les comptes actuels. Le bouton de réparation ne réinstalle pas les applications complètement supprimées."
                        ),
                        "Désinstaller",
                        theme::ALERT,
                    ),
                    DebloatConfirmation::Repair => (
                        "Réenregistrer les applications",
                        "Cette opération lance la commande de réparation sur les paquets Appx présents pour tous les comptes. Elle peut prendre plusieurs minutes.".to_owned(),
                        "Réenregistrer",
                        theme::ACCENT,
                    ),
                };
                widgets::selectable_rich_label(
                    ui,
                    title,
                    RichText::new(title).size(18.0).strong().color(theme::TEXT),
                );
                ui.add_space(9.0);
                widgets::selectable_rich_label(
                    ui,
                    detail.clone(),
                    RichText::new(detail).color(theme::TEXT_SECONDARY),
                );
                ui.add_space(15.0);
                ui.horizontal(|ui| {
                    if ui.button("Retour").clicked() {
                        answer = Some(None);
                    }
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(action_label).strong().color(egui::Color32::WHITE),
                            )
                            .fill(action_color),
                        )
                        .clicked()
                    {
                        answer = Some(Some(confirmation));
                    }
                });
            });
        if let Some(answer) = answer {
            match answer {
                Some(confirmed) => response.confirmed = Some(confirmed),
                None => response.cancel_confirmation = true,
            }
        }
    }

    response
}

pub fn show_loading_overlay(ctx: &egui::Context) {
    egui::Modal::new(egui::Id::unique("debloat-scan-overlay"))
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
                ui.add(egui::Spinner::new().size(28.0));
                ui.add_space(12.0);
                widgets::contextual_label(
                    ui,
                    RichText::new("Analyse des applications installées…")
                        .strong()
                        .color(theme::TEXT),
                );
            });
        });
}

fn show_app_row(
    ui: &mut Ui,
    app: &DebloatApp,
    packages: &[InstalledDebloatApp],
    selected_ids: &mut HashSet<String>,
    busy: bool,
    response: &mut DebloatResponse,
) {
    let matches = app.installed_packages(packages);
    let can_remove = app.can_remove(packages);
    let selected = selected_ids.contains(app.id);
    let status = if matches.is_empty() {
        ("Absente", theme::MUTED)
    } else if matches.iter().any(|package| package.non_removable || package.framework) {
        ("Protégée", theme::WARNING)
    } else {
        ("Installée", theme::SUCCESS)
    };
    let package_summary = matches
        .iter()
        .map(|package| format!("{} · {}", package.name, package.version))
        .collect::<Vec<_>>()
        .join("   ");

    egui::Frame::new()
        .fill(if selected { theme::SUCCESS_SOFT } else { theme::CARD })
        .corner_radius(egui::CornerRadius::same(4))
        .inner_margin(egui::Margin::symmetric(5, 3))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let mut checked = selected;
                if ui
                    .add_enabled(!busy && can_remove, egui::Checkbox::without_text(&mut checked))
                    .changed()
                {
                    if checked {
                        selected_ids.insert(app.id.to_owned());
                    } else {
                        selected_ids.remove(app.id);
                    }
                    response.selection_changed = true;
                }
                ui.vertical(|ui| {
                    widgets::selectable_rich_label(
                        ui,
                        app.name,
                        RichText::new(app.name).size(13.0).strong().color(if can_remove {
                            theme::TEXT
                        } else {
                            theme::MUTED
                        }),
                    );
                    widgets::selectable_rich_label(
                        ui,
                        app.description,
                        RichText::new(app.description).small().color(theme::TEXT_SECONDARY),
                    );
                    if !package_summary.is_empty() {
                        widgets::selectable_rich_label(
                            ui,
                            package_summary.clone(),
                            RichText::new(package_summary.clone()).size(10.0).color(theme::MUTED),
                        );
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    widgets::selectable_rich_label(
                        ui,
                        status.0,
                        RichText::new(status.0).small().strong().color(status.1),
                    );
                });
            });
        });
}

fn status_card(ui: &mut Ui, message: &str, color: egui::Color32) {
    egui::Frame::new()
        .fill(theme::CARD)
        .stroke(egui::Stroke::new(1.0, theme::BORDER))
        .corner_radius(egui::CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                widgets::selectable_rich_label(
                    ui,
                    message,
                    RichText::new(message).color(color).size(12.5),
                );
            });
        });
}
