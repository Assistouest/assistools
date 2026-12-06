use eframe::egui::{self, Align, Align2, Color32, FontId, Layout, Pos2, Rect, Sense, Ui};

use crate::{
    models::MaintenanceStage,
    ui::{icons, theme, widgets},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Page {
    Maintenance,
    Cleanup,
    Storage,
    Backup,
    Debloat,
    Updates,
    Journal,
    About,
}

pub struct NavigationResponse {
    pub page: Option<Page>,
    pub stop_requested: bool,
}

pub fn show(
    ui: &mut Ui,
    logo: &egui::TextureHandle,
    computer_name: &str,
    selected: Page,
    execution_running: bool,
    _current_stage: Option<MaintenanceStage>,
    _message: &str,
) -> NavigationResponse {
    let mut response = NavigationResponse { page: None, stop_requested: false };

    ui.add_space(24.0);
    ui.horizontal(|ui| {
        ui.add(egui::Image::from_texture(logo).fit_to_exact_size(egui::vec2(40.0, 40.0)));
        ui.add_space(10.0);
        ui.vertical(|ui| {
            widgets::selectable_rich_label(
                ui,
                "Assistools",
                egui::RichText::new("Assistools").size(21.0).strong().color(theme::TEXT),
            );
        });
    });

    ui.add_space(20.0);
    let windows_version = windows_version();
    widgets::selectable_rich_label(
        ui,
        windows_version,
        egui::RichText::new(windows_version).size(10.5).color(theme::TEXT_SECONDARY),
    );
    ui.add_space(18.0);
    widgets::selectable_rich_label(
        ui,
        "NAVIGATION",
        egui::RichText::new("NAVIGATION").size(9.5).strong().color(theme::MUTED),
    );
    ui.add_space(9.0);
    egui::ScrollArea::vertical()
        .id_salt("navigation-items")
        .max_height((ui.available_height() - 70.0).max(100.0))
        .show(ui, |ui| {
            nav_item(
                ui,
                &mut response.page,
                selected,
                Page::Maintenance,
                "Maintenance",
                icons::Icon::House,
                true,
            );
            nav_item(
                ui,
                &mut response.page,
                selected,
                Page::Cleanup,
                "Nettoyage",
                icons::Icon::Broom,
                true,
            );
            nav_item(
                ui,
                &mut response.page,
                selected,
                Page::Storage,
                "Stockage",
                icons::Icon::HardDrive,
                true,
            );
            nav_item(
                ui,
                &mut response.page,
                selected,
                Page::Backup,
                "Sauvegarde",
                icons::Icon::Archive,
                true,
            );
            nav_item(
                ui,
                &mut response.page,
                selected,
                Page::Debloat,
                "Debloat",
                icons::Icon::Trash,
                true,
            );
            nav_item(
                ui,
                &mut response.page,
                selected,
                Page::Updates,
                "Mise à jour",
                icons::Icon::RefreshCw,
                true,
            );
            nav_item(
                ui,
                &mut response.page,
                selected,
                Page::Journal,
                "Journal d'exécution",
                icons::Icon::FileText,
                true,
            );
            nav_item(
                ui,
                &mut response.page,
                selected,
                Page::About,
                "À propos",
                icons::Icon::Info,
                true,
            );
        });
    ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
        ui.add_space(12.0);
        widgets::selectable_rich_label(
            ui,
            computer_name,
            egui::RichText::new(computer_name).size(10.0).color(theme::MUTED),
        );
        ui.add_space(16.0);
        if execution_running {
            ui.add_space(12.0);
            if ui
                .add_sized(
                    [ui.available_width(), 34.0],
                    egui::Button::new(egui::RichText::new("Arrêter").strong().color(theme::TEXT))
                        .fill(theme::ACCENT_SOFT)
                        .stroke(egui::Stroke::new(1.0, theme::BORDER))
                        .corner_radius(egui::CornerRadius::same(4)),
                )
                .clicked()
            {
                response.stop_requested = true;
            }
        }
    });

    response
}

