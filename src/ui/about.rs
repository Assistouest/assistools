use eframe::egui::{self, Align, Layout, RichText, ScrollArea, Ui};

use super::{icons, theme, widgets};

const INTRODUCTION: &str = "Assistools est un logiciel gratuit et open source développé par Assistouest Informatique, entreprise spécialisée dans la maintenance et le dépannage informatique à Nantes. Initialement conçu pour répondre aux besoins de nos interventions informatiques, Assistools automatise de nombreuses opérations de maintenance, de réparation et de nettoyage de Windows.";
const PROFESSIONAL_NOTICE: &str = "Si vous rencontrez un problème avec votre ordinateur ou si vous ne savez pas quelles opérations effectuer, nous vous invitons à vous rapprocher d’un professionnel de l’informatique.";

pub fn show(ui: &mut Ui) {
    ui.add_space(5.0);
    ui.horizontal(|ui| {
        icons::show(ui, icons::Icon::Info, 24.0, theme::TEXT);
        widgets::selectable_rich_label(
            ui,
            "À propos d’Assistools",
            RichText::new("À propos d’Assistools").size(25.0).strong().color(theme::NAVY),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            widgets::contextual_label(
                ui,
                RichText::new(format!("Version {}", env!("CARGO_PKG_VERSION")))
                    .small()
                    .color(theme::TEXT_SECONDARY),
            );
        });
    });
    ui.add_space(2.0);
    wrapped_label(
        ui,
        "Informations sur le logiciel, son éditeur et ses ressources.",
        RichText::new("Informations sur le logiciel, son éditeur et ses ressources.")
            .size(13.0)
            .color(theme::TEXT_SECONDARY),
    );
    ui.add_space(12.0);

    ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        widgets::card_frame().show(ui, |ui| {
            wrapped_label(
                ui,
                INTRODUCTION,
                RichText::new(INTRODUCTION).color(theme::TEXT_SECONDARY),
            );

            ui.add_space(14.0);
            wrapped_label(
                ui,
                PROFESSIONAL_NOTICE,
                RichText::new(PROFESSIONAL_NOTICE).color(theme::TEXT_SECONDARY),
            );
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                widgets::selectable_rich_label(
                    ui,
                    "Éditeur",
                    RichText::new("Éditeur").small().color(theme::MUTED),
                );
                widgets::selectable_rich_label(
                    ui,
                    "Assistouest Informatique",
                    RichText::new("Assistouest Informatique").strong().color(theme::TEXT),
                );
            });
        });

        ui.add_space(14.0);
        widgets::selectable_rich_label(
            ui,
            "Liens et soutien",
            RichText::new("Liens et soutien").size(16.0).strong().color(theme::NAVY),
        );
        ui.add_space(8.0);
        ui.columns(3, |columns| {
            resource_card(
                &mut columns[0],
                "Site officiel",
                "assistouest.fr",
                "https://assistouest.fr/",
                icons::Icon::Globe,
            );
            resource_card(
                &mut columns[1],
                "Code source · GitHub",
                "github.com/Assistouest/assistools",
                "https://github.com/Assistouest/assistools",
                icons::Icon::CodeXml,
            );
            resource_card(
                &mut columns[2],
                "Soutenir le développement",
                "Buy Me a Coffee",
                "https://buymeacoffee.com/assistouest",
                icons::Icon::Coffee,
            );
        });
        ui.add_space(8.0);
    });
}

fn resource_card(ui: &mut Ui, title: &str, label: &str, url: &str, icon: icons::Icon) {
    let content_width = (ui.available_width() - 32.0).max(0.0);
    widgets::card_frame().show(ui, |ui| {
        ui.set_min_width(content_width);
        ui.set_min_height(74.0);
        ui.horizontal(|ui| {
            icons::show(ui, icon, 21.0, theme::TEXT_SECONDARY);
            ui.vertical(|ui| {
                wrapped_label(ui, title, RichText::new(title).strong().color(theme::TEXT));
                ui.add_space(3.0);
                let response = ui.hyperlink_to(
                    RichText::new(label).size(11.5).color(theme::TEXT_SECONDARY),
                    url,
                );
                widgets::with_text_context_menu(&response, url);
            });
        });
    });
}

fn wrapped_label(ui: &mut Ui, text: &str, rich_text: RichText) {
    let response = ui.add(egui::Label::new(rich_text).selectable(true).wrap());
    widgets::with_text_context_menu(&response, text);
}
