use eframe::egui::{self, Align, Color32, RichText, ScrollArea, Ui};

use crate::{
    maintenance::cleanup_page::{
        CleanupCatalog, CleanupPageAction, CleanupRule, CleanupRunReport, CleanupSection,
    },
    ui::{icons, theme, widgets},
};

pub struct CleanupResponse {
    pub analyze_requested: bool,
    pub cancel_requested: bool,
    pub run_requested: bool,
    pub confirmation_requested: bool,
    pub cancel_confirmation: bool,
    pub select_recommended: bool,
    pub deselect_all: bool,
    pub selection_changed: bool,
    pub analysis_required: bool,
    pub changed_rule: Option<String>,
}

#[allow(clippy::too_many_arguments)]
pub fn show(
    ui: &mut Ui,
    catalog: &mut CleanupCatalog,
    state_running: bool,
    analysis_running: bool,
    run_running: bool,
    status: &str,
    error: Option<&str>,
    run_report: Option<&CleanupRunReport>,
    confirmation_open: bool,
) -> CleanupResponse {
    let mut response = CleanupResponse {
        analyze_requested: false,
        cancel_requested: false,
        run_requested: false,
        confirmation_requested: false,
        cancel_confirmation: false,
        select_recommended: false,
        deselect_all: false,
        selection_changed: false,
        analysis_required: false,
        changed_rule: None,
    };

    let selection_confirmation_open = catalog.has_pending_selection_confirmation();
    let controls_disabled = state_running
        || analysis_running
        || run_running
        || confirmation_open
        || selection_confirmation_open;
    let selected_limit_exceeded = catalog.selected_candidates_truncated();
    let has_selection = catalog.selected_rule_count() > 0;
    let action_label = if catalog.analysis_complete {
        "Nettoyer la sélection"
    } else if has_selection {
        "Analyser la sélection"
    } else {
        "Sélectionnez des éléments"
    };
    let can_analyze = has_selection && !controls_disabled;
    let can_clean = catalog.analysis_complete
        && has_selection
        && !selected_limit_exceeded
        && !controls_disabled;

    ui.add_space(8.0);
    ui.horizontal(|ui| {
        icons::show(ui, icons::Icon::Broom, 26.0, theme::TEXT);
        ui.vertical(|ui| {
            widgets::selectable_rich_label(
                ui,
                "Nettoyage",
                RichText::new("Nettoyage").size(26.0).strong().color(theme::NAVY),
            );
            widgets::selectable_rich_label(
                ui,
                "Analysez, sélectionnez des opérations précises et vérifiez leur impact.",
                RichText::new(
                    "Analysez, sélectionnez des opérations précises et vérifiez leur impact.",
                )
                .size(13.0)
                .color(theme::TEXT_SECONDARY),
            );
        });
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            let action_enabled = if catalog.analysis_complete { can_clean } else { can_analyze };
            if ui
                .add_enabled(
                    action_enabled,
                    egui::Button::new(RichText::new(action_label).strong().color(Color32::WHITE))
                        .fill(theme::ACCENT)
                        .corner_radius(egui::CornerRadius::same(4)),
                )
                .clicked()
            {
                if catalog.analysis_complete {
                    if catalog.has_unconfirmed_sensitive_selection() {
                        response.confirmation_requested = true;
                    } else {
                        response.run_requested = true;
                    }
                } else {
                    response.analyze_requested = true;
                }
            }
            if analysis_running && ui.button("Annuler l'analyse").clicked() {
                response.cancel_requested = true;
            }
            if catalog.analysis_complete {
                if let Some(bytes) = catalog.selected_bytes() {
                    widgets::contextual_label(
                        ui,
                        RichText::new(format!("≈ {} récupérables", format_bytes(bytes)))
                            .small()
                            .color(theme::TEXT_SECONDARY),
                    );
                }
            }
        });
    });
    if analysis_running || run_running || !status.is_empty() {
        ui.add_space(5.0);
        ui.horizontal(|ui| {
            if analysis_running || run_running {
                ui.spinner();
            }
            widgets::contextual_label(
                ui,
                RichText::new(status).small().color(theme::TEXT_SECONDARY),
            );
        });
    }
    if analysis_running || run_running {
        ui.add(egui::ProgressBar::new(catalog.analysis_progress.clamp(0.0, 1.0)).show_percentage());
    }
    if let Some(error) = error {
        ui.add_space(4.0);
        widgets::contextual_label(ui, RichText::new(error).small().color(theme::ALERT));
    }
    if catalog.analysis_complete && selected_limit_exceeded {
        widgets::contextual_label(
            ui,
            RichText::new(
                "La sélection dépasse la limite mémoire sûre; réduisez-la puis relancez l'analyse.",
            )
            .small()
            .strong()
            .color(theme::WARNING),
        );
    }
    if catalog.analysis_complete && catalog.selected_browser_candidates_truncated() {
        widgets::contextual_label(
            ui,
            RichText::new("Estimation partielle pour certains navigateurs ; les fichiers seront nettoyés par lots.")
                .small()
                .color(theme::TEXT_SECONDARY),
        );
    }

    if catalog.analysis_complete
        && catalog.browser_profiles.iter().any(|profile| {
            profile.selected
                && catalog.rules.iter().any(|rule| {
                    rule.group_id.as_deref() == Some(profile.id.as_str())
                        && rule.selected
                        && rule.is_available()
                })
        })
    {
        ui.add_space(4.0);
        widgets::contextual_label(
            ui,
            RichText::new("Le nettoyage ferme de force les navigateurs sélectionnés. Enregistrez votre travail avant de continuer.")
                .small()
                .color(theme::TEXT_SECONDARY),
        );
    }

    if let Some(report) = run_report {
        ui.add_space(7.0);
        show_run_report(ui, report);
    }
    ui.add_space(8.0);

    ScrollArea::vertical().id_salt("cleanup-page-sections").auto_shrink([false, false]).show(
        ui,
        |ui| {
            for section in CleanupSection::ALL {
                show_section(ui, catalog, section, &mut response, controls_disabled);
                ui.add_space(5.0);
            }
        },
    );

    if selection_confirmation_open {
        let warning = catalog.pending_selection_warning();
        egui::Window::new("Confirmer la sélection")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ui.ctx(), |ui| {
                ui.set_max_width(440.0);
                widgets::contextual_label(ui, "Confirmer les opérations sensibles sélectionnées ?");
                ui.add_space(6.0);
                if let Some((name, warning)) = &warning {
                    widgets::contextual_label(ui, RichText::new(name).small().strong());
                    ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                        widgets::contextual_label(
                            ui,
                            RichText::new(warning).small().color(theme::WARNING),
                        );
                    });
                }
                ui.horizontal(|ui| {
                    if ui.button("Non").clicked() {
                        catalog.confirm_pending_selection(false);
                    }
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Oui, sélectionner").strong().color(Color32::WHITE),
                            )
                            .fill(theme::ALERT),
                        )
                        .clicked()
                    {
                        response.selection_changed |= catalog.confirm_pending_selection(true);
                    }
                });
            });
    }

    if confirmation_open {
        egui::Window::new("Confirmer le nettoyage")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ui.ctx(), |ui| {
                ui.set_max_width(440.0);
                widgets::contextual_label(
                    ui,
                    "Certaines opérations peuvent supprimer définitivement des données personnelles ou empêcher de revenir à une ancienne installation Windows.",
                );
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button("Retour").clicked() {
                        response.cancel_confirmation = true;
                    }
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Confirmer et nettoyer")
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(theme::ALERT),
                        )
                        .clicked()
                    {
                        response.run_requested = true;
                    }
                });
            });
    }
    response
}

