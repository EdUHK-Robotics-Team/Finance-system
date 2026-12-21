use crate::{lang::{self, t, tr, tr_record, Show}, settings::{team_logo, Prefs}, net::{self, Cmd, Msg, Worker}, store::Store, theme::*, tour::{spot_rect, Tour}};
use chrono::NaiveDate;
use eframe::egui::{self, *};
use finance_core::*;
use rust_decimal::Decimal;
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    sync::{atomic::{AtomicBool, Ordering}, mpsc::{channel, Receiver, Sender}, Arc, Mutex},
    time::{Duration, Instant},
};

#[derive(Clone, PartialEq)]
pub enum Page { Mine, Review, Budget, Export, Team, Settings, Detail(String) }

pub struct BomImport { pub file: String, pub bom: bom::Bom, pub boards: u32 }

pub struct App {
    pub store: Arc<Mutex<Store>>,
    pub tx: Sender<Cmd>,
    msgs: Receiver<Msg>,
    pub(crate) msg_tx: Sender<Msg>,
    pub me: Option<User>,
    pub list: Vec<(Payment, bool)>,
    /// 待上传的图片：编号、所属申请、类型、SHA-256。
    pub pending: Vec<(String, String, EvidenceKind, String)>,
    pub page: Page,
    pub back: Page,
    pub edit: Option<Payment>,
    pub note: String,
    pub bom: Option<BomImport>,
    pub confirm_delete: bool,
    pub viewer: Option<String>,
    pub textures: HashMap<String, TextureHandle>,
    pub fetching: HashSet<String>,
    pub fx: HashMap<(NaiveDate, Currency), RateInfo>,
    pub fx_asked: HashMap<(NaiveDate, Currency), Instant>,
    fx_alert: Option<String>,
    backup_alert: Option<String>,
    outdated: Option<String>,
    pub(crate) update: crate::update::Updates,
    pub(crate) server_version: String,
    pub(crate) admin: crate::admin::Admin,
    pub(crate) offline: Option<String>,
    pub(crate) busy: usize,
    pub(crate) next_sync: Instant,
    pub(crate) last_sync: Option<chrono::DateTime<chrono::Local>>,
    toasts: Vec<(String, bool, Instant)>,
    search: String,
    filter: Option<Status>,
    picked: BTreeSet<String>,
    export_status: Status,
    export_evidence: bool,
    rate_date: NaiveDate,
    rate_ccy: Currency,
    rate_text: String,
    rate_note: String,
    pub server: String,
    token: String,
    login: Option<Arc<AtomicBool>>,
    pub confirm_logout: bool,
    rate_check: Option<(net::Approval, RateCheck)>,
    #[cfg(not(any(windows, target_os = "macos")))]
    pub confirm_purge: bool,
    #[cfg(any(windows, target_os = "macos"))]
    pub local: crate::local::Manager,
    /// 等待二次确认的“标记为已报销”。
    confirm_paid: Option<Vec<Payment>>,
    /// 等待选择部门的一批申请。
    confirm_send: Option<(Vec<Payment>, Option<Department>)>,
    /// 各部门已提交的次数；还没和服务器同步过时为空。
    submitted: Vec<DepartmentCount>,
    paid_changed: bool,
    /// 正在审核的申请，以及打开时（或上次确认核对时）的内容标识。
    pub reviewed: Option<(String, String)>,
    /// 无法解码的凭证。
    pub broken: HashSet<String>,
    paid_checked: bool,
    pub budget: Option<Budget>,
    pub categories: Vec<Category>,
    /// 正在编辑的预算：金额与起始日。
    pub budget_edit: Option<(String, NaiveDate)>,
    pub ai_help: bool,
    pub prefs: Prefs,
    pub new_open: bool,
    /// 正在进行的新手引导。
    pub tour: Option<Tour>,
    pub logo: Option<TextureHandle>,
    emblem: Option<TextureHandle>,
}

/// CLI 与本程序装在同一目录。
fn ai_prompt() -> Option<String> {
    let cli = std::env::current_exe().ok()?.with_file_name(format!("eduhk-finance-cli{}", std::env::consts::EXE_SUFFIX));
    cli.is_file().then(|| t!("请帮我填写 EdUHK Robotics 报销。先运行 \"{}\" guide 并完整阅读说明，严格按说明操作。\n\n特别注意：商品 title 必须写商品页上的完整标题，逐字照抄，一个字都不能改、不能删、不能概括或翻译。看不全标题就来问我，不要自己补。\n\n填好后先把全部内容列给我核对，我同意后再提交。", cli.display()))
}

pub fn today() -> NaiveDate { chrono::Utc::now().with_timezone(&chrono::FixedOffset::east_opt(28800).unwrap()).date_naive() }

impl App {
    pub fn new(ctx: &Context, store: Store) -> Self {
        let me = store.token().and(store.get("me")).and_then(|m| serde_json::from_str(&m).ok());
        let server = store.get("server").unwrap_or_else(|| option_env!("FINANCE_SERVER_URL").unwrap_or("").into());
        let budget = store.get("budget").and_then(|b| serde_json::from_str(&b).ok()).flatten();
        let categories = store.get("categories").and_then(|c| serde_json::from_str(&c).ok()).unwrap_or_default();
        let prefs: Prefs = store.get("prefs").and_then(|p| serde_json::from_str(&p).ok()).unwrap_or_default();
        prefs.apply(ctx);
        #[cfg(any(windows, target_os = "macos"))]
        let local = crate::local::Manager::settings(&store);
        let store = Arc::new(Mutex::new(store));
        let (tx, rx) = channel();
        let (msg_tx, msgs) = channel();
        let w = Worker { store: store.clone(), tx: msg_tx.clone(), ctx: ctx.clone() };
        std::thread::spawn(move || w.run(rx));
        let mut a = App {
            store, tx, msgs, msg_tx, me, list: vec![], pending: vec![], page: Page::Mine, back: Page::Mine, edit: None, note: String::new(), bom: None,
            confirm_delete: false, viewer: None, textures: HashMap::new(), fetching: HashSet::new(), fx: HashMap::new(), fx_asked: HashMap::new(),
            fx_alert: None, backup_alert: None, outdated: None, update: Default::default(), server_version: String::new(), admin: Default::default(), offline: None, busy: 0, next_sync: Instant::now(), last_sync: None, toasts: vec![], search: String::new(), filter: None,
            picked: BTreeSet::new(), export_status: Status::Approved, export_evidence: true, rate_date: today(), rate_ccy: Currency::Cny,
            rate_text: String::new(), rate_note: String::new(), server, token: String::new(), login: None, confirm_logout: false, rate_check: None,
            #[cfg(not(any(windows, target_os = "macos")))]
            confirm_purge: false,
            #[cfg(any(windows, target_os = "macos"))]
            local,
            confirm_paid: None, confirm_send: None, submitted: vec![], paid_changed: false, reviewed: None, broken: HashSet::new(), paid_checked: false, budget, categories, budget_edit: None, ai_help: false, prefs, new_open: false, tour: None,
            logo: team_logo(ctx),
            emblem: texture(ctx, "emblem", include_bytes!("../assets/team-emblem.png"), 256),
        };
        a.reload();
        a
    }

    pub fn send(&mut self, c: Cmd) {
        self.busy += 1;
        let _ = self.tx.send(c);
    }
    pub fn toast(&mut self, text: impl Into<String>, error: bool) {
        let text = text.into();
        self.toasts.retain(|t| t.0 != text);
        self.toasts.push((text, error, Instant::now()));
    }
    pub fn ask_paid(&mut self, list: &[Payment]) { self.confirm_paid = Some(list.to_vec()); self.paid_checked = false; self.paid_changed = false; }
    pub fn ask_send(&mut self, list: &[Payment]) { self.confirm_send = Some((list.to_vec(), None)); self.paid_changed = false; }
    pub fn is_finance(&self) -> bool { self.me.as_ref().is_some_and(|m| m.is_finance) }
    pub fn is_sysadmin(&self) -> bool { self.me.as_ref().is_some_and(|m| m.is_sysadmin) }
    pub fn my_id(&self) -> i64 { self.me.as_ref().map(|m| m.id).unwrap_or(-1) }
    pub fn soon(&mut self) { self.next_sync = Instant::now() + Duration::from_secs(2); }

