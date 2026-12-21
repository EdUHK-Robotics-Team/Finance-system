use anyhow::{Context, Result};
use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use finance_core::*;
use rusqlite::{params, Connection, OptionalExtension, Row};
use rust_decimal::Decimal;
use std::{path::Path, str::FromStr};

const SCHEMA: &str = "
CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE users(
  id INTEGER PRIMARY KEY, email TEXT NOT NULL UNIQUE COLLATE NOCASE, google_sub TEXT UNIQUE,
  name TEXT NOT NULL, abbr TEXT NOT NULL UNIQUE COLLATE NOCASE,
  is_finance INTEGER NOT NULL DEFAULT 0, is_admin INTEGER NOT NULL DEFAULT 0, disabled INTEGER NOT NULL DEFAULT 0,
  created_at TEXT NOT NULL);
CREATE TABLE sessions(
  token_hash TEXT PRIMARY KEY, user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  scope TEXT NOT NULL, created_at TEXT NOT NULL, expires_at INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE payments(
  id TEXT PRIMARY KEY, owner_id INTEGER NOT NULL REFERENCES users(id), kind TEXT NOT NULL, status TEXT NOT NULL,
  seq INTEGER UNIQUE, platform TEXT NOT NULL, platform_other TEXT NOT NULL, txn_date TEXT NOT NULL,
  currency TEXT NOT NULL, pay_method TEXT NOT NULL, card_no TEXT NOT NULL,
  delivery_fee TEXT NOT NULL, adjustment TEXT NOT NULL, note TEXT NOT NULL,
  rate TEXT, rate_source TEXT NOT NULL DEFAULT 'pending', rate_note TEXT NOT NULL DEFAULT '',
  purchase_approved INTEGER NOT NULL DEFAULT 0, approved_hkd TEXT,
  version INTEGER NOT NULL, rev INTEGER NOT NULL, updated_at TEXT NOT NULL);
CREATE INDEX payments_rev ON payments(rev);
CREATE TABLE products(
  payment_id TEXT NOT NULL REFERENCES payments(id) ON DELETE CASCADE, pos INTEGER NOT NULL,
  title TEXT NOT NULL, url TEXT NOT NULL, PRIMARY KEY(payment_id, pos)) WITHOUT ROWID;
CREATE TABLE skus(
  payment_id TEXT NOT NULL, product_pos INTEGER NOT NULL, pos INTEGER NOT NULL,
  specs TEXT NOT NULL, qty INTEGER NOT NULL, unit_price TEXT, url TEXT NOT NULL,
  PRIMARY KEY(payment_id, product_pos, pos),
  FOREIGN KEY(payment_id, product_pos) REFERENCES products(payment_id, pos) ON DELETE CASCADE) WITHOUT ROWID;
CREATE TABLE evidence(
  id TEXT PRIMARY KEY, payment_id TEXT NOT NULL REFERENCES payments(id) ON DELETE CASCADE,
  kind TEXT NOT NULL, sha256 TEXT NOT NULL, size INTEGER NOT NULL, created_at TEXT NOT NULL);
CREATE INDEX evidence_payment ON evidence(payment_id);
CREATE TABLE events(
  id INTEGER PRIMARY KEY, payment_id TEXT NOT NULL REFERENCES payments(id) ON DELETE CASCADE,
  at TEXT NOT NULL, actor TEXT NOT NULL, text TEXT NOT NULL);
CREATE INDEX events_payment ON events(payment_id);
CREATE TABLE deleted(id TEXT PRIMARY KEY, owner_id INTEGER NOT NULL, rev INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE fx_rates(
  date TEXT NOT NULL, currency TEXT NOT NULL, rate TEXT NOT NULL, source TEXT NOT NULL, note TEXT NOT NULL,
  fetched_at TEXT NOT NULL, PRIMARY KEY(date, currency)) WITHOUT ROWID;
CREATE TABLE audit(id INTEGER PRIMARY KEY, at TEXT NOT NULL, actor TEXT NOT NULL, text TEXT NOT NULL);
INSERT INTO meta VALUES('rev','0'),('seq','0');
";

pub fn now() -> DateTime<FixedOffset> {
    Utc::now().with_timezone(&FixedOffset::east_opt(8 * 3600).unwrap())
}
pub fn now_str() -> String { now().format("%Y-%m-%d %H:%M:%S").to_string() }
pub fn today() -> NaiveDate { now().date_naive() }

/// 一次升级：在事务里把数据库从版本 n 改到 n+1，可以搬移数据。
pub type Step = fn(&Connection) -> Result<()>;

/// 第 i 项把版本 i+1 升到 i+2。
///
/// 规则（详见 docs/开发指南.md）：
/// - 只能在末尾追加；已发布的项和上面的 SCHEMA 永远不改，测试会核对。
/// - 只增不删：加表、加列（带默认值），不删列、不改列的含义。旧数据必须原样保留。
pub const MIGRATIONS: &[Step] = &[
    // 2：报销领域。旧申请为空，即“未分类”。
    |c| Ok(c.execute_batch("
        ALTER TABLE payments ADD COLUMN category TEXT NOT NULL DEFAULT '';
        CREATE TABLE categories(id TEXT PRIMARY KEY, name TEXT NOT NULL UNIQUE COLLATE NOCASE, pos INTEGER NOT NULL, archived INTEGER NOT NULL DEFAULT 0) WITHOUT ROWID;
        INSERT INTO categories(id,name,pos) VALUES('mech','Mech 相关',1),('elec','Elec & Software 相关',2),('daily','日常材料',3);")?),
    // 3：管理控制台的两步验证。恢复码只存哈希。
    |c| Ok(c.execute_batch("
        CREATE TABLE totp(user_id INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE, secret TEXT NOT NULL, enabled INTEGER NOT NULL DEFAULT 0, last_step INTEGER NOT NULL DEFAULT 0, created_at TEXT NOT NULL);
        CREATE TABLE recovery_codes(user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE, hash TEXT NOT NULL, PRIMARY KEY(user_id, hash)) WITHOUT ROWID;")?),
    // 4：系统管理员。升级后没有人自动获得，由服务器上的命令指定。
    |c| Ok(c.execute_batch("ALTER TABLE users ADD COLUMN is_sysadmin INTEGER NOT NULL DEFAULT 0;")?),
    // 5：提交给部门。次数按部门连续；一笔申请可以多次提交，submission_id 是最近一次，全部历史在 submission_items。
    |c| Ok(c.execute_batch("
        CREATE TABLE submissions(id INTEGER PRIMARY KEY, department TEXT NOT NULL, no INTEGER NOT NULL, at TEXT NOT NULL, actor TEXT NOT NULL, UNIQUE(department, no));
        CREATE TABLE submission_items(submission_id INTEGER NOT NULL REFERENCES submissions(id), payment_id TEXT NOT NULL REFERENCES payments(id), PRIMARY KEY(submission_id, payment_id)) WITHOUT ROWID;
        ALTER TABLE payments ADD COLUMN submission_id INTEGER REFERENCES submissions(id);")?),
];

/// 当前程序使用的数据库版本。
pub const VERSION: i64 = 1 + MIGRATIONS.len() as i64;

fn connect(path: &Path) -> Result<Connection> {
    let c = Connection::open(path).with_context(|| format!("无法打开数据库 {}", path.display()))?;
    c.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=10000;")?;
    Ok(c)
}

pub fn version(c: &Connection) -> Result<i64> { Ok(c.query_row("PRAGMA user_version", [], |r| r.get(0))?) }

/// 打开已是当前版本的数据库。需要升级时报错，升级只在启动时由 `open_and_upgrade` 进行。
pub fn open(path: &Path) -> Result<Connection> {
    let c = connect(path)?;
    match version(&c)? {
        v if v == VERSION => Ok(c),
        v if v > VERSION => anyhow::bail!("数据库版本 {v} 比当前程序（{VERSION}）新。请安装新版服务端，不要用旧版打开"),
        v => anyhow::bail!("数据库版本 {v} 需要先升级到 {VERSION}，请重新启动服务端"),
    }
}

/// 启动时调用：新建或升级到当前版本。升级前先在备份目录留一份完整副本。
pub fn open_and_upgrade(path: &Path, backup_dir: &Path) -> Result<Connection> {
    upgrade(connect(path)?, backup_dir, MIGRATIONS)
}

pub fn upgrade(mut c: Connection, backup_dir: &Path, steps: &[Step]) -> Result<Connection> {
    let target = 1 + steps.len() as i64;
    let from = version(&c)?;
    anyhow::ensure!(from <= target, "数据库版本 {from} 比当前程序（{target}）新。请安装新版服务端，不要用旧版打开，否则会丢失数据");
    if from == target { return Ok(c); }
    let saved = if from > 0 {
        std::fs::create_dir_all(backup_dir)?;
        let to = backup_dir.join(format!("before-upgrade-v{from}-{}.db", now().format("%Y%m%d-%H%M%S")));
        c.execute("VACUUM INTO ?1", [to.to_str().context("备份路径不是 UTF-8")?])?;
        let ok: String = Connection::open(&to)?.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
        anyhow::ensure!(ok == "ok", "升级前的备份校验失败，没有升级：{ok}");
        Some(to)
    } else { None };
    // 重建表时外键要暂时关闭；只能在事务外设置。
    c.execute_batch("PRAGMA foreign_keys=OFF;")?;
    let r = (|| -> Result<()> {
        let tx = c.transaction()?;
        if from == 0 {
            tx.execute_batch(SCHEMA)?;
            tx.execute("INSERT INTO meta VALUES('epoch', ?1)", [uuid::Uuid::new_v4().to_string()])?;
        }
        for (i, step) in steps.iter().enumerate().skip((from.max(1) - 1) as usize) {
            step(&tx).with_context(|| format!("升级到版本 {} 失败", i + 2))?;
        }
        let broken: i64 = tx.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r.get(0))?;
        anyhow::ensure!(broken == 0, "升级后有 {broken} 条记录的关联失效");
        tx.pragma_update(None, "user_version", target)?;
        tx.commit()?;
        Ok(())
    })();
    c.execute_batch("PRAGMA foreign_keys=ON;")?;
    if let Err(e) = r {
        let hint = saved.map(|p| format!("数据库保持原样，升级前的副本在 {}。", p.display())).unwrap_or_default();
        return Err(e.context(format!("数据库升级失败，已全部撤销。{hint}")));
    }
    if let Some(p) = saved { println!("数据库已从版本 {from} 升级到 {target}，升级前的副本在 {}", p.display()); }
    Ok(c)
}

pub fn meta(c: &Connection, key: &str) -> Result<String> {
    Ok(c.query_row("SELECT value FROM meta WHERE key=?1", [key], |r| r.get(0))?)
}

pub fn budget(c: &Connection) -> Result<Option<Budget>> {
    let v: Option<String> = c.query_row("SELECT value FROM meta WHERE key='budget'", [], |r| r.get(0)).optional()?;
    Ok(v.map(|v| serde_json::from_str(&v)).transpose()?)
}
pub fn set_budget(c: &Connection, b: &Budget) -> Result<()> {
    c.execute("INSERT INTO meta(key,value) VALUES('budget',?1) ON CONFLICT(key) DO UPDATE SET value=?1", [serde_json::to_string(b)?])?;
    Ok(())
}

pub fn categories(c: &Connection) -> Result<Vec<Category>> {
    let mut st = c.prepare("SELECT id,name,archived FROM categories ORDER BY pos,id")?;
    let v = st.query_map([], |r| Ok(Category { id: r.get(0)?, name: r.get(1)?, archived: r.get(2)? }))?.collect::<Result<_, _>>()?;
    Ok(v)
}
pub fn check_category_name(s: &str) -> Result<&str> {
    let s = s.trim();
    anyhow::ensure!(!s.is_empty() && s.chars().count() <= 30 && !s.contains(char::is_control), "领域名称须为 1–30 个字");
    Ok(s)
}
pub fn add_category(c: &Connection, name: &str) -> Result<()> {
    let name = check_category_name(name)?;
    c.execute("INSERT INTO categories(id,name,pos) SELECT ?1,?2,coalesce(max(pos),0)+1 FROM categories", params![uuid::Uuid::new_v4().to_string(), name]).context("这个领域已存在")?;
    Ok(())
}

/// 计数器自增。必须在事务内调用。
pub fn bump(c: &Connection, key: &str) -> Result<i64> {
    Ok(c.query_row("UPDATE meta SET value=CAST(value AS INTEGER)+1 WHERE key=?1 RETURNING CAST(value AS INTEGER)", [key], |r| r.get(0))?)
}

pub fn audit(c: &Connection, actor: &str, text: &str) -> Result<()> {
    c.execute("INSERT INTO audit(at,actor,text) VALUES(?1,?2,?3)", params![now_str(), actor, text])?;
    Ok(())
}

pub fn event(c: &Connection, payment: &str, actor: &str, text: &str) -> Result<()> {
    c.execute("INSERT INTO events(payment_id,at,actor,text) VALUES(?1,?2,?3,?4)", params![payment, now_str(), actor, text])?;
    Ok(())
}

pub const USER_COLS: &str = "id,email,name,abbr,is_finance,is_admin,is_sysadmin";
pub fn user_row(r: &Row) -> rusqlite::Result<User> {
    Ok(User { id: r.get(0)?, email: r.get(1)?, name: r.get(2)?, abbr: r.get(3)?, is_finance: r.get(4)?, is_admin: r.get(5)?, is_sysadmin: r.get(6)? })
}

pub fn make_sysadmin(c: &Connection, id: i64) -> Result<()> { c.execute("UPDATE users SET is_sysadmin=1 WHERE id=?1", [id])?; Ok(()) }

pub fn add_user(c: &Connection, email: &str, name: &str, abbr: &str, finance: bool, admin: bool) -> Result<User> {
    let (email, name) = (email.trim().to_lowercase(), name.trim());
    anyhow::ensure!(email.contains('@') && !email.contains(char::is_whitespace), "邮箱格式不正确：{email}");
    anyhow::ensure!(!name.is_empty(), "姓名不能为空");
    let exists = c.query_row("SELECT 1 FROM users WHERE email=?1", [&email], |_| Ok(())).optional()?.is_some();
    anyhow::ensure!(!exists, "{email} 已存在");
    let mut st = c.prepare("SELECT abbr FROM users")?;
    let taken: Vec<String> = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    let abbr = if abbr.trim().is_empty() { make_abbr(name, &taken) } else { check_abbr(abbr)? };
    anyhow::ensure!(!taken.iter().any(|t| t.eq_ignore_ascii_case(&abbr)), "缩写 {abbr} 已被使用");
    c.execute("INSERT INTO users(email,name,abbr,is_finance,is_admin,created_at) VALUES(?1,?2,?3,?4,?5,?6)",
        params![email, name, abbr, finance, admin, now_str()])?;
    Ok(User { id: c.last_insert_rowid(), email, name: name.into(), abbr, is_finance: finance, is_admin: admin, is_sysadmin: false })
}

pub fn check_abbr(s: &str) -> Result<String> {
    let s = s.trim().to_ascii_uppercase();
    anyhow::ensure!((2..=5).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric()), "缩写须为 2–5 位英文字母或数字");
    Ok(s)
}

fn parse<T: FromStr>(r: &Row, col: &str) -> rusqlite::Result<T> where T::Err: std::fmt::Display {
    let s: String = r.get(col)?;
    s.parse().map_err(|e: T::Err| rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, format!("{col}={s}: {e}").into()))
}
fn parse_opt(r: &Row, col: &str) -> rusqlite::Result<Option<Decimal>> {
    if r.get_ref(col)? == rusqlite::types::ValueRef::Null { Ok(None) } else { parse(r, col).map(Some) }
}

/// cond 只能是程序内的常量条件。
pub fn payments(c: &Connection, cond: &str, args: impl rusqlite::Params) -> Result<Vec<Payment>> {
    let mut st = c.prepare(&format!("SELECT p.*, u.name AS owner_name, u.abbr AS owner_abbr, s.department AS sent_to, s.no AS sent_no, s.at AS sent_at, s.actor AS sent_by
        FROM payments p JOIN users u ON u.id=p.owner_id LEFT JOIN submissions s ON s.id=p.submission_id WHERE {cond}"))?;
    let mut list: Vec<Payment> = st.query_map(args, |r| Ok(Payment {
        id: r.get("id")?, kind: parse(r, "kind")?, platform: parse(r, "platform")?, platform_other: r.get("platform_other")?,
        txn_date: parse(r, "txn_date")?, currency: parse(r, "currency")?, pay_method: parse(r, "pay_method")?, card_no: r.get("card_no")?,
        products: vec![], delivery_fee: parse(r, "delivery_fee")?, adjustment: parse(r, "adjustment")?, note: r.get("note")?,
        category: Some(r.get::<_, String>("category")?).filter(|s| !s.is_empty()),
        owner_id: r.get("owner_id")?, owner_name: r.get("owner_name")?, owner_abbr: r.get("owner_abbr")?, status: parse(r, "status")?,
        seq: r.get("seq")?, rate: parse_opt(r, "rate")?, rate_source: parse(r, "rate_source")?, rate_note: r.get("rate_note")?,
        purchase_approved: r.get("purchase_approved")?, approved_hkd: parse_opt(r, "approved_hkd")?,
        submission: match r.get::<_, Option<i64>>("sent_no")? {
            Some(no) => Some(Submission { department: parse(r, "sent_to")?, no, at: r.get("sent_at")?, actor: r.get("sent_by")? }),
            None => None,
        },
        evidence: vec![], events: vec![], version: r.get("version")?, rev: r.get("rev")?, updated_at: r.get("updated_at")?,
    }))?.collect::<Result<_, _>>()?;
    let mut prod = c.prepare_cached("SELECT title,url FROM products WHERE payment_id=?1 ORDER BY pos")?;
    let mut sku = c.prepare_cached("SELECT product_pos,specs,qty,unit_price,url FROM skus WHERE payment_id=?1 ORDER BY product_pos,pos")?;
    let mut evi = c.prepare_cached("SELECT id,kind,sha256,size FROM evidence WHERE payment_id=?1 ORDER BY created_at,rowid")?;
    let mut evt = c.prepare_cached("SELECT at,actor,text FROM events WHERE payment_id=?1 ORDER BY id")?;
    for p in &mut list {
        p.products = prod.query_map([&p.id], |r| Ok(Product { title: r.get(0)?, url: r.get(1)?, skus: vec![] }))?.collect::<Result<_, _>>()?;
        let mut rows = sku.query([&p.id])?;
        while let Some(r) = rows.next()? {
            let pos: usize = r.get(0)?;
            let specs: String = r.get(1)?;
            p.products[pos].skus.push(Sku { specs: serde_json::from_str(&specs)?, qty: r.get(2)?, unit_price: parse_opt(r, "unit_price")?, url: r.get(4)? });
        }
        p.evidence = evi.query_map([&p.id], |r| Ok(EvidenceMeta { id: r.get(0)?, kind: parse(r, "kind")?, sha256: r.get(2)?, size: r.get(3)? }))?.collect::<Result<_, _>>()?;
        p.events = evt.query_map([&p.id], |r| Ok(Event { at: r.get(0)?, actor: r.get(1)?, text: r.get(2)? }))?.collect::<Result<_, _>>()?;
    }
    Ok(list)
}

pub fn payment(c: &Connection, id: &str) -> Result<Option<Payment>> {
    Ok(payments(c, "p.id=?1", [id])?.pop())
}

/// 每个部门已经提交过几次，没有提交过的为 0。
pub fn submitted(c: &Connection) -> Result<Vec<DepartmentCount>> {
    Department::ALL.iter().map(|d| Ok(DepartmentCount { department: *d, last: c.query_row("SELECT coalesce(max(no),0) FROM submissions WHERE department=?1", [d.code()], |r| r.get(0))? })).collect()
}
/// 记录一次提交，返回它的 ID。必须在事务内调用。
pub fn add_submission(c: &Connection, d: Department, no: i64, actor: &str) -> Result<i64> {
    c.execute("INSERT INTO submissions(department,no,at,actor) VALUES(?1,?2,?3,?4)", params![d.code(), no, now_str(), actor])?;
    Ok(c.last_insert_rowid())
}
pub fn set_submission(c: &Connection, payment: &str, submission: Option<i64>) -> Result<()> {
    c.execute("UPDATE payments SET submission_id=?1 WHERE id=?2", params![submission, payment])?;
    if let Some(s) = submission { c.execute("INSERT INTO submission_items VALUES(?1,?2)", params![s, payment])?; }
    Ok(())
}

/// 写入付款及其商品，分配新的 rev。提交部门由 `set_submission` 另写。必须在事务内调用。
pub fn save(c: &Connection, p: &Payment) -> Result<()> {
    let rev = bump(c, "rev")?;
    c.execute("INSERT INTO payments(id,owner_id,kind,status,seq,platform,platform_other,txn_date,currency,pay_method,card_no,delivery_fee,adjustment,note,rate,rate_source,rate_note,purchase_approved,approved_hkd,version,rev,updated_at,category)
        VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23)
        ON CONFLICT(id) DO UPDATE SET kind=?3,status=?4,seq=?5,platform=?6,platform_other=?7,txn_date=?8,currency=?9,pay_method=?10,card_no=?11,delivery_fee=?12,adjustment=?13,note=?14,rate=?15,rate_source=?16,rate_note=?17,purchase_approved=?18,approved_hkd=?19,version=?20,rev=?21,updated_at=?22,category=?23",
        params![p.id, p.owner_id, p.kind.code(), p.status.code(), p.seq, p.platform.code(), p.platform_other.trim(), p.txn_date.to_string(),
            p.currency.code(), p.pay_method.code(), p.card_no.trim(), p.delivery_fee.to_string(), p.adjustment.to_string(), p.note.trim(),
            p.rate.map(|d| d.to_string()), p.rate_source.code(), p.rate_note, p.purchase_approved, p.approved_hkd.map(|d| d.to_string()), p.version, rev, now_str(), p.category.as_deref().unwrap_or("")])?;
    c.execute("DELETE FROM products WHERE payment_id=?1", [&p.id])?;
    for (i, pr) in p.products.iter().enumerate() {
        c.execute("INSERT INTO products VALUES(?1,?2,?3,?4)", params![p.id, i, pr.title.trim(), pr.url.trim()])?;
        for (j, s) in pr.skus.iter().enumerate() {
            c.execute("INSERT INTO skus VALUES(?1,?2,?3,?4,?5,?6,?7)", params![p.id, i, j, serde_json::to_string(&s.specs)?, s.qty, s.unit_price.map(|d| d.to_string()), s.url.trim()])?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod upgrade_tests {
    use super::*;
    use sha2::{Digest, Sha256};

    fn dir() -> std::path::PathBuf { std::env::temp_dir().join(format!("finance-up-{}", uuid::Uuid::new_v4())) }
    fn v1(d: &Path) -> Connection {
        std::fs::create_dir_all(d).unwrap();
        let c = Connection::open(d.join("finance.db")).unwrap();
        // 导出的表按名称排序，先关外键再载入
        c.execute_batch("PRAGMA foreign_keys=OFF;").unwrap();
        c.execute_batch(include_str!("../tests/fixtures/v1.sql")).unwrap();
        c.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
        c
    }
    fn count(c: &Connection, t: &str) -> i64 { c.query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get(0)).unwrap() }

    /// 已发布的建表语句改了，旧数据库就和新建的不一致。要改结构请新增迁移。
    #[test]
    fn released_schema_never_changes() {
        assert_eq!(crate::auth::hex(&Sha256::digest(SCHEMA)), "98d6f7ff0f9676fe0ae9dc39408f9db5373413afddfed782705386b7c959f82e", "版本 1 的建表语句已发布，不能修改；请在 MIGRATIONS 末尾追加");
    }

    #[test]
    fn upgrade_keeps_every_row_and_backs_up_first() {
        let d = dir();
        let c = v1(&d);
        let before: Vec<i64> = ["payments", "products", "skus", "evidence", "events", "users", "fx_rates"].iter().map(|t| count(&c, t)).collect();
        // 模拟将来的一次升级：加一列，并搬移数据
        let steps: &[Step] = &[|c| { c.execute_batch("ALTER TABLE payments ADD COLUMN tag TEXT NOT NULL DEFAULT ''; UPDATE payments SET tag=platform;")?; Ok(()) }];
        let c = upgrade(c, &d.join("b"), steps).unwrap();
        assert_eq!(version(&c).unwrap(), 2);
        let after: Vec<i64> = ["payments", "products", "skus", "evidence", "events", "users", "fx_rates"].iter().map(|t| count(&c, t)).collect();
        assert_eq!(before, after);
        assert_eq!(c.query_row("SELECT count(*) FROM payments WHERE tag=platform", [], |r| r.get::<_, i64>(0)).unwrap(), before[0]);
        assert!(std::fs::read_dir(d.join("b")).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with("before-upgrade-v1-")));
        // 再次启动不重复升级
        assert_eq!(version(&upgrade(c, &d.join("b"), steps).unwrap()).unwrap(), 2);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn failed_upgrade_changes_nothing() {
        let d = dir();
        let c = v1(&d);
        let steps: &[Step] = &[|c| { c.execute_batch("ALTER TABLE payments ADD COLUMN tag TEXT")?; Ok(()) }, |c| { c.execute_batch("DELETE FROM users; SELECT * FROM no_such_table")?; Ok(()) }];
        let e = upgrade(c, &d.join("b"), steps).unwrap_err();
        assert!(format!("{e:#}").contains("已全部撤销"), "{e:#}");
        let c = Connection::open(d.join("finance.db")).unwrap();
        assert_eq!((version(&c).unwrap(), count(&c, "users")), (1, 3));
        assert!(c.prepare("SELECT tag FROM payments").is_err(), "第一步也要撤销");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn older_program_refuses_newer_database() {
        let d = dir();
        let c = v1(&d);
        c.pragma_update(None, "user_version", VERSION + 1).unwrap();
        assert!(upgrade(c, &d.join("b"), MIGRATIONS).is_err());
        assert!(open(&d.join("finance.db")).is_err());
        let c = Connection::open(d.join("finance.db")).unwrap();
        assert_eq!(count(&c, "payments"), 7, "拒绝时不能动数据");
        std::fs::remove_dir_all(d).unwrap();
    }

    /// 0.3.0（数据库版本 2）的样本：领域和申请都要原样读出。
    #[test]
    fn reads_everything_written_by_0_3_0() {
        let d = dir();
        std::fs::create_dir_all(&d).unwrap();
        let c = Connection::open(d.join("finance.db")).unwrap();
        c.execute_batch("PRAGMA foreign_keys=OFF;").unwrap();
        c.execute_batch(include_str!("../tests/fixtures/v2.sql")).unwrap();
        let c = upgrade(c, &d.join("b"), MIGRATIONS).unwrap();
        assert_eq!(categories(&c).unwrap().iter().map(|k| k.name.as_str()).collect::<Vec<_>>(), ["Mech 相关", "Elec & Software 相关", "日常材料"]);
        let ps = payments(&c, "1 ORDER BY p.seq", []).unwrap();
        assert_eq!(ps.len(), 7);
        assert_eq!(ps.iter().filter(|p| p.category.is_some()).count(), 3);
        let old: Payment = serde_json::from_str(include_str!("../../core/tests/fixtures/payment-0.3.0.json")).unwrap();
        assert_eq!((old.category.as_deref(), ps.iter().find(|p| p.id == old.id)), (Some("mech"), Some(&old)));
        std::fs::remove_dir_all(d).unwrap();
    }

    /// 版本 3 的样本：升级后两步验证仍然开启，恢复码仍可用。
    #[test]
    fn two_step_survives_upgrade_from_version_3() {
        let d = dir();
        std::fs::create_dir_all(&d).unwrap();
        let c = Connection::open(d.join("finance.db")).unwrap();
        c.execute_batch("PRAGMA foreign_keys=OFF;").unwrap();
        c.execute_batch(include_str!("../tests/fixtures/v3.sql")).unwrap();
        let c = upgrade(c, &d.join("b"), MIGRATIONS).unwrap();
        assert_eq!(payments(&c, "1", []).unwrap().len(), 7);
        assert!(crate::totp::enabled(&c, 3).unwrap());
        assert_eq!(crate::totp::verify(&c, 3, "AAAAA-BBBBB", 59).unwrap(), Some(crate::totp::Used::Recovery));
        assert_eq!(crate::totp::verify(&c, 3, "287082", 59).unwrap(), Some(crate::totp::Used::Code));
        std::fs::remove_dir_all(d).unwrap();
    }

    /// 版本 4 的样本：身份原样保留；从版本 3 升级时没有人自动成为系统管理员。
    #[test]
    fn sysadmin_is_kept_but_never_granted_by_upgrade() {
        for (sql, want) in [(include_str!("../tests/fixtures/v3.sql"), vec![]), (include_str!("../tests/fixtures/v4.sql"), vec![3])] {
            let d = dir();
            std::fs::create_dir_all(&d).unwrap();
            let c = Connection::open(d.join("finance.db")).unwrap();
            c.execute_batch("PRAGMA foreign_keys=OFF;").unwrap();
            c.execute_batch(sql).unwrap();
            let c = upgrade(c, &d.join("b"), MIGRATIONS).unwrap();
            let ids: Vec<i64> = c.prepare("SELECT id FROM users WHERE is_sysadmin=1").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
            assert_eq!((ids, payments(&c, "1", []).unwrap().len(), count(&c, "users")), (want, 7, 3));
            std::fs::remove_dir_all(d).unwrap();
        }
    }

    /// 版本 5 的样本：提交给部门的记录原样保留，次数接着往下数。
    #[test]
    fn department_submissions_survive_upgrades() {
        for (sql, last, sent) in [(include_str!("../tests/fixtures/v4.sql"), 0, 0), (include_str!("../tests/fixtures/v5.sql"), 2, 1)] {
            let d = dir();
            std::fs::create_dir_all(&d).unwrap();
            let c = Connection::open(d.join("finance.db")).unwrap();
            c.execute_batch("PRAGMA foreign_keys=OFF;").unwrap();
            c.execute_batch(sql).unwrap();
            let c = upgrade(c, &d.join("b"), MIGRATIONS).unwrap();
            let ps = payments(&c, "1", []).unwrap();
            assert_eq!((ps.len(), ps.iter().filter(|p| p.stage() == Status::Sent).count(), count(&c, "submission_items")), (7, sent, last));
            assert_eq!(submitted(&c).unwrap(), [DepartmentCount { department: Department::Mit, last }, DepartmentCount { department: Department::Ses, last: 0 }]);
            std::fs::remove_dir_all(d).unwrap();
        }
    }

    /// 新程序直接读 0.1.0 的数据库：每笔申请的每个字段都要读得出来。
    #[test]
    fn reads_every_payment_written_by_0_1_0() {
        let d = dir();
        let c = upgrade(v1(&d), &d.join("b"), MIGRATIONS).unwrap();
        let ps = payments(&c, "1 ORDER BY p.rowid", []).unwrap();
        assert_eq!(ps.len(), 7);
        let old: Payment = serde_json::from_str(include_str!("../../core/tests/fixtures/payment-0.1.0.json")).unwrap();
        assert_eq!(ps.iter().find(|p| p.id == old.id).unwrap(), &old);
        assert!(ps.iter().any(|p| p.products.iter().any(|x| x.title == "第二件商品 【包邮】 全角符号～")), "标题必须原样保留");
        std::fs::remove_dir_all(d).unwrap();
    }
}
