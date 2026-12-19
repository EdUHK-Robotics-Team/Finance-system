mod admin;
mod api;
mod auth;
mod backup;
mod db;
mod fx;
mod limits;
mod totp;

use anyhow::{bail, Context, Result};
use std::future::IntoFuture;
use rusqlite::Connection;
use std::{path::{Path, PathBuf}, sync::{Arc, Mutex}, time::Instant};

pub struct Config {
    pub data_dir: PathBuf,
    pub backup_dir: PathBuf,
    pub backup_hours: i64,
    /// 每小时备份与上传备份各保留几份。
    pub backup_keep: usize,
    pub backup_retry: std::time::Duration,
    pub google_id: String,
    pub google_secret: String,
    pub hsbc_url: String,
    pub history_url: String,
    pub rate_field: String,
    pub user_quota_mb: u64,
    pub min_free_mb: u64,
}
impl Config {
    fn from_env() -> Result<Self> {
        let get = |k: &str, d: &str| std::env::var(k).ok().filter(|v| !v.is_empty()).unwrap_or_else(|| d.into());
        let rate_field = get("HSBC_RATE_FIELD", "ttSelRt");
        anyhow::ensure!(["ttSelRt", "ttBuyRt", "bankSellRt", "bankBuyRt"].contains(&rate_field.as_str()), "HSBC_RATE_FIELD 不正确");
        Ok(Config {
            data_dir: get("DATA_DIR", "./data").into(),
            backup_dir: get("BACKUP_DIR", "./backups").into(),
            backup_hours: get("BACKUP_INTERVAL_HOURS", "1").parse::<i64>().context("BACKUP_INTERVAL_HOURS")?.max(1),
            backup_keep: get("BACKUP_KEEP", "2").parse::<usize>().context("BACKUP_KEEP")?.max(1),
            // 只为测试时不用等 5 分钟，不需要写进 .env。
            backup_retry: std::time::Duration::from_secs(get("BACKUP_RETRY_SECONDS", "300").parse::<u64>().context("BACKUP_RETRY_SECONDS")?.max(1)),
            google_id: get("GOOGLE_CLIENT_ID", ""),
            google_secret: get("GOOGLE_CLIENT_SECRET", ""),
            hsbc_url: get("HSBC_URL", fx::HSBC_URL),
            // 只供测试改用假接口，不需要写进 .env。
            history_url: get("HSBC_HISTORY_URL", finance_core::rates::HISTORY_URL),
            rate_field,
            user_quota_mb: get("USER_QUOTA_MB", "1024").parse().context("USER_QUOTA_MB")?,
            min_free_mb: get("MIN_FREE_MB", "500").parse().context("MIN_FREE_MB")?,
        })
    }
    pub fn db_path(&self) -> PathBuf { self.data_dir.join("finance.db") }
    pub fn evidence_dir(&self) -> PathBuf { self.data_dir.join("evidence") }
}

pub struct App {
    pub cfg: Config,
    db: Mutex<Connection>,
    pub limits: limits::Limits,
    pub last_fetch: Mutex<Option<(Instant, Option<String>)>>,
    pub history: fx::Cache,
    pub backup: Mutex<backup::Health>,
}

const HELP: &str = "finance-server [serve]                      启动服务
finance-server add-user 邮箱 姓名 [finance] [admin] [sysadmin]  添加队员
finance-server admin-token 邮箱             生成管理控制台一次性口令
finance-server reset-2fa 邮箱               关闭某位管理员的两步验证（手机和恢复码都丢失时）
finance-server client-token 邮箱            生成客户端会话（Google 不可用时应急）
finance-server backup                       立即备份
finance-server export 文件.zip              导出全部数据
finance-server restore 文件.zip|备份.db     恢复（需先停止服务）";

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cfg = Config::from_env()?;
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    if let ["restore", f] = a[..] {
        backup::restore(&cfg, Path::new(f))?;
        println!("恢复完成");
        return Ok(());
    }
    if let ["healthcheck"] = a[..] {
        ureq::get("http://127.0.0.1:8080/healthz").timeout(std::time::Duration::from_secs(4)).call()?;
        return Ok(());
    }
    std::fs::create_dir_all(&cfg.data_dir)?;
    let c = db::open_and_upgrade(&cfg.db_path(), &cfg.backup_dir)?;
    match a[..] {
        [] | ["serve"] => serve(cfg, c),
        ["add-user", email, name, ref roles @ ..] => {
            let u = db::add_user(&c, email, name, "", roles.contains(&"finance"), roles.contains(&"admin"))?;
            if roles.contains(&"sysadmin") { db::make_sysadmin(&c, u.id)?; }
            db::audit(&c, "命令行", &format!("添加 {}", u.email))?;
            println!("已添加 {} {}", u.abbr, u.email);
            Ok(())
        }
        ["admin-token" | "client-token", email] => {
            let id: i64 = c.query_row("SELECT id FROM users WHERE email=?1 AND disabled=0", [email], |r| r.get(0)).context("找不到该用户")?;
            let scope = if a[0] == "admin-token" { "admin-once" } else { "client" };
            let token = auth::new_session(&c, id, scope)?;
            if scope == "admin-once" { c.execute("UPDATE sessions SET expires_at=unixepoch()+600 WHERE scope='admin-once' AND user_id=?1", [id])?; }
            db::audit(&c, "命令行", &format!("为 {email} 生成 {}", a[0]))?;
            println!("{token}");
            Ok(())
        }
        ["reset-2fa", email] => {
            let id: i64 = c.query_row("SELECT id FROM users WHERE email=?1", [email], |r| r.get(0)).context("找不到该用户")?;
            totp::disable(&c, id)?;
            c.execute("DELETE FROM sessions WHERE user_id=?1 AND scope IN ('admin','admin-2fa')", [id])?;
            db::audit(&c, "命令行", &format!("关闭 {email} 的两步验证"))?;
            println!("已关闭 {email} 的两步验证");
            Ok(())
        }
        ["backup"] => { println!("{}", backup::run(&cfg, backup::Kind::Hourly)?.display()); Ok(()) }
        ["export", f] => backup::export(&cfg, Path::new(f)),
        _ => bail!("{HELP}"),
    }
}