    pub fn reload(&mut self) {
        let s = self.store.lock().unwrap();
        match s.payments() {
            Ok(mut l) => { l.sort_by(|a, b| (b.0.seq.unwrap_or(i64::MAX), &b.0.updated_at).cmp(&(a.0.seq.unwrap_or(i64::MAX), &a.0.updated_at))); self.list = l; }
            Err(e) => { let m = t!("本地缓存读取失败：{e}"); drop(s); return self.toast(m, true); }
        }
        self.pending = s.pending().unwrap_or_default().into_iter().map(|p| (p.id, p.payment, p.kind, crate::store::sha256(&p.jpeg))).collect();
        // 引导里的示例不在缓存中，不能当成“已被删除”而关掉。
        if self.tour.is_some() { return; }
        // 打开中的编辑内容以用户输入为准，只刷新服务器字段。
        if let Some(e) = &mut self.edit {
            match self.list.iter().find(|x| x.0.id == e.id) {
                Some((p, dirty)) => {
                    let mut n = p.clone();
                    // 上传后内容相同则保留输入框原文，避免正在输入的空格消失；别的设备改过则显示新内容。
                    if *dirty || p.same_content(e) { n.copy_editable_from(e); }
                    *e = n;
                }
                None => { self.edit = None; self.page = self.back.clone(); }
            }
        }
    }

    pub fn save_edit(&mut self) {
        // 引导里的示例绝不能写进缓存，否则会被上传。
        if self.tour.is_some() { return; }
        let Some(e) = &self.edit else { return };
        let r = self.store.lock().unwrap().save_local(e);
        match r { Ok(()) => { self.reload(); self.soon(); } Err(e) => self.toast(t!("保存失败：{e}"), true) }
    }

    pub fn open_payment(&mut self, id: &str) {
        let Some((p, _)) = self.list.iter().find(|x| x.0.id == id) else { return };
        self.edit = Some(p.clone());
        self.note.clear();
        self.confirm_delete = false;
        self.back = if matches!(self.page, Page::Detail(_)) { Page::Mine } else { self.page.clone() };
        self.reviewed = None;
        self.page = Page::Detail(id.into());
    }

    pub fn create(&mut self, kind: Kind) {
        let mut p = Payment::new(uuid::Uuid::new_v4().to_string(), kind, today());
        let me = self.me.as_ref().unwrap();
        (p.owner_id, p.owner_name, p.owner_abbr) = (me.id, me.name.clone(), me.abbr.clone());
        if let Some((last, _)) = self.list.iter().find(|x| x.0.owner_id == me.id && x.0.seq.is_some()) {
            (p.platform, p.pay_method, p.card_no, p.currency) = (last.platform, last.pay_method, last.card_no.clone(), last.currency);
            p.platform_other = last.platform_other.clone();
            p.tidy_card();
        }
        let id = p.id.clone();
        self.edit = Some(p);
        self.save_edit();
        self.page = Page::Mine;
        self.open_payment(&id);
    }

    /// 当前应使用的汇率：已锁定的优先，否则向服务器查询当日汇率估算。
    pub fn rate_for(&mut self, p: &Payment) -> Option<RateInfo> {
        if let Some(r) = p.rate {
            return Some(RateInfo { date: p.txn_date, currency: p.currency, rate: Some(r), source: p.rate_source, note: p.rate_note.clone() });
        }
        if p.currency == Currency::Hkd {
            return Some(RateInfo { date: p.txn_date, currency: p.currency, rate: Some(Decimal::ONE), source: RateSource::Hkd, note: t!("港币无需折算").into() });
        }
        let k = (p.txn_date, p.currency);
        if self.fx_asked.get(&k).is_none_or(|t| t.elapsed() > Duration::from_secs(300)) && p.txn_date <= today() {
            self.fx_asked.insert(k, Instant::now());
            self.send(Cmd::Fx(k.0, k.1));
        }
        self.fx.get(&k).cloned()
    }

    fn pump(&mut self, ctx: &Context) {
        while let Ok(m) = self.msgs.try_recv() {
            match m {
                Msg::LoggedIn(server, s) => {
                    // 以发起登录时的地址为准：等待期间输入框可能被改过，令牌不能发给别的服务器。
                    self.server = server;
                    self.login = None;
                    let r = self.store.lock().unwrap().sign_in(&self.server, &s.user, &s.token);
                    if let Err(e) = r { self.toast(t!("无法保存登录状态：{e}"), true); continue; }
                    #[cfg(any(windows, target_os = "macos"))]
                    { self.local.clear_review(); self.local.fresh=false; }
                    self.me = Some(s.user);
                    self.budget = None;
                    self.token.clear();
                    self.page = Page::Mine;
                    self.next_sync = Instant::now();
                    self.reload();
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                }
                #[cfg(target_os = "macos")]
                Msg::RestoreReview(lines) => self.local.review=Some(lines),
                Msg::Synced { me, fx_alert, backup_alert, today_rate, budget, submitted, categories, min_client, server_version } => {
                    self.submitted = submitted;
                    self.server_version = server_version;
                    self.outdated = older_than(env!("CARGO_PKG_VERSION"), &min_client).then_some(min_client);
                    self.budget = budget;
                    self.categories = categories;
                    self.me = Some(me);
                    if !self.prefs.toured && self.tour.is_none() { self.start_tour(); }
                    self.fx_alert = fx_alert;
                    self.backup_alert = backup_alert;
                    self.fx.insert((today_rate.date, today_rate.currency), today_rate);
                    self.offline = None;
                    self.last_sync = Some(chrono::Local::now());
                }
                Msg::SentTo(ids) => if self.page == Page::Export { self.export_status = Status::Sent; self.picked = ids.into_iter().collect(); },
                Msg::Acted(id, seen) => if self.reviewed.as_ref().is_some_and(|r| r.0 == id) { self.reviewed = Some((id, seen)); },
                Msg::Admin(i, done) => self.admin.received(i, done),
                Msg::TwoFactor(r) => self.admin.two_factor(r),
                Msg::Update(u) => self.update.state = u,
                Msg::ServerUpdate(v) => self.update.server = v,
                Msg::CheckRate(a, c) => self.rate_check = Some((a, c)),
                Msg::Offline(e) => self.offline = Some(e),
                Msg::Changed => self.reload(),
                Msg::Evidence(id) => { self.fetching.remove(&id); }
                Msg::Fx(r) => { self.fx.insert((r.date, r.currency), r); }
                Msg::Info(s) => self.toast(s, false),
                Msg::Error(s) => { self.login = None; self.toast(s, true); }
                Msg::SessionEnded(refused) => {
                    self.me = None;
                    self.tour = None;
                    self.edit = None;
                    self.page = Page::Mine;
                    self.list.clear();
                    self.textures.clear();
                    self.budget = None;
                    self.backup_alert = None;
                    self.rate_check = None;
                    self.admin = Default::default();
                    if refused { self.toast(t!("登录已失效，请重新登录。还没上传的内容保留在本机，登录后会继续上传。"), true); } else { self.toast(t!("已退出登录"), false); }
                }
                Msg::Purged => ctx.send_viewport_cmd(ViewportCommand::Close),
                Msg::Done => self.busy = self.busy.saturating_sub(1),
            }
        }
        #[cfg(any(windows, target_os = "macos"))]
        if self.local.active() || self.local.reviewing() { return; }
        if self.me.is_some() && self.busy == 0 && Instant::now() >= self.next_sync {
            self.next_sync = Instant::now() + Duration::from_secs(30);
            self.send(Cmd::Sync);
        }
        ctx.request_repaint_after(Duration::from_secs(1));
    }

