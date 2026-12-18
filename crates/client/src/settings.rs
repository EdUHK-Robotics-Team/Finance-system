//! 欢迎页、新手引导、软件设定与团队设定。
use crate::{lang::{self, t, Show}, theme::*, ui::{App, Page}};
use eframe::egui::{self, *};
use finance_core::*;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Look { System, Light, Dark }

/// 这台电脑上的偏好，退出登录后保留。
#[derive(Clone, Serialize, Deserialize)]
pub struct Prefs {
    pub trad: bool,
    pub look: Look,
    /// 已看过欢迎页。
    pub welcomed: bool,
    /// 已看过新手引导。
    pub toured: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        let l = sys_locale::get_locale().unwrap_or_default().to_lowercase().replace('_', "-");
        Prefs { trad: l.contains("hant") || ["zh-hk", "zh-tw", "zh-mo"].iter().any(|x| l.starts_with(x)), look: Look::System, welcomed: false, toured: false }
    }
}

impl Prefs {
    pub fn apply(&self, ctx: &Context) {
        lang::set_trad(self.trad);
        ctx.set_theme(match self.look { Look::System => ThemePreference::System, Look::Light => ThemePreference::Light, Look::Dark => ThemePreference::Dark });
    }
}

fn step(ui: &mut Ui, n: usize, title: &str, text: &str) {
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

    /// 语言与外观，点一下立即生效。
    pub fn appearance(&mut self, ui: &mut Ui) {
        let (trad, look) = (self.prefs.trad, self.prefs.look);
        Grid::new("appearance").num_columns(2).spacing(vec2(18.0, 10.0)).show(ui, |ui| {
            ui.label(muted(t!("语言")));
            ui.horizontal(|ui| {
                // 语言名称固定用各自的写法。
                ui.selectable_value(&mut self.prefs.trad, false, "简体中文");
                ui.selectable_value(&mut self.prefs.trad, true, "繁體中文");
            });
            ui.end_row();
            ui.label(muted(t!("外观")));
            ui.horizontal(|ui| for (v, s) in [(Look::System, with(icon::DESKTOP, t!("跟随系统"))), (Look::Light, with(icon::SUN, t!("日间"))), (Look::Dark, with(icon::MOON, t!("夜间")))] { ui.selectable_value(&mut self.prefs.look, v, s); });
            ui.end_row();
        });
        if (trad, look) != (self.prefs.trad, self.prefs.look) { let ctx = ui.ctx().clone(); self.save_prefs(&ctx); }
    }

    /// 队徽是深色的，夜间垫浅色底板，不改动队徽本身。
    pub fn team_logo(&self, ui: &mut Ui) {
        let Some(l) = &self.logo else { return };
        let size = l.size_vec2() * (230.0 / l.size_vec2().x);
        let pad = if dark() { 14.0 } else { 0.0 };
        let (r, _) = ui.allocate_exact_size(size + Vec2::splat(pad * 2.0), Sense::hover());
        if dark() { ui.painter().rect_filled(r, 14, Color32::from_rgb(236, 241, 238)); }
        Image::new(l).paint_at(ui, r.shrink(pad));
    }

    pub fn welcome(&mut self, ctx: &Context) {
        CentralPanel::default().frame(Frame::new().fill(pal().bg)).show(ctx, |ui| ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() * 0.5 - 285.0).max(16.0));
            ui.set_max_width(500.0);
            Frame::new().fill(pal().card).stroke(Stroke::new(1.0_f32, pal().line)).corner_radius(20).inner_margin(32).show(ui, |ui| {
                ui.set_width(ui.available_width());
                self.team_logo(ui);
                ui.add_space(14.0);
                ui.label(strong(t!("欢迎使用财务系统"), 24.0));
                ui.add_space(10.0);
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    self.appearance(ui);
                    ui.add_space(12.0);
                    step(ui, 1, t!("填写服务器地址"), t!("地址由管理员提供，只需填一次。"));
                    step(ui, 2, t!("用 Google 账号登录"), t!("使用你告诉管理员的那个邮箱。没有加入名单会无法登录。"));
                    step(ui, 3, t!("看一遍一分钟引导"), t!("登录后自动打开，以后可以在“软件设定”里重看。"));
                });
                if primary(ui, t!("    开始使用    ")).clicked() { self.prefs.welcomed = true; self.save_prefs(ctx); }
            });
        }));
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

    pub fn start_tour(&mut self) { self.tour = Some(0); }

    pub fn tour_dialog(&mut self, ctx: &Context) {
        let Some(at) = self.tour else { return };
        let total = if self.is_finance() { 5 } else { 4 };
        let (mut next, mut back, mut end) = (false, false, false);
        Modal::new("tour".into()).frame(dialog()).show(ctx, |ui| {
            ui.set_width(540.0);
            ui.label(muted(t!("新手引导 {} / {total}", at + 1)));
            // 高度固定，按钮不会随内容跳动。
            ui.allocate_ui_with_layout(vec2(540.0, 330.0), Layout::top_down(Align::Min), |ui| {
                ui.set_min_height(330.0);
                let head = |ui: &mut Ui, s: &str| { ui.label(strong(s, 20.0)); ui.add_space(8.0); };
                match at {
                    0 => {
                        head(ui, t!("从左上角的“新建”开始"));
                        step(ui, 1, t!("已经买了：选“报销”"), t!("填好商品和付款信息，补齐凭证后交给财务审核。"));
                        step(ui, 2, t!("还没买：选“采购申请”"), t!("先提交给财务批准，批准后再购买，并回来补凭证。"));
                        step(ui, 3, t!("想省时间：选“让 AI 帮我填”"), t!("复制提示词，发给能在你电脑上运行命令的 AI。提交前仍要你自己核对。"));
                        ui.label(muted(t!("一次付款建一笔。一次付款买了几件商品，就放在同一笔里。")));
                    }
                    1 => {
                        head(ui, t!("填写时最容易出错的地方"));
                        step(ui, 1, t!("Title 要写商品页上的完整标题"), t!("逐字照抄，不要缩写或概括，末尾是“…”的标题不能提交。"));
                        step(ui, 2, t!("规格分开填"), t!("每个型号至少填 1 项选型，例如 M3、10mm、杯头。"));
                        step(ui, 3, t!("运费单独填"), t!("不要摊进单价。优惠券和满减填在“优惠 / 调整”，用负数。"));
                        step(ui, 4, t!("合计要等于实付金额"), t!("对照付款截图检查右侧的合计。"));
                    }
                    2 => {
                        head(ui, t!("准备三类凭证"));
                        for (i, (k, s)) in EvidenceKind::ALL.iter().zip([t!("平台页面要能看到“已签收”或“已送达”。"), t!("微信、支付宝或银行的付款记录，金额要看得清。"), t!("收到的实物，多件商品尽量拍在一起。")]).enumerate() { step(ui, i + 1, &k.show(), s); }
                        ui.label(muted(t!("货还没到也可以先提交取得编号，到货后再补。同一张图片不能当两类凭证。")));
                    }
                    3 => {
                        head(ui, t!("提交之后"));
                        ui.horizontal_wrapped(|ui| for (i, s) in [Status::AwaitingEvidence, Status::FinalReview, Status::Approved, Status::Paid].into_iter().enumerate() {
                            if i > 0 { ui.label(muted("→")); }
                            status_chip(ui, s, &s.show());
                        });
                        ui.add_space(8.0);
                        step(ui, 1, t!("被退回时"), t!("打开申请就能看到财务写的原因，改好后重新提交。"));
                        step(ui, 2, t!("汇率自动计算"), t!("按交易当天的汇丰汇率换算成港币。取不到汇率时人民币暂用 1.13，并显示提醒。"));
                        step(ui, 3, t!("没有网络也能填"), t!("草稿保存在本机，恢复连接后自动上传。左下角可以看到同步状态。"));
                    }
                    _ => {
                        head(ui, t!("财务成员还可以"));
                        step(ui, 1, t!("审核"), t!("通过、退回或拒绝申请，包括自己的。退回和拒绝要写明原因。"));
                        step(ui, 2, t!("导出报账"), t!("勾选已通过的申请，一次导出 Excel、FO 表格和凭证 PDF。"));
                        step(ui, 3, t!("标记为已报销"), t!("钱到账后再标记，标记后不能撤销。"));
                        step(ui, 4, t!("预算看板与团队设定"), t!("在“团队设定”里填写总预算、补录汇率，看板会自动计算可用预算。"));
                    }
                }
            });
            ui.horizontal(|ui| {
                let plain = |ui: &mut Ui, s: &str| ui.add(egui::Button::new(s).min_size(vec2(0.0, 34.0))).clicked();
                if at + 1 < total { end = ui.add(egui::Button::new(muted(t!("跳过"))).fill(Color32::TRANSPARENT).stroke(Stroke::NONE).min_size(vec2(0.0, 34.0))).clicked(); }
                // “下一步”固定在右下角，连续点击不会误触“上一步”。
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    next = primary(ui, if at + 1 == total { t!("完成") } else { t!("下一步") }).clicked();
                    if at > 0 { back = plain(ui, t!("上一步")); }
                });
            });
        });
        end |= ctx.input(|i| i.key_pressed(Key::Escape)) || (next && at + 1 == total);
        self.tour = if end { None } else if next { Some(at + 1) } else if back { Some(at - 1) } else { Some(at) };
        if end && !self.prefs.toured { self.prefs.toured = true; self.save_prefs(ctx); }
    }

    pub fn settings_page(&mut self, ui: &mut Ui) {
        ui.label(strong(t!("软件设定"), 24.0));
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            card(ui, |ui| { heading(ui, icon::TRANSLATE, t!("语言与外观")); self.appearance(ui); ui.label(muted(t!("只影响这台电脑。商品标题、姓名和备注始终按原文显示。"))); });
            card(ui, |ui| {
                heading(ui, icon::USER_CIRCLE, t!("账号"));
                let m = self.me.clone();
                Grid::new("account").num_columns(2).spacing(vec2(18.0, 8.0)).show(ui, |ui| {
                    if let Some(m) = &m {
                        let role = match (m.is_finance, m.is_admin) { (true, true) => t!("财务、管理员"), (true, false) => t!("财务"), (false, true) => t!("管理员"), _ => t!("普通成员") };
                        for (k, v) in [(t!("姓名"), format!("{}  ({})", m.name, m.abbr)), (t!("邮箱"), m.email.clone()), (t!("身份"), role.to_string()), (t!("服务器"), self.server.clone()),
                            (t!("登录信息"), if self.store.lock().unwrap().keychain { t!("保存在系统钥匙串") } else { t!("保存在本机文件（这台电脑没有可用的钥匙串）") }.to_string())] {
                            ui.label(muted(k));
                            ui.label(v);
                            ui.end_row();
                        }
                    }
                });
                if danger(ui, &with(icon::SIGN_OUT, t!("退出登录"))).clicked() { self.confirm_logout = true; }
            });
            card(ui, |ui| {
                heading(ui, icon::QUESTION, t!("帮助"));
                ui.horizontal(|ui| {
                    if ui.button(with(icon::BOOK_OPEN, t!("重看新手引导"))).clicked() { self.start_tour(); }
                    if ui.button(with(icon::SPARKLE, t!("让 AI 帮我填"))).clicked() { self.ai_help = true; }
                });
                ui.label(muted(t!("版本 {}", env!("CARGO_PKG_VERSION"))));
            });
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
            card(ui, |ui| {
                heading(ui, icon::USERS_THREE, t!("成员与权限"));
                ui.label(t!("添加成员、设定财务或管理员身份、修改姓名缩写，都在服务器的管理控制台进行。"));
                ui.label(muted(if self.me.as_ref().is_some_and(|m| m.is_admin) { t!("控制台只能从服务器本机打开，步骤见项目文件 docs/部署与管理.md。") } else { t!("需要更改时，请联系管理员。") }));
            });
        });
    }

    fn edit_budget(&mut self) {
        // 首次设置时从最早一笔付款算起，避免漏掉以前的付款。
        self.budget_edit = Some(self.budget.as_ref().map_or_else(
            || (String::new(), self.list.iter().map(|x| x.0.txn_date).min().unwrap_or_else(crate::ui::today)),
            |b| (Decimal::normalize(&b.total).to_string(), b.since)));
    }
}
