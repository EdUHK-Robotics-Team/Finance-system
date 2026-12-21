//! 后台线程：同步、登录、压缩与导出。界面线程从不等待网络。
use crate::{lang::{self, t, tr, Show}, store::{sha256, Store}};
use anyhow::{anyhow, bail, Context, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chrono::NaiveDate;
use finance_core::*;
use finance_secret::place;
use rust_decimal::Decimal;
use serde::{de::DeserializeOwned, Serialize};
use sha2::{Digest, Sha256};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::PathBuf,
    sync::{atomic::{AtomicBool, Ordering}, mpsc::{Receiver, Sender}, Arc, Mutex},
    time::{Duration, Instant},
};

pub enum Cmd {
    Sync,
    /// seen：财务操作时屏幕上那份内容的标识；申请人自己的操作为 None。
    Action { id: String, action: Action, note: String, seen: Option<(i64, String)> },
    /// 财务核对汇率后通过，使用选定的汇率。
    ApproveAt(Approval, Decimal),
    Delete(String),
    AddEvidence { payment: String, kind: EvidenceKind, files: Vec<PathBuf> },
    DeleteEvidence(String),
    FetchEvidence(EvidenceMeta),
    Fx(NaiveDate, Currency),
    ManualRate(ManualRate),
    AdminInfo,
    Unlock(String),
    Admin(AdminOp),
    TwoFactor(TwoFactorOp),
    ExportAll(PathBuf),
    SetBudget(Budget),
    SetCategory { id: String, category: String, version: i64 },
    Pdf { id: String, to: PathBuf },
    Export { ids: Vec<String>, dir: PathBuf, evidence: bool },
    /// 把勾选的一批提交给部门。
    SubmitTo(SubmitRequest),
    MarkPaid(Vec<(String, i64, String)>),
    Logout,
    #[cfg(not(any(windows, target_os = "macos")))]
    Relocate(PathBuf),
    /// 删除本机全部资料并退出程序。
    Purge(crate::store::Outstanding),
}

/// 等待财务选定汇率的审核，内容与点“审核通过”时相同。
#[derive(Clone)]
pub struct Approval { pub id: String, pub note: String, pub version: i64, pub seen: String }

pub enum Msg {
    CheckRate(Approval, RateCheck),
    #[cfg(target_os="macos")]
    RestoreReview(crate::store::archive::Review),
    Purged,
    /// 登录时使用的服务器地址，以及取得的会话。
    LoggedIn(String, Session),
    Synced { me: User, fx_alert: Option<String>, backup_alert: Option<String>, today_rate: RateInfo, budget: Option<Budget>, submitted: Vec<DepartmentCount>, categories: Vec<Category>, min_client: String, server_version: String },
    /// 管理资料；为 true 时表示刚完成一项操作，可以关闭对话框。
    Admin(AdminInfo, bool),
    TwoFactor(TwoFactorReply),
    Update(crate::update::State),
    ServerUpdate(Option<String>),
    /// 刚提交给部门的申请，留在导出页上接着导出。
    SentTo(Vec<String>),
    /// 本人刚完成的操作带来的新内容，不需要重新核对。
    Acted(String, String),
    Offline(String),
    /// 缓存已改变，重新读取。
    Changed,
    Evidence(String),
    Fx(RateInfo),
    Info(String),
    Error(String),
    /// true 表示服务器拒绝了登录，而不是用户主动退出。
    SessionEnded(bool),
    Done,
}

/// 服务器明确拒绝（区别于网络不通）。
#[derive(Debug)]
struct Refused(u16, String);
impl std::fmt::Display for Refused { fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str(&self.1) } }
impl std::error::Error for Refused {}
fn code(e: &anyhow::Error) -> Option<u16> { e.downcast_ref::<Refused>().map(|r| r.0) }

/// 服务器限速、繁忙或空间不足：稍后重试即可。
fn wait(e: &anyhow::Error) -> bool { matches!(code(e), Some(408 | 429 | 503 | 507)) }

#[derive(Clone)]
struct Api { base: String, token: String, agent: ureq::Agent }
impl Api {
    fn new(base: &str, token: &str) -> Self {
        Api { base: base.trim_end_matches('/').into(), token: token.into(), agent: ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(8)).timeout(Duration::from_secs(60)).build() }
    }
    fn req(&self, method: &str, path: &str) -> ureq::Request {
        self.agent.request(method, &format!("{}{path}", self.base)).set("Authorization", &format!("Bearer {}", self.token))
    }
    fn check(r: Result<ureq::Response, ureq::Error>) -> Result<ureq::Response> {
        match r {
            Ok(r) => Ok(r),
            Err(ureq::Error::Status(c, r)) => Err(Refused(c, r.into_json::<ApiError>().map(|e| tr(&e.error)).unwrap_or(t!("服务器返回 {c}"))).into()),
            Err(_) => Err(anyhow!("无法连接服务器")),
        }
    }
    /// 大文件：总时长不限，只要求一直有数据。完整收到才改成正式文件名。
    fn download(&self, path: &str, to: &std::path::Path) -> Result<()> {
        let agent = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(8)).timeout_read(Duration::from_secs(600)).build();
        let r = Self::check(agent.post(&format!("{}{path}", self.base)).set("Authorization", &format!("Bearer {}", self.token)).call())?;
        let want: Option<u64> = r.header("content-length").and_then(|n| n.parse().ok());
        let mut name = to.file_name().context("文件名无效")?.to_os_string();
        name.push(".partial");
        let tmp = to.with_file_name(name);
        let write = || -> Result<()> {
            let mut f = std::fs::File::create(&tmp)?;
            let n = std::io::copy(&mut r.into_reader(), &mut f).context(t!("下载中断，请重试"))?;
            anyhow::ensure!(want.is_none_or(|w| w == n), "{}", t!("下载中断，请重试"));
            f.sync_all()?;
            Ok(std::fs::rename(&tmp, to)?)
        };
        write().inspect_err(|_| { let _ = std::fs::remove_file(&tmp); })
    }
    fn call<T: DeserializeOwned>(&self, method: &str, path: &str) -> Result<T> { Ok(Self::check(self.req(method, path).call())?.into_json()?) }
    fn send<T: DeserializeOwned>(&self, method: &str, path: &str, body: impl Serialize) -> Result<T> { Ok(Self::check(self.req(method, path).send_json(body))?.into_json()?) }
}

