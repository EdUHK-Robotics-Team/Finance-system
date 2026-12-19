//! 团队设定里的管理功能：成员、领域、运行状态、操作记录和两步验证。能不能做由服务端判断，这里只决定显示什么。
use crate::{lang::{t, tr, tr_record}, net::Cmd, theme::*, ui::App};
use eframe::egui::*;
use finance_core::*;
use std::{collections::HashMap, time::{Duration, Instant}};

#[derive(Default)]
pub struct Admin {
    pub info: Option<AdminInfo>,
    /// 收到 `info` 的时间，用来倒数解锁时限。
    at: Option<Instant>,
    asked: Option<Instant>,
    roles: HashMap<i64, RoleChange>,
    code: String,
    pub dialog: Option<Dialog>,
}

#[derive(Clone)]
pub enum Dialog {
    Add(String),
    Member { member: Member, now: MemberEdit },
    NewCategory(String),
    Category { was: Category, now: Category },
    /// 扫码，然后输入动态码确认。
    Setup { reply: TwoFactorReply, code: String },
    /// 只显示一次的恢复码；保存过才能关闭。
    Codes { reply: TwoFactorReply, saved: bool },
    Confirm { disable: bool, code: String },
}

impl Admin {
    pub fn received(&mut self, info: AdminInfo, done: bool) {
        (self.at, self.asked) = (Some(Instant::now()), Some(Instant::now()));
        self.info = Some(info);
        if done { self.roles.clear(); self.dialog = None; }
    }
    pub fn two_factor(&mut self, r: TwoFactorReply) {
        self.dialog = if !r.codes.is_empty() { Some(Dialog::Codes { reply: r, saved: false }) } else if !r.secret.is_empty() { Some(Dialog::Setup { reply: r, code: String::new() }) } else { None };
        self.asked = None;
    }
    /// 管理操作还能用多少秒。
    fn left(&self) -> u64 {
        let (Some(i), Some(at)) = (&self.info, self.at) else { return 0 };
        i.unlocked.saturating_sub(at.elapsed().as_secs())
    }
}

fn health(ui: &mut Ui, name: &str, h: &Health) {
    ui.horizontal_wrapped(|ui| {
        let (mark, c) = if h.ok { (icon::CHECK_CIRCLE, pal().good) } else { (icon::WARNING, pal().red) };
        ui.label(RichText::new(with(mark, name)).color(c));
        ui.label(tr_record(&h.text));
    });
}

/// 固定白底黑码并留白边，夜间外观也能扫。
fn qr(ui: &mut Ui, text: &str) {
    let Ok(q) = qrcodegen::QrCode::encode_text(text, qrcodegen::QrCodeEcc::Medium) else { return };
    let (n, side) = (q.size(), 5.0);
    let (r, _) = ui.allocate_exact_size(Vec2::splat((n + 8) as f32 * side), Sense::hover());
    let mut shapes = vec![Shape::rect_filled(r, 6.0, Color32::WHITE)];
    for y in 0..n { for x in 0..n { if q.get_module(x, y) {
        shapes.push(Shape::rect_filled(Rect::from_min_size(r.min + vec2((x + 4) as f32, (y + 4) as f32) * side, Vec2::splat(side)), 0.0, Color32::BLACK));
    } } }
    ui.painter().extend(shapes);
}

impl App {
    pub fn is_manager(&self) -> bool { self.me.as_ref().is_some_and(|m| m.is_manager()) }

    pub fn admin_cards(&mut self, ui: &mut Ui) {
        let quiet = self.admin.roles.is_empty() && self.admin.dialog.is_none();
        if self.admin.asked.is_none_or(|t| quiet && t.elapsed() > Duration::from_secs(60)) {
            self.admin.asked = Some(Instant::now());
            self.send(Cmd::AdminInfo);
        }
        let Some(info) = self.admin.info.clone() else {
            card(ui, |ui| { heading(ui, icon::USERS_THREE, t!("成员与权限")); ui.label(muted(t!("正在读取…"))); });
            return;
        };
        self.access_card(ui, &info);
        let open = self.admin.left() > 0;
        self.members_card(ui, &info, open);
        self.categories_card(ui, &info, open);
        self.status_card(ui, &info, open);
        self.server_card(ui);
        self.audit_card(ui, &info);
    }

