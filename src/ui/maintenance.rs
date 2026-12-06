use std::time::Duration;

use eframe::egui::{self, Align, Align2, Color32, Layout, RichText, ScrollArea, Sense, Stroke, Ui};

use crate::{
    maintenance::cleanup_catalog::{CleanupAction, CleanupCategory, CleanupItem},
    maintenance::cleanup_page::{CleanupCatalog, CleanupSection},
    models::{AppState, CleanupStats, MaintenanceReport, MaintenanceStage},
    ui::{icons, theme, widgets},
    windows::hardware::HardwareSnapshot,
};

pub struct MaintenanceResponse {
    pub start_requested: bool,
    pub stop_requested: bool,
    pub storage_open_requested: bool,
    pub browser_run_confirmation_accepted: bool,
    pub browser_run_confirmation_cancelled: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Group {
    Cleanup,
    Repair,
    Security,
    Optimization,
}

struct StepMeta {
    stage: MaintenanceStage,
    title: &'static str,
    group: Group,
    icon: icons::Icon,
}

const STEP_META: [StepMeta; MaintenanceStage::COUNT] = [
    StepMeta {
        stage: MaintenanceStage::SystemVerification,
        title: "Diagnostic du magasin de composants (DISM)",
        group: Group::Repair,
        icon: icons::Icon::Wrench,
    },
    StepMeta {
        stage: MaintenanceStage::DismRestoreHealth,
        title: "Réparation de l’image Windows (DISM)",
        group: Group::Repair,
        icon: icons::Icon::Wrench,
    },
    StepMeta {
        stage: MaintenanceStage::Sfc,
        title: "Réparation des fichiers système (SFC)",
        group: Group::Repair,
        icon: icons::Icon::Wrench,
    },
    StepMeta {
        stage: MaintenanceStage::Cleanmgr,
        title: "Options de nettoyage Windows",
        group: Group::Cleanup,
        icon: icons::Icon::Wrench,
    },
    StepMeta {
        stage: MaintenanceStage::DefenderQuickScan,
        title: "Analyse rapide avec Microsoft Defender",
        group: Group::Security,
        icon: icons::Icon::Shield,
    },
    StepMeta {
        stage: MaintenanceStage::OptimizeDisks,
        title: "Optimisation des lecteurs (TRIM / défragmentation)",
        group: Group::Optimization,
        icon: icons::Icon::Shield,
    },
];

#[allow(clippy::too_many_arguments)]
pub fn show(
    ui: &mut Ui,
    state: AppState,
    other_operation_running: bool,
    _progress: Option<f32>,
    _message: &str,
    current_stage: Option<MaintenanceStage>,
    _completed_stages: &[MaintenanceStage],
    enabled_stages: &mut [bool; MaintenanceStage::COUNT],
    cleanup_items: &mut [CleanupItem],
    browser_catalog: &mut CleanupCatalog,
    browser_run_confirmation_open: bool,
    _stats: &CleanupStats,
    elapsed: Duration,
    last_report: Option<&MaintenanceReport>,
    hardware: &HardwareSnapshot,
) -> MaintenanceResponse {
    let mut response = MaintenanceResponse {
        start_requested: false,
        stop_requested: false,
        storage_open_requested: false,
        browser_run_confirmation_accepted: false,
        browser_run_confirmation_cancelled: false,
    };

    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            widgets::selectable_rich_label(
                ui,
                "Maintenance Windows",
                RichText::new("Maintenance Windows").size(26.0).strong().color(theme::NAVY),
            );
            widgets::selectable_rich_label(
                ui,
                "Nettoyage, vérification et réparation complète de Windows",
                RichText::new("Nettoyage, vérification et réparation complète de Windows")
                    .size(14.0)
                    .color(theme::TEXT_SECONDARY),
            );
        });
    });
    ui.add_space(8.0);

    response.storage_open_requested = show_hardware_cards(ui, hardware);
    ui.add_space(8.0);

    show_maintenance_card(
        ui,
        state,
        other_operation_running,
        current_stage,
        last_report.is_some(),
        enabled_stages,
        cleanup_items,
        browser_catalog,
        elapsed,
        browser_run_confirmation_open,
        &mut response,
    );
    if enabled_stages[MaintenanceStage::Sfc.index()] {
        enabled_stages[MaintenanceStage::DismRestoreHealth.index()] = true;
    }
    if browser_catalog.has_pending_selection_confirmation() {
        show_browser_selection_confirmation(ui, browser_catalog);
    }
    if browser_run_confirmation_open {
        egui::Modal::new(egui::Id::unique("maintenance-browser-run-confirmation"))
            .backdrop_color(Color32::from_black_alpha(72))
            .show(ui.ctx(), |ui| {
                ui.set_max_width(440.0);
                widgets::selectable_rich_label(
                    ui,
                    "Les navigateurs concernés seront fermés. Les sous-éléments sélectionnés seront supprimés.",
                    RichText::new("Les navigateurs concernés seront fermés. Les sous-éléments sélectionnés seront supprimés.")
                        .color(theme::TEXT),
                );
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button("Retour").clicked() {
                        response.browser_run_confirmation_cancelled = true;
                    }
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Confirmer et démarrer")
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(theme::ALERT),
                        )
                        .clicked()
                    {
                        response.browser_run_confirmation_accepted = true;
                    }
                });
            });
    }
    response
}

