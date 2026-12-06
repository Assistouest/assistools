#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod backup;
mod logging;
mod maintenance;
mod models;
mod ui;
mod windows;

fn main() -> eframe::Result {
    let elevation = windows::privileges::elevation_status();
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/app.png"))
        .expect("l'icône Assistools est invalide");
    let native_options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Assistools")
            .with_icon(std::sync::Arc::new(icon))
            // Keep the first launch inside the usable desktop area, including
            // the taskbar on smaller laptop screens.
            .with_inner_size([1180.0, 660.0])
            .with_min_inner_size([960.0, 540.0]),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };

    eframe::run_native(
        "Assistools",
        native_options,
        Box::new(move |creation_context| {
            Ok(Box::new(app::AssistoolsApp::new(creation_context, elevation)))
        }),
    )
}
