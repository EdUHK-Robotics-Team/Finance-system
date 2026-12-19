//! 定时备份、一键导出与恢复。
use crate::{api, db, App, Config};
use anyhow::{bail, ensure, Context, Result};
use rusqlite::Connection;
use std::{fs, io::{Read, Write}, path::{Path, PathBuf}, sync::Mutex, time::{Duration, Instant}};

fn stamp() -> String { db::now().format("%Y%m%d-%H%M%S").to_string() }

/// 用独立连接生成一致的快照，不阻塞正常请求；校验通过才算成功。
fn snapshot(cfg: &Config, to: &Path) -> Result<()> {
    let _ = fs::remove_file(to);
    db::open(&cfg.db_path())?.execute("VACUUM INTO ?1", [to.to_str().context("路径不是 UTF-8")?])?;
    verify(to)?;
    fs::File::open(to)?.sync_all()?;
    Ok(())
}

fn verify(p: &Path) -> Result<()> {
    let c = Connection::open(p)?;
    let r: String = c.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    ensure!(r == "ok", "数据库完整性校验失败：{r}");
    let v: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    ensure!(v > 0, "不是本系统的数据库");
    ensure!(v <= db::VERSION, "这份备份来自更新版本的服务端（数据库版本 {v}），请先升级服务端再恢复");
    Ok(())
}

fn shas(p: &Path) -> Result<Vec<String>> {
    let c = Connection::open(p)?;
    let mut st = c.prepare("SELECT DISTINCT sha256 FROM evidence ORDER BY 1")?;
    let v = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    Ok(v)
}

pub fn list(cfg: &Config) -> Vec<(String, u64)> {
    let mut v: Vec<_> = fs::read_dir(&cfg.backup_dir).into_iter().flatten().flatten().filter_map(|e| {
        let n = e.file_name().into_string().ok()?;
        (n.starts_with("finance-") && n.ends_with(".db")).then(|| (n, e.metadata().map(|m| m.len()).unwrap_or(0)))
    }).collect();
    v.sort_by(|a, b| b.0.cmp(&a.0));
    v
}

pub fn taken(name: &str) -> Option<chrono::NaiveDateTime> { chrono::NaiveDateTime::parse_from_str(name.get(8..23)?, "%Y%m%d-%H%M%S").ok() }

/// 后台备份的状况。重启后从头计数。
#[derive(Default)]
pub struct Health { pub error: Option<String>, failures: u32, last: Option<chrono::NaiveDateTime> }

pub fn health(app: &App) -> std::sync::MutexGuard<'_, Health> { app.backup.lock().unwrap_or_else(|e| e.into_inner()) }
pub fn succeeded(app: &App) { *health(app) = Health { last: Some(db::now().naive_local()), ..Default::default() }; }

/// 给财务和管理员的提示。偶尔失败一次会自动重试，连续两次才提醒；具体错误只在“团队设定”的运行状态里显示。
pub fn alert(app: &App) -> Option<String> {
    let h = health(app);
    if h.failures < 2 { return None; }
    // 备份盘没接上时读不到文件，所以也用内存里记住的时间。
    let last = h.last.max(list(&app.cfg).first().and_then(|x| taken(&x.0)));
    Some(match last {
        Some(t) => format!("自动备份失败，最近一次成功是 {}。请联系服务器管理员处理", t.format("%Y-%m-%d %H:%M")),
        None => "自动备份失败，目前找不到成功的备份。请联系服务器管理员处理".into(),
    })
}

/// 两种备份分开计数：连续上传只会替换上传备份，不会挤掉每小时的备份。
#[derive(Clone, Copy, PartialEq)]
pub enum Kind { Hourly, Upload }
const UPLOAD: &str = "-upload.db";

fn expired(names: &[String], kind: Kind, keep: usize) -> Vec<String> {
    names.iter().filter(|n| n.ends_with(UPLOAD) == (kind == Kind::Upload)).skip(keep).cloned().collect()
}

