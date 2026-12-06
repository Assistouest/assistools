use eframe::egui::{self, Align, Color32, Layout, RichText, Stroke, Ui};

pub use super::theme::BORDER;
pub const SURFACE: Color32 = super::theme::CARD;

pub fn card_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(SURFACE)
        .stroke(egui::Stroke::new(1.0, BORDER))
        .corner_radius(egui::CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(16, 14))
}

#[derive(Default)]
pub struct SelectionMemory {
    selected_text: Option<String>,
    secondary_click_pos: Option<egui::Pos2>,
}

/// Route egui hyperlinks through the Windows shell, which uses the user's
/// configured handler for the URL scheme.
pub struct BrowserLinks;

impl egui::plugin::Plugin for BrowserLinks {
    fn debug_name(&self) -> &'static str {
        "AssistoolsBrowserLinks"
    }

    fn output_hook(&mut self, ctx: &egui::Context, output: &mut egui::FullOutput) {
        let errors = dispatch_browser_links(
            &mut output.platform_output.commands,
            crate::windows::shell::open_url,
        );
        if !errors.is_empty() {
            ctx.data_mut(|data| {
                data.insert_temp(egui::Id::unique("browser_open_error"), errors.join("\n"));
            });
            ctx.request_repaint();
        }
    }
}

pub(crate) fn dispatch_browser_links(
    commands: &mut Vec<egui::OutputCommand>,
    mut open: impl FnMut(&str) -> Result<(), String>,
) -> Vec<String> {
    let mut errors = Vec::new();
    commands.retain(|command| {
        if let egui::OutputCommand::OpenUrl(url) = command {
            if let Err(error) = open(&url.url) {
                errors.push(error);
            }
            false
        } else {
            true
        }
    });
    errors
}

pub fn show_browser_error(ctx: &egui::Context) {
    let id = egui::Id::unique("browser_open_error");
    let error = ctx.data(|data| data.get_temp::<String>(id));
    if let Some(error) = error {
        let mut close = false;
        egui::Window::new("Ouverture du lien impossible")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                ui.label(error);
                if ui.button("Fermer").clicked() {
                    close = true;
                }
            });
        if close {
            ctx.data_mut(|data| data.remove::<String>(id));
        }
    }
}

impl egui::plugin::Plugin for SelectionMemory {
    fn debug_name(&self) -> &'static str {
        "AssistoolsSelectionMemory"
    }

    fn input_hook(&mut self, _ctx: &egui::Context, input: &mut egui::RawInput) {
        self.secondary_click_pos = None;

        // A new primary press starts a new interaction. Do not let a selection from a previous
        // label accidentally become the payload of a later context menu.
        if !egui::Popup::is_any_open(_ctx)
            && input.events.iter().any(|event| {
                matches!(
                    event,
                    egui::Event::PointerButton {
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        ..
                    }
                )
            })
        {
            self.selected_text = None;
        }

        for event in &input.events {
            if let egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Secondary,
                pressed: false,
                ..
            } = event
            {
                self.secondary_click_pos = Some(*pos);
            }
        }

        // egui's label selector treats any pointer button as a possible selection interaction.
        // When a selection already exists, a secondary click must not reach that state machine:
        // otherwise the right click is interpreted as a new click outside the label and the
        // selection is cleared before the custom context menu can read it. The click position is
        // retained above so the menu can still be opened without the secondary events.
        if self.selected_text.as_deref().is_some_and(|text| !text.is_empty()) {
            input.events.retain(|event| {
                !matches!(
                    event,
                    egui::Event::PointerButton { button: egui::PointerButton::Secondary, .. }
                )
            });
        }
    }

    fn output_hook(&mut self, _ctx: &egui::Context, output: &mut egui::FullOutput) {
        for command in &output.platform_output.commands {
            if let egui::OutputCommand::TextSelectionSettled(text) = command {
                if !text.is_empty() {
                    self.selected_text = Some(text.clone());
                }
            }
        }
    }
}

/// Affiche un texte sélectionnable avec un menu contextuel cohérent dans toute l'application.
///
/// La sélection native d'egui conserve le comportement attendu de `Ctrl+C`. Le menu ajouté ici
/// permet aussi de copier tout le contenu logique du libellé ou de le rechercher directement
/// dans le navigateur par défaut.
pub fn selectable_rich_label(
    ui: &mut Ui,
    text: impl Into<String>,
    rich_text: RichText,
) -> egui::Response {
    let text = text.into();
    let response = selectable_label_widget(ui, rich_text);
    with_text_context_menu(&response, text);
    response
}

