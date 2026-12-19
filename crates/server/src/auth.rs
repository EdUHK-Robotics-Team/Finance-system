//! Google OAuth（授权码 + PKCE，loopback 回调）与会话。
use crate::{db, App};
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chrono::Utc;
use finance_core::*;
use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};
use std::time::Duration;

#[derive(Debug, PartialEq)]
struct Identity { sub: String, email: String }

pub fn random() -> String { URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>()) }
pub fn challenge(verifier: &str) -> String { URL_SAFE_NO_PAD.encode(Sha256::digest(verifier)) }
pub fn hex(b: &[u8]) -> String { b.iter().map(|x| format!("{x:02x}")).collect() }
pub fn hash(token: &str) -> String { hex(&Sha256::digest(token)) }

/// ID token 直接经 TLS 从 Google 的 token 端点取得，按 OIDC Core 3.1.3.7 可不验签，但必须核对各项声明。
fn check_claims(c: &serde_json::Value, client_id: &str, nonce: &str, now: i64) -> Result<Identity> {
    ensure!(matches!(c["iss"].as_str(), Some("https://accounts.google.com" | "accounts.google.com")), "登录凭证签发者不正确");
    ensure!(c["aud"].as_str() == Some(client_id), "登录凭证不是发给本系统的");
    ensure!(c["exp"].as_i64().is_some_and(|e| e > now), "登录凭证已过期");
    ensure!(!nonce.is_empty() && c["nonce"].as_str() == Some(nonce), "登录请求不匹配，请重试");
    ensure!(c["email_verified"].as_bool() == Some(true), "Google 账号邮箱未验证");
    Ok(Identity { sub: c["sub"].as_str().context("缺少 sub")?.into(), email: c["email"].as_str().context("缺少邮箱")?.to_lowercase() })
}

pub fn google(app: &App, l: &GoogleLogin) -> Result<User> {
    ensure!(!app.cfg.google_id.is_empty(), "服务器尚未配置 Google 登录");
    ensure!(l.redirect_uri.starts_with("http://127.0.0.1:") || l.redirect_uri.starts_with("http://localhost:"), "回调地址不正确");
    let resp = ureq::post("https://oauth2.googleapis.com/token").timeout(Duration::from_secs(15)).send_form(&[
        ("grant_type", "authorization_code"), ("code", &l.code), ("client_id", &app.cfg.google_id), ("client_secret", &app.cfg.google_secret),
        ("redirect_uri", &l.redirect_uri), ("code_verifier", &l.verifier)]);
    let body: serde_json::Value = match resp {
        Ok(r) => r.into_json()?,
        Err(ureq::Error::Status(_, r)) => bail!("Google 拒绝了登录请求：{}", r.into_json::<serde_json::Value>().ok().and_then(|j| j["error"].as_str().map(String::from)).unwrap_or_default()),
        Err(_) => bail!("服务器无法连接 Google"),
    };
    let payload = body["id_token"].as_str().and_then(|t| t.split('.').nth(1)).context("Google 没有返回 ID token")?;
    let claims = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload.trim_end_matches('='))?)?;
    let who = check_claims(&claims, &app.cfg.google_id, &l.nonce, Utc::now().timestamp())?;
    let c = app.db();
    let r = bind(&c, &who);
    if let Err(e) = &r { db::audit(&c, &who.email, &format!("登录被拒绝：{e}"))?; }
    r
}

