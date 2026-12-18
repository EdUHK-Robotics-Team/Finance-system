//! 首次打开：选择语言、外观和资料存放位置。按下“开始使用”之前不写任何文件。
use crate::{lang::t, settings::{team_logo, Prefs}, store::Store, theme::*, ui::App};
#[cfg(not(any(windows, target_os = "macos")))]
use crate::settings::{appearance,show_logo,step};
use anyhow::{Context as _, Result};
use eframe::egui::{self, *};
use finance_secret::place::{self, Place, DB};
use std::path::{Path, PathBuf};

/// 署名由团队指定，各平台安装界面用同一句，不翻译。packaging/ 里的安装包也要一致。
pub const CREDIT: &str = "by EdUHK Robotics Team Steven Zhang Yancheng, DEC 2026";

pub enum Root { Setup(Box<Setup>), Main(Box<App>) }

pub struct Setup { prefs: Prefs, dir: Option<PathBuf>, missing: Option<PathBuf>, error: Option<String>, logo: Option<TextureHandle>,
    #[cfg(any(windows, target_os = "macos"))]
    manager: crate::local::Manager,
}

impl Root {
    pub fn new(ctx: &Context) -> Result<Self> {
        Self::from_place(ctx,place::find(),place::forced().is_some())
    }
    fn from_place(ctx:&Context, location:Place, _forced:bool) -> Result<Self> {
        install(ctx)?;
        let mut error = None;
        let missing = match location {
            Place::Ready(dir) => {
                let open = || -> Result<Store> {
                    #[cfg(any(windows, target_os = "macos"))]
                    if !_forced { return Store::existing(&dir); }
                    place::create(&dir)?;
                    Store::open(&dir.join(DB))
                };
                match open() {
                    Ok(store) => return Ok(Root::Main(Box::new(App::new(ctx,store)))),
                    Err(e) if cfg!(any(windows, target_os = "macos")) && !_forced => { error=Some(format!("{e:#}")); Some(dir) }
                    Err(e) => return Err(e),
                }
            }
            Place::Missing(d) => Some(d),
            Place::Unset => None,
        };
        let prefs = Prefs::default();
        prefs.apply(ctx);
        Ok(Root::Setup(Box::new(Setup { prefs, dir: place::default_dir(), missing, error,
            #[cfg(any(windows, target_os = "macos"))]
            manager: Default::default(),
            logo: team_logo(ctx) })))
    }
}

/// 建立资料文件夹并记住它。那里已有资料（例如重装后）就接着用。
pub(crate) fn begin(dir: &Path, prefs: &Prefs) -> Result<Store> {
    let (new_dir, file) = (!dir.exists(), dir.join(DB));
    let fresh = !file.try_exists()?;
    let mut owned = false;
    #[cfg(any(windows, target_os = "macos"))]
    {
        let parent = dir.ancestors().find(|p| p.is_dir()).context(t!("找不到资料目录"))?;
        anyhow::ensure!(!place::looks_synced(dir) && !place::looks_synced(&parent.canonicalize()?), "{}", t!("不能放在云盘里"));
        anyhow::ensure!(fresh, "{}", t!("这里已有资料，请重新选择并核对原目录"));
    }
    let r = place::create(dir).context(t!("不能在这里建立文件夹，请换一个位置")).and_then(|()| {
        if fresh {
            Store::reserve(dir)?;
            owned = true;
        }
        let s = Store::open(&file)?;
        #[cfg(any(windows, target_os = "macos"))]
        if let Place::Missing(previous) = place::find() {
            s.set("previous_location", &previous.display().to_string())?;
        }
        let old: Option<Prefs> = s.get("prefs").and_then(|p| serde_json::from_str(&p).ok());
        s.set("prefs", &serde_json::to_string(&Prefs { welcomed: true, toured: old.is_some_and(|p| p.toured), ..prefs.clone() })?)?;
        place::save(dir)?;
        Ok(s)
    });
    if r.is_err() && fresh {
        if owned {
            for f in [DB, "cache.db-wal", "cache.db-shm", "cache.db-journal"] { let _ = std::fs::remove_file(dir.join(f)); }
        }
        if new_dir { let _ = std::fs::remove_dir(dir); }
    }
    r
}