fn windows_version() -> &'static str {
    static VERSION: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    VERSION.get_or_init(read_windows_version)
}

#[cfg(windows)]
fn read_windows_version() -> String {
    use std::ptr::null_mut;
    use windows_sys::Win32::System::Registry::{
        HKEY_LOCAL_MACHINE, KEY_READ, RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
    };
    let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<_>>();
    let mut key = null_mut();
    let path = wide("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");
    if unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, path.as_ptr(), 0, KEY_READ, &mut key) } != 0 {
        return "Version Windows indisponible".to_owned();
    }
    let get_string = |name: &str| {
        let name = wide(name);
        let mut buffer = [0u16; 256];
        let mut size = (buffer.len() * 2) as u32;
        let mut kind = 0;
        let result = unsafe {
            RegQueryValueExW(
                key,
                name.as_ptr(),
                null_mut(),
                &mut kind,
                buffer.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if result != 0 || kind != 1 {
            return None;
        }
        let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
        String::from_utf16(&buffer[..end]).ok()
    };
    let product_name = get_string("ProductName");
    let display = get_string("DisplayVersion").or_else(|| get_string("ReleaseId"));
    let build = get_string("CurrentBuildNumber");
    unsafe { RegCloseKey(key) };
    let family = windows_family(build.as_deref(), product_name.as_deref());
    match (display.filter(|value| !value.is_empty()), build) {
        (Some(display), Some(build)) => format!("{family} {display} · build {build}"),
        (_, Some(build)) => format!("{family} · build {build}"),
        (Some(display), None) => format!("{family} {display}"),
        _ => family.to_owned(),
    }
}

#[cfg(not(windows))]
fn read_windows_version() -> String {
    "Version Windows indisponible".to_owned()
}

fn windows_family(build: Option<&str>, product_name: Option<&str>) -> &'static str {
    if product_name.is_some_and(|name| name.starts_with("Windows Server")) {
        return "Windows Server";
    }
    if let Some(build) = build.and_then(|value| value.parse::<u32>().ok()) {
        if build >= 22_000 {
            return "Windows 11";
        }
        if build >= 10_240 {
            return "Windows 10";
        }
    }
    match product_name {
        Some(name) if name.starts_with("Windows 11") => "Windows 11",
        Some(name) if name.starts_with("Windows 10") => "Windows 10",
        Some(name) if name.starts_with("Windows 8.1") => "Windows 8.1",
        Some(name) if name.starts_with("Windows 8") => "Windows 8",
        Some(name) if name.starts_with("Windows 7") => "Windows 7",
        _ => "Windows",
    }
}

fn nav_item(
    ui: &mut Ui,
    requested: &mut Option<Page>,
    selected: Page,
    page: Page,
    label: &str,
    icon: icons::Icon,
    enabled: bool,
) {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 42.0), Sense::click());
    widgets::with_text_context_menu(&response, label);
    let is_selected = selected == page;
    let fill = if is_selected {
        theme::CARD
    } else if response.hovered() {
        theme::HOVER
    } else {
        Color32::TRANSPARENT
    };
    let color = if is_selected {
        theme::TEXT
    } else if enabled {
        theme::TEXT_SECONDARY
    } else {
        theme::MUTED
    };
    ui.painter().rect_filled(rect, egui::CornerRadius::same(4), fill);
    icons::paint(
        ui.painter(),
        Rect::from_center_size(
            Pos2::new(rect.left() + 22.0, rect.center().y),
            egui::vec2(18.0, 18.0),
        ),
        icon,
        color,
    );
    ui.painter().text(
        Pos2::new(rect.left() + 46.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::new(13.5, egui::FontFamily::Proportional),
        color,
    );
    if enabled && response.clicked() {
        *requested = Some(page);
    }
    if !enabled {
        response.on_hover_text("Disponible après la première exécution");
    }
}
