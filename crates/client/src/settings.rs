//! 欢迎页、新手引导、软件设定与团队设定。
#[cfg(any(windows, target_os = "macos"))]
use crate::local::appearance;
use crate::{lang::{self, t}, theme::*, ui::{App, Page}};
use eframe::egui::{self, *};
use finance_core::*;
#[cfg(not(any(windows, target_os = "macos")))]
use finance_secret::place;
#[cfg(not(any(windows, target_os = "macos")))]
use crate::net::Cmd;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Look { System, Light, Dark }

/// 这台电脑上的偏好，退出登录后保留。
#[derive(Clone, Serialize, Deserialize)]
pub struct Prefs {
    pub trad: bool,
    pub look: Look,
    /// 已看过欢迎页。现在由“有没有选过存放位置”决定，保留它是为了退回旧版时不用重看。
    pub welcomed: bool,
    /// 已看过新手引导。
    pub toured: bool,
    /// 后台下载新版本；安装仍要使用者确认。
    #[serde(default)]
    pub auto_update: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        let l = sys_locale::get_locale().unwrap_or_default().to_lowercase().replace('_', "-");
        Prefs { trad: l.contains("hant") || ["zh-hk", "zh-tw", "zh-mo"].iter().any(|x| l.starts_with(x)), look: Look::System, welcomed: false, toured: false, auto_update: false }
    }
}

impl Prefs {
    pub fn apply(&self, ctx: &Context) {
        lang::set_trad(self.trad);
        ctx.set_theme(match self.look { Look::System => ThemePreference::System, Look::Light => ThemePreference::Light, Look::Dark => ThemePreference::Dark });
    }
}

/// 语言与外观；返回有没有改动。
#[cfg(not(any(windows, target_os = "macos")))]
pub fn appearance(ui: &mut Ui, p: &mut Prefs) -> bool {
    let before = (p.trad, p.look);
    Grid::new("appearance").num_columns(2).spacing(vec2(18.0, 10.0)).show(ui, |ui| {
        ui.label(muted(t!("语言")));
        ui.horizontal(|ui| {
            // 语言名称固定用各自的写法。
            ui.selectable_value(&mut p.trad, false, "简体中文");
            ui.selectable_value(&mut p.trad, true, "繁體中文");
        });
        ui.end_row();
        ui.label(muted(t!("外观")));
        ui.horizontal(|ui| for (v, s) in [(Look::System, with(icon::DESKTOP, t!("跟随系统"))), (Look::Light, with(icon::SUN, t!("日间"))), (Look::Dark, with(icon::MOON, t!("夜间")))] { ui.selectable_value(&mut p.look, v, s); });
        ui.end_row();
    });
    before != (p.trad, p.look)
}

pub fn team_logo(ctx: &Context) -> Option<TextureHandle> { texture(ctx, "logo", include_bytes!("../assets/team-logo-medium.png"), 600) }
/// 队徽是深色的，夜间垫浅色底板，不改动队徽本身。
#[cfg(not(any(windows, target_os = "macos")))]
pub fn show_logo(ui: &mut Ui, l: &Option<TextureHandle>) {
    let Some(l) = l else { return };
    let size = l.size_vec2() * (230.0 / l.size_vec2().x);
    let pad = if dark() { 14.0 } else { 0.0 };
    let (r, _) = ui.allocate_exact_size(size + Vec2::splat(pad * 2.0), Sense::hover());
    if dark() { ui.painter().rect_filled(r, 14, Color32::from_rgb(236, 241, 238)); }
    Image::new(l).paint_at(ui, r.shrink(pad));
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn step(ui: &mut Ui, n: usize, title: &str, text: &str) {
    ui.horizontal_top(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
        ui.painter().circle_filled(r.center(), 13.0, pal().mint_soft);
        ui.painter().text(r.center(), Align2::CENTER_CENTER, n, FontId::new(13.5, bold()), pal().good);
        ui.add_space(4.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.label(strong(title, 14.5));
            ui.label(RichText::new(text).color(pal().muted));
        });
    });
    ui.add_space(6.0);
}

impl App {
    pub fn save_prefs(&mut self, ctx: &Context) {
        self.prefs.apply(ctx);
        let r = self.store.lock().unwrap().set("prefs", &serde_json::to_string(&self.prefs).unwrap());
        if let Err(e) = r { self.toast(t!("设定没有保存：{e}"), true); }
    }