#[allow(clippy::too_many_arguments)]
fn show_maintenance_card(
    ui: &mut Ui,
    state: AppState,
    other_operation_running: bool,
    current_stage: Option<MaintenanceStage>,
    has_report: bool,
    enabled_stages: &mut [bool; MaintenanceStage::COUNT],
    cleanup_items: &mut [CleanupItem],
    browser_catalog: &mut CleanupCatalog,
    elapsed: Duration,
    browser_run_confirmation_open: bool,
    response: &mut MaintenanceResponse,
) {
    const CARD_HEIGHT: f32 = 338.0;
    const LEFT_WIDTH: f32 = 218.0;
    const CONTROLS_HEIGHT: f32 = 236.0;

    widgets::card_frame().show(ui, |ui| {
        let card_height = ui.available_height().min(CARD_HEIGHT).max(250.0);
        let inner_height = (card_height - 2.0).max(230.0);
        let content_width = ui.available_width();
        let right_width = (content_width - LEFT_WIDTH - 33.0).max(260.0);

        ui.set_min_height(card_height);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.allocate_ui_with_layout(
                egui::vec2(LEFT_WIDTH, inner_height),
                Layout::top_down(Align::Center).with_main_align(Align::Min),
                |ui| {
                    // Center the whole control group, rather than centering each widget in the
                    // remaining height one after another. The latter makes the first label hug
                    // the top of the panel in egui.
                    let top_padding = ((inner_height - CONTROLS_HEIGHT) * 0.5).max(0.0);
                    ui.add_space(top_padding);
                    show_maintenance_controls(
                        ui,
                        state,
                        other_operation_running,
                        elapsed,
                        has_report,
                        enabled_stages,
                        browser_catalog.selected_browser_rule_count() > 0,
                        browser_run_confirmation_open,
                        response,
                    );
                },
            );
            ui.add_space(16.0);
            let (divider, _) =
                ui.allocate_exact_size(egui::vec2(1.0, inner_height), Sense::hover());
            ui.painter().rect_filled(divider, egui::CornerRadius::same(0), theme::BORDER);
            ui.add_space(16.0);
            ui.allocate_ui_with_layout(
                egui::vec2(right_width, inner_height),
                Layout::top_down(Align::Min),
                |ui| {
                    show_steps_content(
                        ui,
                        state,
                        current_stage,
                        enabled_stages,
                        cleanup_items,
                        browser_catalog,
                        inner_height,
                    );
                },
            );
        });
    });
}

fn show_hardware_cards(ui: &mut Ui, hardware: &HardwareSnapshot) -> bool {
    const CARD_COLUMNS: f32 = 4.0;
    const CARD_HEIGHT: f32 = 144.0;
    let spacing = 10.0;
    // Keep four fixed slots from the first frame. The collector starts asynchronously, so
    // changing from a 3-column layout to a 4-column layout when the battery result arrives would
    // visibly move every card (CLS). An empty fourth slot is preferable to shifting the row.
    let card_width =
        ((ui.available_width() - spacing * (CARD_COLUMNS - 1.0)) / CARD_COLUMNS).max(170.0).floor();
    let mut storage_open_requested = false;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = spacing;
        storage_open_requested = show_hardware_card(
            ui,
            card_width,
            icons::Icon::HardDrive,
            "Stockage",
            storage_primary(hardware),
            storage_secondary(hardware),
            if hardware.storage.media.is_empty() {
                "Analyse du disque système".to_owned()
            } else {
                hardware.storage.media.clone()
            },
            false,
            storage_model_detail(hardware),
            storage_ratio(hardware),
            storage_alert(hardware),
        );
        show_hardware_card(
            ui,
            card_width,
            icons::Icon::Memory,
            "Mémoire vive",
            memory_primary(hardware),
            if hardware.memory.total_bytes == 0 {
                "Analyse de la mémoire".to_owned()
            } else {
                format!("{} % utilisée", hardware.memory.used_percent)
            },
            memory_detail(hardware),
            memory_speed_alert(hardware),
            memory_pagefile_detail(hardware),
            (hardware.memory.total_bytes > 0)
                .then_some(hardware.memory.used_percent as f32 / 100.0),
            memory_alert(hardware),
        );
        show_hardware_card(
            ui,
            card_width,
            icons::Icon::Cpu,
            "Processeur",
            processor_primary(hardware),
            processor_name_detail(hardware),
            processor_secondary(hardware),
            false,
            String::new(),
            processor_ratio(hardware),
            processor_alert(hardware),
        );
        if hardware.battery.is_some() {
            show_hardware_card(
                ui,
                card_width,
                icons::Icon::Battery,
                "Batterie",
                battery_primary(hardware),
                battery_secondary(hardware),
                battery_detail(hardware),
                false,
                String::new(),
                battery_ratio(hardware),
                battery_alert(hardware),
            );
        } else {
            // Reserve the battery column even on a desktop or on a laptop without a battery.
            ui.allocate_exact_size(egui::vec2(card_width, CARD_HEIGHT), Sense::hover());
        }
    });
    show_memory_info_window(ui.ctx());
    storage_open_requested
}

const MEMORY_INFO_URL: &str =
    "https://assistouest.fr/blog/hardware/xmp-astuce-qui-accelere-vraiment-la-ram/";

fn show_memory_info_button(ui: &mut Ui) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, true, "Informations sur la mémoire vive")
    });
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 5.0, theme::HOVER);
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    icons::paint(ui.painter(), rect.shrink(3.0), icons::Icon::Info, theme::TEXT_SECONDARY);
    let response = response.on_hover_text("Comprendre les vitesses de la mémoire vive");
    #[cfg(test)]
    ui.ctx().data_mut(|data| {
        data.insert_temp(egui::Id::unique("memory_info_test_rect"), response.rect)
    });
    if response.clicked() {
        ui.ctx().data_mut(|data| data.insert_temp(egui::Id::unique("memory_info_open"), true));
    }
    response
}