/// 数据库快照 + 凭证增量镜像。新备份校验通过后才删除同类的旧备份。
pub fn run(cfg: &Config, kind: Kind) -> Result<PathBuf> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    fs::create_dir_all(&cfg.backup_dir)?;
    // 上次中途失败留下的半成品。
    for e in fs::read_dir(&cfg.backup_dir)?.flatten() {
        if e.path().extension().is_some_and(|x| x == "partial") { fs::remove_file(e.path())?; }
    }
    let to = cfg.backup_dir.join(format!("finance-{}{}", stamp(), if kind == Kind::Upload { UPLOAD } else { ".db" }));
    let tmp = to.with_extension("partial");
    snapshot(cfg, &tmp)?;
    let mirror = cfg.backup_dir.join("evidence");
    for sha in shas(&tmp)? {
        if !api::blob_path(&mirror, &sha).exists() {
            let data = fs::read(api::blob_path(&cfg.evidence_dir(), &sha)).with_context(|| format!("凭证文件缺失 {sha}"))?;
            api::write_blob(&mirror, &sha, &data)?;
        }
    }
    // 凭证全部就位后才使用正式文件名：目录里的每个 .db 都能完整恢复。
    fs::rename(&tmp, &to)?;
    fs::File::open(&cfg.backup_dir)?.sync_all()?;
    let names: Vec<String> = list(cfg).into_iter().map(|x| x.0).collect();
    for n in expired(&names, kind, cfg.backup_keep) {
        match fs::remove_file(cfg.backup_dir.join(n)) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()), _ => {} }
    }
    Ok(to)
}

/// 单个 ZIP：数据库、全部凭证、可直接查看的 Excel。
pub fn export(cfg: &Config, to: &Path) -> Result<()> {
    let snap = to.with_extension("db.tmp");
    snapshot(cfg, &snap)?;
    let r = (|| {
        let c = db::open(&snap)?;
        c.execute("DELETE FROM sessions", [])?;
        let ps = db::payments(&c, "p.seq IS NOT NULL AND p.rate IS NOT NULL ORDER BY p.seq", [])?;
        let cats = db::categories(&c)?;
        c.execute_batch("PRAGMA journal_mode=DELETE; VACUUM;")?;
        drop(c);
        let tmp = to.with_extension("partial");
        let mut z = zip::ZipWriter::new(fs::File::create(&tmp)?);
        let deflate = zip::write::SimpleFileOptions::default().large_file(true);
        let store = deflate.compression_method(zip::CompressionMethod::Stored);
        z.start_file("finance.db", deflate)?;
        std::io::copy(&mut fs::File::open(&snap)?, &mut z)?;
        z.start_file("payments.xlsx", store)?;
        z.write_all(&finance_core::excel::export(&ps, &cats)?)?;
        for sha in shas(&snap)? {
            z.start_file(format!("evidence/{sha}.jpg"), store)?;
            std::io::copy(&mut fs::File::open(api::blob_path(&cfg.evidence_dir(), &sha)).with_context(|| format!("凭证文件缺失 {sha}"))?, &mut z)?;
        }
        z.finish()?.sync_all()?;
        fs::rename(tmp, to)?;
        Ok(())
    })();
    let _ = fs::remove_file(&snap);
    r
}

/// 从导出的 ZIP 或备份目录中的 .db 恢复。现有数据改名保留，不会删除。
pub fn restore(cfg: &Config, from: &Path) -> Result<()> {
    fs::create_dir_all(&cfg.data_dir)?;
    let work = cfg.data_dir.join(format!("restoring-{}", stamp()));
    let ev = work.join("evidence");
    fs::create_dir_all(&ev)?;
    let new_db = work.join("finance.db");
    let check = |data: &[u8], sha: &str| -> Result<()> {
        use sha2::Digest;
        ensure!(crate::auth::hex(&sha2::Sha256::digest(data)) == sha, "凭证 {sha} 校验失败");
        Ok(())
    };
    if from.extension().is_some_and(|e| e == "zip") {
        let mut z = zip::ZipArchive::new(fs::File::open(from)?)?;
        std::io::copy(&mut z.by_name("finance.db").context("压缩包内没有 finance.db")?, &mut fs::File::create(&new_db)?)?;
        verify(&new_db)?;
        for sha in shas(&new_db)? {
            let mut data = vec![];
            z.by_name(&format!("evidence/{sha}.jpg")).with_context(|| format!("压缩包缺少凭证 {sha}"))?.read_to_end(&mut data)?;
            check(&data, &sha)?;
            api::write_blob(&ev, &sha, &data)?;
        }
    } else {
        fs::copy(from, &new_db)?;
        verify(&new_db)?;
        let mirror = from.parent().unwrap_or(Path::new(".")).join("evidence");
        for sha in shas(&new_db)? {
            let data = fs::read(api::blob_path(&mirror, &sha)).with_context(|| format!("备份缺少凭证 {sha}"))?;
            check(&data, &sha)?;
            api::write_blob(&ev, &sha, &data)?;
        }
    }
    {
        // 备份可能来自旧版本，要先升级。原备份文件不动，升级前的副本随工作目录清理。
        let c = db::open_and_upgrade(&new_db, &work.join("upgrade"))?;
        c.execute("UPDATE meta SET value=?1 WHERE key='epoch'", [uuid::Uuid::new_v4().to_string()])?;
        c.execute("DELETE FROM sessions", [])?;
        db::audit(&c, "系统", &format!("从 {} 恢复", from.display()))?;
        c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
    }
    if cfg.db_path().exists() {
        // 独占锁能拿到才说明服务已停止。
        let c = Connection::open(cfg.db_path())?;
        if c.execute_batch("PRAGMA locking_mode=EXCLUSIVE; PRAGMA journal_mode=DELETE;").is_err() || db_in_use(&c) {
            bail!("服务器仍在运行，请先停止再恢复");
        }
        drop(c);
        let old = cfg.data_dir.join(format!("before-restore-{}", stamp()));
        fs::create_dir_all(&old)?;
        fs::rename(cfg.db_path(), old.join("finance.db"))?;
        if cfg.evidence_dir().exists() { fs::rename(cfg.evidence_dir(), old.join("evidence"))?; }
        println!("原数据已保留在 {}", old.display());
    }
    fs::rename(&new_db, cfg.db_path())?;
    fs::rename(&ev, cfg.evidence_dir())?;
    fs::remove_dir_all(&work)?;
    Ok(())
}