/// 直接向汇丰查过去某一天的卖出价。只发送币种；连不上就算了，由服务端决定。
fn hsbc(date: NaiveDate, ccy: Currency) -> Option<RateInfo> {
    if cfg!(test) || ccy == Currency::Hkd || date >= chrono::Local::now().date_naive() { return None; }
    let h: History = ureq::get(&format!("{}{}", rates::HISTORY_URL, ccy.code())).timeout(Duration::from_secs(8)).call().ok()?.into_json().ok()?;
    h.at(date, ccy).filter(|q| q.date == date)
}

pub fn insecure() -> &'static str { t!("服务器地址没有加密，已停止连接。请改用 https:// 开头的地址登录") }

pub struct Worker { pub store: Arc<Mutex<Store>>, pub tx: Sender<Msg>, pub ctx: eframe::egui::Context }

impl Worker {
    fn say(&self, m: Msg) { let _ = self.tx.send(m); self.ctx.request_repaint(); }
    fn api(&self) -> Result<Api> {
        let s = self.store.lock().unwrap();
        let (server, token) = (s.get("server").context(t!("尚未登录"))?, s.token().context(t!("尚未登录"))?);
        if !server_ok(&server) {
            // 按登录失效处理：不再发送令牌，未上传的内容保留到重新登录。
            self.say(Msg::Error(insecure().into()));
            return Err(Refused(401, insecure().into()).into());
        }
        Ok(Api::new(&server, &token))
    }

    pub fn run(self, rx: Receiver<Cmd>) {
        for cmd in rx {
            if let Err(e) = self.handle(cmd) {
                match code(&e) {
                    Some(401) => {
                        if let Err(e) = self.store.lock().unwrap().revoke() { self.say(Msg::Error(format!("{e:#}"))); }
                        self.say(Msg::SessionEnded(true));
                    }
                    Some(_) => self.say(Msg::Error(format!("{e:#}"))),
                    None if e.to_string() == "无法连接服务器" => self.say(Msg::Offline(e.to_string())),
                    None => self.say(Msg::Error(format!("{e:#}"))),
                }
            }
            self.say(Msg::Done);
        }
    }