#[cfg(any(windows, target_os = "macos"))]
mod desktop;
#[cfg(not(any(windows, target_os = "macos")))]
impl Setup {
    /// 返回打开好的资料时，进入主界面。
    fn show(&mut self, ctx: &Context) -> Option<Store> {
        TopBottomPanel::bottom("credit").show_separator_line(false).frame(Frame::new().fill(pal().bg).inner_margin(Margin::symmetric(16, 10))).show(ctx, |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(RichText::new(CREDIT).size(11.0).color(pal().muted)));
        });
        let mut done = None;
        let roomy = ctx.screen_rect().height() > 790.0 && self.missing.is_none() && self.error.is_none();
        CentralPanel::default().frame(Frame::new().fill(pal().bg)).show(ctx, |ui| ScrollArea::vertical().auto_shrink(false).show(ui, |ui| ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() * 0.5 - if roomy { 345.0 } else if self.missing.is_some() { 310.0 } else { 250.0 }).max(12.0));
            ui.set_max_width(540.0);
            Frame::new().fill(pal().card).stroke(Stroke::new(1.0_f32, pal().line)).corner_radius(20).inner_margin(28).show(ui, |ui| {
                ui.set_width(ui.available_width());
                // 最小窗口放不下队徽。
                if ctx.screen_rect().height() > 700.0 { show_logo(ui, &self.logo); ui.add_space(10.0); }
                ui.label(strong(t!("欢迎使用财务系统"), 24.0));
                ui.add_space(8.0);
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    if appearance(ui, &mut self.prefs) { self.prefs.apply(ctx); }
                    ui.add_space(10.0);
                    self.location(ui);
                    ui.add_space(10.0);
                    // 窗口小或有提示时省去说明，保证“开始使用”不用滚动就看得到。
                    if roomy {
                        step(ui, 1, t!("填写服务器地址"), t!("地址由管理员提供，只需填一次。"));
                        step(ui, 2, t!("用 Google 账号登录"), t!("使用你告诉管理员的那个邮箱。没有加入名单会无法登录。"));
                        step(ui, 3, t!("看一遍一分钟引导"), t!("登录后自动打开，以后可以在“软件设定”里重看。"));
                    }
                });
                let ready = self.dir.as_deref().filter(|d| !place::looks_synced(d));
                if ui.add_enabled_ui(ready.is_some(), |ui| primary(ui, t!("    开始使用    "))).inner.clicked() {
                    match begin(ready.unwrap(), &self.prefs) { Ok(s) => done = Some(s), Err(e) => self.error = Some(format!("{e:#}")) }
                }
            });
            ui.add_space(12.0);
        })));
        done
    }

    fn location(&mut self, ui: &mut Ui) {
        if let Some(d) = self.missing.clone() {
            notice(ui, &t!("找不到原来的资料文件夹 {} 。如果它在移动硬盘上，请接上后重试。选择新位置不会删除原来的资料，但里面没上传的草稿不会出现在这里。", d.display()), pal().amber, pal().amber_soft);
        }
        ui.label(muted(t!("资料存放位置")));
        Frame::new().fill(pal().bg).stroke(Stroke::new(1.0_f32, pal().line)).corner_radius(10).inner_margin(Margin::symmetric(12, 9)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(Label::new(self.dir.as_ref().map_or_else(|| t!("还没有选择").to_string(), |d| d.display().to_string())).wrap());
        });
        ui.horizontal(|ui| {
            if ui.button(with(icon::FOLDER_OPEN, t!("选择其他位置…"))).clicked() {
                if let Some(d) = rfd::FileDialog::new().set_title(t!("选择存放位置")).pick_folder() { (self.dir, self.error) = (Some(place::inside(&d)), None); }
            }
            if self.dir != place::default_dir() && ui.button(t!("用默认位置")).clicked() { (self.dir, self.error) = (place::default_dir(), None); }
            if self.missing.is_some() && ui.button(with(icon::ARROW_CLOCKWISE, t!("重试原位置"))).clicked() {
                if let Place::Ready(d) = place::find() { (self.dir, self.missing, self.error) = (Some(d), None, None); } else { self.error = Some(t!("还是找不到原来的文件夹").into()); }
            }
        });
        ui.label(muted(t!("草稿、已下载的申请和凭证图片只放在这个文件夹里。请选只有你使用的位置，以后可以在“软件设定”里更改。")));
        if self.dir.as_deref().is_some_and(place::looks_synced) { notice(ui, t!("不能放在云盘里：同步可能损坏资料，也会把凭证传出去"), pal().red, pal().red_soft); }
        if let Some(e) = &self.error { notice(ui, e, pal().red, pal().red_soft); }
    }
}

