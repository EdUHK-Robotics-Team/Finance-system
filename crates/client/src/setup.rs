//! 首次打开：选择语言、外观和资料存放位置。按下“开始使用”之前不写任何文件。
use crate::{lang::t, settings::{appearance, show_logo, step, team_logo, Prefs}, store::Store, theme::*, ui::App};
use anyhow::{Context as _, Result};
use eframe::egui::{self, *};
use finance_secret::place::{self, Place, DB};
use std::path::{Path, PathBuf};

/// 署名由团队指定，各平台安装界面用同一句，不翻译。packaging/ 里的安装包也要一致。
pub const CREDIT: &str = "by EdUHK Robotics Team Steven Zhang Yancheng, DEC 2027";

pub enum Root { Setup(Box<Setup>), Main(Box<App>) }

pub struct Setup { prefs: Prefs, dir: Option<PathBuf>, missing: Option<PathBuf>, error: Option<String>, logo: Option<TextureHandle> }

impl Root {
    pub fn new(ctx: &Context) -> Result<Self> {
        install(ctx);
        let missing = match place::find() {
            Place::Ready(dir) => {
                place::create(&dir)?;
                return Ok(Root::Main(Box::new(App::new(ctx, Store::open(&dir.join(DB))?))));
            }
            Place::Missing(d) => Some(d),
            Place::Unset => None,
        };
        let prefs = Prefs::default();
        prefs.apply(ctx);
        Ok(Root::Setup(Box::new(Setup { prefs, dir: place::default_dir(), missing, error: None, logo: team_logo(ctx) })))
    }
}

/// 建立资料文件夹并记住它。那里已有资料（例如重装后）就接着用。
fn begin(dir: &Path, prefs: &Prefs) -> Result<Store> {
    let (new_dir, file) = (!dir.exists(), dir.join(DB));
    let fresh = !file.exists();
    let r = place::create(dir).context(t!("不能在这里建立文件夹，请换一个位置")).and_then(|()| {
        let s = Store::open(&file)?;
        let old: Option<Prefs> = s.get("prefs").and_then(|p| serde_json::from_str(&p).ok());
        s.set("prefs", &serde_json::to_string(&Prefs { welcomed: true, toured: old.is_some_and(|p| p.toured), ..prefs.clone() })?)?;
        place::save(dir)?;
        Ok(s)
    });
    if r.is_err() && fresh {
        for f in [DB, "cache.db-wal", "cache.db-shm"] { let _ = std::fs::remove_file(dir.join(f)); }
        if new_dir { let _ = std::fs::remove_dir(dir); }
    }
    r
}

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
        match self {
            Root::Main(a) => a.update(ctx, f),
            Root::Setup(s) => {
                follow(ctx);
                if let Some(store) = s.show(ctx) { *self = Root::Main(Box::new(App::new(ctx, store))); ctx.request_repaint(); }
            }
        }
    }
}