fn show_section(
    ui: &mut Ui,
    catalog: &mut CleanupCatalog,
    section: CleanupSection,
    response: &mut CleanupResponse,
    disabled: bool,
) {
    let (available, selected, bytes) = if section == CleanupSection::Browsers {
        let profiles = catalog
            .browser_profiles
            .iter()
            .filter(|profile| catalog.browser_profile_available_rule_count(&profile.id) > 0)
            .collect::<Vec<_>>();
        let selected_rules = catalog.rules.iter().filter(|rule| {
            rule.section == section
                && rule.selected
                && rule.is_available()
                && rule.group_id.as_ref().is_some_and(|id| {
                    catalog
                        .browser_profiles
                        .iter()
                        .any(|profile| profile.id == *id && profile.selected)
                })
        });
        (
            profiles.len(),
            profiles.iter().filter(|profile| profile.selected).count(),
            sum_estimated_bytes(selected_rules),
        )
    } else {
        let rules = catalog.rules.iter().filter(|rule| rule.section == section).collect::<Vec<_>>();
        (
            rules.iter().filter(|rule| rule.is_available()).count(),
            rules.iter().filter(|rule| rule.selected && rule.is_available()).count(),
            sum_estimated_bytes(
                rules.iter().copied().filter(|rule| rule.selected && rule.is_available()),
            ),
        )
    };
    let mut all_selected = available > 0 && selected == available;
    let mixed = selected > 0 && selected < available;
    let id = ui.make_persistent_id(("cleanup-section", section as u8));
    let collapsing = egui::collapsing_header::CollapsingState::load_with_default_open(
        ui.ctx(),
        id,
        section == CleanupSection::Browsers,
    );
    let mut section_change = None;
    widgets::card_frame().show(ui, |ui| {
        let header = collapsing.show_header(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 7.0;
            icons::show(ui, section_icon(section), 18.0, theme::TEXT_SECONDARY);
            let checkbox = ui.add_enabled(
                !disabled && available > 0,
                egui::Checkbox::without_text(&mut all_selected).indeterminate(mixed),
            );
            if checkbox.changed() {
                section_change = Some(all_selected);
            }
            widgets::contextual_label(
                ui,
                RichText::new(section.title()).strong().color(theme::NAVY),
            );
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                let volume = bytes
                    .map(|bytes| format!("≈ {}", format_bytes(bytes)))
                    .unwrap_or_else(|| "≈ —".to_owned());
                widgets::contextual_label(
                    ui,
                    RichText::new(volume).small().color(theme::TEXT_SECONDARY),
                );
            });
        });
        header.body_unindented(|ui| {
            if section == CleanupSection::Browsers {
                show_browser_profiles(ui, catalog, response, disabled);
            }
            let indexes = catalog
                .rules
                .iter()
                .enumerate()
                .filter_map(|(index, rule)| {
                    (rule.section == section && rule.group_id.is_none()).then_some(index)
                })
                .collect::<Vec<_>>();
            for index in indexes {
                show_rule(ui, catalog, index, response, disabled);
            }
        });
    });
    if let Some(selected) = section_change {
        response.selection_changed |= catalog.set_section(section, selected);
    }
}