    fn login_fields(&mut self,ui:&mut Ui,ctx:&Context) {
        ui.with_layout(Layout::top_down(Align::Min), |ui| {
            ui.label(muted(t!("服务器地址")));
            let unlocked = self.store.lock().unwrap().get("restore_server").is_none();
            ui.add_enabled(unlocked, TextEdit::singleline(&mut self.server).hint_text("https://finance.example.com").desired_width(f32::INFINITY).margin(vec2(10.0, 8.0)));
            let s = self.server.trim();
            if s.starts_with("http://") && !server_ok(s) {
                ui.label(RichText::new(t!("http 连接未加密，不能登录，请改用 https")).size(12.5).color(pal().red));
            }
        });
        ui.add_space(8.0);
        if let Some(c) = &self.login {
            ui.horizontal(|ui| { ui.spinner(); ui.label(t!("请在浏览器中完成登录…")); });
            if ui.button(t!("取消")).clicked() { c.store(true, Ordering::Relaxed); }
        } else if ui.add_sized([ui.available_width(),36.],Button::new(strong(with(icon::GOOGLE_LOGO,t!("使用 Google 账号登录")),14.).color(Color32::WHITE)).fill(pal().mint_fill)).clicked() {
            self.server = self.server.trim().trim_end_matches('/').to_string();
            if !server_ok(&self.server) { self.toast(t!("请填写服务器地址，以 https:// 开头"), true); }
            else {
                let cancel = Arc::new(AtomicBool::new(false));
                self.login = Some(cancel.clone());
                let (server, tx, ctx) = (self.server.clone(), self.msg_tx.clone(), ctx.clone());
                std::thread::spawn(move || {
                    let _ = tx.send(match net::google_login(&server, &cancel) { Ok(s) => Msg::LoggedIn(server, s), Err(e) => Msg::Error(format!("{e:#}")) });
                    ctx.request_repaint();
                });
            }
        }
        ui.add_space(10.0);
    }
    fn emergency(&mut self,ui:&mut Ui) {
        CollapsingHeader::new(muted(t!("使用管理员提供的应急口令"))).id_salt("token").show(ui, |ui| {
            let login = ui.horizontal(|ui| {
                ui.add(TextEdit::singleline(&mut self.token).password(true).hint_text(t!("口令"))
                    .margin(vec2(10., 7.)).desired_width((ui.available_width() - 96.).max(100.)));
                ui.button(t!("登录")).clicked()
            }).inner;
            if login && !self.token.trim().is_empty() {
                self.server = self.server.trim().trim_end_matches('/').to_string();
                let (server, token, tx, ctx) = (self.server.clone(), self.token.trim().to_string(), self.msg_tx.clone(), ui.ctx().clone());
                std::thread::spawn(move || {
                    let _ = tx.send(match net::token_login(&server, &token) { Ok(s) => Msg::LoggedIn(server, s), Err(e) => Msg::Error(format!("{e:#}")) });
                    ctx.request_repaint();
                });
            }
        });
    }