    fn access_card(&mut self, ui: &mut Ui, info: &AdminInfo) {
        card(ui, |ui| {
            heading(ui, icon::SHIELD_CHECK, t!("两步验证"));
            if !info.two_factor {
                ui.label(t!("开启后才能使用下面的管理功能，查看不受影响。需要手机上的验证器，例如 Google、Microsoft 或 Apple 的。"));
                if ui.add_enabled_ui(self.busy == 0, |ui| primary(ui, t!("开启两步验证"))).inner.clicked() { self.send(Cmd::TwoFactor(TwoFactorOp::Start)); }
                return;
            }
            match self.admin.left() {
                0 => {
                    ui.label(t!("输入动态码后，可以使用管理功能 10 分钟。手机不在身边时输入一个恢复码。"));
                    ui.horizontal(|ui| {
                        let r = ui.add(TextEdit::singleline(&mut self.admin.code).hint_text(t!("动态码")).desired_width(140.0).margin(vec2(10.0, 8.0)));
                        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        let ready = self.busy == 0 && !self.admin.code.trim().is_empty();
                        let clicked = ui.add_enabled_ui(ready, |ui| primary(ui, t!("解锁"))).inner.clicked();
                        if ready && (clicked || enter) { let code = std::mem::take(&mut self.admin.code); self.send(Cmd::Unlock(code)); }
                    });
                }
                s => {
                    ui.label(RichText::new(with(icon::CHECK_CIRCLE, t!("管理功能已解锁，还剩 {} 分钟", s.div_ceil(60)))).color(pal().good));
                    ui.ctx().request_repaint_after(Duration::from_secs(5));
                }
            }
            ui.horizontal(|ui| {
                let few = info.codes_left < 3;
                ui.label(RichText::new(t!("剩余 {} 个恢复码", info.codes_left)).size(12.5).color(if few { pal().red } else { pal().muted }));
                if ui.button(t!("重新生成恢复码…")).clicked() { self.admin.dialog = Some(Dialog::Confirm { disable: false, code: String::new() }); }
                if ui.button(t!("关闭两步验证…")).clicked() { self.admin.dialog = Some(Dialog::Confirm { disable: true, code: String::new() }); }
            });
        });
    }

    /// 身份先在这里改好，再一次保存。
    fn members_card(&mut self, ui: &mut Ui, info: &AdminInfo, open: bool) {
        card(ui, |ui| {
            heading(ui, icon::USERS_THREE, t!("成员与权限"));
            let (mine, sys) = (self.my_id(), self.is_sysadmin());
            ScrollArea::horizontal().id_salt("members").show(ui, |ui| Grid::new("members").num_columns(6).spacing(vec2(18.0, 8.0)).striped(true).show(ui, |ui| {
                for h in [t!("姓名"), t!("邮箱"), t!("财务"), t!("管理员"), t!("系统管理员"), ""] { ui.label(muted(h)); }
                ui.end_row();
                for x in &info.members {
                    let was = x.user.roles();
                    let mut now = self.admin.roles.get(&x.user.id).map_or(was, |e| e.now);
                    let name = format!("{}  ({})", x.user.name, x.user.abbr);
                    if x.disabled { ui.label(muted(format!("{name}  {}", t!("已停用")))); } else { ui.label(name); }
                    ui.label(muted(&x.user.email));
                    let can = open && sys && !x.disabled;
                    let why = if sys { t!("先输入动态码解锁；停用的成员不能改身份") } else { t!("只有系统管理员能改身份") };
                    ui.add_enabled(can, Checkbox::new(&mut now.finance, "")).on_disabled_hover_text(why);
                    ui.add_enabled(can, Checkbox::new(&mut now.admin, "")).on_disabled_hover_text(why);
                    ui.add_enabled(can && x.user.id != mine, Checkbox::new(&mut now.sysadmin, "")).on_disabled_hover_text(if x.user.id == mine { t!("不能取消自己的系统管理员权限") } else { why });
                    if ui.add_enabled(open, Button::new(with(icon::PENCIL_SIMPLE, t!("编辑")))).clicked() { self.admin.dialog = Some(Dialog::Member { member: x.clone(), now: x.edit() }); }
                    ui.end_row();
                    if now == was { self.admin.roles.remove(&x.user.id); } else { self.admin.roles.insert(x.user.id, RoleChange { id: x.user.id, was, now }); }
                }
            }));
            if !self.admin.roles.is_empty() {
                let show = |r: Roles| if r == Roles::default() { t!("普通成员").to_string() } else { r.labels().into_iter().map(tr).collect::<Vec<_>>().join("、") };
                let name = |id| info.members.iter().find(|x| x.user.id == id).map_or("", |x| x.user.name.as_str());
                let mut lines: Vec<_> = self.admin.roles.values().map(|e| format!("{}：{} → {}", name(e.id), show(e.was), show(e.now))).collect();
                lines.sort();
                notice(ui, &lines.join("\n"), pal().amber, pal().amber_soft);
                ui.horizontal(|ui| {
                    if ui.add_enabled_ui(open && self.busy == 0, |ui| primary(ui, t!("保存权限"))).inner.clicked() {
                        let changes = self.admin.roles.values().cloned().collect();
                        self.send(Cmd::Admin(AdminOp::SetRoles { changes }));
                    }
                    if ui.button(t!("取消")).clicked() { self.admin.roles.clear(); }
                });
            }
            ui.label(muted(t!("财务：审核和报账。管理员：使用本页的管理功能。系统管理员：另外还能改身份。都不勾选就是普通成员。")));
            if ui.add_enabled(open, Button::new(with(icon::PLUS, t!("添加成员…")))).clicked() { self.admin.dialog = Some(Dialog::Add(String::new())); }
        });
    }