/// Ajoute le même menu contextuel à un libellé standard, sans devoir recopier son texte brut.
pub fn contextual_label(ui: &mut Ui, label: impl Into<egui::WidgetText>) -> egui::Response {
    let label = label.into();
    let text = label.text().to_owned();
    let response = selectable_label_widget(ui, label);
    with_text_context_menu(&response, text);
    response
}

fn selectable_label_widget(ui: &mut Ui, label: impl Into<egui::WidgetText>) -> egui::Response {
    // egui's label selection treats every pointer button as a possible drag. During a right
    // click we therefore make the label non-interactive for that frame. The context menu is
    // opened separately below so the secondary button cannot move or clear the selection.
    let preserving_selection =
        ui.input(|input| input.pointer.secondary_down() || input.pointer.secondary_clicked());
    let sense =
        if preserving_selection { egui::Sense::hover() } else { egui::Sense::click_and_drag() };
    let label = egui::Label::new(label).selectable(false).sense(sense);
    let (galley_pos, galley, response) = label.layout_in_ui(ui);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), galley.text())
    });

    if ui.is_rect_visible(response.rect) {
        let response_color = ui.style().interact(&response).text_color();
        let underline = if response.has_focus() || response.highlighted() {
            Stroke::new(1.0, response_color)
        } else {
            Stroke::NONE
        };
        egui::text_selection::LabelSelectionState::label_text_selection(
            ui,
            &response,
            galley_pos,
            galley,
            response_color,
            underline,
        );
    }
    response
}

/// Ajoute le menu copier/rechercher à une réponse egui existante (par exemple un élément peint
/// manuellement ou un label dimensionné avec `add_sized`).
pub fn with_text_context_menu(response: &egui::Response, text: impl Into<String>) {
    let text = text.into();
    let ctx = response.ctx.clone();
    let popup_id = response.id.with("assistools_text_context_menu");
    let right_click_pos =
        ctx.plugin_opt::<SelectionMemory>().and_then(|plugin| plugin.lock().secondary_click_pos);
    let right_clicked_here = right_click_pos
        .is_some_and(|global_pos| response_contains_global_pos(response, global_pos));

    // Do not use Response::context_menu here: it creates an interactive response for the
    // secondary button, which is enough to make egui's label selector treat the right click as a
    // new drag. A manually opened Popup keeps the selection response completely passive.
    egui::Popup::new(popup_id, ctx.clone(), egui::PopupAnchor::PointerFixed, response.layer_id)
        .open_memory(right_clicked_here.then_some(egui::SetOpenCommand::Bool(true)))
        .kind(egui::PopupKind::Menu)
        .layout(Layout::top_down_justified(Align::Min))
        .gap(0.0)
        .show(|ui| {
            ui.set_min_width(190.0);
            if ui.button("Copier").clicked() {
                let copy_text = selected_text_for_target(ui.ctx(), &text);
                if crate::windows::shell::copy_text(&copy_text).is_err() {
                    ui.ctx().copy_text(copy_text);
                }
                ui.close();
            }
            if ui.button("Rechercher sur Internet").clicked() {
                let search_text = selected_text_for_target(ui.ctx(), &text);
                let _ = crate::windows::shell::search_web(&search_text);
                ui.close();
            }
        });
}

fn response_contains_global_pos(response: &egui::Response, global_pos: egui::Pos2) -> bool {
    let local_pos = response
        .ctx
        .layer_transform_from_global(response.layer_id)
        .map(|transform| transform * global_pos)
        .unwrap_or(global_pos);
    response.interact_rect.contains(local_pos)
}

fn selected_text_for_target(ctx: &egui::Context, target: &str) -> String {
    let selected_text =
        ctx.plugin_opt::<SelectionMemory>().and_then(|plugin| plugin.lock().selected_text.clone());
    selected_text
        .filter(|selected| !selected.is_empty() && target.contains(selected.as_str()))
        .unwrap_or_else(|| target.to_owned())
}

#[cfg(test)]
mod browser_link_tests {
    use super::*;

    #[test]
    fn reports_opening_errors_and_preserves_other_commands() {
        let mut commands = vec![
            egui::OutputCommand::CopyText("copie".to_owned()),
            egui::OutputCommand::OpenUrl(egui::OpenUrl::new_tab("https://example.com")),
        ];
        let errors = dispatch_browser_links(&mut commands, |_| Err("échec du navigateur".into()));
        assert_eq!(errors, ["échec du navigateur"]);
        assert!(matches!(&commands[..], [egui::OutputCommand::CopyText(text)] if text == "copie"));
    }
}