fn show_memory_info_window(ctx: &egui::Context) -> Option<egui::Rect> {
    let id = egui::Id::unique("memory_info_open");
    let mut open = ctx.data(|data| data.get_temp::<bool>(id).unwrap_or(false));
    if !open {
        return None;
    }
    let mut close_requested = false;
    let response = egui::Window::new("Vitesse de la mémoire vive")
        .id(egui::Id::unique("memory_info_window"))
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .frame(
            egui::Frame::new()
                .fill(theme::CARD)
                .stroke(Stroke::new(1.0, theme::BORDER))
                .corner_radius(egui::CornerRadius::same(8))
                .inner_margin(egui::Margin::symmetric(20, 18))
                .shadow(egui::epaint::Shadow {
                    offset: [0, 5],
                    blur: 20,
                    spread: 0,
                    color: Color32::from_black_alpha(35),
                }),
        )
        .show(ctx, |ui| {
            ui.set_width(380.0_f32.min((ctx.content_rect().width() - 64.0).max(180.0)));
            ui.label(RichText::new("Vitesse de la mémoire vive").size(18.0).strong().color(theme::NAVY));
            ui.add_space(4.0);
            ui.label(RichText::new("Comprendre les valeurs affichées").size(12.0).color(theme::MUTED));
            ui.add_space(12.0);
            ui.separator();
            ui.add_space(10.0);
            ui.label(RichText::new("Vitesse actuelle / vitesse déclarée").size(13.0).strong().color(theme::TEXT));
            ui.add_space(4.0);
            ui.label(RichText::new("La première valeur correspond à la vitesse utilisée. La seconde indique la vitesse maximale déclarée pour les barrettes.").size(12.5).color(theme::TEXT_SECONDARY));
            ui.add_space(10.0);
            ui.label(RichText::new("La vitesse dépend aussi du processeur, de la carte mère et du BIOS. Selon le matériel, un profil XMP ou EXPO peut être disponible.").size(12.5).color(theme::TEXT_SECONDARY));
            ui.add_space(14.0);
            ui.separator();
            ui.add_space(8.0);
            let mut link_rect = egui::Rect::NOTHING;
            ui.horizontal(|ui| {
                link_rect = ui.hyperlink_to("Comprendre XMP et EXPO", MEMORY_INFO_URL).rect;
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Fermer").clicked() { close_requested = true; }
                });
            });
            link_rect
        });
    if close_requested {
        open = false;
    }
    ctx.data_mut(|data| data.insert_temp(id, open));
    response.and_then(|response| response.inner)
}

fn show_hardware_card(
    ui: &mut Ui,
    width: f32,
    icon: icons::Icon,
    label: &str,
    primary: String,
    secondary: String,
    detail: String,
    detail_alert: bool,
    extra_detail: String,
    ratio: Option<f32>,
    alert: bool,
) -> bool {
    const CARD_HEIGHT: f32 = 144.0;
    let allocated = ui.allocate_ui_with_layout(
        egui::vec2(width, CARD_HEIGHT),
        Layout::top_down(Align::Min),
        |ui| {
            ui.set_min_width(width);
            ui.set_width(width);
            egui::Frame::new()
                .fill(theme::CARD)
                .stroke(Stroke::new(1.0, theme::BORDER))
                .corner_radius(egui::CornerRadius::same(6))
                .inner_margin(egui::Margin::symmetric(13, 10))
                .show(ui, |ui| {
                    let content_width = (width - 26.0).max(1.0);
                    ui.set_min_size(egui::vec2(content_width, CARD_HEIGHT - 20.0));
                    ui.set_width(content_width);
                    ui.allocate_ui_with_layout(
                        egui::vec2(content_width, 18.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            icons::show(ui, icon, 15.0, theme::TEXT_SECONDARY);
                            widgets::selectable_rich_label(
                                ui,
                                label,
                                RichText::new(label).size(11.0).strong().color(theme::MUTED),
                            );
                        },
                    );
                    ui.add_space(3.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(content_width, 21.0),
                        Layout::left_to_right(Align::Min),
                        |ui| {
                            widgets::selectable_rich_label(
                                ui,
                                primary.clone(),
                                RichText::new(primary).size(17.0).strong().color(theme::TEXT),
                            );
                        },
                    );
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(content_width, 4.0), Sense::hover());
                    if let Some(ratio) = ratio {
                        let painter = ui.painter();
                        painter.rect_filled(rect, 2.0, theme::ACCENT_SOFT);
                        painter.rect_filled(
                            egui::Rect::from_min_size(
                                rect.min,
                                egui::vec2(rect.width() * ratio.clamp(0.0, 1.0), rect.height()),
                            ),
                            2.0,
                            if alert { theme::ALERT } else { theme::ACCENT },
                        );
                    } else {
                        ui.painter().rect_filled(rect, 2.0, theme::ACCENT_SOFT);
                    }
                    ui.add_space(3.0);
                    show_hardware_card_text(
                        ui,
                        content_width,
                        17.0,
                        secondary.clone(),
                        RichText::new(secondary).size(10.5).color(theme::TEXT_SECONDARY),
                        None,
                    );
                    if label == "Mémoire vive" && !detail.is_empty() {
                        ui.allocate_ui_with_layout(
                            egui::vec2(content_width, 30.0),
                            Layout::left_to_right(Align::Min),
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                let text_width = ui.fonts_mut(|fonts| {
                                    fonts
                                        .layout_no_wrap(
                                            detail.clone(),
                                            egui::FontId::proportional(10.5),
                                            theme::TEXT_SECONDARY,
                                        )
                                        .size()
                                        .x
                                });
                                ui.allocate_ui_with_layout(
                                    egui::vec2(
                                        text_width.min((content_width - 24.0).max(0.0)),
                                        20.0,
                                    ),
                                    Layout::left_to_right(Align::Min),
                                    |ui| {
                                        let _label_response = widgets::selectable_rich_label(
                                            ui,
                                            detail.clone(),
                                            RichText::new(detail).size(10.5).color(
                                                if detail_alert {
                                                    theme::ALERT
                                                } else {
                                                    theme::MUTED
                                                },
                                            ),
                                        );
                                        #[cfg(test)]
                                        ui.ctx().data_mut(|data| {
                                            data.insert_temp(
                                                egui::Id::unique("memory_detail_test_rect"),
                                                _label_response.rect,
                                            );
                                        });
                                    },
                                );
                                show_memory_info_button(ui);
                            },
                        );
                    } else {
                        show_hardware_card_text(
                            ui,
                            content_width,
                            30.0,
                            detail.clone(),
                            RichText::new(detail).size(10.5).color(if detail_alert {
                                theme::ALERT
                            } else {
                                theme::MUTED
                            }),
                            None,
                        );
                    }
                    show_hardware_card_text(
                        ui,
                        content_width,
                        17.0,
                        extra_detail.clone(),
                        RichText::new(extra_detail).size(10.5).color(theme::MUTED),
                        None,
                    );
                });
        },
    );
    if label == "Stockage" {
        let response = allocated.response.interact(Sense::click());
        if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            ui.painter().rect_filled(
                response.rect,
                egui::CornerRadius::same(6),
                Color32::from_black_alpha(5),
            );
            ui.painter().rect_stroke(
                response.rect,
                egui::CornerRadius::same(6),
                Stroke::new(1.0, theme::TEXT_SECONDARY),
                egui::StrokeKind::Inside,
            );
        }
        response.on_hover_text("Voir l’occupation détaillée du disque système").clicked()
    } else {
        false
    }
}