/// 有其他连接时无法离开 WAL 模式。
fn db_in_use(c: &Connection) -> bool {
    c.query_row("PRAGMA journal_mode", [], |r| r.get::<_, String>(0)).map(|m| m == "wal").unwrap_or(true)
}

/// 申请、凭证、审核或预算有任何变化，这个值就会改变。
fn state(c: &Connection) -> Result<String> {
    Ok(c.query_row("SELECT group_concat(key||'='||value, char(10)) FROM (SELECT * FROM meta ORDER BY key)", [], |r| r.get(0))?)
}

/// 停顿这么久没有新变化就备份；一直有变化时最多等 MAX_WAIT。
const QUIET: Duration = Duration::from_secs(3);
const MAX_WAIT: Duration = Duration::from_secs(30);

struct Watch { saved: Option<String>, seen: Option<String>, first: Instant, last: Instant, retry: Option<Instant> }

fn tick(app: &App, w: &mut Watch) -> Result<()> {
    let now = state(&app.db())?;
    if w.seen.as_ref() != Some(&now) {
        if w.seen == w.saved { w.first = Instant::now(); }
        w.last = Instant::now();
        w.seen = Some(now.clone());
    }
    if w.retry.is_some_and(|t| Instant::now() < t) { return Ok(()); }
    let newest = list(&app.cfg).into_iter().find(|x| !x.0.ends_with(UPLOAD)).and_then(|x| taken(&x.0));
    let hourly = newest.is_none_or(|t| (db::now().naive_local() - t).num_minutes() >= app.cfg.backup_hours * 60);
    let upload = w.saved.as_ref() != Some(&now) && (w.last.elapsed() >= QUIET || w.first.elapsed() >= MAX_WAIT);
    let mut done = false;
    for (due, kind) in [(upload, Kind::Upload), (hourly, Kind::Hourly)] {
        if !due { continue; }
        println!("备份完成 {}", run(&app.cfg, kind)?.display());
        done = true;
    }
    // 到期的都成功才算恢复，否则一种成功会掩盖另一种一直失败。
    if done { succeeded(app); }
    if upload { w.saved = Some(now); }
    w.retry = None;
    Ok(())
}

/// 后台备份：每 N 小时一次，另外每次有新内容上传后几秒内一次。
pub fn background(app: &App) {
    // 以最近一份备份的内容为准：上次停机前没来得及备份的变化，启动后会补上。
    let saved = list(&app.cfg).first().and_then(|(n, _)| state(&Connection::open(app.cfg.backup_dir.join(n)).ok()?).ok());
    health(app).last = list(&app.cfg).first().and_then(|x| taken(&x.0));
    let mut w = Watch { seen: saved.clone(), saved, first: Instant::now(), last: Instant::now(), retry: None };
    loop {
        // 出现意外错误也不能让备份从此停止。
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| tick(app, &mut w))).unwrap_or_else(|_| Err(anyhow::anyhow!("内部错误")));
        if let Err(e) = r {
            eprintln!("备份失败，{} 秒后重试: {e:#}", app.cfg.backup_retry.as_secs());
            let mut h = health(app);
            h.error = Some(format!("{e:#}"));
            h.failures += 1;
            w.retry = Some(Instant::now() + app.cfg.backup_retry);
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uploads_never_push_out_hourly_backups() {
        let names = ["finance-20261218-0305-upload.db", "finance-20261218-0304-upload.db", "finance-20261218-0303-upload.db", "finance-20261218-0300.db", "finance-20261218-0200.db", "finance-20261218-0100.db"].map(String::from);
        assert_eq!(expired(&names, Kind::Upload, 2), [names[2].clone()]);
        assert_eq!(expired(&names, Kind::Hourly, 2), [names[5].clone()]);
    }
}