    fn categories_card(&mut self, ui: &mut Ui, info: &AdminInfo, open: bool) {
        card(ui, |ui| {
            heading(ui, icon::CHART_PIE_SLICE, t!("报销领域"));
            ui.label(muted(t!("填报时选择，用于预算看板的花销占比。停用后不能再选，旧申请仍显示原名称；改名会同时改变旧申请显示的名称。")));
            Grid::new("categories").num_columns(3).spacing(vec2(18.0, 8.0)).striped(true).show(ui, |ui| {
                for x in &info.categories {
                    let k = &x.category;
                    if k.archived { ui.label(muted(format!("{}  {}", k.name, t!("已停用")))); } else { ui.label(&k.name); }
                    ui.label(muted(t!("{} 笔", x.count)));
                    if ui.add_enabled(open, Button::new(with(icon::PENCIL_SIMPLE, t!("编辑")))).clicked() { self.admin.dialog = Some(Dialog::Category { was: k.clone(), now: k.clone() }); }
                    ui.end_row();
                }
            });
            if ui.add_enabled(open, Button::new(with(icon::PLUS, t!("添加领域…")))).clicked() { self.admin.dialog = Some(Dialog::NewCategory(String::new())); }
        });
    }

    fn status_card(&mut self, ui: &mut Ui, info: &AdminInfo, open: bool) {
        card(ui, |ui| {
            heading(ui, icon::DATABASE, t!("备份与汇率"));
            health(ui, t!("备份"), &info.backup);
            health(ui, t!("汇率"), &info.fx);
            ui.add_enabled_ui(open && self.busy == 0, |ui| ui.horizontal(|ui| {
                if ui.button(t!("立即备份")).clicked() { self.send(Cmd::Admin(AdminOp::Backup)); }
                if ui.button(t!("重新获取汇率")).clicked() { self.send(Cmd::Admin(AdminOp::RefreshRate)); }
                if ui.button(with(icon::EXPORT, t!("导出全部数据…"))).clicked() {
                    let name = format!("finance-export-{}.zip", chrono::Local::now().format("%Y%m%d-%H%M%S"));
                    if let Some(to) = rfd::FileDialog::new().set_file_name(name).add_filter("ZIP", &["zip"]).save_file() { self.send(Cmd::ExportAll(to)); }
                }
            }));
            ui.label(muted(t!("导出的文件包含全部申请、凭证和成员资料，没有加密。请放在安全的地方，不要发给别人。")));
        });
    }