fn show_hardware_card_text(
    ui: &mut Ui,
    width: f32,
    height: f32,
    text: String,
    rich_text: RichText,
    tooltip: Option<&str>,
) {
    ui.allocate_ui_with_layout(egui::vec2(width, height), Layout::top_down(Align::Min), |ui| {
        ui.set_width(width);
        if !text.is_empty() {
            let response = widgets::selectable_rich_label(ui, text, rich_text);
            if let Some(tooltip) = tooltip {
                response.on_hover_text(tooltip);
            }
        }
    });
}

fn storage_alert(hardware: &HardwareSnapshot) -> bool {
    hardware.storage.total_bytes > 0
        && (hardware.storage.free_bytes as f64 / hardware.storage.total_bytes as f64) < 0.15
}

fn memory_alert(hardware: &HardwareSnapshot) -> bool {
    let ram_alert = hardware.memory.total_bytes > 0 && hardware.memory.used_percent >= 80;
    let swap_alert = hardware.memory.pagefile_total_bytes > 0
        && (hardware.memory.pagefile_used_bytes as f64
            / hardware.memory.pagefile_total_bytes as f64)
            >= 0.75;
    ram_alert || swap_alert
}

fn storage_primary(hardware: &HardwareSnapshot) -> String {
    if hardware.storage.total_bytes == 0 {
        return "Analyse en cours…".to_owned();
    }
    format!("{} libres", format_bytes(hardware.storage.free_bytes))
}

fn storage_secondary(hardware: &HardwareSnapshot) -> String {
    if hardware.storage.total_bytes == 0 {
        return "Informations du disque système".to_owned();
    }
    let free_percent =
        ((hardware.storage.free_bytes as f64 / hardware.storage.total_bytes.max(1) as f64) * 100.0)
            .round() as u64;
    format!("sur {} ({} %)", format_bytes(hardware.storage.total_bytes), free_percent)
}

fn storage_ratio(hardware: &HardwareSnapshot) -> Option<f32> {
    (hardware.storage.total_bytes > 0).then_some(
        (1.0 - hardware.storage.free_bytes as f32 / hardware.storage.total_bytes as f32)
            .clamp(0.0, 1.0),
    )
}

fn storage_model_detail(hardware: &HardwareSnapshot) -> String {
    hardware.storage.model.clone()
}

fn processor_primary(hardware: &HardwareSnapshot) -> String {
    hardware
        .processor
        .usage_percent
        .map(|usage| format!("{usage} % utilisé"))
        .unwrap_or_else(|| "Mesure en cours…".to_owned())
}

fn processor_name_detail(hardware: &HardwareSnapshot) -> String {
    if hardware.processor.name.is_empty() {
        return "Analyse du processeur".to_owned();
    }
    let mut name = hardware.processor.name.chars().take(58).collect::<String>();
    if hardware.processor.name.chars().count() > 58 {
        name.push('…');
    }
    name
}

fn processor_ratio(hardware: &HardwareSnapshot) -> Option<f32> {
    hardware.processor.usage_percent.map(|usage| usage as f32 / 100.0)
}

fn processor_alert(hardware: &HardwareSnapshot) -> bool {
    hardware.processor.cpu_alert
}

fn memory_primary(hardware: &HardwareSnapshot) -> String {
    if hardware.memory.total_bytes == 0 {
        return "Analyse en cours…".to_owned();
    }
    format!(
        "{} / {}",
        format_bytes_decimal(hardware.memory.used_bytes),
        format_bytes_decimal(hardware.memory.total_bytes)
    )
}

fn memory_detail(hardware: &HardwareSnapshot) -> String {
    if hardware.memory.total_bytes == 0 {
        return String::new();
    }
    let memory_type = if hardware.memory.memory_type.is_empty() {
        "RAM".to_owned()
    } else {
        hardware.memory.memory_type.clone()
    };
    match (hardware.memory.speed_mt_s, hardware.memory.nominal_speed_mt_s) {
        (Some(active), Some(nominal)) => format!("{memory_type} · {active} / {nominal} MHz"),
        (Some(active), None) => format!("{memory_type} · {active} MHz"),
        (None, Some(nominal)) => format!("{memory_type} · nominale {nominal} MHz"),
        (None, None) => memory_type,
    }
}

fn memory_speed_alert(hardware: &HardwareSnapshot) -> bool {
    matches!(
        (hardware.memory.speed_mt_s, hardware.memory.nominal_speed_mt_s),
        (Some(active), Some(nominal)) if nominal > active
    )
}

fn memory_pagefile_detail(hardware: &HardwareSnapshot) -> String {
    if hardware.memory.pagefile_total_bytes == 0 {
        return "Swap système indisponible".to_owned();
    }
    format!(
        "Swap utilisé : {} / {}",
        format_bytes_decimal(hardware.memory.pagefile_used_bytes),
        format_bytes_decimal(hardware.memory.pagefile_total_bytes)
    )
}

fn processor_secondary(hardware: &HardwareSnapshot) -> String {
    if hardware.processor.physical_cores == 0 {
        return "Analyse en cours…".to_owned();
    }
    let frequency = hardware
        .processor
        .max_mhz
        .map(|mhz| format!(" · {} GHz · fréquence de base", format_decimal(mhz as f32 / 1000.0)))
        .unwrap_or_else(|| " · fréquence de base indisponible".to_owned());
    format!(
        "{}C / {}T{frequency}",
        hardware.processor.physical_cores, hardware.processor.logical_processors
    )
}

fn battery_primary(hardware: &HardwareSnapshot) -> String {
    match hardware.battery.as_ref().and_then(|battery| battery.health_percent) {
        Some(health) => format!("Santé {health} %"),
        None => "Santé indisponible".to_owned(),
    }
}