    #[cfg(any(windows, target_os = "macos"))]
    fn login_screen(&mut self,ctx:&Context) {
        use crate::local::{self,link};
        let logo=self.logo.clone();
        let dir=self.store.lock().unwrap().dir().to_owned();
        local::welcome(ctx,&logo,|ui|{
            if self.local.fresh {
                ui.label(strong(t!("登录财务系统"),24.));
                ui.label(muted(t!("填写管理员提供的服务器地址，使用队伍登记的账号登录。")));
            } else {
                ui.label(strong(t!("欢迎回来"),24.));
                ui.label(muted(t!("已找到这台电脑上的资料，将沿用原位置。")));
            }
            self.login_fields(ui,ctx);
            ui.horizontal(|ui|{
                ui.label(strong(t!("本机资料"),14.));
                ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                    if ui.add_enabled_ui(self.login.is_none(),|ui|link(ui,icon::GEAR_SIX,t!("管理资料…"))).inner { self.local.manage(); }
                });
            });
            local::location_box(ui,&dir,local::name(&dir),None);
            ui.separator();
            CollapsingHeader::new(muted(t!("语言与外观"))).id_salt("look").show(ui, |ui| self.appearance(ui));
            self.emergency(ui);
        });
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    fn login_screen(&mut self, ctx: &Context) {
        CentralPanel::default().frame(Frame::new().fill(pal().bg)).show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space((ui.available_height() * 0.5 - 250.0).max(20.0));
                ui.set_max_width(430.0);
                Frame::new().fill(pal().card).stroke(Stroke::new(1.0_f32, pal().line)).corner_radius(20).inner_margin(34)
                    .shadow(Shadow { offset: [0, 12], blur: 40, spread: 0, color: Color32::from_black_alpha(18) }).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    crate::settings::show_logo(ui, &self.logo);
                    ui.add_space(18.0);
                    ui.label(strong(t!("财务系统"), 24.0));
                    ui.label(muted(t!("报销与采购申请")));
                    ui.add_space(18.0);
                    self.login_fields(ui,ctx);
                    CollapsingHeader::new(muted(t!("语言与外观"))).id_salt("look").show(ui, |ui| self.appearance(ui));
                    self.emergency(ui);
                });
            });
        });
    }

    fn sidebar(&mut self, ctx: &Context) {
        SidePanel::left("side").exact_width(214.0).resizable(false).show_separator_line(false).frame(Frame::new().fill(pal().side).inner_margin(16)).show(ctx, |ui| {
            ui.horizontal(|ui| {
                if let Some(e) = &self.emblem { ui.add(Image::new(e).fit_to_exact_size(vec2(40.0, 40.0))); }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.add_space(2.0);
                    ui.label(strong("Finance", 17.0).color(Color32::WHITE));
                    ui.label(RichText::new("EdUHK Robotics").size(11.5).color(Color32::from_white_alpha(150)));
                });
            });
            ui.add_space(18.0);
            #[cfg(any(windows, target_os = "macos"))]
            { ui.spacing_mut().item_spacing.y=4.; }
            let new = ui.add_sized([182.0, 38.0], egui::Button::new(strong(with(icon::PLUS, t!("新建")), 14.0).color(Color32::WHITE)).fill(pal().mint_fill).stroke(Stroke::NONE));
            spot_rect(ui, "new", new.rect);
            if new.clicked() { self.new_open = true; }
            ui.add_space(14.0);
            let todo = self.list.iter().filter(|(p, _)| matches!(p.status, Status::Submitted | Status::FinalReview)).count();
            let (finance, admin) = (self.is_finance(), self.is_manager());
            let mut nav = vec![(Page::Mine, icon::FILES, t!("我的申请"), 0)];
            if finance {
                nav.extend([(Page::Review, icon::LIST_CHECKS, t!("审核"), todo), (Page::Budget, icon::CHART_PIE_SLICE, t!("预算看板"), 0), (Page::Export, icon::EXPORT, t!("导出报账"), 0)]);
            }
            let current = if let Page::Detail(_) = self.page { self.back.clone() } else { self.page.clone() };
            for (p, icon, label, n) in nav { self.nav(ui, p, icon, label, n, &current); }
            ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                #[cfg(any(windows, target_os = "macos"))]
                {
                    let (r,_) = ui.allocate_exact_size(vec2(182.,57.),Sense::hover());
                    crate::local::credit(ui,r.shrink2(vec2(6.,0.)),true);
                    ui.separator();
                }
                let dim = Color32::from_white_alpha(150);
                let unsent = self.list.iter().filter(|x| x.1).count() + self.pending.len();
                let warn = Color32::from_rgb(255, 196, 110);
                let (mark, text, c) = match (&self.offline, unsent) {
                    (Some(_), n) => (icon::CLOUD_SLASH, if n > 0 { t!("离线，{n} 项待上传") } else { t!("离线，显示本地缓存").into() }, warn),
                    (None, n) if n > 0 => (icon::CLOUD_ARROW_UP, t!("{n} 项待上传"), warn),
                    _ => (if self.last_sync.is_some() { icon::CLOUD_CHECK } else { icon::ARROWS_CLOCKWISE }, self.last_sync.map(|t| t!("已同步 {}", t.format("%H:%M"))).unwrap_or(t!("正在连接…").into()), Color32::from_rgb(120, 220, 175)),
                };
                let sync = ui.add(Label::new(RichText::new(with(mark, text)).size(12.0).color(c)).selectable(false).sense(Sense::click())).on_hover_cursor(CursorIcon::PointingHand).on_hover_text(t!("点击立即同步"));
                spot_rect(ui, "sync", sync.rect);
                if sync.clicked() { self.next_sync = Instant::now(); }
                if let Some(m) = &self.me {
                    ui.add(Label::new(RichText::new(&m.email).size(11.5).color(dim)).truncate()).on_hover_text(&m.email);
                    ui.add(Label::new(strong(format!("{}  {}", m.name, m.abbr), 14.0).color(Color32::WHITE)).truncate()).on_hover_text(&m.name);
                }
                ui.add_space(8.0);
                self.nav(ui, Page::Settings, icon::GEAR_SIX, t!("软件设定"), 0, &current);
                if finance || admin { self.nav(ui, Page::Team, icon::USERS_THREE, t!("团队设定"), 0, &current); }
            });
        });
    }

    /// n 大于 0 时在右侧显示待处理数量。
    #[allow(clippy::too_many_arguments)]
    fn nav(&mut self, ui: &mut Ui, p: Page, icon: &str, label: &str, n: usize, current: &Page) {
        let on = p == *current;
        let (r, hit) = ui.allocate_exact_size(vec2(182.0, 36.0), Sense::click());
        spot_rect(ui, match p { Page::Mine => "mine", Page::Review => "review", Page::Export => "export", Page::Team => "team", _ => "" }, r);
        if on || hit.hovered() { ui.painter().rect_filled(r, 8, if on { pal().side_on } else { Color32::from_white_alpha(10) }); }
        let color = if on { Color32::WHITE } else { Color32::from_white_alpha(185) };
        ui.painter().text(pos2(r.left() + 12.0, r.center().y), Align2::LEFT_CENTER, icon, FontId::proportional(18.0), color);
        ui.painter().text(pos2(r.left() + 40.0, r.center().y), Align2::LEFT_CENTER, label, FontId::proportional(14.0), color);
        if n > 0 {
            let text = ui.painter().layout_no_wrap(n.to_string(), FontId::new(12.0, bold()), Color32::WHITE);
            let pill = Rect::from_center_size(pos2(r.right() - 22.0, r.center().y), vec2((text.size().x + 12.0).max(20.0), 20.0));
            ui.painter().rect_filled(pill, 10, pal().mint_fill);
            ui.painter().galley(pill.center() - text.size() * 0.5, text, Color32::WHITE);
        }
        let spoken = if n > 0 { format!("{label} {n}") } else { label.to_string() };
        hit.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, &spoken));
        if hit.on_hover_cursor(CursorIcon::PointingHand).clicked() { self.page = p; self.edit = None; self.filter = None; }
    }

    fn row(&mut self, ui: &mut Ui, p: &Payment, dirty: bool, owner: bool) {
        let rate = p.rate;
        let r = Frame::new().fill(pal().card).stroke(Stroke::new(1.0_f32, pal().line)).corner_radius(12).inner_margin(Margin::symmetric(18, 12)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(vec2((ui.available_width() - if p.rate_source == RateSource::Fallback { 350.0 } else { 260.0 }).max(200.0), 44.0), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.add(Label::new(strong(lang::headline(p), 15.0)).truncate().selectable(false));
                    let mut sub = format!("{}   ·   {}   ·   {}", p.code().unwrap_or_else(|| t!("未编号").into()), lang::platform(p), p.txn_date);
                    if owner { sub = format!("{}   ·   {sub}", p.owner_name); }
                    if let Some(c) = category_name(&self.categories, p.category.as_deref()) { sub += &format!("   ·   {c}"); }
                    if p.kind == Kind::Purchase { sub += t!("   ·   采购"); }
                    if dirty { sub += t!("   ·   待上传"); }
                    // 放在最后：太长时只截断它，不挤掉其他信息。
                    if !p.note.trim().is_empty() { sub += &format!("   ·   {}", lang::title(p)); }
                    ui.add(Label::new(muted(sub)).truncate().selectable(false));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    { let chip = status_chip(ui, p.stage(), &p.stage().show()); if let Some(s) = &p.submission { chip.on_hover_text(tr(&s.label())); } }
                    if p.rate_source == RateSource::Fallback { chip(ui, "Fallback", pal().amber, pal().amber_soft).on_hover_text(tr_record(&p.rate_note)); }
                    ui.with_layout(Layout::top_down(Align::Max), |ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        let orig = format!("{} {}", p.currency.display_code(), money(p.total()));
                        match p.total_hkd(rate) {
                            Some(h) => { ui.add(Label::new(strong(format!("HK$ {}", money(h)), 15.0)).selectable(false)); ui.add(Label::new(muted(orig)).selectable(false)); }
                            None => { ui.add(Label::new(strong(orig, 15.0)).selectable(false)); }
                        }
                    });
                });
            });
        }).response.interact(Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        if r.hovered() { ui.painter().rect_stroke(r.rect, 12, Stroke::new(1.5_f32, pal().mint), StrokeKind::Inside); }
        if r.clicked() { self.open_payment(&p.id); }
    }

    fn list_page(&mut self, ui: &mut Ui, review: bool) {
        ui.horizontal(|ui| {
            ui.label(strong(if review { t!("审核") } else { t!("我的申请") }, 24.0));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add(TextEdit::singleline(&mut self.search).hint_text(with(icon::MAGNIFYING_GLASS, t!("搜索编号、备注、商品、姓名"))).desired_width(220.0).margin(vec2(10.0, 7.0)));
            });
        });
        let mine = self.my_id();
        let scope: Vec<_> = self.list.iter().filter(|(p, _)| if review { p.status != Status::Draft } else { p.owner_id == mine }).cloned().collect();
        let waiting = |s: Status| matches!(s, Status::Submitted | Status::FinalReview);
        ui.horizontal_wrapped(|ui| {
            if ui.selectable_label(self.filter.is_none(), if review { t!("待我处理") } else { t!("全部") }).clicked() { self.filter = None; }
            for s in Status::ALL {
                let n = scope.iter().filter(|x| x.0.stage() == *s).count();
                if n > 0 && ui.selectable_label(self.filter == Some(*s), format!("{} {n}", s.show())).clicked() { self.filter = Some(*s); }
            }
        });
        ui.add_space(6.0);
        let q = self.search.trim().to_lowercase();
        let shown: Vec<_> = scope.into_iter().filter(|(p, _)| match self.filter { Some(s) => p.stage() == s, None => !review || waiting(p.status) })
            .filter(|(p, _)| q.is_empty() || format!("{} {} {} {}", p.code().unwrap_or_default(), p.owner_name, p.note, p.products.iter().map(|x| x.title.as_str()).collect::<String>()).to_lowercase().contains(&q)).collect();
        if shown.is_empty() {
            ui.vertical_centered(|ui| {
                ui.add_space(90.0);
                ui.label(RichText::new(if review { icon::CHECKS } else { icon::RECEIPT }).size(52.0).color(pal().muted));
                ui.label(strong(if review { t!("没有需要处理的申请") } else { t!("这里还没有申请") }, 17.0));
                if !review { ui.label(muted(t!("点左上角的“新建”开始。"))); }
            });
        }
        ScrollArea::vertical().auto_shrink(false).show_rows(ui, 70.0, shown.len(), |ui, range| {
            for (p, d) in &shown[range] { self.row(ui, p, *d, review); }
        });
    }

    fn export_page(&mut self, ui: &mut Ui) {
        ui.label(strong(t!("导出报账"), 24.0));
        ui.horizontal(|ui| {
            for s in [Status::Approved, Status::Sent, Status::Paid] {
                if ui.selectable_label(self.export_status == s, s.show()).clicked() { self.export_status = s; self.picked.clear(); }
            }
        });
        let mut ps: Vec<Payment> = self.list.iter().map(|x| &x.0).filter(|p| p.stage() == self.export_status).cloned().collect();
        ps.sort_by_key(|p| p.seq);
        self.picked.retain(|id| ps.iter().any(|p| p.id == *id));
        let chosen: Vec<&Payment> = ps.iter().filter(|p| self.picked.contains(&p.id)).collect();
        let total: Decimal = chosen.iter().filter_map(|p| p.total_hkd(p.rate)).sum();
        let fallback = chosen.iter().filter(|p| p.rate_source == RateSource::Fallback).count();
        let ids: Vec<String> = chosen.iter().map(|p| p.id.clone()).collect();
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(strong(format!("HK$ {}", money(total)), 22.0));
                    ui.label(muted(t!("已选 {} / {} 笔", ids.len(), ps.len())));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_enabled_ui(!ids.is_empty() && self.busy == 0, |ui| {
                        if primary(ui, &with(icon::FILE_XLS, t!("导出 Excel + FO 表"))).clicked() {
                            if let Some(dir) = rfd::FileDialog::new().set_title(t!("选择导出位置")).pick_folder() { self.send(Cmd::Export { ids: ids.clone(), dir, evidence: self.export_evidence }); }
                        }
                        let list = || chosen.iter().map(|p| (*p).clone()).collect::<Vec<Payment>>();
                        if self.export_status == Status::Sent && ui.button(with(icon::HAND_COINS, t!("标记为已报销…"))).clicked() { self.ask_paid(&list()); }
                        if self.export_status != Status::Paid && ui.button(with(icon::BUILDINGS, if self.export_status == Status::Sent { t!("重新提交…") } else { t!("提交给部门…") })).clicked() { self.ask_send(&list()); }
                    });
                    ui.checkbox(&mut self.export_evidence, t!("附上凭证 PDF"));
                });
            });
            if self.export_status == Status::Approved { ui.label(muted(t!("先提交给部门再导出，文件夹和 Excel 会写明部门和第几次提交。"))); }
            if fallback > 0 { notice(ui, &t!("所选申请中有 {fallback} 笔使用 Fallback 汇率 1.13。可先在“团队设定”补录当日汇率；已通过的申请需退回后重新提交才会更新。"), pal().amber, pal().amber_soft); }
        });
        // 点一下选中同一次提交的全部申请，方便整批导出或标记。
        let mut batches: Vec<&Submission> = vec![];
        for s in ps.iter().filter_map(|p| p.submission.as_ref()) { if !batches.iter().any(|b| (b.department, b.no) == (s.department, s.no)) { batches.push(s); } }
        batches.sort_by_key(|s| (s.department.code(), -s.no));
        if !batches.is_empty() {
            ScrollArea::vertical().id_salt("batches").max_height(76.0).show(ui, |ui| ui.horizontal_wrapped(|ui| for b in batches {
                let of: BTreeSet<String> = ps.iter().filter(|p| p.submission.as_ref().is_some_and(|s| (s.department, s.no) == (b.department, b.no))).map(|p| p.id.clone()).collect();
                if ui.selectable_label(self.picked == of, tr(&b.label())).on_hover_text(format!("{} · {}", b.actor, b.at)).clicked() { self.picked = of; }
            }));
        }
        let mut all = !ps.is_empty() && ids.len() == ps.len();
        if ui.checkbox(&mut all, t!("全选")).changed() { self.picked = if all { ps.iter().map(|p| p.id.clone()).collect() } else { BTreeSet::new() }; }
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            Grid::new("export").striped(true).num_columns(7).spacing(vec2(18.0, 10.0)).show(ui, |ui| {
                for p in &ps {
                    let mut on = self.picked.contains(&p.id);
                    if ui.checkbox(&mut on, p.code().unwrap_or_default()).changed() { if on { self.picked.insert(p.id.clone()); } else { self.picked.remove(&p.id); } }
                    ui.label(&p.owner_name);
                    ui.add_sized([260.0, 20.0], Label::new(lang::headline(p)).truncate()).on_hover_text(lang::title(p));
                    ui.label(format!("{} {}", p.currency.display_code(), money(p.total())));
                    ui.label(strong(format!("HK$ {}", money(p.total_hkd(p.rate).unwrap_or_default())), 14.0));
                    if p.rate_source == RateSource::Fallback { chip(ui, "Fallback", pal().amber, pal().amber_soft); } else { ui.label(""); }
                    ui.label(p.submission.as_ref().map(|s| tr(&s.label())).unwrap_or_default());
                    ui.end_row();
                }
            });
        });
    }

    fn budget_page(&mut self, ui: &mut Ui) {
        let b = self.budget.clone();
        ui.horizontal(|ui| {
            ui.label(strong(t!("预算看板"), 24.0));
            if b.is_none() { ui.with_layout(Layout::right_to_left(Align::Center), |ui| if primary(ui, &with(icon::GEAR_SIX, t!("去设置总预算"))).clicked() { self.page = Page::Team; }); }
        });
        // 整页一起滚动：窗口小时，列表不会被上面的卡片挤没。
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| self.budget_body(ui, b));
    }

    fn budget_body(&mut self, ui: &mut Ui, b: Option<Budget>) {
        let since = b.as_ref().map(|b| b.since);
        let s = budget_summary(since, self.list.iter().map(|x| &x.0));
        let hk = |d: Decimal| if d < Decimal::ZERO { format!("-HK$ {}", money(-d)) } else { format!("HK$ {}", money(d)) };
        let free = b.as_ref().map(|b| b.total - s.paid - s.pending);
        ui.columns(3, |c| {
            let tile = |ui: &mut Ui, icon: &str, name: &str, value: RichText, sub: String| card(ui, |ui| { ui.label(muted(with(icon, name))); ui.label(value); ui.label(muted(sub)); });
            tile(&mut c[0], icon::WALLET, t!("总预算"), strong(b.as_ref().map_or(t!("未设置").into(), |b| hk(b.total)), 24.0), since.map_or(t!("在“团队设定”里填写").into(), |d| t!("{d} 起")));
            let over = free.is_some_and(|f| f < Decimal::ZERO);
            let v = strong(free.map_or("—".into(), hk), 24.0);
            tile(&mut c[1], icon::PIGGY_BANK, t!("可用预算"), if over { v.color(pal().red) } else { v }, if over { t!("已超出预算").into() } else { t!("总预算 − 已报销 − 在途").into() });
            tile(&mut c[2], icon::HOURGLASS_MEDIUM, t!("在途账单"), strong(hk(s.pending), 24.0), t!("{} 笔，已提交但还没报销", s.pending_count));
        });
        if s.unpriced > 0 { notice(ui, &t!("有 {} 笔没有汇率，金额未计入。", s.unpriced), pal().amber, pal().amber_soft); }
        if let Some(b) = &b {
            card(ui, |ui| {
                let parts = [(t!("已报销"), s.paid, pal().part_paid), (t!("在途"), s.pending, pal().part_pending), (t!("可用"), free.unwrap_or_default().max(Decimal::ZERO), pal().part_free)];
                // 超支时以实际支出为全长，避免画出界。
                let whole = b.total.max(s.paid + s.pending);
                let share = |v: Decimal| (v / whole).to_string().parse::<f32>().unwrap_or(0.0);
                let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
                let shown: Vec<_> = parts.iter().filter(|p| p.1 > Decimal::ZERO).collect();
                let room = bar.width() - 2.0 * shown.len().saturating_sub(1) as f32;
                // 很小的一段也至少画 3 像素，由最长的一段让出。
                let mut w: Vec<f32> = shown.iter().map(|p| (share(p.1) * room).max(3.0)).collect();
                let extra = w.iter().sum::<f32>() - room;
                if let Some(m) = w.iter_mut().max_by(|a, b| a.total_cmp(b)) { *m -= extra; }
                let mut x = bar.left();
                for (i, ((name, v, color), w)) in shown.iter().zip(&w).enumerate() {
                    let r = Rect::from_min_size(pos2(x, bar.top()), vec2(*w, bar.height()));
                    let (l, e) = (if i == 0 { 4 } else { 0 }, if i + 1 == shown.len() { 4 } else { 0 });
                    ui.painter().rect_filled(r, CornerRadius { nw: l, sw: l, ne: e, se: e }, *color);
                    ui.interact(r.expand2(vec2(0.0, 8.0)), ui.id().with(("part", i)), Sense::hover()).on_hover_text(format!("{name}  {}  {:.1}%", hk(*v), share(*v) * 100.0));
                    x += w + 2.0;
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    for (name, v, color) in parts {
                        let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                        ui.painter().rect_filled(r, 3, color);
                        ui.label(format!("{name}  {}", hk(v)));
                        ui.label(muted(format!("{:.1}%", share(v) * 100.0)));
                        ui.add_space(16.0);
                    }
                });
            });
        }
        self.category_card(ui, &s);
        heading(ui, icon::HOURGLASS_MEDIUM, t!("在途账单"));
        ui.horizontal_wrapped(|ui| {
            for (st, n, v) in s.stages.iter().filter(|x| x.1 > 0) {
                status_chip(ui, *st, &t!("{}  {n} 笔  {}", st.show(), hk(*v)));
            }
        });
        let open: Vec<_> = self.list.iter().filter(|(p, _)| s.stages.iter().any(|x| x.0 == p.stage()) && since.is_none_or(|d| p.txn_date >= d)).cloned().collect();
        if open.is_empty() { ui.label(muted(t!("目前没有在途账单。"))); }
        for (p, d) in &open { self.row(ui, p, *d, true); }
    }

    /// 各领域的花销占比：已报销与在途合计。停用的领域有花销时仍列出。
    fn category_card(&self, ui: &mut Ui, s: &BudgetSummary) {
        let mut rows = s.categories.clone();
        for c in self.categories.iter().filter(|c| !c.archived) {
            if !rows.iter().any(|r| r.id.as_deref() == Some(&c.id)) { rows.push(CategorySpend { id: Some(c.id.clone()), count: 0, paid: Decimal::ZERO, pending: Decimal::ZERO }); }
        }
        if rows.is_empty() { return; }
        let whole = s.paid + s.pending;
        let ratio = |v: Decimal| if whole > Decimal::ZERO { (v / whole).to_string().parse::<f32>().unwrap_or(0.0).clamp(0.0, 1.0) } else { 0.0 };
        card(ui, |ui| {
            ui.horizontal(|ui| {
                heading(ui, icon::CHART_BAR_HORIZONTAL, t!("各领域花销占比"));
                ui.label(muted(t!("已报销 + 在途")));
            });
            let names = 170.0;
            for r in &rows {
                ui.horizontal(|ui| {
                    ui.allocate_ui_with_layout(vec2(names, 20.0), Layout::left_to_right(Align::Center), |ui| {
                        ui.set_min_width(names);
                        ui.add(Label::new(category_name(&self.categories, r.id.as_deref()).unwrap_or(t!("未分类"))).truncate());
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.allocate_ui_with_layout(vec2(210.0, 20.0), Layout::right_to_left(Align::Center), |ui| {
                            ui.set_min_width(210.0);
                            ui.label(strong(format!("{:.1}%", ratio(r.total()) * 100.0), 14.0));
                            ui.label(muted(format!("HK$ {} · {}", money(r.total()), t!("{} 笔", r.count))));
                        });
                        let (bar, hit) = ui.allocate_exact_size(vec2(ui.available_width(), 12.0), Sense::hover());
                        ui.painter().rect_filled(bar, 4, pal().grey_soft);
                        let mut x = bar.left();
                        for (v, color) in [(r.paid, pal().part_paid), (r.pending, pal().part_pending)] {
                            if v <= Decimal::ZERO { continue; }
                            let w = (ratio(v) * bar.width()).max(3.0).min(bar.right() - x);
                            ui.painter().rect_filled(Rect::from_min_size(pos2(x, bar.top()), vec2(w, bar.height())), 4, color);
                            x += w;
                        }
                        hit.on_hover_text(t!("已报销 HK$ {}，在途 HK$ {}", money(r.paid), money(r.pending)));
                    });
                });
            }
        });
    }

    pub fn rates_cards(&mut self, ui: &mut Ui) {
        let cny = self.fx.get(&(today(), Currency::Cny)).cloned();
        card(ui, |ui| {
            heading(ui, icon::CURRENCY_CNY, t!("今日人民币汇率"));
            match cny {
                Some(r) => { ui.label(strong(format!("1 RMB = {} HKD", r.rate.unwrap_or_default().normalize()), 22.0)); ui.label(muted(tr_record(&r.note))); }
                None => { ui.label(t!("尚未取得")); }
            }
        });
        card(ui, |ui| {
            heading(ui, icon::CALENDAR_PLUS, t!("补录某一天的汇率"));
            ui.label(muted(t!("系统会自动查询汇丰当天和过去的牌价。周日、假期或查询失败时，可按汇丰记录补录；当天仍在使用 Fallback 且未通过的申请会自动更新。")));
            ui.horizontal(|ui| {
                ui.add(egui_extras::DatePickerButton::new(&mut self.rate_date).id_salt("rate").format("%Y-%m-%d").show_icon(false).highlight_weekends(false));
                ComboBox::from_id_salt("rate_ccy").selected_text(self.rate_ccy.show()).show_ui(ui, |ui| {
                    for c in Currency::ALL.iter().filter(|c| **c != Currency::Hkd) { ui.selectable_value(&mut self.rate_ccy, *c, c.show()); }
                });
                ui.add(TextEdit::singleline(&mut self.rate_text).hint_text(t!("兑港币，如 1.1739")).margin(vec2(9.0, 7.0)).desired_width(140.0));
                ui.add(TextEdit::singleline(&mut self.rate_note).hint_text(t!("来源，如 汇丰网页截图")).margin(vec2(9.0, 7.0)).desired_width(220.0));
                if primary(ui, t!("保存")).clicked() {
                    match self.rate_text.trim().parse::<Decimal>() {
                        Ok(rate) if rate > Decimal::ZERO && !self.rate_note.trim().is_empty() => {
                            self.fx_asked.remove(&(self.rate_date, self.rate_ccy));
                            self.send(Cmd::ManualRate(ManualRate { date: self.rate_date, currency: self.rate_ccy, rate, note: self.rate_note.trim().into() }));
                            self.rate_text.clear();
                        }
                        _ => self.toast(t!("请填写正确的汇率和来源"), true),
                    }
                }
            });
        });
    }

    pub(crate) fn overlays(&mut self, ctx: &Context) {
        self.toasts.retain(|t| t.2.elapsed() < Duration::from_secs(if t.1 { 12 } else { 5 }));
        let mut close = None;
        Area::new("toasts".into()).anchor(Align2::RIGHT_BOTTOM, vec2(-20.0, -20.0)).order(Order::Foreground).show(ctx, |ui| {
            for (i, (text, err, _)) in self.toasts.iter().enumerate() {
                let (fg, bg) = if *err { (pal().red, pal().red_soft) } else { (pal().good, pal().mint_soft) };
                let r = Frame::new().fill(bg).stroke(Stroke::new(1.0_f32, fg.gamma_multiply(0.35))).corner_radius(10).inner_margin(Margin::symmetric(16, 11)).show(ui, |ui| {
                    ui.set_max_width(420.0);
                    ui.label(RichText::new(with(if *err { icon::WARNING_CIRCLE } else { icon::CHECK_CIRCLE }, text)).color(fg));
                });
                if r.response.interact(Sense::click()).clicked() { close = Some(i); }
            }
        });
        if let Some(i) = close { self.toasts.remove(i); }
        self.new_dialog(ctx);
        self.admin_dialog(ctx);
        self.tour_dialog(ctx);
        if self.ai_help {
            let prompt = ai_prompt();
            let r = Modal::new("ai".into()).frame(dialog()).show(ctx, |ui| {
                ui.set_width(560.0);
                ui.label(strong(t!("让 AI 帮我填"), 18.0));
                match &prompt {
                    Some(p) => {
                        ui.label(t!("把下面这段话发给能在你电脑上运行命令的 AI（如 Claude Code、Codex、Cursor），再附上订单链接和截图的位置。"));
                        notice(ui, p, pal().ink, pal().bg);
                        ui.label(muted(t!("AI 以你的身份填写草稿。提交前请逐字核对商品标题和金额；AI 无法审核。")));
                        ui.horizontal(|ui| {
                            if primary(ui, &with(icon::COPY, t!("复制"))).clicked() { ctx.copy_text(p.clone()); self.toasts.push((t!("已复制，发给你的 AI 即可").into(), false, Instant::now())); self.ai_help = false; }
                            if ui.button(t!("关闭")).clicked() { self.ai_help = false; }
                        });
                    }
                    None => {
                        notice(ui, t!("没有找到 eduhk-finance-cli。Windows 请把它和本程序放在同一个文件夹，其他系统请重新安装最新版。"), pal().amber, pal().amber_soft);
                        if ui.button(t!("关闭")).clicked() { self.ai_help = false; }
                    }
                }
            });
            if r.should_close() { self.ai_help = false; }
        }
        if let Some(listed) = self.confirm_paid.clone() {
            // 列出后又有变化：更新列表、取消勾选，让财务重新核对，不能带着旧的确认继续。
            let now: Vec<Payment> = self.list.iter().map(|x| &x.0).filter(|p| p.stage() == Status::Sent && listed.iter().any(|l| l.id == p.id)).cloned().collect();
            let same = now.len() == listed.len() && listed.iter().all(|l| now.iter().any(|p| p.seen() == l.seen() && p.id == l.id));
            if !same {
                self.paid_checked = false;
                self.paid_changed = true;
                self.confirm_paid = Some(now.clone());
            }
            let ps: Vec<&Payment> = now.iter().collect();
            let total: Decimal = ps.iter().filter_map(|p| p.total_hkd(p.rate)).sum();
            let (mut ok, mut cancel) = (false, ps.is_empty());
            let r = Modal::new("paid".into()).frame(dialog()).show(ctx, |ui| {
                ui.set_width(460.0);
                ui.label(strong(t!("将 {} 笔标记为已报销？", ps.len()), 18.0));
                ui.label(strong(format!("HK$ {}", money(total)), 24.0));
                ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                    for p in &ps {
                        ui.horizontal(|ui| {
                            ui.label(p.code().unwrap_or_default());
                            ui.label(muted(&p.owner_name));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(format!("HK$ {}", money(p.total_hkd(p.rate).unwrap_or_default()))));
                        });
                    }
                });
                if self.paid_changed { notice(ui, t!("列表刚刚有更新，请重新核对。"), pal().red, pal().red_soft); }
                notice(ui, t!("标记后不能撤销。"), pal().amber, pal().amber_soft);
                ui.checkbox(&mut self.paid_checked, t!("我已核对，以上款项确实已经报销"));
                ui.horizontal(|ui| {
                    ui.add_enabled_ui(self.paid_checked, |ui| ok = primary(ui, &with(icon::HAND_COINS, t!("确认已报销"))).clicked());
                    cancel |= ui.button(t!("取消")).clicked();
                });
            });
            if ok && same { self.send(Cmd::MarkPaid(ps.iter().map(|p| (p.id.clone(), p.version, p.seen())).collect())); }
            if ok || cancel || r.should_close() { self.confirm_paid = None; }
        }
        if let Some((listed, mut to)) = self.confirm_send.clone() {
            let now: Vec<Payment> = self.list.iter().map(|x| &x.0).filter(|p| p.status == Status::Approved && listed.iter().any(|l| l.id == p.id)).cloned().collect();
            let same = now.len() == listed.len() && listed.iter().all(|l| now.iter().any(|p| p.seen() == l.seen() && p.id == l.id));
            // 列出后又有变化：重新选一次部门，等于重新核对。
            if !same { to = None; self.paid_changed = true; }
            let total: Decimal = now.iter().filter_map(|p| p.total_hkd(p.rate)).sum();
            let again = now.iter().filter(|p| p.submission.is_some()).count();
            let next = to.and_then(|d| self.submitted.iter().find(|x| x.department == d)).map(|x| x.last + 1);
            let (mut ok, mut cancel) = (false, now.is_empty());
            let r = Modal::new("send".into()).frame(dialog()).show(ctx, |ui| {
                ui.set_width(460.0);
                ui.label(strong(t!("将 {} 笔提交给哪个部门？", now.len()), 18.0));
                ui.label(strong(format!("HK$ {}", money(total)), 24.0));
                ScrollArea::vertical().max_height(200.0).show(ui, |ui| for p in &now {
                    ui.horizontal(|ui| {
                        ui.label(p.code().unwrap_or_default());
                        ui.label(muted(&p.owner_name));
                        if let Some(s) = &p.submission { ui.label(muted(tr(&s.label()))); }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(format!("HK$ {}", money(p.total_hkd(p.rate).unwrap_or_default()))));
                    });
                });
                if self.paid_changed { notice(ui, t!("列表刚刚有更新，请重新核对。"), pal().red, pal().red_soft); }
                if again > 0 { notice(ui, &t!("其中 {again} 笔已经提交过。再次提交会算新的一次，以前的记录保留。"), pal().amber, pal().amber_soft); }
                if self.submitted.is_empty() { notice(ui, t!("还没有取得提交次数，请连接服务器后再试；服务器也需要更新到新版本。"), pal().amber, pal().amber_soft); }
                ui.horizontal(|ui| {
                    ui.label(t!("提交给"));
                    for x in &self.submitted { ui.selectable_value(&mut to, Some(x.department), strong(x.department.label(), 16.0)); }
                });
                if let (Some(d), Some(n)) = (to, next) { ui.label(strong(t!("这是第 {n} 次提交给 {}", d.label()), 15.0)); }
                ui.horizontal(|ui| {
                    ui.add_enabled_ui(next.is_some(), |ui| ok = primary(ui, &with(icon::BUILDINGS, t!("确认提交"))).clicked());
                    cancel |= ui.button(t!("取消")).clicked();
                });
            });
            self.confirm_send = Some((now.clone(), to));
            if let (true, true, Some(department), Some(no)) = (ok, same, to, next) {
                self.send(Cmd::SubmitTo(SubmitRequest { department, no, items: now.iter().map(|p| SubmitItem { id: p.id.clone(), version: p.version, seen: p.seen() }).collect() }));
            }
            if ok || cancel || r.should_close() { self.confirm_send = None; }
        }
        if let Some((mut text, mut since)) = self.budget_edit.clone() {
            let (mut save, mut cancel) = (false, false);
            Modal::new("budget".into()).frame(dialog()).show(ctx, |ui| {
                ui.set_width(380.0);
                ui.label(strong(t!("设置总预算"), 18.0));
                ui.label(muted(t!("总预算（港币）")));
                ui.add(TextEdit::singleline(&mut text).hint_text(t!("如 50000")).desired_width(f32::INFINITY).margin(vec2(10.0, 8.0)));
                ui.label(muted(t!("起始日期：只计算这一天及之后的付款")));
                ui.add(egui_extras::DatePickerButton::new(&mut since).id_salt("budget").format("%Y-%m-%d").show_icon(false).highlight_weekends(false));
                ui.horizontal(|ui| { save = primary(ui, t!("保存")).clicked(); cancel = ui.button(t!("取消")).clicked(); });
            });
            let amount = text.trim().replace(',', "").parse::<Decimal>().ok().filter(|d| *d > Decimal::ZERO);
            self.budget_edit = Some((text, since));
            match amount {
                Some(total) if save => { self.send(Cmd::SetBudget(Budget { total, since, updated_by: String::new(), updated_at: String::new() })); self.budget_edit = None; }
                None if save => self.toast(t!("请填写正确的预算金额"), true),
                _ => {}
            }
            // 日期选择器是独立弹层，点它会被当成点在对话框外，所以只响应按钮和 Esc。
            if cancel || ctx.input(|i| i.key_pressed(Key::Escape)) { self.budget_edit = None; }
        }
        if let Some((a, c)) = self.rate_check.clone() {
            // 内容已变就不再适用，让财务重新看一遍。
            let p = self.list.iter().map(|x| &x.0).find(|p| p.id == a.id && p.version == a.version).cloned();
            let (mut pick, mut cancel) = (None, p.is_none());
            let r = Modal::new("rate".into()).frame(dialog()).show(ctx, |ui| {
                ui.set_width(460.0);
                ui.label(strong(t!("通过前请核对汇率"), 18.0));
                notice(ui, &tr(&c.reason), pal().amber, pal().amber_soft);
                let Some(p) = &p else { return };
                ui.label(muted(format!("{} · {} {}", p.code().unwrap_or_default(), p.currency.display_code(), money(p.total()))));
                for (i, o) in c.options.iter().enumerate() {
                    let Some(rate) = o.rate else { continue };
                    card(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(strong(format!("HK$ {}", money(p.total_hkd(o.rate).unwrap_or_default())), 20.0));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let text = if i == 0 { t!("保留 {}", rate.normalize()) } else { t!("改用 {}", rate.normalize()) };
                                if ui.button(text).clicked() { pick = Some(rate); }
                            });
                        });
                        ui.label(muted(tr_record(&o.note)));
                    });
                }
                ui.label(muted(t!("选定后立即通过。两个都不对时请取消，到“团队设定”补录或退回申请。")));
                cancel |= ui.button(t!("取消")).clicked();
            });
            if let Some(rate) = pick { self.send(Cmd::ApproveAt(a, rate)); }
            if pick.is_some() || cancel || r.should_close() { self.rate_check = None; }
        }
        if self.confirm_logout {
            let unsent = self.list.iter().filter(|x| x.1).count() + self.pending.len();
            Modal::new("logout".into()).frame(dialog()).show(ctx, |ui| {
                ui.set_width(340.0);
                ui.label(strong(t!("退出登录？"), 18.0));
                ui.label(t!("本机缓存会被清除，服务器上的数据不受影响。"));
                if unsent > 0 { notice(ui, &t!("还有 {unsent} 项没有上传，退出后会永久丢失。"), pal().red, pal().red_soft); }
                ui.horizontal(|ui| {
                    if danger(ui, &with(icon::SIGN_OUT, t!("退出登录"))).clicked() { self.confirm_logout = false; self.send(Cmd::Logout); }
                    if ui.button(t!("取消")).clicked() { self.confirm_logout = false; }
                });
            });
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        if self.confirm_purge {
            let counts = self.store.lock().unwrap().outstanding();
            let Ok(counts) = counts else {self.confirm_purge=false;self.toast(t!("无法核对待上传数量，已取消清除"),true);return;};
            let unsent=counts.total();
            Modal::new("purge".into()).frame(dialog()).show(ctx, |ui| {
                ui.set_width(380.0);
                ui.label(strong(t!("清除本机资料？"), 18.0));
                ui.label(t!("会退出登录，删除这台电脑上的资料和设定，然后关闭程序。服务器上的数据和已导出的文件不受影响。"));
                if unsent > 0 { notice(ui, &t!("还有 {unsent} 项没有上传，清除后会永久丢失。"), pal().red, pal().red_soft); }
                ui.horizontal(|ui| {
                    if danger(ui, &with(icon::TRASH, t!("清除并退出"))).clicked() { self.confirm_purge = false; self.send(Cmd::Purge(counts)); }
                    if ui.button(t!("取消")).clicked() { self.confirm_purge = false; }
                });
            });
        }
        if let Some(id) = self.viewer.clone() {
            let key = format!("full:{id}");
            if !self.textures.contains_key(&key) {
                let b = self.store.lock().unwrap().blob(&id);
                if let Some(t) = b.and_then(|b| texture(ctx, &key, &b, 4096)) { self.textures.insert(key.clone(), t); }
            }
            let r = Modal::new("viewer".into()).frame(dialog()).show(ctx, |ui| {
                let max = ctx.screen_rect().size() - vec2(90.0, 130.0);
                if let Some(t) = self.textures.get(&key) {
                    let (w, h) = (t.size_vec2().x, t.size_vec2().y);
                    // 长截图按宽度显示并可滚动。
                    let width = (w * (max.y / h).min(1.0)).max(w.min(560.0)).min(max.x);
                    ScrollArea::vertical().max_height(max.y).show(ui, |ui| ui.add(Image::new(t).fit_to_exact_size(vec2(width, h * width / w))));
                } else { ui.spinner(); }
                ui.button(t!("关闭")).clicked()
            });
            if r.inner || r.should_close() { self.viewer = None; self.textures.remove(&key); }
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        follow(ctx);
        self.pump(ctx);
        #[cfg(any(windows, target_os = "macos"))]
        {
            if self.local.running(){ self.file_dialog(ctx); return; }
            #[cfg(target_os="macos")]
            if self.me.is_some() && self.store.lock().unwrap().needs_review().unwrap_or(true){
                self.review_screen(ctx);
                self.file_dialog(ctx);
                return;
            }
        }
        if self.me.is_none() {
            self.login_screen(ctx);
            #[cfg(any(windows, target_os = "macos"))]
            self.file_dialog(ctx);
            return self.overlays(ctx);
        }
        self.tour_scene(ctx);
        self.sidebar(ctx);
        if let Some(v) = self.outdated.clone() {
            TopBottomPanel::top("outdated").show_separator_line(false).frame(Frame::new().fill(pal().red_soft).inner_margin(Margin::symmetric(26, 10))).show(ctx, |ui| {
                ui.label(RichText::new(t!("这个版本太旧了（{}），服务器需要 {v} 或更新的版本。请安装新版，否则部分功能无法使用。", env!("CARGO_PKG_VERSION"))).font(FontId::new(13.5, bold())).color(pal().red));
            });
        }
        if let Some(a) = self.backup_alert.clone() {
            TopBottomPanel::top("backup").show_separator_line(false).frame(Frame::new().fill(pal().red_soft).inner_margin(Margin::symmetric(26, 10))).show(ctx, |ui| {
                ui.label(RichText::new(with(icon::WARNING, t!("注意：{}", tr(&a)))).font(FontId::new(13.5, bold())).color(pal().red));
            });
        }
        if let Some(a) = self.fx_alert.clone() {
            TopBottomPanel::top("fx").show_separator_line(false).frame(Frame::new().fill(pal().amber_soft).inner_margin(Margin::symmetric(26, 10))).show(ctx, |ui| {
                ui.label(RichText::new(with(icon::WARNING, t!("注意：{}", tr(&a)))).font(FontId::new(13.5, bold())).color(pal().amber));
            });
        }
        CentralPanel::default().frame(Frame::new().fill(pal().bg).inner_margin(26)).show(ctx, |ui| match self.page.clone() {
            Page::Mine => self.list_page(ui, false),
            Page::Review => self.list_page(ui, true),
            Page::Budget => self.budget_page(ui),
            Page::Export => self.export_page(ui),
            Page::Team => self.team_page(ui),
            Page::Settings => self.settings_page(ui),
            Page::Detail(_) => self.detail(ui),
        });
        self.overlays(ctx);
        self.update_tick(ctx);
        #[cfg(any(windows, target_os = "macos"))]
        self.file_dialog(ctx);
    }
}