    fn handle(&self, cmd: Cmd) -> Result<()> {
        match cmd {
            Cmd::Sync => self.sync(),
            Cmd::Action { id, action, note, seen: Some((version, seen)) } => {
                // 按屏幕上的版本提交，不先同步：内容若已变化，由服务器拒绝，而不是批准没看过的内容。
                if let Err(e) = self.decide(&id, action, &note, version, &seen, None) {
                    if code(&e) == Some(428) {
                        if let Some(c) = self.api()?.call::<Option<RateCheck>>("GET", &format!("/api/payments/{id}/rate"))? { self.say(Msg::CheckRate(Approval { id, note, version, seen }, c)); return Ok(()); }
                    }
                    if code(&e) == Some(409) { self.sync()?; }
                    return Err(e);
                }
                self.say(Msg::Info(t!("已{}", action.show())));
                self.sync()
            }
            Cmd::Action { id, action, note, seen: None } => {
                self.sync()?;
                self.act(&id, action, &note)?;
                self.say(Msg::Info(t!("已{}", action.show())));
                self.sync()
            }
            Cmd::ApproveAt(a, rate) => {
                if let Err(e) = self.decide(&a.id, Action::Approve, &a.note, a.version, &a.seen, Some(rate)) {
                    if code(&e) == Some(409) { self.sync()?; }
                    return Err(e);
                }
                self.say(Msg::Info(t!("已{}", Action::Approve.show())));
                self.sync()
            }
            Cmd::SubmitTo(r) => {
                let done = match self.api()?.send::<Vec<Payment>>("POST", "/api/submissions", &r) {
                    Ok(v) => v,
                    Err(e) => {
                        // 次数或内容已变：先取得最新的，再让财务重新确认。
                        if code(&e) == Some(409) { self.sync()?; }
                        return Err(e);
                    }
                };
                for p in &done {
                    self.store.lock().unwrap().pulled(p)?;
                    self.say(Msg::Acted(p.id.clone(), p.seen()));
                }
                self.say(Msg::SentTo(done.iter().map(|p| p.id.clone()).collect()));
                self.say(Msg::Changed);
                self.say(Msg::Info(t!("已提交 {} 笔给 {}，这是第 {} 次", done.len(), r.department.label(), r.no)));
                self.sync()
            }
            Cmd::MarkPaid(list) => {
                let (mut done, mut failed) = (0, vec![]);
                for (id, version, seen) in &list {
                    match self.decide(id, Action::MarkPaid, "", *version, seen, None) {
                        Ok(()) => done += 1,
                        Err(e) if code(&e) == Some(401) => return Err(e),
                        Err(e) => {
                            let name = self.store.lock().unwrap().payment(id)?.and_then(|(p, _)| p.code()).unwrap_or_else(|| id.clone());
                            failed.push(format!("{name}：{e}"));
                        }
                    }
                }
                if done > 0 { self.say(Msg::Info(t!("已将 {done} 笔标记为已报销"))); }
                if !failed.is_empty() { self.say(Msg::Error(t!("{} 笔没有标记：\n{}", failed.len(), failed.join("\n")))); }
                self.sync()
            }
            Cmd::SetBudget(b) => {
                let _: Budget = self.api()?.send("PUT", "/api/budget", b)?;
                self.say(Msg::Info(t!("预算已保存").into()));
                self.sync()
            }
            Cmd::SetCategory { id, category, version } => {
                let r = self.api()?.send::<Payment>("PUT", &format!("/api/payments/{id}/category"), SetCategory { category, version });
                match r {
                    Ok(r) => {
                        self.store.lock().unwrap().pulled(&r)?;
                        self.say(Msg::Acted(r.id.clone(), r.seen()));
                        self.say(Msg::Changed);
                        self.say(Msg::Info(t!("领域已更改").into()));
                        Ok(())
                    }
                    Err(e) => { if code(&e) == Some(409) { self.sync()?; } Err(e) }
                }
            }
            Cmd::Delete(id) => {
                // 从未上传过的草稿只存在本地。
                let synced = self.store.lock().unwrap().payment(&id)?.is_some_and(|(p, _)| p.version > 0);
                if synced { self.api()?.call::<()>("DELETE", &format!("/api/payments/{id}"))?; }
                self.store.lock().unwrap().remove(&id)?;
                self.say(Msg::Changed);
                Ok(())
            }
            Cmd::AddEvidence { payment, kind, files } => {
                let mut errors = vec![];
                for f in files {
                    let name = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    match std::fs::read(&f).map_err(Into::into).and_then(|b| evidence::compress(&b)) {
                        Ok(jpg) => { self.store.lock().unwrap().add_pending(&payment, kind, &jpg)?; self.say(Msg::Changed); }
                        Err(e) => errors.push(format!("{name}：{}", tr(&e.to_string()))),
                    }
                }
                if !errors.is_empty() { self.say(Msg::Error(errors.join("\n"))); }
                self.sync()
            }
            Cmd::DeleteEvidence(id) => {
                let local = self.store.lock().unwrap().pending()?.iter().any(|p| p.id == id);
                if local { self.store.lock().unwrap().drop_pending(&id)?; }
                else if let Some(p) = self.api()?.call::<Option<Payment>>("DELETE", &format!("/api/evidence/{id}"))? { self.store.lock().unwrap().pulled(&p)?; }
                self.say(Msg::Changed);
                Ok(())
            }
            Cmd::FetchEvidence(e) => { self.blob(&e)?; self.say(Msg::Evidence(e.sha256)); Ok(()) }
            Cmd::Fx(date, ccy) => {
                let r = self.api()?.call::<RateInfo>("GET", &format!("/api/fx?date={date}&currency={}", ccy.code()));
                // 服务端查不到时自己问汇丰，先给申请人一个估算；提交时仍以服务端核验的为准。
                let own = if r.as_ref().is_ok_and(|r| !matches!(r.source, RateSource::Fallback | RateSource::Pending)) { None } else { hsbc(date, ccy) };
                self.say(Msg::Fx(match own { Some(q) => q, None => r? }));
                Ok(())
            }
            Cmd::ManualRate(m) => {
                let n: usize = self.api()?.send("PUT", "/api/fx", &m)?;
                self.say(Msg::Info(t!("汇率已保存，更新了 {n} 笔使用 Fallback 的申请")));
                self.sync()
            }
            Cmd::AdminInfo => match self.api()?.call("GET", "/api/admin") {
                Ok(i) => { self.say(Msg::Admin(i, false)); Ok(()) }
                Err(e) if code(&e) == Some(404) => Err(Refused(404, t!("服务端版本较旧，升级后才能在这里管理").into()).into()),
                Err(e) => Err(e),
            },
            Cmd::Unlock(code) => {
                self.say(Msg::Admin(self.api()?.send("POST", "/api/admin/unlock", CodeRequest { code })?, false));
                Ok(())
            }
            Cmd::Admin(op) => {
                let text = match &op {
                    AdminOp::AddMembers { .. } => t!("成员已添加"),
                    AdminOp::SetRoles { .. } => t!("权限已保存，对方下次同步后生效"),
                    AdminOp::ResetLogin { .. } => t!("已重置登录，对方需要重新登录"),
                    AdminOp::Backup => t!("备份完成"),
                    AdminOp::RefreshRate => t!("汇率已更新"),
                    _ => t!("已保存"),
                };
                match self.api()?.send("POST", "/api/admin", op) {
                    Ok(i) => { self.say(Msg::Admin(i, true)); self.say(Msg::Info(text.into())); self.sync() }
                    Err(e) => {
                        // 别人刚改过：取回最新的，让操作者重新核对。解锁到期时也要更新显示。
                        if let Some(c @ (403 | 409)) = code(&e) { self.say(Msg::Admin(self.api()?.call("GET", "/api/admin")?, c == 409)); }
                        Err(e)
                    }
                }
            }
            Cmd::TwoFactor(op) => {
                self.say(Msg::TwoFactor(self.api()?.send("POST", "/api/2fa", op)?));
                Ok(())
            }
            Cmd::ExportAll(to) => {
                self.api()?.download("/api/admin/export", &to)?;
                self.say(Msg::Info(t!("已导出到 {}", to.display())));
                self.say(Msg::Admin(self.api()?.call("GET", "/api/admin")?, false));
                Ok(())
            }
            Cmd::Pdf { id, to } => {
                let (p, _) = self.store.lock().unwrap().payment(&id)?.context(t!("找不到申请"))?;
                let pdf = self.evidence_pdf(&p)?;
                std::fs::write(&to, &pdf)?;
                self.say(Msg::Info(t!("已导出 {}（{} KB）", to.display(), pdf.len() / 1024)));
                Ok(())
            }
            Cmd::Export { ids, dir, evidence } => {
                let mut ps = vec![];
                for id in &ids { ps.push(self.store.lock().unwrap().payment(id)?.context(t!("找不到申请"))?.0); }
                ps.sort_by_key(|p| p.seq);
                let cats: Vec<Category> = self.store.lock().unwrap().get("categories").and_then(|c| serde_json::from_str(&c).ok()).unwrap_or_default();
                let batch = same_submission(&ps).map(|s| format!("{}-第{}次-", s.department.code(), s.no)).unwrap_or_default();
                let name = format!("Finance-{batch}{}", chrono::Local::now().format("%Y%m%d-%H%M%S"));
                let (out, tmp) = (dir.join(&name), dir.join(format!("{name}.partial")));
                std::fs::create_dir(&tmp)?;
                let write = || -> Result<()> {
                    std::fs::write(tmp.join("Finance.xlsx"), excel::export(&ps, &cats)?)?;
                    std::fs::write(tmp.join("FO_Attachment.docx"), fo_docx::export(&ps)?)?;
                    if evidence {
                        for p in &ps { std::fs::write(tmp.join(format!("{}.pdf", p.code().unwrap_or_default())), self.evidence_pdf(p)?)?; }
                    }
                    Ok(std::fs::rename(&tmp, &out)?)
                };
                // 全部写好才用正式名称；中途失败不留下半份文件。
                if let Err(e) = write() { let _ = std::fs::remove_dir_all(&tmp); return Err(e); }
                self.say(Msg::Info(t!("已导出 {} 笔到 {}", ps.len(), out.display())));
                let _ = open::that_detached(&out);
                Ok(())
            }
            #[cfg(not(any(windows, target_os = "macos")))]
            Cmd::Relocate(to) => {
                let left = self.store.lock().unwrap().relocate(&to, |_| Ok(place::save(&to)?))?;
                self.say(match left {
                    None => Msg::Info(t!("资料已移到 {}", to.display())),
                    Some(d) => Msg::Error(t!("资料已移到新位置，但旧文件没有删掉，请手动删除：{}", d.display())),
                });
                Ok(())
            }
            Cmd::Purge(expected) => {
                let api = self.api();
                let mut store = self.store.lock().unwrap();
                anyhow::ensure!(place::find() == place::Place::Ready(store.dir().to_owned()), "{}", t!("位置已改变，请重新打开程序。"));
                let left = store.destroy(expected)?;
                if let Ok(api) = api { std::thread::spawn(move || { let _ = api.call::<()>("POST", "/api/auth/logout"); }); }
                if left.is_none() { place::forget(); }
                match left { None => self.say(Msg::Purged), Some(d) => self.say(Msg::Error(t!("有文件没有删掉，请退出程序后手动删除：{}", d.display()))) }
                Ok(())
            }
            Cmd::Logout => {
                if let Ok(api) = self.api() { let _ = api.call::<()>("POST", "/api/auth/logout"); }
                self.store.lock().unwrap().wipe()?;
                self.say(Msg::SessionEnded(false));
                Ok(())
            }
        }
    }

