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
PRAGMA user_version=1;
";

pub fn now() -> DateTime<FixedOffset> {
    Utc::now().with_timezone(&FixedOffset::east_opt(8 * 3600).unwrap())
}
pub fn now_str() -> String { now().format("%Y-%m-%d %H:%M:%S").to_string() }
pub fn today() -> NaiveDate { now().date_naive() }

pub fn open(path: &Path) -> Result<Connection> {
    let mut c = Connection::open(path).with_context(|| format!("无法打开数据库 {}", path.display()))?;
    c.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=10000;")?;
    let v: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    match v {
        0 => {
            let tx = c.transaction()?;
            tx.execute_batch(SCHEMA)?;
            tx.execute("INSERT INTO meta VALUES('epoch', ?1)", [uuid::Uuid::new_v4().to_string()])?;
            tx.commit()?;
        }
        1 => {}
        _ => anyhow::bail!("数据库版本 {v} 比当前程序新，请升级服务端"),
    }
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

pub const USER_COLS: &str = "id,email,name,abbr,is_finance,is_admin";
pub fn user_row(r: &Row) -> rusqlite::Result<User> {
    Ok(User { id: r.get(0)?, email: r.get(1)?, name: r.get(2)?, abbr: r.get(3)?, is_finance: r.get(4)?, is_admin: r.get(5)? })
}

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
    Ok(User { id: c.last_insert_rowid(), email, name: name.into(), abbr, is_finance: finance, is_admin: admin })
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
    let mut st = c.prepare(&format!("SELECT p.*, u.name AS owner_name, u.abbr AS owner_abbr FROM payments p JOIN users u ON u.id=p.owner_id WHERE {cond}"))?;
    let mut list: Vec<Payment> = st.query_map(args, |r| Ok(Payment {
        id: r.get("id")?, kind: parse(r, "kind")?, platform: parse(r, "platform")?, platform_other: r.get("platform_other")?,
        txn_date: parse(r, "txn_date")?, currency: parse(r, "currency")?, pay_method: parse(r, "pay_method")?, card_no: r.get("card_no")?,
        products: vec![], delivery_fee: parse(r, "delivery_fee")?, adjustment: parse(r, "adjustment")?, note: r.get("note")?,
        owner_id: r.get("owner_id")?, owner_name: r.get("owner_name")?, owner_abbr: r.get("owner_abbr")?, status: parse(r, "status")?,
        seq: r.get("seq")?, rate: parse_opt(r, "rate")?, rate_source: parse(r, "rate_source")?, rate_note: r.get("rate_note")?,
        purchase_approved: r.get("purchase_approved")?, approved_hkd: parse_opt(r, "approved_hkd")?,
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

/// 写入付款及其商品，分配新的 rev。必须在事务内调用。
pub fn save(c: &Connection, p: &Payment) -> Result<()> {
    let rev = bump(c, "rev")?;
    c.execute("INSERT INTO payments(id,owner_id,kind,status,seq,platform,platform_other,txn_date,currency,pay_method,card_no,delivery_fee,adjustment,note,rate,rate_source,rate_note,purchase_approved,approved_hkd,version,rev,updated_at)
        VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22)
        ON CONFLICT(id) DO UPDATE SET kind=?3,status=?4,seq=?5,platform=?6,platform_other=?7,txn_date=?8,currency=?9,pay_method=?10,card_no=?11,delivery_fee=?12,adjustment=?13,note=?14,rate=?15,rate_source=?16,rate_note=?17,purchase_approved=?18,approved_hkd=?19,version=?20,rev=?21,updated_at=?22",
        params![p.id, p.owner_id, p.kind.code(), p.status.code(), p.seq, p.platform.code(), p.platform_other.trim(), p.txn_date.to_string(),
            p.currency.code(), p.pay_method.code(), p.card_no.trim(), p.delivery_fee.to_string(), p.adjustment.to_string(), p.note.trim(),
            p.rate.map(|d| d.to_string()), p.rate_source.code(), p.rate_note, p.purchase_approved, p.approved_hkd.map(|d| d.to_string()), p.version, rev, now_str()])?;
    c.execute("DELETE FROM products WHERE payment_id=?1", [&p.id])?;
    for (i, pr) in p.products.iter().enumerate() {
        c.execute("INSERT INTO products VALUES(?1,?2,?3,?4)", params![p.id, i, pr.title.trim(), pr.url.trim()])?;
        for (j, s) in pr.skus.iter().enumerate() {
            c.execute("INSERT INTO skus VALUES(?1,?2,?3,?4,?5,?6,?7)", params![p.id, i, j, serde_json::to_string(&s.specs)?, s.qty, s.unit_price.map(|d| d.to_string()), s.url.trim()])?;
        }
    }
    Ok(())
}