impl eframe::App for Root {
    fn update(&mut self, ctx: &egui::Context, f: &mut eframe::Frame) {
        #[cfg(windows)]
        crate::fit_window(ctx);
        match self {
            Root::Main(a) => a.update(ctx, f),
            Root::Setup(s) => {
                follow(ctx);
                if let Some(store) = s.show(ctx) {
                    let app=Box::new(App::new(ctx,store));
                    #[cfg(any(windows, target_os = "macos"))]
                    let app={let mut app=app; app.local.fresh=app.server.is_empty() || app.store.lock().unwrap().get("server").is_none();app};
                    *self = Root::Main(app);
                    ctx.request_repaint();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[cfg(any(windows, target_os = "macos"))]
    use super::*;

    #[test]
    fn dmg_credit_stays_in_the_header() {
        for (scale, png) in [
            (1, include_bytes!("../../../packaging/macos/background.png").as_slice()),
            (2, include_bytes!("../../../packaging/macos/background@2x.png").as_slice()),
        ] {
            let img = image::load_from_memory(png).unwrap().to_rgb8();
            assert_eq!(img.dimensions(), (660 * scale, 440 * scale));
            let ink = |start, end| img.enumerate_pixels().filter(|(_, y, p)| {
                *y >= start * scale && *y < end * scale && p[1] < 185
            }).count();
            assert_eq!(ink(380, 440), 0, "窗口底部可能被 Finder 遮挡");
            assert!(ink(126, 151) > 100, "署名应紧接队徽，位于分隔线上方");
        }
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn reinstall_reuses_desktop_cache_and_keeps_management_available() {
        let _guard = crate::lang::TEST_LANGUAGE.lock().unwrap();
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        place::create(&dir).unwrap();
        let store = Store::open(&dir.join(DB)).unwrap();
        store.set("prefs", r#"{"trad":true,"look":"Dark","welcomed":true,"toured":true}"#).unwrap();
        drop(store);
        let root = Root::from_place(&Context::default(), Place::Ready(dir.clone()), false).unwrap();
        let Root::Main(app) = root else { panic!("重装后沿用已有资料，在登录页提供管理入口") };
        assert_eq!(app.store.lock().unwrap().dir(), dir);
        assert!(app.prefs.trad && app.prefs.toured && app.prefs.look == crate::settings::Look::Dark);
        drop(app);
        // Windows 会在后台线程释放 SQLite 后才允许删除测试目录。
        for _ in 0..50 {
            if std::fs::remove_dir_all(&dir).is_ok() { return; }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn desktop_setup_fits_before_scrolling() {
        let _guard = crate::lang::TEST_LANGUAGE.lock().unwrap();
        let ctx = Context::default();
        let Root::Setup(mut setup) = Root::from_place(&ctx, Place::Unset, false).unwrap() else { panic!() };
        setup.dir = Some("/Users/finance-team-test-account/Library/Application Support/EdUHK-Robotics-Finance".into());
        for (w, h) in [(980.0, 620.0), (1200.0, 800.0), (1240.0, 820.0), (1440.0, 900.0)] {
            for look in [crate::settings::Look::Dark, crate::settings::Look::Light] {
                setup.prefs.look = look;
                setup.prefs.apply(&ctx);
                let screen = Rect::from_min_size(Pos2::ZERO, vec2(w, h));
                let mut draw = || ctx.run(RawInput { screen_rect: Some(screen), ..Default::default() }, |ctx| {
                    follow(ctx);
                    setup.show(ctx);
                });
                let _ = draw();
                let output = draw();
                let mut count = 0;
                for shape in output.shapes {
                    if let Shape::Text(t) = shape.shape {
                        let text = t.galley.text();
                        if text == "DEC 2026" || text == "Steven Zhang Yancheng" || text == "by EdUHK Robotics Team" || text.contains("Application Support") || text.contains("开始使用") || text.contains("開始使用") {
                            let r = Rect::from_min_size(t.pos, t.galley.size());
                            assert!(shape.clip_rect.intersect(screen).contains_rect(r), "{text} 在 {r:?} 超出了 {screen:?}");
                            assert!(r.bottom() < h - 26.0, "{text} 底部需要留白，实际位置为 {r:?}，窗口高度为 {h}");
                            count += 1;
                        }
                    }
                }
                assert_eq!(count, 5, "署名、路径和按钮都应可见，窗口 {w} × {h}");
            }
        }
    }
}