    fn act(&self, id: &str, action: Action, note: &str) -> Result<()> {
        let (p, dirty) = self.store.lock().unwrap().payment(id)?.context(t!("这笔申请已不存在，请查看列表"))?;
        if dirty { bail!("{}", t!("修改还没有上传成功，请稍后再试")); }
        let rate = (action == Action::Submit).then(|| hsbc(p.txn_date, p.currency)).flatten().and_then(|q| q.rate);
        let r: Payment = self.api()?.send("POST", &format!("/api/payments/{id}/action"), ActionRequest { action, note: note.into(), version: p.version, seen: None, rate })?;
        self.store.lock().unwrap().pulled(&r)?;
        self.say(Msg::Changed);
        Ok(())
    }

    /// 财务操作：只对操作者看到的那一份内容生效。
    fn decide(&self, id: &str, action: Action, note: &str, version: i64, seen: &str, rate: Option<Decimal>) -> Result<()> {
        let r: Payment = self.api()?.send("POST", &format!("/api/payments/{id}/action"), ActionRequest { action, note: note.into(), version, seen: Some(seen.into()), rate })?;
        self.store.lock().unwrap().pulled(&r)?;
        self.say(Msg::Acted(r.id.clone(), r.seen()));
        self.say(Msg::Changed);
        Ok(())
    }

    /// 取得的图片必须与申请记录里的 SHA-256 一致，财务看到的才是服务器会批准的那张。
    fn blob(&self, e: &EvidenceMeta) -> Result<Vec<u8>> {
        if let Some(b) = self.store.lock().unwrap().blob(&e.sha256) { return Ok(b); }
        let mut b = vec![];
        Api::check(self.api()?.req("GET", &format!("/api/evidence/{}", e.id)).call())?.into_reader().take(20_000_000).read_to_end(&mut b)?;
        if sha256(&b) != e.sha256 { bail!("{}", t!("收到的图片与记录不符，请同步后重试")); }
        self.store.lock().unwrap().put_blob(&b)?;
        Ok(b)
    }

    fn evidence_pdf(&self, p: &Payment) -> Result<Vec<u8>> {
        let mut pages = vec![];
        for k in EvidenceKind::ALL {
            let title = match k { EvidenceKind::Delivered => "Delivery status", EvidenceKind::Payment => "Payment record", EvidenceKind::Photo => "Item photo" };
            for e in p.evidence.iter().filter(|e| e.kind == *k) {
                pages.push((format!("{}   {title}", p.code().unwrap_or_default()), self.blob(e)?));
            }
        }
        if pages.is_empty() { bail!("{}", t!("“{}”没有已上传的凭证图片", lang::title(p))); }
        evidence::to_pdf(&pages)
    }

