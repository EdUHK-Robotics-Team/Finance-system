//! 软件更新：检查 GitHub Releases、下载并核对安装包、交给系统安装。下载在自己的线程里，不耽误同步。
use crate::{lang::{t, tr}, net::{Cmd, Msg}, store, theme::*, ui::{App, Page}};
use anyhow::{ensure, Context as _, Result};
use eframe::egui::*;
use finance_core::{older_than, updates::{self, Asset, Release}, RoleChange, Roles};
use sha2::{Digest, Sha256};
use std::{io::{Read, Write}, path::{Path, PathBuf}, process::{Command, Stdio}, sync::mpsc::Sender, time::{Duration, Instant}};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const EVERY: Duration = Duration::from_secs(6 * 3600);
const MAX: u64 = 200 << 20;

#[derive(Clone, PartialEq)]
pub struct Found { pub version: String, pub asset: Option<Asset> }

#[derive(Clone, Default, PartialEq)]
pub enum State {
    #[default]
    Idle,
    Checking,
    Current,
    Available(Found),
    Downloading(Found, u64),
    Ready(Found, PathBuf),
    /// 下载失败时带上找到的版本，可以重试或改到网页下载。
    Failed(Option<Found>, String),
}

#[derive(Default)]
pub struct Updates {
    pub state: State,
    /// 服务端可以升级到的版本。
    pub server: Option<String>,
    next: Option<Instant>,
    /// 上次检查时服务端的版本；服务端升级后立即重查。
    checked: Option<String>,
    /// 每个版本每次打开只弹一次。
    asked: String,
    asked_server: String,
    open: Option<Ask>,
    started: bool,
}
#[derive(Clone, PartialEq)]
enum Ask { Client, Server(String) }

fn agent() -> ureq::Agent { ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(10)).timeout_read(Duration::from_secs(30)).user_agent("eduhk-finance").https_only(!cfg!(debug_assertions)).build() }

/// 只在调试版里可以换成本机的假地址，正式版不受环境变量影响。
fn local() -> Option<String> { if cfg!(debug_assertions) { std::env::var("FINANCE_UPDATE_TEST").ok() } else { None } }

fn releases() -> Result<Vec<Release>> {
    let url = local().map_or(updates::RELEASES_API.to_string(), |b| format!("{b}/releases"));
    Ok(agent().get(&url).timeout(Duration::from_secs(20)).call().ok().context("无法连接 GitHub")?.into_json()?)
}

fn digest(f: &Path) -> Result<String> {
    let (mut h, mut f) = (Sha256::new(), std::fs::File::open(f)?);
    std::io::copy(&mut f, &mut h)?;
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// 先写到 .part，大小和 SHA-256 都对了才改名。已经下载好的直接使用。
fn download(a: &Asset, url: &str, dir: &Path, mut progress: impl FnMut(u64)) -> Result<PathBuf> {
    let want = a.sha256().context("安装包没有校验值")?;
    ensure!(!a.name.starts_with('.') && a.name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)), "安装包名称不正确");
    ensure!(a.size <= MAX, "安装包大小不正确");
    let file = dir.join(&a.name);
    if digest(&file).is_ok_and(|d| d == want) { return Ok(file); }
    // 只留一份：旧版本的安装包和上次没下载完的都不要了。
    if dir.exists() { std::fs::remove_dir_all(dir)?; }
    std::fs::create_dir_all(dir)?;
    let part = dir.join("download.part");
    let r = (|| {
        let mut from = agent().get(url).call().ok().context("下载失败，请检查网络")?.into_reader().take(a.size + 1);
        let mut to = std::fs::File::create(&part)?;
        let (mut buf, mut done, mut last) = (vec![0; 64 << 10], 0u64, 0);
        loop {
            let n = from.read(&mut buf).context("下载中断，请重试")?;
            if n == 0 { break; }
            to.write_all(&buf[..n])?;
            done += n as u64;
            let pct = done * 100 / a.size.max(1);
            if pct != last { last = pct; progress(pct.min(100)); }
        }
        to.sync_all()?;
        ensure!(done == a.size && digest(&part)? == want, "下载的文件与发布的不一致，已丢弃");
        std::fs::rename(&part, &file)?;
        Ok(file)
    })();
    if r.is_err() { let _ = std::fs::remove_dir_all(dir); }
    r
}