    fn audit_card(&mut self, ui: &mut Ui, info: &AdminInfo) {
        card(ui, |ui| {
            CollapsingHeader::new(with(icon::CLOCK_COUNTER_CLOCKWISE, t!("操作记录"))).show(ui, |ui| {
                for e in &info.audit {
                    ui.horizontal_wrapped(|ui| { ui.label(muted(&e.at)); ui.label(muted(tr(&e.actor))); ui.label(tr_record(&e.text)); });
                }
            });
        });
    }

    pub fn admin_dialog(&mut self, ctx: &Context) {
        let Some(mut d) = self.admin.dialog.take() else { return };
        let idle = self.busy == 0;
        let (mut close, mut cmd, mut copied) = (false, None, false);
        let mut save_codes = None;
        // 窗口缩到最小时，扫码和恢复码的内容放不下，要能滚动。
        let tall = ctx.screen_rect().height() - 80.0;
        let r = Modal::new("admin".into()).frame(dialog()).show(ctx, |ui| ScrollArea::vertical().max_height(tall).show(ui, |ui| {
            ui.set_width(460.0);
            fn line(ui: &mut Ui, text: &mut String, hint: &str) { ui.add(TextEdit::singleline(text).hint_text(hint).desired_width(f32::INFINITY).margin(vec2(10.0, 8.0))); }
            // 一排按钮：确认、取消。
            let buttons = |ui: &mut Ui, text: &str, ready: bool, close: &mut bool| ui.horizontal(|ui| {
                let ok = ui.add_enabled_ui(idle && ready, |ui| primary(ui, text)).inner.clicked();
                *close |= ui.button(t!("取消")).clicked();
                ok
            }).inner;
            match &mut d {
                Dialog::Add(lines) => {
                    ui.label(strong(t!("添加成员"), 18.0));
                    ui.label(t!("每行一位：邮箱,姓名,缩写。姓名写“常用名 + 姓”；缩写可以不写，会自动生成，例如 Steven Zhang 是 STZ。"));
                    ui.add(TextEdit::multiline(lines).hint_text("steven@example.edu,Steven Zhang").desired_rows(5).desired_width(f32::INFINITY).margin(vec2(10.0, 8.0)));
                    ui.label(muted(t!("新成员都是普通成员。需要其他身份时，由系统管理员添加后再勾选。")));
                    if buttons(ui, t!("添加"), !lines.trim().is_empty(), &mut close) { cmd = Some(Cmd::Admin(AdminOp::AddMembers { lines: lines.clone() })); }
                }
                Dialog::Member { member, now } => {
                    let (me, sys) = (self.my_id() == member.user.id, self.is_sysadmin());
                    let above = member.user.is_sysadmin && !sys;
                    ui.label(strong(t!("编辑成员"), 18.0));
                    ui.label(muted(&member.user.email));
                    ui.label(muted(t!("姓名")));
                    line(ui, &mut now.name, "");
                    ui.label(muted(t!("缩写")));
                    line(ui, &mut now.abbr, "");
                    if now.abbr != member.user.abbr { ui.label(muted(t!("这位成员已有申请的完整编号会一起改用新缩写，序号不变。已经导出的文件不会跟着变。"))); }
                    let why = if me { t!("不能对自己使用") } else { t!("只有系统管理员能这样做") };
                    ui.add_enabled(!me && !above, Checkbox::new(&mut now.disabled, t!("停用（离队时使用，历史申请会保留）"))).on_disabled_hover_text(why);
                    if buttons(ui, t!("保存"), *now != member.edit(), &mut close) { cmd = Some(Cmd::Admin(AdminOp::SaveMember { id: member.user.id, was: member.edit(), now: now.clone() })); }
                    ui.separator();
                    ui.label(muted(if member.bound { t!("重置登录会退出这位成员的所有设备，并允许改用新的 Google 账号登录。电脑丢失或换账号时使用。") } else { t!("这位成员还没有登录过。") }));
                    if ui.add_enabled_ui(idle && member.bound && !me && !above, |ui| danger(ui, t!("重置登录"))).inner.on_disabled_hover_text(why).clicked() { cmd = Some(Cmd::Admin(AdminOp::ResetLogin { id: member.user.id })); }
                }
                Dialog::NewCategory(name) => {
                    ui.label(strong(t!("添加领域"), 18.0));
                    line(ui, name, t!("名称，最多 30 个字"));
                    if buttons(ui, t!("添加"), !name.trim().is_empty(), &mut close) { cmd = Some(Cmd::Admin(AdminOp::AddCategory { name: name.clone() })); }
                }
                Dialog::Category { was, now } => {
                    ui.label(strong(t!("编辑领域"), 18.0));
                    line(ui, &mut now.name, "");
                    ui.checkbox(&mut now.archived, t!("停用（不能再选，旧申请仍显示）"));
                    if buttons(ui, t!("保存"), was != now, &mut close) { cmd = Some(Cmd::Admin(AdminOp::SaveCategory { was: was.clone(), now: now.clone() })); }
                }
                Dialog::Setup { reply, code } => {
                    ui.label(strong(t!("开启两步验证"), 18.0));
                    ui.label(t!("1. 用手机上的验证器扫描二维码"));
                    ui.vertical_centered(|ui| qr(ui, &reply.uri));
                    CollapsingHeader::new(t!("无法扫描？手动输入密钥")).show(ui, |ui| {
                        let grouped = reply.secret.as_bytes().chunks(4).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join(" ");
                        ui.label(RichText::new(grouped).monospace());
                        ui.label(muted(t!("类型：基于时间，6 位，30 秒，SHA-1")));
                        if ui.button(with(icon::COPY, t!("复制密钥"))).clicked() { ctx.copy_text(reply.secret.clone()); copied = true; }
                    });
                    ui.label(t!("2. 输入验证器显示的 6 位动态码"));
                    line(ui, code, t!("动态码"));
                    ui.label(muted(t!("确认之前不会生效。开启后，这个账号在其他电脑上的登录会退出，还没上传的内容会保留。")));
                    if buttons(ui, t!("确认开启"), !code.trim().is_empty(), &mut close) { cmd = Some(Cmd::TwoFactor(TwoFactorOp::Enable { code: std::mem::take(code) })); }
                }
                Dialog::Codes { reply, saved } => {
                    ui.label(strong(t!("保存恢复码"), 18.0));
                    notice(ui, t!("只显示这一次，关闭后无法再查看。"), pal().red, pal().red_soft);
                    ui.label(t!("手机丢失或不在身边时，用其中一个代替动态码，每个只能用一次。"));
                    ui.columns(2, |c| for (i, x) in reply.codes.iter().enumerate() { c[i % 2].label(RichText::new(x).monospace().size(16.0)); });
                    if primary(ui, &with(icon::DOWNLOAD_SIMPLE, t!("保存为 txt…"))).clicked() { save_codes = Some(reply.text.clone()); }
                    ui.checkbox(saved, t!("我已保存好恢复码"));
                    if ui.add_enabled(*saved, Button::new(t!("完成"))).clicked() { close = true; }
                }
                Dialog::Confirm { disable, code } => {
                    ui.label(strong(if *disable { t!("关闭两步验证") } else { t!("重新生成恢复码") }, 18.0));
                    ui.label(if *disable { t!("关闭后不能使用管理功能，恢复码也会作废。") } else { t!("旧的恢复码会全部作废。") });
                    line(ui, code, t!("动态码或恢复码"));
                    if buttons(ui, t!("确认"), !code.trim().is_empty(), &mut close) {
                        let code = std::mem::take(code);
                        cmd = Some(Cmd::TwoFactor(if *disable { TwoFactorOp::Disable { code } } else { TwoFactorOp::NewCodes { code } }));
                    }
                }
            }
        }));
        if copied { self.toast(t!("已复制"), false); }
        if let Some(text) = save_codes {
            if let Some(to) = rfd::FileDialog::new().set_file_name("finance-recovery-codes.txt").add_filter("TXT", &["txt"]).save_file() {
                match std::fs::write(&to, text) {
                    Ok(()) => { if let Dialog::Codes { saved, .. } = &mut d { *saved = true; } self.toast(t!("恢复码已保存"), false); }
                    Err(e) => self.toast(t!("保存失败：{e}"), true),
                }
            }
        }
        // 恢复码没保存时，点空白处或按 Esc 都不能关掉。
        close |= r.should_close() && !matches!(d, Dialog::Codes { .. });
        if !close { self.admin.dialog = Some(d); }
        if let Some(c) = cmd { self.send(c); }
    }
}