    fn sync(&self) -> Result<()> {
        let api = self.api()?;
        #[cfg(target_os="macos")]
        if self.store.lock().unwrap().needs_review()? {
            // 恢复后的第一轮严格只读。账号核对通过且用户确认之前绝不提交队列。
            let remote:SyncResponse=api.call("GET","/api/sync?since=0")?;
            let store=self.store.lock().unwrap();
            anyhow::ensure!(store.get("account").as_deref()==Some(&remote.me.email.to_lowercase()),"{}",t!("服务器账号与备份不一致"));
            let mut review = crate::store::archive::Review { account: remote.me.email.to_lowercase(), ..Default::default() };
            for (p,dirty) in store.payments()? {
                if !dirty{continue;}
                let status=match remote.payments.iter().find(|r| r.id==p.id) {
                    Some(r) if crate::store::archive::identical(&p,r) => {
                        review.matched.push(r.clone());
                        t!("服务器已有相同内容").to_owned()
                    }
                    Some(r) if p.version!=r.version=>t!("本机版本 {}，服务器版本 {}",p.version,r.version),
                    Some(_)=>t!("有本机修改").to_owned(),
                    None=>t!("仅在本机").to_owned(),
                };
                review.lines.push(t!("{}　·　{status}",lang::title(&p)));
            }
            for e in store.pending()? {
                let found = remote.payments.iter().find(|p| p.id == e.payment)
                    .and_then(|p| p.evidence.iter().find(|v| v.id == e.id));
                let state = if let Some(v) = found {
                    anyhow::ensure!(v.kind == e.kind && v.sha256 == sha256(&e.jpeg), "{}", t!("同编号凭证内容不同，已暂停上传"));
                    review.images.push((e.id, v.sha256.clone()));
                    t!("服务器已有相同凭证")
                } else { t!("待上传") };
                review.lines.push(t!("{}　·　{state}",e.kind.show()));
            }
            self.say(Msg::RestoreReview(review));
            return Ok(());
        }
        let mut full = false;
        let mut busy = None;
        // 1. 上传本地修改
        let dirty: Vec<Payment> = self.store.lock().unwrap().payments()?.into_iter().filter(|x| x.1).map(|x| x.0).collect();
        for mut p in dirty {
            self.store.lock().unwrap().note_sent(&p)?;
            let mut r = api.send::<Payment>("PUT", &format!("/api/payments/{}", p.id), &p);
            if r.as_ref().is_err_and(|e| code(e) == Some(409)) {
                // 可能是上次已经存好、只是回应在途中丢失；核对后接着上传，不当作冲突。
                let all: SyncResponse = api.call("GET", "/api/sync?since=0")?;
                let resumed = match all.payments.iter().find(|x| x.id == p.id) { Some(x) => self.store.lock().unwrap().resume(x)?, None => false };
                if resumed {
                    let Some((now, _)) = self.store.lock().unwrap().payment(&p.id)? else { continue };
                    p = now;
                    self.store.lock().unwrap().note_sent(&p)?;
                    r = api.send("PUT", &format!("/api/payments/{}", p.id), &p);
                }
            }
            match r {
                Ok(r) => self.store.lock().unwrap().pushed(&p, &r)?,
                Err(e) if wait(&e) => { busy = Some(e); break; }
                Err(e) if code(&e) == Some(409) => {
                    self.store.lock().unwrap().fork(&p.id)?;
                    full = true;
                    self.say(Msg::Error(t!("“{}”已在别处更新，你的修改已另存为“冲突副本”草稿", lang::title(&p))));
                }
                Err(e) if matches!(code(&e), Some(403 | 422)) => self.say(Msg::Error(t!("“{}”没有保存到服务器：{e}", lang::title(&p)))),
                Err(e) => return Err(e),
            }
        }
        // 2. 上传凭证
        let pending = self.store.lock().unwrap().pending()?;
        for e in pending {
            // 旧版本允许在采购获批前选图；服务器这时不收，先留在本机，批准后再传。
            if self.store.lock().unwrap().payment(&e.payment)?.is_some_and(|(p, _)| p.before_purchase()) { continue; }
            let r = Api::check(api.req("PUT", &format!("/api/payments/{}/evidence/{}/{}", e.payment, e.kind.code(), e.id)).send_bytes(&e.jpeg));
            match r {
                Ok(r) => {
                    let p: Payment = r.into_json()?;
                    let s = self.store.lock().unwrap();
                    s.put_blob(&e.jpeg)?;
                    s.drop_pending(&e.id)?;
                    s.pulled(&p)?;
                }
                // 内容留在队列，下次同步再试；不影响接收别人的更新。
                Err(x) if wait(&x) => { busy = Some(x); break; }
                // 404：所属申请尚未上传成功，留在队列。
                Err(x) if code(&x) == Some(404) => {}
                Err(x) if code(&x) == Some(422) => {
                    self.say(Msg::Error(t!("{} 未能上传，原图仍保留在本机：{x}", e.kind.show())));
                }
                Err(x) => return Err(x),
            }
        }
        // 3. 拉取变化
        let (rev, epoch, role) = { let s = self.store.lock().unwrap(); (s.get("rev").and_then(|v| v.parse::<i64>().ok()).unwrap_or(0), s.get("epoch").unwrap_or_default(), s.get("role").unwrap_or_default()) };
        let mut since = if full { 0 } else { rev };
        let mut r: SyncResponse = api.call("GET", &format!("/api/sync?since={since}"))?;
        // 旧版本不认识的字段没有存进缓存，所以换了版本也要全部重新取得。
        let now_role = format!("{}:{}:{}", r.me.id, r.me.is_finance, env!("CARGO_PKG_VERSION"));
        if since != 0 && (r.epoch != epoch || r.rev < since || now_role != role) {
            since = 0;
            r = api.call("GET", "/api/sync?since=0")?;
        }
        {
            let s = self.store.lock().unwrap();
            for p in &r.payments { s.pulled(p)?; }
            for id in &r.deleted { s.remove_synced(id)?; }
            if since == 0 { s.retain(&r.payments)?; }
            s.set("rev", &r.rev.to_string())?;
            s.set("epoch", &r.epoch)?;
            s.set("role", &now_role)?;
            s.set("me", &serde_json::to_string(&r.me)?)?;
            s.set("budget", &serde_json::to_string(&r.budget)?)?;
            s.set("categories", &serde_json::to_string(&r.categories)?)?;
        }
        self.say(Msg::Changed);
        self.say(Msg::Synced { me: r.me, fx_alert: r.fx_alert, backup_alert: r.backup_alert, today_rate: r.today_rate, budget: r.budget, submitted: r.submitted, categories: r.categories, min_client: r.min_client, server_version: r.server_version });
        busy.map_or(Ok(()), Err)
    }
}

