#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod editor;
mod lang;
mod net;
mod settings;
mod setup;
mod store;
mod theme;
mod tour;
mod ui;

use eframe::egui;

fn main() -> anyhow::Result<()> {
    // macOS 会用它覆盖 Dock 图标，因此使用带标准留边的版本。
    #[cfg(target_os = "macos")]
    let icon = include_bytes!("../../../packaging/macos/icon.png").as_slice();
    #[cfg(not(target_os = "macos"))]
    let icon = include_bytes!("../assets/app-icon.png").as_slice();
    let icon = eframe::icon_data::from_png_bytes(icon)?;
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title("EdUHK Robotics Finance").with_app_id("eduhk-finance")
            .with_icon(icon).with_inner_size([1240.0, 820.0]).with_min_inner_size([980.0, 620.0]),
        ..Default::default()
    };
    eframe::run_native("eduhk-finance", options, Box::new(|cc| Ok(Box::new(setup::Root::new(&cc.egui_ctx)?)))).map_err(|e| anyhow::anyhow!("{e}"))
}