impl App {
    /// 某个请求意外中断时，它的事务已经回滚，连接仍可用；不能因此让之后的请求全部失败。
    pub fn db(&self) -> std::sync::MutexGuard<'_, Connection> { self.db.lock().unwrap_or_else(|e| e.into_inner()) }
}

fn serve(cfg: Config, c: Connection) -> Result<()> {
    if let Ok(email) = std::env::var("BOOTSTRAP_ADMIN_EMAIL") {
        let n: i64 = c.query_row("SELECT count(*) FROM users", [], |r| r.get(0))?;
        if n == 0 && !email.is_empty() {
            let name = std::env::var("BOOTSTRAP_ADMIN_NAME").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| email.split('@').next().unwrap().into());
            let u = db::add_user(&c, &email, &name, "", false, true)?;
            db::make_sysadmin(&c, u.id)?;
            println!("已创建首位管理员 {email}");
        }
    }
    if cfg.google_id.is_empty() { eprintln!("警告：未配置 GOOGLE_CLIENT_ID，队员无法用 Google 登录"); }
    let app = Arc::new(App { cfg, db: Mutex::new(c), limits: Default::default(), last_fetch: Mutex::new(None), history: Default::default(), backup: Default::default() });
    let bg = app.clone();
    std::thread::spawn(move || backup::background(&bg));
    let bg = app.clone();
    std::thread::spawn(move || loop {
        if let Err(e) = fx::refresh(&bg) { eprintln!("汇率更新失败: {e:#}"); }
        if let Err(e) = fx::correct(&bg) { eprintln!("汇率更正失败: {e:#}"); }
        std::thread::sleep(std::time::Duration::from_secs(1800));
    });
    let addr = |k: &str, d: &str| std::env::var(k).unwrap_or_else(|_| d.into());
    let (listen, admin_listen) = (addr("LISTEN", "127.0.0.1:8080"), addr("ADMIN_LISTEN", "127.0.0.1:8081"));
    tokio::runtime::Builder::new_multi_thread().max_blocking_threads(48).enable_all().build()?.block_on(async move {
        let l1 = tokio::net::TcpListener::bind(&listen).await.with_context(|| listen.clone())?;
        let l2 = tokio::net::TcpListener::bind(&admin_listen).await.with_context(|| admin_listen.clone())?;
        println!("API http://{listen}  管理控制台 http://{admin_listen}");
        let (tx, rx) = tokio::sync::watch::channel(false);
        tokio::spawn(async move {
            let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).unwrap();
            tokio::select! { _ = term.recv() => {}, _ = tokio::signal::ctrl_c() => {} }
            let _ = tx.send(true);
        });
        let stop = |mut rx: tokio::sync::watch::Receiver<bool>| async move { let _ = rx.wait_for(|v| *v).await; };
        tokio::try_join!(
            axum::serve(l1, api::router(app.clone())).with_graceful_shutdown(stop(rx.clone())).into_future(),
            axum::serve(l2, admin::router(app)).with_graceful_shutdown(stop(rx)).into_future(),
        )?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 持有数据库时出错，只影响那一个请求。
    #[test]
    fn one_crash_does_not_take_down_the_service() {
        let c = db::open_and_upgrade(Path::new(":memory:"), Path::new(".")).unwrap();
        let app = App { cfg: Config::from_env().unwrap(), db: Mutex::new(c), limits: Default::default(), last_fetch: Mutex::new(None), history: Default::default(), backup: Default::default() };
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut c = app.db();
            let tx = c.transaction().unwrap();
            db::bump(&tx, "rev").unwrap();
            panic!("模拟内部错误");
        }));
        assert!(r.is_err());
        assert_eq!(db::meta(&app.db(), "rev").unwrap(), "0", "未完成的修改已撤销");
        assert_eq!(db::bump(&app.db(), "rev").unwrap(), 1);
    }
}