fn fetch(f: Found, dir: &Path, say: &impl Fn(Msg)) {
    let Some(a) = f.asset.clone() else { return };
    say(Msg::Update(State::Downloading(f.clone(), 0)));
    let url = local().map_or(a.browser_download_url.clone(), |b| a.browser_download_url.replace(updates::DOWNLOADS, &format!("{b}/")));
    say(Msg::Update(match download(&a, &url, dir, |p| say(Msg::Update(State::Downloading(f.clone(), p)))) {
        Ok(p) => State::Ready(f, p),
        Err(e) => State::Failed(Some(f), e.to_string()),
    }));
}

/// 能否原地更新。不能时只提供下载页。
fn target() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    if cfg!(target_os = "macos") {
        let app = exe.ancestors().nth(3)?.to_path_buf();
        // 直接从安装窗口或被系统隔离的位置打开时，那里不能写入。
        let s = app.to_str()?;
        (s.ends_with(".app") && !s.starts_with("/Volumes/") && !s.contains("/AppTranslocation/")).then_some(app)
    } else if cfg!(windows) { Some(exe) } else {
        (local().is_some() || (exe == Path::new("/usr/bin/eduhk-finance") && Path::new("/usr/bin/pkexec").exists() && Path::new("/usr/bin/apt-get").exists())).then_some(exe)
    }
}