/// 名单按邮箱匹配；首次登录后绑定不变的 Google sub，邮箱被回收再分配也无法冒用。
fn bind(c: &Connection, who: &Identity) -> Result<User> {
    let row: Option<(i64, Option<String>, bool)> = c.query_row("SELECT id,google_sub,disabled FROM users WHERE google_sub=?1 OR email=?2 ORDER BY google_sub IS ?1 DESC LIMIT 1",
        [&who.sub, &who.email], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
    let Some((id, sub, disabled)) = row else { bail!("{} 不在队员名单中，请联系管理员", who.email) };
    ensure!(!disabled, "该账号已停用，请联系管理员");
    match sub {
        None => { c.execute("UPDATE users SET google_sub=?1 WHERE id=?2", params![who.sub, id])?; }
        Some(s) => ensure!(s == who.sub, "该邮箱已绑定另一个 Google 账号，请联系管理员重置"),
    }
    Ok(c.query_row(&format!("SELECT {} FROM users WHERE id=?1", db::USER_COLS), [id], db::user_row)?)
}

/// scope：client（30 天）、admin（8 小时）或 admin-2fa（已过第一步、等待两步验证，10 分钟）。数据库只保存 token 的哈希。
pub fn new_session(c: &Connection, user: i64, scope: &str) -> Result<String> {
    let token = random();
    let ttl = match scope { "admin" => 8 * 3600, "admin-2fa" => 600, _ => 30 * 86400 };
    let now = Utc::now().timestamp();
    c.execute("DELETE FROM sessions WHERE expires_at<?1", [now])?;
    c.execute("INSERT INTO sessions VALUES(?1,?2,?3,?4,?5)", params![hash(&token), user, scope, db::now_str(), now + ttl])?;
    Ok(token)
}

pub fn session_user(c: &Connection, token: &str, scope: &str) -> Result<Option<User>> {
    Ok(c.query_row("SELECT u.id,u.email,u.name,u.abbr,u.is_finance,u.is_admin,u.is_sysadmin FROM sessions s JOIN users u ON u.id=s.user_id WHERE s.token_hash=?1 AND s.scope=?2 AND s.expires_at>?3 AND u.disabled=0",
        params![hash(token), scope, Utc::now().timestamp()], db::user_row).optional()?)
}

/// 一次性口令：查找与作废是同一条语句，并发提交也只有一个能成功。
pub fn take_once(c: &Connection, token: &str) -> Result<Option<User>> {
    let id: Option<i64> = c.query_row("DELETE FROM sessions WHERE token_hash=?1 AND scope='admin-once' AND expires_at>?2 RETURNING user_id",
        params![hash(token), Utc::now().timestamp()], |r| r.get(0)).optional()?;
    let Some(id) = id else { return Ok(None) };
    Ok(c.query_row(&format!("SELECT {} FROM users WHERE id=?1 AND disabled=0", db::USER_COLS), [id], db::user_row).optional()?)
}

pub fn end_session(c: &Connection, token: &str) -> Result<()> {
    c.execute("DELETE FROM sessions WHERE token_hash=?1", [hash(token)])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn claims_and_binding() {
        let good = serde_json::json!({"iss":"https://accounts.google.com","aud":"cid","exp":200,"nonce":"n","email_verified":true,"sub":"s1","email":"A@x.hk"});
        let id = check_claims(&good, "cid", "n", 100).unwrap();
        assert_eq!(id.email, "a@x.hk");
        for (k, v) in [("iss", "evil".into()), ("aud", "other".into()), ("exp", 50.into()), ("nonce", "z".into()), ("email_verified", false.into())] {
            let mut bad = good.clone();
            bad[k] = v;
            assert!(check_claims(&bad, "cid", "n", 100).is_err(), "{k}");
        }
        let c = db::open_and_upgrade(std::path::Path::new(":memory:"), std::path::Path::new(".")).unwrap();
        assert!(bind(&c, &id).is_err(), "不在名单中");
        db::add_user(&c, "a@x.hk", "Ann Lee", "", false, false).unwrap();
        assert_eq!(bind(&c, &id).unwrap().abbr, "ANL");
        assert!(bind(&c, &Identity { sub: "s2".into(), email: "a@x.hk".into() }).is_err(), "同邮箱不同账号");
        assert_eq!(bind(&c, &Identity { sub: "s1".into(), email: "new@x.hk".into() }).unwrap().abbr, "ANL");
        c.execute("UPDATE users SET disabled=1", []).unwrap();
        assert!(bind(&c, &id).is_err());
    }
}