    pub fn appearance(&mut self, ui: &mut Ui) {
        if appearance(ui, &mut self.prefs) { let ctx = ui.ctx().clone(); self.save_prefs(&ctx); }
    }

    pub fn new_dialog(&mut self, ctx: &Context) {
        if !self.new_open { return; }
        let mut pick = None;
        let r = Modal::new("new".into()).frame(dialog()).show(ctx, |ui| {
            ui.set_width(440.0);
            ui.label(strong(t!("新建"), 18.0));
            for (i, (mark, title, text)) in [
                (icon::RECEIPT, t!("报销"), t!("已经买好并付款，申请把钱拿回来。")),
                (icon::SHOPPING_CART, t!("采购申请"), t!("还没有买，需要财务先批准。")),
                (icon::SPARKLE, t!("让 AI 帮我填"), t!("把订单链接和截图交给你电脑上的 AI 填写。")),
            ].into_iter().enumerate() {
                let r = Frame::new().fill(pal().bg).stroke(Stroke::new(1.0_f32, pal().line)).corner_radius(12).inner_margin(Margin::symmetric(16, 12)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::hover());
                        ui.painter().rect_filled(r, 10, pal().mint_soft);
                        ui.painter().text(r.center(), Align2::CENTER_CENTER, mark, FontId::proportional(22.0), pal().good);
                        ui.add_space(6.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 3.0;
                            ui.add(Label::new(strong(title, 15.0)).selectable(false));
                            ui.add(Label::new(muted(text)).selectable(false));
                        });
                    });
                }).response.interact(Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
                if r.hovered() || r.has_focus() { ui.painter().rect_stroke(r.rect, 12, Stroke::new(1.5_f32, pal().mint), StrokeKind::Inside); }
                if r.clicked() { pick = Some(i); }
            }
            ui.button(t!("取消")).clicked()
        });
        if pick.is_some() || r.inner || r.should_close() { self.new_open = false; }
        match pick { Some(0) => self.create(Kind::Reimburse), Some(1) => self.create(Kind::Purchase), Some(_) => self.ai_help = true, None => {} }
    }

    pub fn settings_page(&mut self, ui: &mut Ui) {
        ui.label(strong(t!("软件设定"), 24.0));
        #[cfg(any(windows, target_os = "macos"))]
        let tab = {
            ui.horizontal(|ui|{
                for (i,title) in [t!("语言与外观"),t!("账号"),t!("本机资料"),t!("更新与帮助")].into_iter().enumerate(){
                    if ui.selectable_label(self.local.tab==i,title).clicked(){self.local.tab=i;self.local.refresh_size();}
                }
            });
            ui.separator();
            Some(self.local.tab)
        };
        #[cfg(not(any(windows, target_os = "macos")))]
        let tab:Option<usize>=None;
        ScrollArea::vertical().id_salt(("settings",tab)).auto_shrink(false).show(ui, |ui| {
            if tab.is_none_or(|i| i == 0) {
                card(ui, |ui| { heading(ui, icon::TRANSLATE, t!("语言与外观")); self.appearance(ui); ui.label(muted(t!("只影响这台电脑。商品标题、姓名和备注始终按原文显示。"))); });
            }
            if tab.is_none_or(|i| i == 1) {
                card(ui, |ui| {
                    heading(ui, icon::USER_CIRCLE, t!("账号"));
                    let m = self.me.clone();
                    Grid::new("account").num_columns(2).spacing(vec2(18.0, 8.0)).show(ui, |ui| {
                        if let Some(m) = &m {
                            let role = if m.roles() == Roles::default() { t!("普通成员").to_string() } else { m.roles().labels().into_iter().map(lang::tr).collect::<Vec<_>>().join("、") };
                            for (k, v) in [(t!("姓名"), format!("{}  ({})", m.name, m.abbr)), (t!("邮箱"), m.email.clone()), (t!("身份"), role), (t!("服务器"), self.server.clone()),
                                (t!("登录信息"), if self.store.lock().unwrap().keychain { t!("保存在系统钥匙串") } else { t!("保存在本机文件（这台电脑没有可用的钥匙串）") }.to_string())] {
                                ui.label(muted(k));
                                ui.label(v);
                                ui.end_row();
                            }
                        }
                    });
                    if danger(ui, &with(icon::SIGN_OUT, t!("退出登录"))).clicked() { self.confirm_logout = true; }
                });
            }
            #[cfg(any(windows, target_os = "macos"))]
            if tab==Some(2) {self.local_card(ui);}
            #[cfg(not(any(windows, target_os = "macos")))]
            card(ui, |ui| {
                heading(ui, icon::FOLDER_OPEN, t!("本机资料"));
                let dir = self.store.lock().unwrap().dir().to_path_buf();
                ui.label(dir.display().to_string());
                ui.label(muted(t!("草稿、已下载的申请和凭证图片都在这个文件夹里。导出的文件每次由你选择位置。")));
                ui.horizontal(|ui| {
                    if ui.button(with(icon::FOLDER_OPEN, t!("打开文件夹"))).clicked() { let _ = open::that_detached(&dir); }
                    if place::forced().is_none() && ui.button(with(icon::PENCIL_SIMPLE, t!("更改位置…"))).clicked() {
                        if let Some(d) = rfd::FileDialog::new().set_title(t!("选择存放位置")).pick_folder() {
                            let to = place::inside(&d);
                            if place::looks_synced(&to) { self.toast(t!("不能放在云盘里：同步可能损坏资料，也会把凭证传出去"), true); }
                            else if to != dir { self.send(Cmd::Relocate(to)); }
                        }
                    }
                    if danger(ui, &with(icon::TRASH, t!("清除本机资料…"))).clicked() { self.confirm_purge = true; }
                });
                ui.label(muted(t!("卸载程序不会删除这些资料。不再使用这台电脑时，请先在这里清除。")));
            });
            if tab.is_none_or(|i| i == 3) {
                self.update_card(ui);
                card(ui, |ui| {
                    heading(ui, icon::QUESTION, t!("帮助"));
                    ui.horizontal(|ui| {
                        if ui.button(with(icon::BOOK_OPEN, t!("重看新手引导"))).clicked() { self.start_tour(); }
                        if ui.button(with(icon::SPARKLE, t!("让 AI 帮我填"))).clicked() { self.ai_help = true; }
                    });
                    #[cfg(target_os="macos")]
                    ui.label(muted(t!("Finder 和 AppCleaner 仍可删除本机资料。清理前请先同步，并将未上传的草稿和凭证备份到另一块磁盘。")));
                });
            }
        });
    }

    pub fn team_page(&mut self, ui: &mut Ui) {
        ui.label(strong(t!("团队设定"), 24.0));
        ui.label(muted(t!("这里的改动对全队生效。")));
        let finance = self.is_finance();
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            if finance {
                card(ui, |ui| {
                    heading(ui, icon::WALLET, t!("总预算"));
                    let b = self.budget.clone();
                    match &b {
                        Some(b) => {
                            ui.label(strong(format!("HK$ {}", money(b.total)), 22.0));
                            ui.label(muted(t!("计算 {} 及之后的付款 · {} 更新于 {}", b.since, b.updated_by, b.updated_at.get(..16).unwrap_or(&b.updated_at))));
                        }
                        None => { ui.label(t!("还没有设置。设置后，预算看板会显示可用预算。")); }
                    }
                    ui.horizontal(|ui| {
                        if primary(ui, &with(icon::PENCIL_SIMPLE, if b.is_some() { t!("修改预算") } else { t!("设置预算") })).clicked() { self.edit_budget(); }
                        if ui.add(egui::Button::new(with(icon::CHART_PIE_SLICE, t!("查看预算看板"))).min_size(vec2(0.0, 34.0))).clicked() { self.page = Page::Budget; }
                    });
                });
                self.rates_cards(ui);
            }
            if self.is_sysadmin() { self.members_card(ui); self.server_card(ui); }
            else { card(ui, |ui| {
                heading(ui, icon::USERS_THREE, t!("成员与权限"));
                ui.label(t!("添加成员、设定财务或管理员身份、修改姓名缩写，都在服务器的管理控制台进行。"));
                ui.label(muted(if self.me.as_ref().is_some_and(|m| m.is_admin) { t!("控制台只能从服务器本机打开，步骤见项目文件 docs/部署与管理.md。") } else { t!("需要更改时，请联系管理员。") }));
            }); }
        });
    }

    fn edit_budget(&mut self) {
        // 首次设置时从最早一笔付款算起，避免漏掉以前的付款。
        self.budget_edit = Some(self.budget.as_ref().map_or_else(
            || (String::new(), self.list.iter().map(|x| x.0.txn_date).min().unwrap_or_else(crate::ui::today)),
            |b| (Decimal::normalize(&b.total).to_string(), b.since)));
    }
}