#[cfg(all(test, any(windows, target_os="macos")))]
mod login_tests {
    use super::*;

    #[test]
    fn expanded_login_actions_stay_on_screen() {
        let _guard = crate::lang::TEST_LANGUAGE.lock().unwrap();
        let dir=std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&dir).unwrap();
        let store=crate::store::Store::open(&dir.join("cache.db")).unwrap();
        let ctx = Context::default();
        install(&ctx).unwrap();
        let mut app=App::new(&ctx,store);
        ctx.memory_mut(|m|m.set_everything_is_visible(true));
        for (width,height) in [(980.,620.),(1066.,712.),(1240.,820.)] {
            let screen = Rect::from_min_size(Pos2::ZERO,vec2(width,height));
            let mut frame=||ctx.run(RawInput{screen_rect:Some(screen),..Default::default()},|ctx|app.login_screen(ctx));
            for _ in 0..4 { let _=frame(); }
            let mut visible=0;
            for shape in frame().shapes {
                if let Shape::Text(t)=shape.shape {
                    let text=t.galley.text();
                    if text==t!("登录") || text.contains("Google") || text.contains(t!("夜间")) {
                        let rect=Rect::from_min_size(t.pos,t.galley.size());
                        assert!(shape.clip_rect.intersect(screen).contains_rect(rect),"{text} 被裁切 {rect:?}");
                        visible+=1;
                    }
                }
            }
            assert_eq!(visible,3,"两个折叠区同时展开后，夜间选项和两种登录按钮都要看得见");
        }
        drop(app);
        // Windows 上后台线程可能仍在关闭 SQLite，此时暂时无法清理测试文件。
        for _ in 0..50 {
            if std::fs::remove_dir_all(&dir).is_ok() { return; }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
