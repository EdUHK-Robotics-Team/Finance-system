//! 本地 SQLite 缓存：离线可读、草稿离线可写、待上传队列。
use anyhow::{Context, Result};
use finance_core::*;
use finance_secret::place::{self, DB};
use rusqlite::{params, Connection, OptionalExtension};
use std::path::{Path, PathBuf};

#[cfg(target_os = "macos")]
pub mod archive;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Outstanding {
    pub drafts: usize,
    pub images: usize,
}

impl Outstanding {
    pub fn total(self) -> usize { self.drafts + self.images }
}

pub struct Store {
    c: Connection,
    dir: PathBuf,
    token: Option<String>,
    /// 令牌是否在系统钥匙串里；没有钥匙串的电脑退回到仅本人可读的缓存文件。
    pub keychain: bool,
}

/// 本机缓存的升级步骤，规则同服务端：只在末尾追加，只增不删，未上传的内容必须保留。
const MIGRATIONS: &[&str] = &[];
const VERSION: i64 = 1 + MIGRATIONS.len() as i64;

pub fn sha256(b: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

/// 下载的安装包放在资料文件夹里，随资料一起清除。
pub const UPDATES: &str = "updates";

pub struct Pending { pub id: String, pub payment: String, pub kind: EvidenceKind, pub jpeg: Vec<u8> }

fn remove_db(dir: &Path) -> bool {
    for f in [DB, "cache.db-wal", "cache.db-shm", "cache.db-journal"] { let _ = std::fs::remove_file(dir.join(f)); }
    !dir.join(DB).exists()
}
/// 删除资料和钥匙串条目；文件夹里有别的东西时保留文件夹。
fn erase(dir: &Path) -> bool {
    // 钥匙串条目以文件夹的真实路径为名，必须在删除文件夹之前处理。
    finance_secret::delete(dir);
    let _ = std::fs::remove_dir_all(dir.join(UPDATES));
    let gone = remove_db(dir);
    let _ = std::fs::remove_dir(dir);
    gone
}

#[cfg(any(windows, target_os = "macos"))]
pub fn usage(dir: &Path) -> Result<u64> {
    use std::fs;
    use crate::lang::t;
    let mut bytes = fs::metadata(dir.join(DB))?.len();
    for f in ["cache.db-wal", "cache.db-shm", "cache.db-journal"] {
        match fs::symlink_metadata(dir.join(f)) {
            Ok(m) if m.is_file() => bytes += m.len(),
            Ok(_) => anyhow::bail!("{}", t!("资料日志文件无效")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(bytes)
}

impl Store {
    #[cfg(any(windows, target_os = "macos"))]
    pub fn existing(dir: &Path) -> Result<Self> {
        let path = dir.join(DB);
        anyhow::ensure!(path.is_file() && !path.is_symlink(), "请选择原来的资料文件夹");
        let c = Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        // 先查验，避免误把空文件或其他应用的数据库初始化为财务资料。
        c.prepare("SELECT key,value FROM kv LIMIT 0")?;
        c.prepare("SELECT id,json,dirty FROM payments LIMIT 0")?;
        let ok: String = c.query_row("PRAGMA quick_check(1)", [], |row| row.get(0))?;
        anyhow::ensure!(ok == "ok", "本机资料未通过完整性检查");
        Self::initialize(&path, c)
    }

    pub fn reserve(dir: &Path) -> Result<()> {
        for sidecar in ["cache.db-wal", "cache.db-shm", "cache.db-journal"] {
            anyhow::ensure!(!dir.join(sidecar).try_exists()? && !dir.join(sidecar).is_symlink(), "目标位置已有资料日志，请选择空文件夹");
        }
        let mut options = std::fs::OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        drop(options.open(dir.join(DB))?);
        Ok(())
    }

    pub fn open(path: &Path) -> Result<Self> {
        Self::initialize(path, Connection::open(path)?)
    }

    fn initialize(path: &Path, mut c: Connection) -> Result<Self> {
        let from: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        anyhow::ensure!(from <= VERSION, "本机数据来自更新版本的客户端，请安装最新版。为保护未上传的草稿，没有打开它");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).context("这个位置不能设为只有你能读取，请换一个位置")?;
        }
        c.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA busy_timeout=5000; PRAGMA secure_delete=ON;
            CREATE TABLE IF NOT EXISTS kv(key TEXT PRIMARY KEY, value TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS payments(id TEXT PRIMARY KEY, json TEXT NOT NULL, dirty INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS pending(id TEXT PRIMARY KEY, payment TEXT NOT NULL, kind TEXT NOT NULL, jpeg BLOB NOT NULL);
            CREATE TABLE IF NOT EXISTS blobs(id TEXT PRIMARY KEY, jpeg BLOB NOT NULL);
            -- 已发出但还没收到回应的内容，用来分辨“自己刚上传过”与“别处改过”。
            CREATE TABLE IF NOT EXISTS sent(id TEXT NOT NULL, json TEXT NOT NULL, UNIQUE(id, json));
            -- 换账号时，原账号尚未上传的内容暂存在这里，等该账号再次登录时取回。
            CREATE TABLE IF NOT EXISTS stash_payments(account TEXT NOT NULL, id TEXT NOT NULL, json TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS stash_pending(account TEXT NOT NULL, id TEXT NOT NULL, payment TEXT NOT NULL, kind TEXT NOT NULL, jpeg BLOB NOT NULL);")?;
        // 0.1.0 没有记录版本，它的表结构就是上面的版本 1。
        if from < VERSION {
            let tx = c.transaction()?;
            for m in MIGRATIONS.iter().skip((from.max(1) - 1) as usize) { tx.execute_batch(m)?; }
            tx.pragma_update(None, "user_version", VERSION)?;
            tx.commit()?;
        }
        let mut s = Store { c, dir: path.parent().unwrap_or(Path::new(".")).into(), token: None, keychain: false };
        // 旧版本没有单独记录账号；必须在登录失效、资料被清除之前补上，否则认不出草稿是谁的。
        if s.get("account").is_none() {
            let email = s.get("me").and_then(|m| serde_json::from_str::<User>(&m).ok()).map(|u| u.email.to_lowercase()).filter(|e| !e.is_empty());
            if let Some(e) = email { s.set("account", &e)?; }
        }
        // 旧版本按编号缓存图片，无法确认对应哪份内容；服务器上都有，需要时重新下载。
        s.c.execute("DELETE FROM blobs WHERE length(id)<>64", [])?;
        // 旧版本把令牌写在缓存里：移进钥匙串并清除。全新安装时不访问钥匙串，避免无故弹窗。
        if let Some(t) = s.get("token") { s.set_token(&t)?; }
        else if s.get("me").is_some() { s.token = finance_secret::get(&s.dir); s.keychain = s.token.is_some(); }
        Ok(s)
    }
    // 在同一个读快照里检查全部账号。读取失败必须阻止清除。
    pub fn outstanding(&self) -> Result<Outstanding> {
        Ok(self.c.query_row("SELECT
            (SELECT count(*) FROM payments WHERE dirty)+(SELECT count(*) FROM stash_payments),
            (SELECT count(*) FROM pending)+(SELECT count(*) FROM stash_pending)",
            [], |r| Ok(Outstanding { drafts: r.get(0)?, images: r.get(1)? }))?)
    }

    pub fn token(&self) -> Option<String> { self.token.clone() }
    pub fn dir(&self) -> &Path { &self.dir }
    /// 搬家或清除前必须是唯一的使用者：另一个窗口会继续写旧文件，那些草稿就丢了。
    fn alone(&self) -> Result<()> {
        // 有别的连接时，SQLite 不允许退出 WAL 模式。
        let mode = self.c.query_row("PRAGMA journal_mode=DELETE", [], |r| r.get::<_, String>(0));
        anyhow::ensure!(mode.is_ok_and(|m| m == "delete"), "资料正在被另一个窗口使用，请关闭后重试");
        Ok(())
    }
    /// 把全部资料搬到新文件夹。先复制并核对，记住新位置（commit）之后才删旧的；中途失败时旧位置照常可用。
    /// 返回没能删掉的旧文件夹。
    pub fn relocate(&mut self, to: &Path, commit: impl FnOnce(&Store) -> Result<()>) -> Result<Option<PathBuf>> {
        let source = self.dir.canonicalize()?;
        anyhow::ensure!(self.dir.join(DB).is_file() && !self.dir.join(DB).is_symlink(), "原资料目录不可用");
        let target = if to.try_exists()? { to.canonicalize()? } else {
            to.parent().context("目标位置无效")?.canonicalize()?.join(to.file_name().context("目标位置无效")?)
        };
        anyhow::ensure!(!target.starts_with(&source) && !source.starts_with(&target), "原位置和目标位置不能互相包含");
        anyhow::ensure!(!place::looks_synced(&target) && !place::looks_synced(to), "不能放在云盘里");
        #[cfg(target_os = "macos")]
        archive::check_space(to, usage(&self.dir)?)?;
        let file = to.join(DB);
        anyhow::ensure!(!file.try_exists()? && !file.is_symlink(), "那里已经有一份财务系统的资料，请选择别的位置");
        self.alone()?;
        let fresh = !to.exists();
        let mut owned = false;
        let r = (|| -> Result<Self> {
            place::create(to)?;
            Self::reserve(to)?;
            owned = true;
            // 两个副本都带有进度记录，断电后以位置记录为准，禁止自动删除另一份。
            #[cfg(any(windows, target_os = "macos"))]
            self.set("move_in_progress", &format!("{} → {}", self.dir.display(), to.display()))?;
            let new = self.copy_to(&file)?;
            commit(&new)?;
            Ok(new)
        })();
        match r {
            Ok(new) => {
                let old = std::mem::replace(self, new);
                let dir = old.dir.clone();
                drop(old);
                let left = (!erase(&dir)).then_some(dir);
                #[cfg(any(windows, target_os = "macos"))]
                let _ = self.finish_move();
                Ok(left)
            }
            Err(e) => {
                #[cfg(any(windows, target_os = "macos"))]
                let _ = self.finish_move();
                if owned { finance_secret::delete(to); remove_db(to); }
                if fresh { let _ = std::fs::remove_dir(to); }
                let _ = self.c.query_row("PRAGMA journal_mode=WAL", [], |_| Ok(()));
                Err(e)
            }
        }
    }
    #[cfg(any(windows, target_os = "macos"))]
    pub fn finish_move(&self) -> Result<()> {
        self.c.execute("DELETE FROM kv WHERE key='move_in_progress'", [])?;
        Ok(())
    }
    fn copy_to(&self, file: &Path) -> Result<Store> {
        self.c.execute("VACUUM INTO ?1", [file.to_str().context("文件夹名称含有无法识别的字符")?])?;
        let mut new = Store::open(file)?;
        let count = |c: &Connection| -> rusqlite::Result<Vec<i64>> {
            ["payments", "pending", "blobs", "sent", "stash_payments", "stash_pending"].iter().map(|t| c.query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get(0))).collect()
        };
        let sound: String = new.c.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
        anyhow::ensure!(sound == "ok" && count(&self.c)? == count(&new.c)?, "复制后的资料不完整，没有更改位置");
        if let Some(t) = &self.token {
            new.set_token(t)?;
            anyhow::ensure!(!self.keychain || new.keychain, "无法在钥匙串中保存新位置的登录信息，已取消迁移");
        } else if self.get("me").is_some() {
            anyhow::bail!("未能读取原来的登录信息，请重新登录后迁移");
        }
        new.c.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        std::fs::OpenOptions::new().write(true).open(file)?.sync_all()?;
        Ok(new)
    }
    /// 删除这台电脑上的全部资料，包括钥匙串里的令牌。之后程序必须退出。返回没能删掉的文件夹。
    pub fn destroy(&mut self, expected: Outstanding) -> Result<Option<PathBuf>> {
        self.alone()?;
        anyhow::ensure!(self.outstanding()? == expected, "待上传的数量变了，请重新确认");
        anyhow::ensure!(self.dir.join(DB).is_file(), "找不到原来的资料，已停止清除");
        self.c = Connection::open_in_memory()?;
        self.token = None;
        Ok((!erase(&self.dir)).then(|| self.dir.clone()))
    }
    fn set_token(&mut self, t: &str) -> Result<()> {
        self.keychain = finance_secret::set(&self.dir, t);
        if self.keychain {
            self.c.execute("DELETE FROM kv WHERE key='token'", [])?;
            self.c.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        } else { self.set("token", t)?; }
        self.token = Some(t.into());
        Ok(())
    }
    fn clear_token(&mut self) -> Result<()> {
        if self.keychain { finance_secret::delete(&self.dir); }
        self.token = None;
        self.c.execute("DELETE FROM kv WHERE key='token'", [])?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    pub fn needs_review(&self) -> Result<bool> {
        Ok(self.c.query_row("SELECT EXISTS(SELECT 1 FROM kv WHERE key='review:'||(SELECT value FROM kv WHERE key='account'))", [], |r| r.get(0))?)
    }
    #[cfg(target_os = "macos")]
    pub fn allow_upload(&self, review: &archive::Review) -> Result<()> {
        let tx = self.c.unchecked_transaction()?;
        anyhow::ensure!(self.needs_review()? && self.get("account").as_ref() == Some(&review.account), "请重新核对原账号");
        // 只有经本人确认且本机内容仍未变化的项目才能从队列移出。
        for remote in &review.matched {
            if self.payment(&remote.id)?.is_some_and(|(p, dirty)| dirty && archive::identical(&p, remote)) {
                self.write(remote, false)?;
            }
        }
        for (id, digest) in &review.images {
            if let Some(bytes) = tx.query_row("SELECT jpeg FROM pending WHERE id=?1", [id], |r| r.get::<_,Vec<u8>>(0)).optional()? {
                if sha256(&bytes) == *digest { self.put_blob(&bytes)?; self.drop_pending(id)?; }
            }
        }
        self.c.execute("DELETE FROM kv WHERE key='review:'||(SELECT value FROM kv WHERE key='account')", [])?;
        tx.commit()?;
        Ok(())
    }

    /// 登录成功。同一账号保留全部本地内容；换账号则先收好原账号未上传的内容，互相看不到。
    pub fn sign_in(&mut self, server: &str, me: &User, token: &str) -> Result<()> {
        if let Some(origin) = self.c.query_row("SELECT value FROM kv WHERE key='restore_server'", [], |r| r.get::<_,String>(0)).optional()? {
            anyhow::ensure!(origin == server, "恢复的资料只能登录原来的服务器");
        }
        let account = me.email.to_lowercase();
        // 没有账号记录时宁可保留内容归当前登录者，也不删除。
        let before = self.c.query_row("SELECT value FROM kv WHERE key='account'", [], |r| r.get::<_,String>(0)).optional()?;
        if before.as_deref() != Some(&account) {
            let tx = self.c.unchecked_transaction()?;
            if let Some(b) = before {
                tx.execute("INSERT INTO stash_payments SELECT ?1,id,json FROM payments WHERE dirty", [&b])?;
                tx.execute("INSERT INTO stash_pending SELECT ?1,id,payment,kind,jpeg FROM pending ORDER BY rowid", [b])?;
                tx.execute_batch("DELETE FROM payments; DELETE FROM pending; DELETE FROM blobs; DELETE FROM sent; DELETE FROM kv WHERE key NOT IN ('server','prefs','token','restore_server','last_backup','previous_location') AND key NOT LIKE 'review:%';")?;
            }
            // 恢复后还没有当前账号，第一位登录者同样要取回自己的暂存内容。
            tx.execute("INSERT INTO payments SELECT id,json,1 FROM stash_payments WHERE account=?1", [&account])?;
            tx.execute("INSERT INTO pending SELECT id,payment,kind,jpeg FROM stash_pending WHERE account=?1 ORDER BY rowid", [&account])?;
            tx.execute("DELETE FROM stash_payments WHERE account=?1", [&account])?;
            tx.execute("DELETE FROM stash_pending WHERE account=?1", [&account])?;
            self.set("account", &account)?;
            tx.commit()?;
        }
        self.set("server", server)?;
        self.set("me", &serde_json::to_string(me)?)?;
        self.set_token(token)
    }
    /// 服务器拒绝了登录（过期、停用或移出名单）：删除已下载的数据，只留本人尚未上传的内容。
    pub fn revoke(&mut self) -> Result<()> {
        self.clear_token()?;
        self.c.execute_batch("DELETE FROM payments WHERE NOT dirty; DELETE FROM blobs; DELETE FROM kv WHERE key NOT IN ('server','prefs','account','restore_server','last_backup','previous_location') AND key NOT LIKE 'review:%';")?;
        Ok(())
    }
    pub fn note_sent(&self, p: &Payment) -> Result<()> {
        self.c.execute("INSERT OR IGNORE INTO sent VALUES(?1,?2)", params![p.id, serde_json::to_string(p)?])?;
        Ok(())
    }
    fn forget_sent(&self, id: &str) -> Result<()> { self.c.execute("DELETE FROM sent WHERE id=?1", [id])?; Ok(()) }
    /// 服务器上的新版本若正是自己之前上传、只是没收到回应的内容，就接着它继续；返回 false 才是真的冲突。
    pub fn resume(&self, remote: &Payment) -> Result<bool> {
        let mut st = self.c.prepare("SELECT json FROM sent WHERE id=?1")?;
        let sent: Vec<Payment> = st.query_map([&remote.id], |r| r.get::<_, String>(0))?.map(|j| Ok(serde_json::from_str(&j?)?)).collect::<Result<_>>()?;
        if !sent.iter().any(|s| s.version + 1 == remote.version && s.same_content(remote)) { return Ok(false); }
        let Some((local, _)) = self.payment(&remote.id)? else { return Ok(false) };
        let mut p = remote.clone();
        p.copy_editable_from(&local);
        self.write(&p, true)?;
        self.forget_sent(&remote.id)?;
        Ok(true)
    }
    pub fn get(&self, k: &str) -> Option<String> {
        self.c.query_row("SELECT value FROM kv WHERE key=?1", [k], |r| r.get(0)).optional().ok().flatten()
    }
    pub fn set(&self, k: &str, v: &str) -> Result<()> {
        self.c.execute("INSERT OR REPLACE INTO kv VALUES(?1,?2)", [k, v])?;
        Ok(())
    }
    /// 主动退出登录：清除本账号的全部业务数据，只保留服务器地址和本机偏好。
    pub fn wipe(&mut self) -> Result<()> {
        self.clear_token()?;
        self.c.execute_batch("DELETE FROM sent; DELETE FROM payments; DELETE FROM pending; DELETE FROM blobs; DELETE FROM kv WHERE key NOT IN ('server','prefs','restore_server','last_backup','previous_location') AND key NOT LIKE 'review:%';")?;
        Ok(())
    }
    pub fn payments(&self) -> Result<Vec<(Payment, bool)>> {
        let mut st = self.c.prepare("SELECT json,dirty FROM payments")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get(1)?)))?;
        rows.map(|r| { let (j, d) = r?; Ok((serde_json::from_str(&j)?, d)) }).collect()
    }
    pub fn payment(&self, id: &str) -> Result<Option<(Payment, bool)>> {
        let r: Option<(String, bool)> = self.c.query_row("SELECT json,dirty FROM payments WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        r.map(|(j, d)| Ok((serde_json::from_str(&j)?, d))).transpose()
    }
    fn write(&self, p: &Payment, dirty: bool) -> Result<()> {
        self.c.execute("INSERT OR REPLACE INTO payments VALUES(?1,?2,?3)", params![p.id, serde_json::to_string(p)?, dirty])?;
        Ok(())
    }
    /// 保存用户的编辑。版本号等字段保留缓存里服务器给出的值。
    pub fn save_local(&self, edit: &Payment) -> Result<()> {
        let mut p = self.payment(&edit.id)?.map(|x| x.0).unwrap_or_else(|| edit.clone());
        p.copy_editable_from(edit);
        self.write(&p, true)
    }
    /// 保存服务器对 PUT 的回应；sent 是当时发送的内容。期间用户又有修改则继续保持 dirty。
    pub fn pushed(&self, sent: &Payment, reply: &Payment) -> Result<()> {
        self.forget_sent(&sent.id)?;
        match self.payment(&sent.id)? {
            Some((now, _)) if now != *sent => {
                let mut p = reply.clone();
                p.copy_editable_from(&now);
                self.write(&p, true)
            }
            _ => self.write(reply, false),
        }
    }
    /// 保存从服务器拉取的内容。本地有未上传修改时不覆盖：版本相同只更新服务器字段，版本不同留待上传时按冲突处理。
    pub fn pulled(&self, p: &Payment) -> Result<()> {
        match self.payment(&p.id)? {
            Some((local, true)) => {
                if local.version == p.version {
                    let mut m = p.clone();
                    m.copy_editable_from(&local);
                    self.write(&m, true)?;
                }
                Ok(())
            }
            _ => self.write(p, false),
        }
    }
    /// 服务器版本已变：本地修改另存为新草稿，原记录改以服务器为准。
    pub fn fork(&self, id: &str) -> Result<()> {
        if let Some((old, _)) = self.payment(id)? {
            let mut p = Payment::new(uuid::Uuid::new_v4().to_string(), old.kind, old.txn_date);
            p.copy_editable_from(&old);
            // 副本没有批准记录。仍当采购的话，已填的运费和优惠会被当作“还没付款”清掉。
            if old.purchase_approved { p.kind = Kind::Reimburse; }
            p.note = format!("[冲突副本] {}", p.note);
            p.owner_id = old.owner_id;
            p.owner_name = old.owner_name;
            p.owner_abbr = old.owner_abbr;
            let tx = self.c.unchecked_transaction()?;
            self.write(&p, true)?;
            self.forget_sent(id)?;
            tx.execute("UPDATE pending SET payment=?1 WHERE payment=?2", params![p.id, id])?;
            tx.execute("DELETE FROM payments WHERE id=?1", [id])?;
            tx.commit()?;
        }
        Ok(())
    }
    pub fn remove(&self, id: &str) -> Result<()> {
        self.c.execute("DELETE FROM payments WHERE id=?1", [id])?;
        self.c.execute("DELETE FROM pending WHERE payment=?1", [id])?;
        Ok(())
    }
    /// 远端删除不能连带删除尚未上传的本机内容。
    pub fn remove_synced(&self, id: &str) -> Result<()> {
        self.c.execute("DELETE FROM payments WHERE id=?1 AND NOT dirty AND NOT EXISTS(SELECT 1 FROM pending WHERE payment=?1)", [id])?;
        Ok(())
    }
    /// 全量同步后删除服务器上已不存在的记录。
    pub fn retain(&self, keep: &[Payment]) -> Result<()> {
        for (p, dirty) in self.payments()? {
            if !dirty && !keep.iter().any(|k| k.id == p.id) {
                self.remove_synced(&p.id)?;
            }
        }
        Ok(())
    }
    pub fn add_pending(&self, payment: &str, kind: EvidenceKind, jpeg: &[u8]) -> Result<()> {
        self.c.execute("INSERT INTO pending VALUES(?1,?2,?3,?4)", params![uuid::Uuid::new_v4().to_string(), payment, kind.code(), jpeg])?;
        Ok(())
    }
    pub fn pending(&self) -> Result<Vec<Pending>> {
        let mut st = self.c.prepare("SELECT id,payment,kind,jpeg FROM pending ORDER BY rowid")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, String>(2)?, r.get(3)?)))?;
        rows.map(|r| { let (id, payment, k, jpeg) = r?; Ok(Pending { id, payment, kind: k.parse().map_err(anyhow::Error::msg)?, jpeg }) }).collect()
    }
    pub fn drop_pending(&self, id: &str) -> Result<()> {
        self.c.execute("DELETE FROM pending WHERE id=?1", [id])?;
        Ok(())
    }
    /// 已上传的按内容的 SHA-256 查找，待上传的按编号。编号可能被重复使用，不能用来认图片。
    pub fn blob(&self, id: &str) -> Option<Vec<u8>> {
        self.c.query_row("SELECT jpeg FROM blobs WHERE id=?1 UNION ALL SELECT jpeg FROM pending WHERE id=?1", [id], |r| r.get(0)).optional().ok().flatten()
    }
    pub fn put_blob(&self, jpeg: &[u8]) -> Result<()> {
        self.c.execute("INSERT OR REPLACE INTO blobs VALUES(?1,?2)", params![sha256(jpeg), jpeg])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn store() -> Store {
        std::env::set_var("FINANCE_NO_KEYCHAIN", "1");
        Store::open(&std::env::temp_dir().join(format!("{}.db", uuid::Uuid::new_v4()))).unwrap()
    }
    fn p() -> Payment { Payment::new("a".into(), Kind::Reimburse, "2026-12-17".parse().unwrap()) }

    #[test]
    fn edits_during_upload_survive() {
        let s = store();
        let mut e = p();
        e.note = "一".into();
        s.save_local(&e).unwrap();
        let sent = s.payment("a").unwrap().unwrap().0;
        e.note = "二".into();
        s.save_local(&e).unwrap();
        let mut reply = sent.clone();
        reply.version = 1;
        s.pushed(&sent, &reply).unwrap();
        let (now, dirty) = s.payment("a").unwrap().unwrap();
        assert_eq!((now.note.as_str(), now.version, dirty), ("二", 1, true));
        s.pushed(&now.clone(), &now).unwrap();
        assert!(!s.payment("a").unwrap().unwrap().1);
    }
    fn user(email: &str) -> User { User { id: 1, email: email.into(), name: "A".into(), abbr: "A".into(), is_finance: false, is_admin: false, is_sysadmin: false } }
    #[test]
    fn signing_in_again_never_loses_unsent_work() {
        let mut s = store();
        s.sign_in("http://a", &user("a@x.hk"), "t1").unwrap();
        let mut e = p();
        e.note = "还没上传".into();
        s.save_local(&e).unwrap();
        s.add_pending("a", EvidenceKind::Photo, b"jpg").unwrap();
        let mut done = p();
        done.id = "done".into();
        s.pulled(&done).unwrap();

        // 登录过期：令牌和已下载的数据消失，未上传的内容还在
        s.revoke().unwrap();
        assert!(s.token().is_none() && s.get("token").is_none() && s.get("me").is_none());
        assert_eq!((s.payments().unwrap().len(), s.pending().unwrap().len()), (1, 1));

        // 换另一个人登录：看不到前一个人的内容
        s.sign_in("http://a", &user("b@x.hk"), "t2").unwrap();
        assert!(s.payments().unwrap().is_empty() && s.pending().unwrap().is_empty());
        s.save_local(&done).unwrap();

        // 原来的人回来：内容取回，且看不到别人的
        s.sign_in("http://b", &user("A@x.hk"), "t3").unwrap();
        let l = s.payments().unwrap();
        assert_eq!((l.len(), l[0].0.note.as_str(), l[0].1, s.pending().unwrap().len()), (1, "还没上传", true, 1));
        assert_eq!(s.token().as_deref(), Some("t3"));
        s.sign_in("http://b", &user("a@x.hk"), "t4").unwrap();
        assert_eq!(s.payments().unwrap().len(), 1, "同一账号重新登录");
    }
    /// 从旧版本升级：缓存里只有 me 和明文令牌，没有账号记录。
    #[test]
    fn drafts_survive_upgrade_then_expired_session() {
        std::env::set_var("FINANCE_NO_KEYCHAIN", "1");
        let path = std::env::temp_dir().join(format!("{}.db", uuid::Uuid::new_v4()));
        {
            let old = Store::open(&path).unwrap();
            old.set("me", &serde_json::to_string(&user("Old@x.hk")).unwrap()).unwrap();
            old.set("token", "legacy").unwrap();
            old.save_local(&p()).unwrap();
        }
        let mut s = Store::open(&path).unwrap();
        assert_eq!(s.token().as_deref(), Some("legacy"));
        s.revoke().unwrap();
        drop(s);
        let mut s = Store::open(&path).unwrap();
        s.sign_in("http://a", &user("old@x.hk"), "new").unwrap();
        assert_eq!(s.payments().unwrap().len(), 1);
    }
    /// 0.1.0 的缓存没有版本号；升级后未上传的草稿必须还在。版本更新的缓存不能被打开，更不能清空。
    #[test]
    fn cache_upgrades_keep_drafts_and_newer_caches_are_left_alone() {
        std::env::set_var("FINANCE_NO_KEYCHAIN", "1");
        let path = std::env::temp_dir().join(format!("{}.db", uuid::Uuid::new_v4()));
        {
            let c = Connection::open(&path).unwrap();
            c.execute_batch("CREATE TABLE kv(key TEXT PRIMARY KEY, value TEXT NOT NULL);
                CREATE TABLE payments(id TEXT PRIMARY KEY, json TEXT NOT NULL, dirty INTEGER NOT NULL);
                CREATE TABLE pending(id TEXT PRIMARY KEY, payment TEXT NOT NULL, kind TEXT NOT NULL, jpeg BLOB NOT NULL);
                CREATE TABLE blobs(id TEXT PRIMARY KEY, jpeg BLOB NOT NULL);").unwrap();
            c.execute("INSERT INTO payments VALUES('x',?1,1)", [include_str!("../../core/tests/fixtures/payment-0.1.0.json")]).unwrap();
        }
        let s = Store::open(&path).unwrap();
        assert_eq!((s.payments().unwrap().len(), s.payments().unwrap()[0].1), (1, true));
        drop(s);
        Connection::open(&path).unwrap().pragma_update(None, "user_version", VERSION + 1).unwrap();
        assert!(Store::open(&path).is_err());
        assert_eq!(Connection::open(&path).unwrap().query_row("SELECT count(*) FROM payments", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
    }
    /// 搬家：草稿、待上传图片、暂存的另一账号内容和登录都要带过去，旧位置不留文件；失败时原样可用。
    #[test]
    fn moving_keeps_everything_and_cleans_up() {
        std::env::set_var("FINANCE_NO_KEYCHAIN", "1");
        let root = std::env::temp_dir().join(format!("fin-move-{}", uuid::Uuid::new_v4()));
        let (a, b, c) = (root.join("a"), root.join("b"), root.join("c"));
        place::create(&a).unwrap();
        let mut s = Store::open(&a.join(DB)).unwrap();
        s.sign_in("https://a.b", &user("other@x.hk"), "t0").unwrap();
        s.save_local(&p()).unwrap();
        s.sign_in("https://a.b", &user("a@x.hk"), "t1").unwrap();
        s.save_local(&p()).unwrap();
        s.add_pending("a", EvidenceKind::Photo, b"jpg").unwrap();

        assert!(s.relocate(&b, |_| anyhow::bail!("记不住位置")).is_err());
        assert!(!b.exists() && s.dir() == a);
        let second = Connection::open(a.join(DB)).unwrap();
        second.query_row("SELECT count(*) FROM kv", [], |r| r.get::<_, i64>(0)).unwrap();
        s.c.pragma_update(None, "busy_timeout", 50).unwrap();
        assert!(s.relocate(&b, |_| Ok(())).is_err(), "另一个窗口开着时不能搬");
        drop(second);
        std::fs::create_dir_all(&c).unwrap();
        std::fs::write(c.join(DB), "别人的").unwrap();
        assert!(s.relocate(&c, |_| Ok(())).is_err());
        assert_eq!(std::fs::read_to_string(c.join(DB)).unwrap(), "别人的");
        s.add_pending("a", EvidenceKind::Photo, b"jpg2").unwrap();

        assert_eq!(s.relocate(&b, |_| Ok(())).unwrap(), None);
        assert!(!a.exists(), "旧位置不留东西");
        drop(s);
        let mut s = Store::open(&b.join(DB)).unwrap();
        assert_eq!((s.payments().unwrap().len(), s.pending().unwrap().len(), s.token().as_deref()), (1, 2, Some("t1")));
        assert_eq!(s.c.query_row("SELECT count(*) FROM stash_payments", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
        std::fs::write(b.join("我的笔记.txt"), "").unwrap();
        assert!(s.destroy(Outstanding::default()).is_err());
        assert_eq!(s.outstanding().unwrap(), Outstanding {drafts: 2, images: 2});
        assert_eq!(s.destroy(Outstanding {drafts: 2, images: 2}).unwrap(), None);
        assert_eq!(std::fs::read_dir(&b).unwrap().count(), 1, "只删自己的文件");
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn conflict_copy_of_an_approved_purchase_keeps_payment_details() {
        let s = store();
        let mut e = p();
        (e.kind, e.purchase_approved, e.delivery_fee) = (Kind::Purchase, true, 8.into());
        s.save_local(&e).unwrap();
        s.fork("a").unwrap();
        let mut copy = s.payments().unwrap().remove(0).0;
        copy.tidy();
        assert_eq!((copy.kind, copy.delivery_fee), (Kind::Reimburse, 8.into()), "副本上传时运费不能被当作未批准的采购清掉");
    }
    #[test]
    fn newer_server_version_never_overwrites_unsent_edits() {
        let s = store();
        let mut e = p();
        e.note = "本地".into();
        s.save_local(&e).unwrap();
        let mut remote = p();
        remote.version = 5;
        s.pulled(&remote).unwrap();
        assert_eq!(s.payment("a").unwrap().unwrap().0.note, "本地");
        s.add_pending("a", EvidenceKind::Photo, b"attachment").unwrap();
        s.fork("a").unwrap();
        assert_ne!(s.pending().unwrap()[0].payment, "a", "未上传的凭证要跟随本机副本");
        s.pulled(&remote).unwrap();
        let all = s.payments().unwrap();
        assert_eq!(all.len(), 2);
        assert!(all.iter().any(|(p, d)| *d && p.note == "[冲突副本] 本地" && p.version == 0));
    }

    #[cfg(target_os="macos")]
    #[test]
    fn unrelated_file_is_not_initialized_as_a_library() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join(DB);
        std::fs::write(&file, b"other").unwrap();
        assert!(Store::existing(tmp.path()).is_err());
        assert_eq!(std::fs::read(file).unwrap(), b"other");
    }

    #[test]
    fn moving_inside_source_is_rejected() {
        let parent = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        place::create(&parent).unwrap();
        let mut s = Store::open(&parent.join(DB)).unwrap();
        s.save_local(&p()).unwrap();
        let result = s.relocate(&parent.join("nested"), |_| Ok(()));
        assert!(result.is_err() && parent.join(DB).is_file());
        drop(s);
        std::fs::remove_dir_all(parent).unwrap();
    }
}