fn battery_secondary(hardware: &HardwareSnapshot) -> String {
    let Some(battery) = hardware.battery.as_ref() else {
        return String::new();
    };
    if battery.capacity_relative {
        return "Capacité relative".to_owned();
    }
    match (battery.full_charged_capacity_mwh, battery.designed_capacity_mwh) {
        (full, designed) if full > 0 && designed > 0 => {
            format!("{} / {} capacité", format_energy(full), format_energy(designed))
        }
        _ => "Capacité indisponible".to_owned(),
    }
}

fn battery_detail(hardware: &HardwareSnapshot) -> String {
    let Some(battery) = hardware.battery.as_ref() else {
        return String::new();
    };
    let mut details = Vec::new();
    if let Some(cycles) = battery.cycle_count {
        details.push(format!("{cycles} cycles"));
    }
    if !battery.chemistry.is_empty() {
        details.push(battery.chemistry.clone());
    }
    if details.is_empty() {
        "Informations limitées par le fabricant".to_owned()
    } else {
        details.join(" · ")
    }
}

fn battery_ratio(hardware: &HardwareSnapshot) -> Option<f32> {
    hardware
        .battery
        .as_ref()
        .and_then(|battery| battery.health_percent)
        .map(|health| health as f32 / 100.0)
}

fn battery_alert(hardware: &HardwareSnapshot) -> bool {
    hardware
        .battery
        .as_ref()
        .and_then(|battery| battery.health_percent)
        .is_some_and(|health| health < 70)
}

fn format_bytes(bytes: u64) -> String {
    let gib = bytes as f64 / 1_073_741_824.0;
    if gib >= 10.0 {
        format!("{:.0} Go", gib.round())
    } else {
        format!("{} Go", format_decimal(gib as f32))
    }
}

fn format_bytes_decimal(bytes: u64) -> String {
    let gib = bytes as f64 / 1_073_741_824.0;
    if gib >= 10.0 {
        format!("{:.0} Go", gib.round())
    } else {
        format!("{} Go", format_decimal(gib as f32))
    }
}

fn format_decimal(value: f32) -> String {
    format!("{value:.1}").replace('.', ",")
}

fn format_energy(mwh: u32) -> String {
    let wh = mwh as f32 / 1000.0;
    if wh >= 10.0 { format!("{:.0} Wh", wh.round()) } else { format!("{} Wh", format_decimal(wh)) }
}

fn show_maintenance_controls(
    ui: &mut Ui,
    state: AppState,
    other_operation_running: bool,
    elapsed: Duration,
    has_report: bool,
    enabled_stages: &[bool; MaintenanceStage::COUNT],
    has_browser_selection: bool,
    browser_run_confirmation_open: bool,
    response: &mut MaintenanceResponse,
) {
    let running = state.is_running();
    let has_selection =
        has_browser_selection || STEP_META.iter().any(|meta| enabled_stages[meta.stage.index()]);

    ui.with_layout(Layout::top_down(Align::Center).with_main_align(Align::Min), |ui| {
        ui.add_space(4.0);
        widgets::selectable_rich_label(
            ui,
            "MAINTENANCE",
            RichText::new("MAINTENANCE").size(10.0).strong().color(theme::MUTED),
        );
        ui.add_space(8.0);

        let diameter = 124.0;
        let (circle_rect, _) =
            ui.allocate_exact_size(egui::vec2(diameter, diameter), Sense::hover());
        let circle = circle_rect.shrink(3.0);
        let painter = ui.painter();
        painter.circle_stroke(
            circle.center(),
            circle.width() / 2.0,
            Stroke::new(1.5, theme::BORDER),
        );
        if running {
            painter.circle_stroke(
                circle.center(),
                circle.width() / 2.0 - 7.0,
                Stroke::new(1.0, theme::TEXT),
            );
        }
        let timer = if running { format_elapsed(elapsed) } else { "—".to_owned() };
        painter.text(
            circle.center(),
            Align2::CENTER_CENTER,
            timer,
            egui::FontId::proportional(if running { 23.0 } else { 31.0 }),
            theme::TEXT,
        );

        ui.add_space(4.0);
        let status = if running { "En cours" } else { "Prête" };
        widgets::selectable_rich_label(
            ui,
            status,
            RichText::new(status).size(13.0).color(if running {
                theme::TEXT
            } else {
                theme::TEXT_SECONDARY
            }),
        );
        ui.add_space(15.0);

        let action_label = if running {
            "Arrêter"
        } else if has_report {
            "Relancer"
        } else {
            "Démarrer"
        };
        let action_fill = if running { theme::ACCENT_SOFT } else { theme::ACCENT };
        let action_color = if running { theme::TEXT } else { Color32::WHITE };
        if ui
            .add_enabled(
                running
                    || (!other_operation_running
                        && !browser_run_confirmation_open
                        && has_selection),
                egui::Button::new(
                    RichText::new(action_label).strong().size(14.0).color(action_color),
                )
                .fill(action_fill)
                .stroke(if running { Stroke::new(1.0, theme::BORDER) } else { Stroke::NONE })
                .corner_radius(egui::CornerRadius::same(4))
                .min_size(egui::vec2(174.0, 38.0)),
            )
            .clicked()
        {
            if running {
                response.stop_requested = true;
            } else {
                response.start_requested = true;
            }
        }
    });
}

fn format_elapsed(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    if seconds >= 3600 {
        format!("{:02}:{:02}:{:02}", seconds / 3600, (seconds / 60) % 60, seconds % 60)
    } else {
        format!("{:02}:{:02}", seconds / 60, seconds % 60)
    }
}