fn show_browser_profiles(
    ui: &mut Ui,
    catalog: &mut CleanupCatalog,
    response: &mut CleanupResponse,
    disabled: bool,
) {
    if catalog.browser_profiles.is_empty() {
        widgets::contextual_label(
            ui,
            RichText::new("Aucun profil détecté dans les emplacements standards.")
                .small()
                .color(theme::MUTED),
        );
        return;
    }
    let profile_ids = catalog
        .browser_profiles
        .iter()
        .filter(|profile| catalog.browser_profile_available_rule_count(&profile.id) > 0)
        .map(|profile| profile.id.clone())
        .collect::<Vec<_>>();
    if profile_ids.is_empty() {
        widgets::contextual_label(
            ui,
            RichText::new("Aucun profil ne contient actuellement d’élément nettoyable.")
                .small()
                .color(theme::MUTED),
        );
        return;
    }
    let analysis_complete = catalog.analysis_complete;
    for (index, id) in profile_ids.iter().enumerate() {
        let Some(profile_index) =
            catalog.browser_profiles.iter().position(|profile| profile.id == *id)
        else {
            continue;
        };
        ui.add_space(1.0);
        show_profile(ui, catalog, profile_index, response, disabled, index, analysis_complete);
    }
}

fn show_profile(
    ui: &mut Ui,
    catalog: &mut CleanupCatalog,
    profile_index: usize,
    response: &mut CleanupResponse,
    disabled: bool,
    index: usize,
    analysis_complete: bool,
) {
    let (profile_id, browser, profile_name, was_selected, available) = {
        let profile = &catalog.browser_profiles[profile_index];
        (
            profile.id.clone(),
            profile.browser.clone(),
            format!("{} · {}", profile.browser, profile.profile_name),
            profile.selected,
            catalog.browser_profile_available_rule_count(&profile.id),
        )
    };
    let mut checked = was_selected;
    let id = ui.make_persistent_id(("browser-profile", index));
    let collapsing =
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false);
    let mut new_value = None;
    let header = collapsing.show_header(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        let checkbox =
            ui.add_enabled(!disabled && available > 0, egui::Checkbox::without_text(&mut checked));
        if checkbox.changed() {
            new_value = Some(checked);
        }
        icons::show_browser(ui, &browser, 15.0);
        widgets::contextual_label(
            ui,
            RichText::new(profile_name).size(11.5).strong().color(theme::TEXT),
        );
    });
    header.body_unindented(|ui| {
        let indexes = catalog
            .rules
            .iter()
            .enumerate()
            .filter_map(|(index, rule)| {
                (rule.group_id.as_deref() == Some(profile_id.as_str())).then_some(index)
            })
            .collect::<Vec<_>>();
        for rule_index in indexes {
            show_rule(ui, catalog, rule_index, response, disabled);
        }
    });
    if let Some(value) = new_value {
        let changed = catalog.set_profile_selected(&profile_id, value);
        response.selection_changed |= changed;
        response.analysis_required |= changed && value && !was_selected && analysis_complete;
    }
}

