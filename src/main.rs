#![windows_subsystem = "windows"]

mod index_store;
mod registry;
mod scanner;
mod ui_explorer;
mod ui_setup;
mod win_util;

use std::sync::Arc;

use eframe::egui;

fn app_icon() -> Arc<egui::IconData> {
    const ICON_RGBA: &[u8] = include_bytes!("../assets/icon_64x64.rgba");
    Arc::new(egui::IconData {
        rgba: ICON_RGBA.to_vec(),
        width: 64,
        height: 64,
    })
}

fn main() -> eframe::Result {
    let target_folder = std::env::args_os()
        .nth(1)
        .and_then(win_util::normalize_cli_path);

    let icon = app_icon();

    match target_folder {
        None => {
            let options = eframe::NativeOptions {
                viewport: egui::ViewportBuilder::default()
                    .with_title("Show Folder Size — Setup")
                    .with_icon(icon)
                    .with_inner_size([520.0, 326.0])
                    .with_min_inner_size([480.0, 290.0])
                    .with_resizable(false),
                ..Default::default()
            };
            eframe::run_native(
                "Show Folder Size — Setup",
                options,
                Box::new(|cc| Ok(Box::new(ui_setup::SetupApp::new(cc)))),
            )
        }
        Some(folder) => {
            let window_title = folder
                .file_name()
                .map(|n| format!("{} — Show Folder Size", n.to_string_lossy()))
                .unwrap_or_else(|| format!("{} — Show Folder Size", folder.display()));

            let options = eframe::NativeOptions {
                viewport: egui::ViewportBuilder::default()
                    .with_title(&window_title)
                    .with_icon(icon)
                    .with_inner_size([980.0, 620.0])
                    .with_min_inner_size([720.0, 380.0]),
                ..Default::default()
            };
            eframe::run_native(
                "Show Folder Size",
                options,
                Box::new(move |cc| Ok(Box::new(ui_explorer::ExplorerApp::new(cc, folder)))),
            )
        }
    }
}