fn show_steps_content(
    ui: &mut Ui,
    state: AppState,
    current_stage: Option<MaintenanceStage>,
    enabled_stages: &mut [bool; MaintenanceStage::COUNT],
    cleanup_items: &mut [CleanupItem],
    browser_catalog: &mut CleanupCatalog,
    available_height: f32,
) {
    const SCROLLBAR_GAP: f32 = 10.0;
    let mut active_rect = None;
    ScrollArea::vertical()
        .id_salt("maintenance-steps-scroll")
        .max_height(available_height.max(190.0))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // The scrollbar is drawn over the content on compact layouts. Keep the text and
            // right-aligned group summaries a few pixels away from its track.
            ui.set_max_width((ui.available_width() - SCROLLBAR_GAP).max(1.0));
            show_group(
                ui,
                Group::Repair,
                "Réparation système",
                icons::Icon::Wrench,
                state,
                current_stage,
                enabled_stages,
                cleanup_items,
                &mut active_rect,
            );
            ui.add_space(2.0);
            show_group(
                ui,
                Group::Cleanup,
                "Nettoyage",
                icons::Icon::Broom,
                state,
                current_stage,
                enabled_stages,
                cleanup_items,
                &mut active_rect,
            );
            ui.add_space(2.0);
            show_browser_group(ui, state, browser_catalog);
            ui.add_space(2.0);
            show_group(
                ui,
                Group::Security,
                "Sécurité",
                icons::Icon::Shield,
                state,
                current_stage,
                enabled_stages,
                cleanup_items,
                &mut active_rect,
            );
            ui.add_space(2.0);
            show_group(
                ui,
                Group::Optimization,
                "Optimisation",
                icons::Icon::Wrench,
                state,
                current_stage,
                enabled_stages,
                cleanup_items,
                &mut active_rect,
            );
            if let Some(rect) = active_rect {
                ui.scroll_to_rect(rect, Some(Align::Center));
            }
        });
}

fn show_browser_group(ui: &mut Ui, state: AppState, catalog: &mut CleanupCatalog) {
    let available = catalog.available_browser_rule_count();
    let selected = catalog.selected_browser_rule_count();
    let mut all_selected = available > 0 && selected == available;
    let mixed = selected > 0 && selected < available;
    let id = ui.make_persistent_id(("maintenance-group", "Navigateurs"));
    let collapsing =
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, true);

    egui::Frame::new().fill(Color32::TRANSPARENT).inner_margin(egui::Margin::symmetric(0, 4)).show(
        ui,
        |ui| {
            let header = collapsing.show_header(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                icons::show(ui, icons::Icon::Globe, 19.0, group_color(Group::Cleanup));
                let checkbox = ui.add_enabled(
                    !state.is_running() && available > 0,
                    egui::Checkbox::without_text(&mut all_selected).indeterminate(mixed),
                );
                if checkbox.changed() {
                    catalog.set_section(CleanupSection::Browsers, all_selected);
                }
                widgets::selectable_rich_label(
                    ui,
                    "Navigateurs",
                    RichText::new("Navigateurs").strong().color(theme::NAVY),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let summary = format!("({selected}/{available} options)");
                    widgets::selectable_rich_label(
                        ui,
                        summary.clone(),
                        RichText::new(summary).small().color(theme::TEXT_SECONDARY),
                    );
                });
            });
            header.body_unindented(|ui| {
                let profiles = catalog
                    .browser_profiles
                    .iter()
                    .filter(|profile| catalog.browser_profile_available_rule_count(&profile.id) > 0)
                    .map(|profile| profile.id.clone())
                    .collect::<Vec<_>>();
                if profiles.is_empty() {
                    widgets::selectable_rich_label(
                        ui,
                        "Aucun profil de navigateur détecté.",
                        RichText::new("Aucun profil de navigateur détecté.")
                            .size(12.0)
                            .color(theme::MUTED),
                    );
                } else {
                    for (index, profile_id) in profiles.iter().enumerate() {
                        show_dashboard_browser_profile(ui, state, catalog, profile_id, index);
                    }
                }
            });
        },
    );
}

fn show_dashboard_browser_profile(
    ui: &mut Ui,
    state: AppState,
    catalog: &mut CleanupCatalog,
    profile_id: &str,
    index: usize,
) {
    let Some(profile_index) =
        catalog.browser_profiles.iter().position(|profile| profile.id == profile_id)
    else {
        return;
    };
    let (browser, label, was_selected, available) = {
        let profile = &catalog.browser_profiles[profile_index];
        (
            profile.browser.clone(),
            format!("{} · {}", profile.browser, profile.profile_name),
            profile.selected,
            catalog.browser_profile_available_rule_count(profile_id),
        )
    };
    let id = ui.make_persistent_id(("maintenance-browser-profile", index, profile_id));
    let collapsing =
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false);
    let mut checked = was_selected;
    let header = collapsing.show_header(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        let checkbox = ui.add_enabled(
            !state.is_running() && available > 0,
            egui::Checkbox::without_text(&mut checked),
        );
        if checkbox.changed() {
            catalog.set_profile_selected(profile_id, checked);
        }
        icons::show_browser(ui, &browser, 16.0);
        widgets::selectable_rich_label(
            ui,
            label.clone(),
            RichText::new(label).size(11.5).strong().color(theme::TEXT),
        );
    });
    header.body_unindented(|ui| {
        let indexes = catalog
            .rules
            .iter()
            .enumerate()
            .filter_map(|(rule_index, rule)| {
                (rule.section == CleanupSection::Browsers
                    && rule.group_id.as_deref() == Some(profile_id))
                .then_some(rule_index)
            })
            .collect::<Vec<_>>();
        for rule_index in indexes {
            show_dashboard_browser_rule(ui, state, catalog, rule_index, was_selected);
        }
    });
}

fn show_dashboard_browser_rule(
    ui: &mut Ui,
    state: AppState,
    catalog: &mut CleanupCatalog,
    index: usize,
    profile_selected: bool,
) {
    let (id, name, description, consequence, unavailable, was_selected) = {
        let rule = &catalog.rules[index];
        (
            rule.id.clone(),
            rule.name.clone(),
            rule.description.clone(),
            rule.consequence.clone(),
            rule.unavailable_reason.clone(),
            rule.selected,
        )
    };
    let mut checked = was_selected && profile_selected;
    let mut changed = false;
    ui.push_id(id.clone(), |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            ui.add_space(16.0);
            let checkbox = ui.add_enabled(
                !state.is_running() && unavailable.is_none(),
                egui::Checkbox::without_text(&mut checked),
            );
            changed = checkbox.changed();
            let color = if unavailable.is_some() { theme::MUTED } else { theme::TEXT };
            let label = widgets::selectable_rich_label(
                ui,
                name.clone(),
                RichText::new(name).size(11.0).color(color),
            );
            let mut tooltip = format!("{description}\n\n{consequence}");
            if let Some(reason) = &unavailable {
                tooltip.push_str(&format!("\n\nIndisponible : {reason}"));
            }
            label.on_hover_text(tooltip);
        });
    });
    if changed {
        catalog.request_dashboard_browser_rule(&id, checked);
    }
}