fn random() -> String { URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>()) }

fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut i) = (vec![], 0);
    while i < b.len() {
        match (b[i], s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(x)) => { out.push(x); i += 3; }
            (b'+', _) => { out.push(b' '); i += 1; }
            (c, _) => { out.push(c); i += 1; }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// 在系统浏览器里登录 Google，经 127.0.0.1 回调取回授权码，再交给服务器换取会话。
pub fn google_login(server: &str, cancel: &AtomicBool) -> Result<Session> {
    if !server_ok(server) { bail!("{}", insecure()); }
    let api = Api::new(server, "");
    let cfg: AuthConfig = api.call("GET", "/api/auth/config")?;
    if cfg.client_id.is_empty() { bail!("{}", t!("服务器尚未配置 Google 登录，请联系管理员")); }
    let l = TcpListener::bind("127.0.0.1:0")?;
    l.set_nonblocking(true)?;
    let redirect_uri = format!("http://127.0.0.1:{}/", l.local_addr()?.port());
    let (state, nonce, verifier) = (random(), random(), random());
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(&verifier));
    let url = format!("https://accounts.google.com/o/oauth2/v2/auth?response_type=code&scope=openid%20email%20profile&prompt=select_account&code_challenge_method=S256&client_id={}&redirect_uri={}&state={state}&nonce={nonce}&code_challenge={challenge}",
        bom::pct(&cfg.client_id), bom::pct(&redirect_uri));
    open::that_detached(url).context(t!("无法打开浏览器"))?;
    let code = wait_code(&l, &state, cancel, Duration::from_secs(300))?;
    api.send("POST", "/api/auth/google", GoogleLogin { code, verifier, redirect_uri, nonce })
}

/// 应急口令：先向服务器确认身份，再改动本机数据。
pub fn token_login(server: &str, token: &str) -> Result<Session> {
    if !server_ok(server) { bail!("{}", insecure()); }
    let r: SyncResponse = Api::new(server, token).call("GET", &format!("/api/sync?since={}", i64::MAX))?;
    Ok(Session { token: token.into(), user: r.me })
}