/// 再核对一次安装包，然后启动安装脚本。脚本等本程序退出后才动手。
fn launch(file: &Path, want: &str) -> Result<()> {
    ensure!(digest(file).is_ok_and(|d| d == want), "安装包不见了或已被改动，请重新下载");
    let to = target().context("这个位置不能自动更新")?;
    let pid = std::process::id().to_string();
    #[cfg(windows)]
    let mut c = {
        use std::os::windows::process::CommandExt;
        let root = std::env::var_os("SystemRoot").context("找不到 Windows 文件夹")?;
        let mut c = Command::new(Path::new(&root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"));
        c.args(["-NoProfile", "-NonInteractive", "-Command", include_str!("../../../packaging/windows/update.ps1")])
            .env("FINANCE_PID", pid).env("FINANCE_MSI", file).env("FINANCE_EXE", to).creation_flags(0x0800_0000); // 不显示黑色窗口
        c
    };
    #[cfg(unix)]
    let mut c = {
        use std::os::unix::process::CommandExt;
        let script = if cfg!(target_os = "macos") { include_str!("../../../packaging/macos/update.sh") } else { include_str!("../../../packaging/linux/update.sh") };
        let mut c = Command::new("/bin/sh");
        c.args(["-c", script, "finance-update", &pid]).arg(file).arg(to).process_group(0);
        if cfg!(target_os = "macos") { c.env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin"); }
        c
    };
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().context("无法启动安装程序")?;
    Ok(())
}

fn sender(tx: &Sender<Msg>, ctx: &Context) -> impl Fn(Msg) + Send + 'static {
    let (tx, ctx) = (tx.clone(), ctx.clone());
    move |m| { let _ = tx.send(m); ctx.request_repaint(); }
}

impl App {
    fn update_dir(&self) -> PathBuf { self.store.lock().unwrap().dir().join(store::UPDATES) }

    fn check_updates(&mut self, ctx: &Context) {
        if matches!(self.update.state, State::Checking | State::Downloading(..)) { return; }
        self.update.next = Some(Instant::now() + EVERY);
        self.update.checked = Some(self.server_version.clone());
        self.update.state = State::Checking;
        let (say, server, auto, dir) = (sender(&self.msg_tx, ctx), self.server_version.clone(), self.prefs.auto_update, self.update_dir());
        std::thread::spawn(move || {
            let list = match releases() { Ok(l) => l, Err(e) => return say(Msg::Update(State::Failed(None, e.to_string()))) };
            say(Msg::ServerUpdate(updates::latest(&list, &server, "").map(|r| r.version().to_string())));
            let Some(r) = updates::latest(&list, VERSION, &server) else {
                // 已是最新：安装包用过就删，不留在电脑里。
                let _ = std::fs::remove_dir_all(&dir);
                return say(Msg::Update(State::Current));
            };
            let f = Found { version: r.version().into(), asset: r.package(std::env::consts::OS, std::env::consts::ARCH).cloned() };
            if auto && f.asset.is_some() && target().is_some() { fetch(f, &dir, &say) } else { say(Msg::Update(State::Available(f))) }
        });
    }
    fn download_update(&mut self, ctx: &Context, f: Found) {
        self.update.state = State::Downloading(f.clone(), 0);
        let (say, dir) = (sender(&self.msg_tx, ctx), self.update_dir());
        std::thread::spawn(move || fetch(f, &dir, &say));
    }
    fn install_update(&mut self, ctx: &Context, f: &Found, file: &Path) {
        if self.busy > 0 { return self.toast(t!("还有操作正在进行，完成后再安装"), true); }
        match launch(file, f.asset.as_ref().and_then(|a| a.sha256()).unwrap_or("")) {
            Ok(()) => {
                let _ = self.store.lock().unwrap().set("updating_to", &f.version);
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            Err(e) => self.update.state = State::Failed(Some(f.clone()), e.to_string()),
        }
    }

    pub fn update_tick(&mut self, ctx: &Context) {
        if !self.update.started {
            self.update.started = true;
            let s = self.store.lock().unwrap();
            let to = s.get("updating_to").unwrap_or_default();
            let _ = s.set("updating_to", "");
            drop(s);
            if older_than(VERSION, &to) { self.toast(t!("上次更新没有装上，仍是原来的版本。可在“软件设定”里重试"), true); }
        }
        // 同步过才知道服务端是什么版本。
        if self.last_sync.is_none() { return; }
        if self.update.next.is_none_or(|n| Instant::now() >= n) || self.update.checked.as_ref() != Some(&self.server_version) { self.check_updates(ctx); }
        self.update_dialogs(ctx);
    }

    fn update_dialogs(&mut self, ctx: &Context) {
        if self.update.open.is_none() {
            // 不打断正在填写、看引导或处理其他窗口的人。
            if matches!(self.page, Page::Detail(_)) || self.tour.is_some() || ctx.memory(|m| m.top_modal_layer().is_some()) { return; }
            let server = self.update.server.clone().filter(|v| self.is_sysadmin() && *v != self.update.asked_server);
            let client = match &self.update.state {
                State::Available(f) if !self.prefs.auto_update || f.asset.is_none() || target().is_none() => Some(f.version.clone()),
                State::Ready(f, _) => Some(f.version.clone()),
                _ => None,
            }.filter(|v| *v != self.update.asked);
            if let Some(v) = server {
                self.update.asked_server = v.clone();
                if self.store.lock().unwrap().get("skip_server").as_ref() != Some(&v) { self.update.open = Some(Ask::Server(v)); }
            } else if let Some(v) = client {
                self.update.asked = v;
                self.update.open = Some(Ask::Client);
            }
        }
        let Some(ask) = self.update.open.clone() else { return };
        let mut close = false;
        let r = Modal::new("update".into()).frame(dialog()).show(ctx, |ui| {
            ui.set_width(440.0);
            match &ask {
                Ask::Client => {
                    ui.label(strong(t!("有新版本"), 18.0));
                    self.update_body(ui);
                    ui.add_space(4.0);
                    close = ui.button(t!("稍后")).clicked();
                }
                Ask::Server(v) => {
                    ui.label(strong(t!("服务端有新版本 {v}"), 18.0));
                    ui.label(t!("目前是 {}。服务端升级后，队员才会收到客户端的更新提示。", self.server_version));
                    server_steps(ui);
                    ui.horizontal(|ui| {
                        close |= ui.button(t!("稍后")).clicked();
                        if ui.button(t!("不再提醒这个版本")).clicked() { let _ = self.store.lock().unwrap().set("skip_server", v); close = true; }
                    });
                }
            }
        });
        if close || r.should_close() { self.update.open = None; }
    }

    /// 弹窗和设定页共用：说明目前的情况，并给出下一步。
    fn update_body(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let page = |ui: &mut Ui| if ui.button(with(icon::GLOBE, t!("打开下载页"))).clicked() { let _ = open::that_detached(updates::RELEASES_PAGE); };
        match self.update.state.clone() {
            State::Idle | State::Checking => { ui.label(muted(t!("正在检查…"))); }
            State::Current => {
                ui.label(t!("已是最新版本。"));
                if let Some(v) = self.update.server.as_ref().filter(|v| older_than(VERSION, v)) { ui.label(muted(t!("{v} 已发布，等服务端升级后就可以更新。"))); }
            }
            State::Available(f) => {
                ui.label(t!("{} 可以更新，目前是 {VERSION}。", f.version));
                ui.horizontal(|ui| {
                    if let Some(a) = f.asset.as_ref().filter(|_| target().is_some()) {
                        if primary(ui, &with(icon::DOWNLOAD_SIMPLE, t!("下载（{} MB）", a.size.div_ceil(1 << 20)))).clicked() { self.download_update(&ctx, f.clone()); }
                    }
                    page(ui);
                });
            }
            State::Downloading(f, p) => { ui.label(t!("正在下载 {}，不影响使用。", f.version)); ui.add(ProgressBar::new(p as f32 / 100.0).show_percentage()); }
            State::Ready(f, file) => {
                ui.label(t!("{} 已下载并核对，目前是 {VERSION}。", f.version));
                ui.label(muted(t!("安装时程序会关闭，装好后自动打开。没有上传的内容会保留。")));
                if primary(ui, &with(icon::ARROW_CIRCLE_UP, t!("立即安装"))).clicked() { self.install_update(&ctx, &f, &file); }
            }
            State::Failed(f, e) => {
                notice(ui, &tr(&e), pal().amber, pal().amber_soft);
                ui.horizontal(|ui| {
                    if let Some(f) = f { if ui.button(with(icon::ARROWS_CLOCKWISE, t!("重新下载"))).clicked() { self.download_update(&ctx, f); } }
                    page(ui);
                });
            }
        }
    }

    pub fn update_card(&mut self, ui: &mut Ui) {
        card(ui, |ui| {
            heading(ui, icon::ARROW_CIRCLE_UP, t!("软件更新"));
            let ctx = ui.ctx().clone();
            if ui.checkbox(&mut self.prefs.auto_update, t!("自动下载更新")).changed() {
                self.save_prefs(&ctx);
                if let (true, State::Available(f)) = (self.prefs.auto_update, self.update.state.clone()) { if f.asset.is_some() && target().is_some() { self.download_update(&ctx, f); } }
            }
            ui.label(muted(t!("打开后在后台下载，下载好再问你是否安装。关闭时只提醒有新版本。")));
            self.update_body(ui);
            ui.horizontal(|ui| {
                if ui.button(with(icon::ARROWS_CLOCKWISE, t!("检查更新"))).clicked() { self.check_updates(&ctx); }
                ui.label(muted(t!("版本 {}", VERSION)));
            });
        });
    }

    pub fn server_card(&mut self, ui: &mut Ui) {
        card(ui, |ui| {
            heading(ui, icon::HARD_DRIVES, t!("服务端"));
            ui.label(strong(t!("版本 {}", self.server_version), 18.0));
            match (&self.update.server, &self.update.state) {
                (Some(v), _) => { notice(ui, &t!("{v} 已发布，需要升级。"), pal().amber, pal().amber_soft); server_steps(ui); }
                (None, State::Idle | State::Checking) => { ui.label(muted(t!("正在检查…"))); }
                (None, State::Failed(None, e)) => { ui.label(muted(tr(e))); }
                _ => { ui.label(muted(t!("已是最新版本。"))); }
            }
        });
    }

    /// 先在这里改好，再一次保存；两步验证的动态码只用输入一次。
    pub fn members_card(&mut self, ui: &mut Ui) {
        if self.members_asked.is_none_or(|t| t.elapsed() > Duration::from_secs(60)) && self.role_edits.is_empty() {
            self.members_asked = Some(Instant::now());
            self.send(Cmd::Members);
        }
        card(ui, |ui| {
            heading(ui, icon::USERS_THREE, t!("成员与权限"));
            let Some(m) = self.members.clone() else { ui.label(muted(t!("正在读取…"))); return };
            let mine = self.my_id();
            Grid::new("members").num_columns(5).spacing(vec2(18.0, 8.0)).striped(true).show(ui, |ui| {
                for h in [t!("姓名"), t!("邮箱"), t!("财务"), t!("管理员"), t!("系统管理员")] { ui.label(muted(h)); }
                ui.end_row();
                for x in m.list.iter().filter(|x| !x.disabled) {
                    let was = x.user.roles();
                    let mut now = self.role_edits.get(&x.user.id).map_or(was, |e| e.now);
                    ui.label(format!("{}  ({})", x.user.name, x.user.abbr));
                    ui.label(muted(&x.user.email));
                    ui.checkbox(&mut now.finance, "");
                    ui.checkbox(&mut now.admin, "");
                    ui.add_enabled(x.user.id != mine, Checkbox::new(&mut now.sysadmin, "")).on_disabled_hover_text(t!("不能取消自己的系统管理员权限"));
                    ui.end_row();
                    if now == was { self.role_edits.remove(&x.user.id); } else { self.role_edits.insert(x.user.id, RoleChange { id: x.user.id, was, now }); }
                }
            });
            ui.label(muted(t!("财务：审核和报账。管理员：打开服务器上的控制台。系统管理员：在这里改权限、看服务端版本。都不勾选就是普通队员。")));
            if !self.role_edits.is_empty() {
                let show = |r: Roles| if r == Roles::default() { t!("普通成员").to_string() } else { r.labels().into_iter().map(tr).collect::<Vec<_>>().join("、") };
                let name = |id| m.list.iter().find(|x| x.user.id == id).map_or("", |x| x.user.name.as_str());
                let mut lines: Vec<_> = self.role_edits.values().map(|e| format!("{}：{} → {}", name(e.id), show(e.was), show(e.now))).collect();
                lines.sort();
                notice(ui, &lines.join("\n"), pal().amber, pal().amber_soft);
                ui.horizontal(|ui| {
                    if m.needs_code { ui.add(TextEdit::singleline(&mut self.role_code).hint_text(t!("两步验证动态码")).desired_width(140.0).margin(vec2(10.0, 8.0))); }
                    let ready = self.busy == 0 && (!m.needs_code || !self.role_code.trim().is_empty());
                    if ui.add_enabled_ui(ready, |ui| primary(ui, t!("保存权限"))).inner.clicked() {
                        let changes = self.role_edits.values().cloned().collect();
                        let code = std::mem::take(&mut self.role_code);
                        self.send(Cmd::SetRoles { changes, code });
                    }
                    if ui.button(t!("取消")).clicked() { self.role_edits.clear(); self.role_code.clear(); }
                });
            }
            ui.label(muted(t!("添加、停用成员和修改姓名缩写，仍在服务器的管理控制台进行。")));
        });
    }
}

fn server_steps(ui: &mut Ui) {
    const STEPS: &str = "cd deploy\ngit pull\ndocker compose up -d --build";
    ui.label(muted(t!("在服务器的项目文件夹里运行（用自带 Caddy 时，compose 后面加上 --profile https）：")));
    notice(ui, STEPS, pal().ink, pal().bg);
    if ui.button(with(icon::COPY, t!("复制命令"))).clicked() { ui.ctx().copy_text(STEPS.into()); }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn serve(body: &'static [u8]) -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/x", l.local_addr().unwrap());
        std::thread::spawn(move || for s in l.incoming() {
            let mut s = s.unwrap();
            let _ = s.read(&mut [0; 4096]);
            let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = s.write_all(body);
        });
        url
    }
    #[test]
    fn only_verified_packages_are_kept() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let url = serve(b"installer");
        let a = Asset { name: "a_1.deb".into(), size: 9, browser_download_url: String::new(), digest: Some(format!("sha256:{}", store::sha256(b"installer"))) };
        let mut seen = 0;
        let f = download(&a, &url, &dir, |p| seen = p).unwrap();
        assert_eq!((std::fs::read(&f).unwrap().as_slice(), seen), (b"installer".as_slice(), 100));
        assert_eq!(download(&a, "http://127.0.0.1:1/", &dir, |_| ()).unwrap(), f, "下载好的不重复下载");
        std::fs::write(&f, "tampered!").unwrap();
        assert!(launch(&f, a.sha256().unwrap()).is_err(), "安装前再核对一次");
        for bad in [Asset { digest: Some(format!("sha256:{}", "0".repeat(64))), ..a.clone() }, Asset { size: 5, ..a.clone() }, Asset { size: 10, ..a.clone() }, Asset { name: "../a.deb".into(), ..a.clone() }, Asset { digest: None, ..a.clone() }] {
            assert!(download(&bad, &url, &dir, |_| ()).is_err());
        }
        assert!(!dir.exists(), "不合格的文件不能留下");
    }
}