fn show_browser_selection_confirmation(ui: &mut Ui, catalog: &mut CleanupCatalog) {
    egui::Window::new("Confirmer la sélection")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ui.ctx(), |ui| {
            ui.set_max_width(440.0);
            widgets::selectable_rich_label(
                ui,
                "Confirmer les opérations sensibles sélectionnées ?",
                RichText::new("Confirmer les opérations sensibles sélectionnées ?"),
            );
            ui.add_space(6.0);
            if let Some((name, warning)) = catalog.pending_selection_warning() {
                widgets::selectable_rich_label(
                    ui,
                    name.clone(),
                    RichText::new(name).small().strong(),
                );
                ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                    widgets::selectable_rich_label(
                        ui,
                        warning.clone(),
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
                    catalog.confirm_pending_selection(true);
                }
            });
        });
}

#[allow(clippy::too_many_arguments)]
fn show_group(
    ui: &mut Ui,
    group: Group,
    label: &str,
    icon: icons::Icon,
    state: AppState,
    current_stage: Option<MaintenanceStage>,
    enabled_stages: &mut [bool; MaintenanceStage::COUNT],
    cleanup_items: &mut [CleanupItem],
    active_rect: &mut Option<egui::Rect>,
) {
    let steps = STEP_META.iter().filter(|meta| meta.group == group).collect::<Vec<_>>();
    let enabled_count = steps.iter().filter(|meta| enabled_stages[meta.stage.index()]).count();
    let cleanup_total = cleanup_items.iter().filter(|item| is_dashboard_cleanup_item(item)).count();
    let cleanup_selected = cleanup_items
        .iter()
        .filter(|item| is_dashboard_cleanup_item(item) && item.selected)
        .count();
    let color = group_color(group);
    let active_in_group =
        current_stage.is_some_and(|stage| steps.iter().any(|meta| meta.stage == stage));
    let id = ui.make_persistent_id(("maintenance-group", label));
    let mut collapsing = egui::collapsing_header::CollapsingState::load_with_default_open(
        ui.ctx(),
        id,
        group != Group::Cleanup,
    );
    if active_in_group {
        collapsing.set_open(true);
    }

    egui::Frame::new().fill(Color32::TRANSPARENT).inner_margin(egui::Margin::symmetric(0, 4)).show(
        ui,
        |ui| {
            collapsing
                .show_header(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    icons::show(ui, icon, 19.0, color);
                    let mut group_checked = if group == Group::Cleanup {
                        cleanup_total > 0 && cleanup_selected == cleanup_total
                    } else {
                        enabled_count == steps.len()
                    };
                    let group_mixed = if group == Group::Cleanup {
                        cleanup_selected > 0 && cleanup_selected < cleanup_total
                    } else {
                        enabled_count > 0 && enabled_count < steps.len()
                    };
                    let group_checkbox = ui.add_enabled(
                        !state.is_running() && (group != Group::Cleanup || cleanup_total > 0),
                        egui::Checkbox::without_text(&mut group_checked).indeterminate(group_mixed),
                    );
                    if group_checkbox.changed() {
                        if group == Group::Cleanup {
                            for item in cleanup_items
                                .iter_mut()
                                .filter(|item| is_dashboard_cleanup_item(item))
                            {
                                item.selected = group_checked;
                            }
                            enabled_stages[MaintenanceStage::Cleanmgr.index()] =
                                group_checked && cleanup_total > 0;
                        } else {
                            for meta in &steps {
                                enabled_stages[meta.stage.index()] = group_checked;
                            }
                        }
                    }
                    let active_summary = if group == Group::Cleanup {
                        format!("({cleanup_selected}/{cleanup_total} options)")
                    } else {
                        format!("({enabled_count}/{} actifs)", steps.len())
                    };
                    widgets::selectable_rich_label(
                        ui,
                        label,
                        RichText::new(label).strong().color(theme::NAVY),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        widgets::selectable_rich_label(
                            ui,
                            active_summary.clone(),
                            RichText::new(active_summary).small().color(theme::TEXT_SECONDARY),
                        );
                    });
                })
                .body_unindented(|ui| {
                    ui.add_space(2.0);
                    let mut shown_cleanup_items = 0;
                    for meta in &steps {
                        if meta.stage == MaintenanceStage::Cleanmgr {
                            for item in cleanup_items
                                .iter_mut()
                                .filter(|item| is_dashboard_cleanup_item(item))
                            {
                                show_cleanup_item(
                                    ui,
                                    item,
                                    state,
                                    current_stage,
                                    color,
                                    active_rect,
                                );
                                shown_cleanup_items += 1;
                            }
                            if shown_cleanup_items == 0 {
                                widgets::selectable_rich_label(
                                    ui,
                                    "Aucune étape Cleanmgr automatique disponible.",
                                    RichText::new("Aucune étape Cleanmgr automatique disponible.")
                                        .size(12.0)
                                        .color(theme::MUTED),
                                );
                            }
                        } else {
                            show_step(
                                ui,
                                meta,
                                state,
                                current_stage,
                                enabled_stages,
                                color,
                                active_rect,
                            );
                            ui.add_space(1.0);
                        }
                    }
                    enabled_stages[MaintenanceStage::Cleanmgr.index()] = cleanup_items
                        .iter()
                        .any(|item| is_dashboard_cleanup_item(item) && item.selected);
                });
        },
    );
}

fn is_dashboard_cleanup_item(item: &CleanupItem) -> bool {
    item.category == CleanupCategory::Cleanmgr
        && matches!(
            &item.action,
            CleanupAction::CleanmgrHandler { key_name }
                if crate::maintenance::cleanmgr::handler_is_automatic(key_name)
        )
}