fn show_rule(
    ui: &mut Ui,
    catalog: &mut CleanupCatalog,
    index: usize,
    response: &mut CleanupResponse,
    disabled: bool,
) {
    let mut requested_selection = None;
    let analysis_complete = catalog.analysis_complete;
    {
        let rule = &mut catalog.rules[index];
        let rule_id = rule.id.clone();
        ui.push_id(rule_id, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                ui.add_space(12.0);
                let mut selected = rule.selected;
                let checkbox = ui.add_enabled(
                    !disabled && rule.is_available(),
                    egui::Checkbox::without_text(&mut selected),
                );
                if checkbox.changed() {
                    requested_selection = Some(selected);
                }
                widgets::contextual_label(
                    ui,
                    RichText::new(&rule.name).size(11.0).color(if rule.is_available() {
                        theme::TEXT
                    } else {
                        theme::MUTED
                    }),
                );
                if let Some(bytes) = rule.analysis.bytes_recoverable {
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        widgets::contextual_label(
                            ui,
                            RichText::new(format!("≈ {}", format_bytes(bytes)))
                                .size(9.5)
                                .color(theme::TEXT_SECONDARY),
                        );
                    });
                } else if analysis_complete
                    && rule.selected
                    && matches!(
                        rule.action,
                        CleanupPageAction::FileHistoryVersions
                            | CleanupPageAction::CleanmgrHandler { .. }
                    )
                {
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        let label = widgets::contextual_label(
                            ui,
                            RichText::new("estimation indisponible")
                                .size(9.5)
                                .color(theme::TEXT_SECONDARY),
                        );
                        if !rule.analysis.warnings.is_empty() {
                            label.on_hover_text(rule.analysis.warnings.join("\n"));
                        }
                    });
                }
            });
        });
    }
    if let Some(selected) = requested_selection {
        let rule_id = catalog.rules[index].id.clone();
        if catalog.request_rule_selection(&rule_id, selected) {
            response.selection_changed = true;
            response.changed_rule = Some(rule_id);
        }
    }
}

fn sum_estimated_bytes<'a>(rules: impl Iterator<Item = &'a CleanupRule>) -> Option<u64> {
    let mut total = 0u64;
    let mut found = false;
    for rule in rules {
        if let Some(bytes) = rule.analysis.bytes_recoverable {
            total = total.saturating_add(bytes);
            found = true;
        }
    }
    found.then_some(total)
}

fn section_icon(section: CleanupSection) -> icons::Icon {
    match section {
        CleanupSection::WindowsNativeCleanup | CleanupSection::Browsers => icons::Icon::HardDrive,
    }
}

fn show_run_report(ui: &mut Ui, report: &CleanupRunReport) {
    widgets::card_frame().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            widgets::contextual_label(
                ui,
                RichText::new("Dernier nettoyage").strong().color(theme::NAVY),
            );
            let amount = if report.unmeasured_operations > 0 && report.bytes_logical_deleted == 0 {
                "Quantité libérée indisponible".to_owned()
            } else if report.unmeasured_operations > 0 {
                format!(
                    "≈ {} libérés (mesure partielle)",
                    format_bytes(report.bytes_logical_deleted)
                )
            } else {
                format!("≈ {} libérés", format_bytes(report.bytes_logical_deleted))
            };
            widgets::contextual_label(ui, amount);
        });
        if !report.issues.is_empty()
            || report.operations_failed > 0
            || report.operations_partial > 0
        {
            widgets::contextual_label(
                ui,
                RichText::new("Certaines opérations n'ont pas abouti complètement.")
                    .small()
                    .color(theme::WARNING),
            );
        }
        for note in &report.notes {
            widgets::contextual_label(ui, RichText::new(note).small().color(theme::TEXT_SECONDARY));
        }
        if !report.issues.is_empty() {
            egui::CollapsingHeader::new("Voir les opérations à vérifier").default_open(true).show(
                ui,
                |ui| {
                    ScrollArea::vertical()
                        .id_salt("cleanup-run-issues")
                        .max_height(130.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            for issue in &report.issues {
                                ui.label(RichText::new(issue).small().color(theme::TEXT_SECONDARY));
                            }
                        });
                },
            );
        } else if report.operations_ok == 0 && report.operations_skipped > 0 {
            widgets::contextual_label(
                ui,
                RichText::new("Aucun fichier éligible à supprimer dans la sélection.")
                    .small()
                    .color(theme::TEXT_SECONDARY),
            );
        }
    });
}

fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["o", "Ko", "Mo", "Go", "To"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} o")
    } else {
        format!("{value:.1} {}", UNITS[unit]).replace('.', ",")
    }
}
