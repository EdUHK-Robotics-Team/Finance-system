#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod editor;
mod lang;
#[cfg(any(windows, target_os = "macos"))]
mod local;
mod net;
mod settings;
mod setup;
mod store;
mod theme;
mod tour;
mod admin;
mod ui;
mod update;

use eframe::egui;

fn main() -> anyhow::Result<()> {
    // macOS 会用它覆盖 Dock 图标，因此使用带标准留边的版本。
    #[cfg(target_os = "macos")]
    let icon = include_bytes!("../../../packaging/macos/icon.png").as_slice();
    #[cfg(not(target_os = "macos"))]
    let icon = include_bytes!("../assets/app-icon.png").as_slice();
    let icon = eframe::icon_data::from_png_bytes(icon)?;
    let viewport = egui::ViewportBuilder::default()
        .with_title("EdUHK Robotics Finance")
        .with_app_id("eduhk-finance")
        .with_icon(icon);
    // Windows 的工作区还要扣除任务栏和标题栏。由系统最大化，避免按整块屏幕推算窗口高度。
    #[cfg(windows)]
    let viewport = viewport.with_maximized(true).with_inner_size([900., 520.]).with_min_inner_size([560., 300.]);
    #[cfg(not(windows))]
    let viewport = viewport.with_inner_size([1240.0, 820.0]).with_min_inner_size([980.0, 620.0]);
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native("eduhk-finance", options, Box::new(|cc| Ok(Box::new(setup::Root::new(&cc.egui_ctx)?))))
        .map_err(|e| anyhow::anyhow!("{e}"))
}

// 按实际客户区适配。先还原成系统逻辑尺寸，避免连续帧把同一缩放重复计算。
#[cfg(any(windows, test))]
fn fit_zoom(size: egui::Vec2) -> f32 {
    (size.x / 984.).min(size.y / 624.).min(1.)
}

#[cfg(any(windows, test))]
fn fit_window(ctx: &egui::Context) {
    let size = ctx.screen_rect().size() * ctx.zoom_factor();
    if size.x < 100. || size.y < 100. || !size.is_finite() {
        return;
    }
    let id = egui::Id::new("window_fit");
    let last = ctx.data(|d| d.get_temp::<egui::Vec2>(id));
    if last.is_none_or(|previous| (size - previous).abs().max_elem() > 0.5) {
        ctx.data_mut(|d| d.insert_temp(id, size));
        ctx.set_zoom_factor(fit_zoom(size));
    }
}

#[cfg(test)]
mod display_tests {
    use super::*;

    #[test]
    fn windows_high_dpi_fits_the_work_area() {
        for (width, height) in [(1366., 768.), (1920., 1080.), (2560., 1440.), (3840., 2160.)] {
            for scale in [1., 1.25, 1.5, 1.75, 2.] {
                let available = egui::vec2(width, height) / scale - egui::vec2(18., 84.);
                let zoom = fit_zoom(available);
                let layout = available / zoom;
                assert!(layout.x >= 980. && layout.y >= 620., "{width} × {height} at {scale}: {layout:?}");
                if available.x >= 984. && available.y >= 624. {
                    assert_eq!(zoom, 1.);
                }
            }
        }
    }

    #[test]
    fn windows_zoom_recovers_when_resized() {
        let ctx = egui::Context::default();
        for (width, height, dpi) in
            [(1600., 1069., 1.5), (1366., 680., 1.5), (1920., 970., 2.), (1024., 680., 1.25), (1920., 970., 1.)]
        {
            for _ in 0..6 {
                let screen = egui::vec2(width, height) / (dpi * ctx.zoom_factor());
                let mut input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)),
                    ..Default::default()
                };
                input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(dpi);
                let _ = ctx.run(input, fit_window);
            }
            assert!((ctx.zoom_factor() - fit_zoom(egui::vec2(width, height) / dpi)).abs() < 0.001);
        }
        assert_eq!(ctx.zoom_factor(), 1.);
    }

    #[test]
    fn installer_credit_matches_application() {
        assert!(setup::CREDIT.ends_with("DEC 2026"));
        let msi = include_str!("../../../packaging/windows/finance.wxs");
        assert!(msi.contains(setup::CREDIT));
    }
}