fn show_cleanup_item(
    ui: &mut Ui,
    item: &mut CleanupItem,
    state: AppState,
    current_stage: Option<MaintenanceStage>,
    group_color: Color32,
    active_rect: &mut Option<egui::Rect>,
) {
    let CleanupAction::CleanmgrHandler { key_name } = &item.action;
    let title = crate::maintenance::cleanmgr::handler_spec(key_name)
        .map(|handler| handler.name)
        .unwrap_or_else(|| key_name.as_str());
    let is_active = state.is_running() && current_stage == Some(MaintenanceStage::Cleanmgr);
    let fill = if is_active { theme::ACCENT_SOFT } else { Color32::TRANSPARENT };
    let row = egui::Frame::new()
        .fill(fill)
        .corner_radius(egui::CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(4, 2))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let mut checked = item.selected;
                let checkbox =
                    ui.add_enabled(!state.is_running(), egui::Checkbox::without_text(&mut checked));
                if checkbox.changed() {
                    item.selected = checked;
                }
                ui.add_space(3.0);
                if is_active {
                    icons::show(ui, icons::Icon::Broom, 15.0, group_color.gamma_multiply(0.72));
                    ui.add_space(4.0);
                }
                widgets::selectable_rich_label(
                    ui,
                    title,
                    RichText::new(title).size(12.5).color(if is_active {
                        theme::NAVY
                    } else if !item.selected {
                        theme::MUTED
                    } else {
                        theme::TEXT_SECONDARY
                    }),
                );
            });
        });
    if is_active && active_rect.is_none() {
        *active_rect = Some(row.response.rect);
    }
}

fn show_step(
    ui: &mut Ui,
    meta: &StepMeta,
    state: AppState,
    current_stage: Option<MaintenanceStage>,
    enabled_stages: &mut [bool; MaintenanceStage::COUNT],
    group_color: Color32,
    active_rect: &mut Option<egui::Rect>,
) {
    let is_active = state.is_running() && current_stage == Some(meta.stage);
    let is_enabled = enabled_stages[meta.stage.index()];
    let fill = if is_active { theme::ACCENT_SOFT } else { Color32::TRANSPARENT };
    let row = egui::Frame::new()
        .fill(fill)
        .corner_radius(egui::CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(4, 2))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let mut checked = is_enabled;
                let checkbox =
                    ui.add_enabled(!state.is_running(), egui::Checkbox::without_text(&mut checked));
                if checkbox.changed() {
                    enabled_stages[meta.stage.index()] = checked;
                }
                ui.add_space(3.0);
                if is_active {
                    icons::show(ui, meta.icon, 15.0, group_color.gamma_multiply(0.72));
                    ui.add_space(4.0);
                }
                ui.vertical(|ui| {
                    widgets::selectable_rich_label(
                        ui,
                        meta.title,
                        RichText::new(meta.title).size(12.5).color(if is_active {
                            theme::NAVY
                        } else if !is_enabled {
                            theme::MUTED
                        } else {
                            theme::TEXT_SECONDARY
                        }),
                    );
                });
            });
        });
    if is_active {
        *active_rect = Some(row.response.rect);
    }
}

fn group_color(group: Group) -> Color32 {
    match group {
        Group::Cleanup => theme::WARNING,
        Group::Repair => theme::REPAIR,
        Group::Security => theme::ACCENT,
        Group::Optimization => theme::TEXT_SECONDARY,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn processor_summary_shows_four_cores_eight_threads_and_base_clock() {
        let mut hardware = HardwareSnapshot::default();
        hardware.processor.physical_cores = 4;
        hardware.processor.logical_processors = 8;
        hardware.processor.max_mhz = Some(2300);

        assert_eq!(processor_secondary(&hardware), "4C / 8T · 2,3 GHz · fréquence de base");
    }

    #[test]
    fn memory_info_opens_on_click_and_link_requests_article() {
        let ctx = egui::Context::default();
        let button_rect = std::cell::Cell::new(egui::Rect::NOTHING);
        let link_rect = std::cell::Cell::new(None);
        let frame = |events: Vec<egui::Event>| {
            let output = ctx.run_pass(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800.0, 600.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|ui| {
                        show_hardware_card(
                            ui,
                            170.0,
                            icons::Icon::Memory,
                            "Mémoire vive",
                            "6 Go / 10 Go".to_owned(),
                            "60 % utilisée".to_owned(),
                            "DDR4 · 2400 / 2667 MHz".to_owned(),
                            true,
                            "Swap utilisé".to_owned(),
                            Some(0.6),
                            false,
                        );
                        button_rect.set(ctx.data(|data| {
                            data.get_temp(egui::Id::unique("memory_info_test_rect")).unwrap()
                        }));
                    });
                    link_rect.set(show_memory_info_window(ctx));
                },
            );
            let commands = output.platform_output.commands.clone();
            output.drop_without_applying_deltas();
            commands
        };
        let _ = frame(vec![]);
        let detail_rect = ctx.data(|data| {
            data.get_temp::<egui::Rect>(egui::Id::unique("memory_detail_test_rect")).unwrap()
        });
        let gap = button_rect.get().left() - detail_rect.right();
        assert!((0.0..=8.0).contains(&gap), "écart inattendu entre la vitesse et l’icône : {gap}");
        let pos = button_rect.get().center();
        let pointer = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let _ = frame(vec![egui::Event::PointerMoved(pos), pointer(pos, true)]);
        let _ = frame(vec![pointer(pos, false)]);
        assert!(link_rect.get().is_some(), "le clic doit ouvrir la fenêtre");
        let _ = frame(vec![egui::Event::PointerMoved(egui::pos2(700.0, 500.0))]);
        assert!(link_rect.get().is_some(), "la fenêtre doit rester ouverte hors survol");
        let link = link_rect.get().unwrap().center();
        let _ = frame(vec![egui::Event::PointerMoved(link), pointer(link, true)]);
        let mut output = frame(vec![pointer(link, false)]);
        let mut opened = Vec::new();
        let errors = widgets::dispatch_browser_links(&mut output, |url| {
            opened.push(url.to_owned());
            Ok(())
        });
        assert_eq!(opened, [MEMORY_INFO_URL]);
        assert!(errors.is_empty());
        assert!(!output.iter().any(|command| matches!(command, egui::OutputCommand::OpenUrl(_))));
    }
}