fn wait_code(l: &TcpListener, state: &str, cancel: &AtomicBool, limit: Duration) -> Result<String> {
    let start = Instant::now();
    loop {
        if cancel.load(Ordering::Relaxed) { bail!("{}", t!("已取消登录")); }
        if start.elapsed() > limit { bail!("{}", t!("登录超时，请重试")); }
        let Ok((mut s, _)) = l.accept() else { std::thread::sleep(Duration::from_millis(100)); continue };
        s.set_nonblocking(false)?;
        s.set_read_timeout(Some(Duration::from_secs(5)))?;
        let mut line = String::new();
        if BufReader::new(s.try_clone()?).take(8192).read_line(&mut line).is_err() { continue; }
        let query = line.split(' ').nth(1).and_then(|p| p.split_once('?')).map(|x| x.1).unwrap_or("");
        let get = |k: &str| query.split('&').find_map(|kv| kv.split_once('=').filter(|x| x.0 == k).map(|x| unescape(x.1)));
        let ours = get("state").as_deref() == Some(state);
        let text = if !ours { t!("请求不匹配") } else if get("code").is_some() { t!("登录完成，可以关闭此页面并返回 Finance。") } else { t!("登录已取消。") };
        let body = format!("<!doctype html><meta charset=utf-8><title>Finance</title><body style='font:18px system-ui;display:grid;place-items:center;height:90vh;color:#2b3632'>{text}");
        let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        if !ours { continue; } // favicon 或其他程序的请求
        return get("code").context(t!("登录已取消"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn restored_queue_is_read_only_until_confirmed() {
        std::env::set_var("FINANCE_NO_KEYCHAIN", "1");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let me = User { id: 1, email: "a@example.com".into(), name: "A".into(), abbr: "A".into(), is_finance: false, is_admin: false, is_sysadmin: false };
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("cache.db")).unwrap();
        store.sign_in(&base, &me, "t").unwrap();
        let mut p = Payment::new("draft".into(), Kind::Reimburse, "2026-12-18".parse().unwrap());
        p.products[0].title = "原文螺丝钉".into();
        store.save_local(&p).unwrap();
        store.add_pending("draft", EvidenceKind::Photo, b"test").unwrap();
        let mut restored = store.snapshot().unwrap().restore(&dir.path().join("new"), None, |_| Ok(())).unwrap();
        restored.sign_in(&base, &me, "t").unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let w = Worker { store: Arc::new(Mutex::new(restored)), tx, ctx: Default::default() };
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut first = String::new();
            r.read_line(&mut first).unwrap();
            assert!(first.starts_with("GET /api/sync?since=0 "), "{first}");
            loop { let mut h = String::new(); r.read_line(&mut h).unwrap(); if h.trim().is_empty() { break; } }
            let rate = RateInfo { date: p.txn_date, currency: Currency::Cny, rate: None, source: RateSource::Pending, note: String::new() };
            let out = serde_json::to_string(&SyncResponse { rev: 1, epoch: "e".into(), me, payments: vec![p], deleted: vec![], fx_alert: None, backup_alert: None, today_rate: rate, budget: None, submitted: vec![], categories: vec![], min_client: String::new(), server_version: String::new() }).unwrap();
            write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}", out.len()).unwrap();
        });
        w.sync().unwrap();
        server.join().unwrap();
        let Msg::RestoreReview(review) = rx.try_recv().unwrap() else { panic!() };
        assert!(review.lines.len() == 2 && review.lines[0].contains("原文螺丝钉"));
        let s = w.store.lock().unwrap();
        assert!(s.needs_review().unwrap());
        assert_eq!(s.outstanding().unwrap().total(), 2);
        s.allow_upload(&review).unwrap();
        assert_eq!(s.outstanding().unwrap().drafts, 0, "已经同步的草稿不重复提交");
        assert_eq!(s.outstanding().unwrap().images, 1);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn rejected_photo_survives_remote_deletion() {
        std::env::set_var("FINANCE_NO_KEYCHAIN", "1");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let me = User { id: 1, email: "a@example.com".into(), name: "A".into(), abbr: "A".into(), is_finance: false, is_admin: false, is_sysadmin: false };
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("cache.db")).unwrap();
        store.sign_in(&base, &me, "t").unwrap();
        let p = Payment::new("draft".into(), Kind::Reimburse, "2026-12-18".parse().unwrap());
        store.pulled(&p).unwrap();
        store.add_pending("draft", EvidenceKind::Photo, b"only-copy").unwrap();
        let (tx, _rx) = std::sync::mpsc::channel();
        let w = Worker { store: Arc::new(Mutex::new(store)), tx, ctx: Default::default() };
        let server = std::thread::spawn(move || {
            let rate = RateInfo { date: p.txn_date, currency: Currency::Cny, rate: None, source: RateSource::Pending, note: String::new() };
            let out = serde_json::to_string(&SyncResponse { rev: 1, epoch: "e".into(), me, payments: vec![], deleted: vec![p.id], fx_alert: None, backup_alert: None, today_rate: rate, budget: None, submitted: vec![], categories: vec![], min_client: String::new(), server_version: String::new() }).unwrap();
            for (status, data) in [(422, r#"{"error":"invalid"}"#), (200, out.as_str())] {
                let (mut s, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(s.try_clone().unwrap());
                loop { let mut h = String::new(); reader.read_line(&mut h).unwrap(); if h.trim().is_empty() { break; } }
                if status == 422 { reader.read_exact(&mut [0;9]).unwrap(); }
                write!(s, "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{data}", data.len()).unwrap();
            }
        });
        w.sync().unwrap();
        server.join().unwrap();
        let s = w.store.lock().unwrap();
        assert_eq!(s.pending().unwrap()[0].jpeg, b"only-copy");
        assert!(s.payment("draft").unwrap().is_some());
    }

    /// 服务器存好了内容，但回应丢失：重传不能产生“冲突副本”。
    #[test]
    fn lost_reply_does_not_create_a_conflict_copy() {
        std::env::set_var("FINANCE_NO_KEYCHAIN", "1");
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let me = User { id: 1, email: "a@x.hk".into(), name: "A".into(), abbr: "A".into(), is_finance: false, is_admin: false, is_sysadmin: false };
        let (user, db) = (me.clone(), Arc::new(Mutex::new(None::<Payment>)));
        let saved = db.clone();
        std::thread::spawn(move || {
            let mut drop_next = true;
            for s in l.incoming() {
                let mut s = s.unwrap();
                let mut r = BufReader::new(s.try_clone().unwrap());
                let (mut first, mut len) = (String::new(), 0);
                r.read_line(&mut first).unwrap();
                loop {
                    let mut h = String::new();
                    r.read_line(&mut h).unwrap();
                    if let Some(n) = h.to_lowercase().strip_prefix("content-length:") { len = n.trim().parse().unwrap(); }
                    if h.trim().is_empty() { break; }
                }
                let mut body = vec![0; len];
                r.read_exact(&mut body).unwrap();
                let mut db = saved.lock().unwrap();
                let (status, out) = if first.starts_with("PUT") {
                    let mut p: Payment = serde_json::from_slice(&body).unwrap();
                    if db.as_ref().map_or(0, |x| x.version) != p.version { (409, serde_json::to_string(&ApiError { error: "冲突".into() }).unwrap()) }
                    else {
                        p.version += 1;
                        p.owner_id = 1;
                        *db = Some(p.clone());
                        if std::mem::take(&mut drop_next) { continue; }
                        (200, serde_json::to_string(&p).unwrap())
                    }
                } else {
                    let rate = RateInfo { date: "2026-12-18".parse().unwrap(), currency: Currency::Cny, rate: None, source: RateSource::Pending, note: String::new() };
                    (200, serde_json::to_string(&SyncResponse { rev: 1, epoch: "e".into(), me: user.clone(), payments: db.iter().cloned().collect(), deleted: vec![], fx_alert: None, backup_alert: None, today_rate: rate, budget: None, submitted: vec![], categories: vec![], min_client: String::new(), server_version: String::new() }).unwrap())
                };
                let _ = write!(s, "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}", out.len());
            }
        });
        let dir = std::env::temp_dir().join(format!("fin-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut store = Store::open(&dir.join("cache.db")).unwrap();
        store.sign_in(&base, &me, "t").unwrap();
        let mut p = Payment::new(uuid::Uuid::new_v4().to_string(), Kind::Reimburse, "2026-12-18".parse().unwrap());
        p.note = "第一版".into();
        store.save_local(&p).unwrap();
        let (tx, _rx) = std::sync::mpsc::channel();
        let w = Worker { store: Arc::new(Mutex::new(store)), tx, ctx: Default::default() };
        assert!(w.sync().is_err(), "第一次的回应丢失");
        p.note = "断线后又改了".into();
        w.store.lock().unwrap().save_local(&p).unwrap();
        w.sync().unwrap();
        let l = w.store.lock().unwrap().payments().unwrap();
        assert_eq!((l.len(), l[0].0.id == p.id, l[0].0.note.as_str(), l[0].0.version, l[0].1), (1, true, "断线后又改了", 2, false));
        assert_eq!(db.lock().unwrap().as_ref().unwrap().note, "断线后又改了");

        // 真正被别处改过时，仍然另存副本
        db.lock().unwrap().as_mut().unwrap().version = 9;
        db.lock().unwrap().as_mut().unwrap().note = "别的电脑改的".into();
        p.note = "本机改的".into();
        w.store.lock().unwrap().save_local(&p).unwrap();
        w.sync().unwrap();
        let mut notes: Vec<String> = w.store.lock().unwrap().payments().unwrap().into_iter().map(|x| x.0.note).collect();
        notes.sort();
        assert_eq!(notes, ["[冲突副本] 本机改的", "别的电脑改的"]);
        // Windows 不能删除仍在使用的数据库，其他平台也要检查缓存已释放。
        let cache = Arc::downgrade(&w.store);
        drop(w);
        assert!(cache.upgrade().is_none(), "清理测试目录前必须关闭 SQLite 缓存");
        std::fs::remove_dir_all(dir).unwrap();
    }
    /// 同一个编号换了图片时，必须重新下载；内容与记录不符的不能显示，也不能缓存。
    #[test]
    fn evidence_is_matched_by_content_not_by_id() {
        std::env::set_var("FINANCE_NO_KEYCHAIN", "1");
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || for (i, s) in l.incoming().enumerate() {
            let mut s = s.unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            loop { let mut h = String::new(); r.read_line(&mut h).unwrap(); if h.trim().is_empty() { break; } }
            let body = ["old", "new", "bad"][i];
            let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\n{body}");
        });
        let path = std::env::temp_dir().join(format!("{}.db", uuid::Uuid::new_v4()));
        let mut store = Store::open(&path).unwrap();
        let me = User { id: 1, email: "a@x.hk".into(), name: "A".into(), abbr: "A".into(), is_finance: true, is_admin: false, is_sysadmin: false };
        store.sign_in(&base, &me, "t").unwrap();
        let (tx, _rx) = std::sync::mpsc::channel();
        let w = Worker { store: Arc::new(Mutex::new(store)), tx, ctx: Default::default() };
        let e = |b: &[u8]| EvidenceMeta { id: "same".into(), kind: EvidenceKind::Photo, sha256: sha256(b), size: 3 };
        assert_eq!(w.blob(&e(b"old")).unwrap(), b"old");
        assert_eq!(w.blob(&e(b"new")).unwrap(), b"new");
        assert!(w.blob(&e(b"xyz")).is_err());
        assert!(w.store.lock().unwrap().blob(&sha256(b"bad")).is_none());
        assert_eq!(w.blob(&e(b"old")).unwrap(), b"old", "缓存仍可离线使用");

        // 旧设定里的未加密地址：不发送令牌，按登录失效处理
        w.store.lock().unwrap().set("server", "http://192.0.2.1").unwrap();
        assert_eq!(w.api().err().and_then(|e| code(&e)), Some(401));
        assert!(token_login("http://192.0.2.1", "t").is_err_and(|e| e.to_string() == insecure()));
        let cache = Arc::downgrade(&w.store);
        drop(w);
        assert!(cache.upgrade().is_none(), "删除测试文件前必须关闭 SQLite 缓存");
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn loopback_callback() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.set_nonblocking(true).unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let t = std::thread::spawn(move || {
            ureq::get(&format!("{base}/favicon.ico")).call().unwrap();
            ureq::get(&format!("{base}/?state=wrong&code=evil")).call().unwrap();
            ureq::get(&format!("{base}/?state=s1&code=4%2F0Ab-c")).call().unwrap();
        });
        assert_eq!(wait_code(&l, "s1", &AtomicBool::new(false), Duration::from_secs(5)).unwrap(), "4/0Ab-c");
        t.join().unwrap();
        assert!(wait_code(&l, "s1", &AtomicBool::new(true), Duration::from_secs(5)).is_err());
    }
    /// 导出中断时不能留下看似完整的文件，也不能弄坏原来的同名文件。
    #[test]
    fn interrupted_downloads_leave_nothing_behind() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || for body in ["half", "complete!!"] {
            let (mut s, _) = l.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            loop { let mut h = String::new(); r.read_line(&mut h).unwrap(); if h.trim().is_empty() { break; } }
            write!(s, "HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\n{body}").unwrap();
        });
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&dir).unwrap();
        let to = dir.join("all.zip");
        std::fs::write(&to, "old").unwrap();
        let api = Api::new(&base, "t");
        assert!(api.download("/x", &to).is_err());
        assert_eq!((std::fs::read(&to).unwrap(), std::fs::read_dir(&dir).unwrap().count()), (b"old".to_vec(), 1));
        api.download("/x", &to).unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), b"complete!!");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
