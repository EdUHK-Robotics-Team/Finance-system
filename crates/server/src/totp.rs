//! 管理控制台的两步验证：TOTP（RFC 6238）和一次性恢复码。
//!
//! 参数固定为 SHA-1、6 位、30 秒：Google、Microsoft 和 Apple 的验证器都支持这一组，其他参数有的会被忽略。
use crate::{auth, db};
use anyhow::{bail, ensure, Result};
use finance_core::bom::pct;
use hmac::{Hmac, KeyInit, Mac};
use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};

const PERIOD: i64 = 30;
const ISSUER: &str = "EdUHK Robotics Finance";
const CODES: usize = 10;

pub fn base32(data: &[u8]) -> String {
    let (mut out, mut acc, mut bits) = (String::new(), 0u32, 0);
    for b in data {
        acc = acc << 8 | *b as u32;
        bits += 8;
        while bits >= 5 { bits -= 5; out.push(b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567"[(acc >> bits & 31) as usize] as char); }
        acc &= (1 << bits) - 1;
    }
    if bits > 0 { out.push(b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567"[(acc << (5 - bits) & 31) as usize] as char); }
    out
}
fn unbase32(s: &str) -> Vec<u8> {
    let (mut out, mut acc, mut bits) = (vec![], 0u32, 0);
    for c in s.bytes() {
        let v = match c { b'A'..=b'Z' => c - b'A', b'2'..=b'7' => c - b'2' + 26, _ => continue };
        acc = acc << 5 | v as u32;
        bits += 5;
        if bits >= 8 { bits -= 8; out.push((acc >> bits) as u8); acc &= (1 << bits) - 1; }
    }
    out
}

fn code_at(secret: &[u8], step: i64) -> String {
    let mut m = Hmac::<sha1::Sha1>::new_from_slice(secret).expect("HMAC 接受任意长度");
    m.update(&step.to_be_bytes());
    let h = m.finalize().into_bytes();
    let o = (h[19] & 15) as usize;
    let n = u32::from_be_bytes([h[o] & 0x7f, h[o + 1], h[o + 2], h[o + 3]]);
    format!("{:06}", n % 1_000_000)
}

pub fn uri(email: &str, secret: &str) -> String {
    format!("otpauth://totp/{}:{}?secret={secret}&issuer={}&algorithm=SHA1&digits=6&period={PERIOD}", pct(ISSUER), pct(email), pct(ISSUER))
}

/// 二维码 SVG。固定白底黑码并留白边，深色页面上也能扫。
pub fn qr_svg(text: &str) -> Result<String> {
    let q = qrcodegen::QrCode::encode_text(text, qrcodegen::QrCodeEcc::Medium).map_err(|_| anyhow::anyhow!("内容太长，无法生成二维码"))?;
    let n = q.size();
    let mut d = String::new();
    for y in 0..n { for x in 0..n { if q.get_module(x, y) { d += &format!("M{},{}h1v1h-1z", x + 4, y + 4); } } }
    Ok(format!(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {0} {0}" width="232" height="232" shape-rendering="crispEdges" role="img" aria-label="两步验证二维码"><rect width="{0}" height="{0}" fill="#fff"/><path d="{d}" fill="#000"/></svg>"##, n + 8))
}

pub fn enabled(c: &Connection, user: i64) -> Result<bool> {
    Ok(c.query_row("SELECT 1 FROM totp WHERE user_id=?1 AND enabled=1", [user], |_| Ok(())).optional()?.is_some())
}
pub fn codes_left(c: &Connection, user: i64) -> Result<i64> {
    Ok(c.query_row("SELECT count(*) FROM recovery_codes WHERE user_id=?1", [user], |r| r.get(0))?)
}

/// 生成新密钥。验证过一次动态码之前不生效，免得没扫成功就把自己锁在外面。
pub fn start(c: &Connection, user: i64) -> Result<()> {
    ensure!(!enabled(c, user)?, "两步验证已经开启");
    let secret = base32(&rand::random::<[u8; 20]>());
    c.execute("INSERT OR REPLACE INTO totp(user_id,secret,enabled,last_step,created_at) VALUES(?1,?2,0,0,?3)", params![user, secret, db::now_str()])?;
    Ok(())
}
/// 已生成但还没确认的密钥。开启后不再显示密钥。
pub fn pending(c: &Connection, user: i64) -> Result<Option<String>> {
    Ok(c.query_row("SELECT secret FROM totp WHERE user_id=?1 AND enabled=0", [user], |r| r.get(0)).optional()?)
}

/// 前后各容许一个周期的时钟误差；同一个码只能用一次。
fn check_code(c: &Connection, user: i64, code: &str, now: i64) -> Result<bool> {
    let Some((secret, last)) = c.query_row("SELECT secret,last_step FROM totp WHERE user_id=?1", [user], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))).optional()? else { return Ok(false) };
    let (secret, at) = (unbase32(&secret), now / PERIOD);
    let Some(step) = (at - 1..=at + 1).find(|s| *s > last && code_at(&secret, *s) == code) else { return Ok(false) };
    Ok(c.execute("UPDATE totp SET last_step=?1 WHERE user_id=?2 AND last_step<?1", params![step, user])? == 1)
}

fn tidy(s: &str) -> String { s.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_uppercase() }
fn hash(code: &str) -> String { auth::hex(&Sha256::digest(tidy(code))) }

#[derive(Debug, PartialEq)]
pub enum Used { Code, Recovery }

/// 动态码或恢复码。恢复码用后即删。
pub fn verify(c: &Connection, user: i64, input: &str, now: i64) -> Result<Option<Used>> {
    if !enabled(c, user)? { return Ok(None); }
    let input = tidy(input);
    if input.len() == 6 { return Ok(check_code(c, user, &input, now)?.then_some(Used::Code)); }
    let n = c.execute("DELETE FROM recovery_codes WHERE user_id=?1 AND hash=?2", params![user, hash(&input)])?;
    Ok((n == 1).then_some(Used::Recovery))
}

/// 用动态码确认并开启，返回恢复码。恢复码只在这时能看到，数据库只存哈希。
pub fn enable(c: &Connection, user: i64, code: &str, now: i64) -> Result<Vec<String>> {
    ensure!(!enabled(c, user)?, "两步验证已经开启");
    if !check_code(c, user, &tidy(code), now)? { bail!("动态码不正确。请确认手机时间为自动设置，再输入新的动态码"); }
    c.execute("UPDATE totp SET enabled=1 WHERE user_id=?1", [user])?;
    new_codes(c, user)
}

/// 重新生成恢复码，旧的全部作废。
pub fn new_codes(c: &Connection, user: i64) -> Result<Vec<String>> {
    c.execute("DELETE FROM recovery_codes WHERE user_id=?1", [user])?;
    (0..CODES).map(|_| {
        let s = base32(&rand::random::<[u8; 10]>());
        let code = format!("{}-{}", &s[..5], &s[5..10]);
        c.execute("INSERT INTO recovery_codes VALUES(?1,?2)", params![user, hash(&code)])?;
        Ok(code)
    }).collect()
}

pub fn disable(c: &Connection, user: i64) -> Result<()> {
    c.execute("DELETE FROM recovery_codes WHERE user_id=?1", [user])?;
    c.execute("DELETE FROM totp WHERE user_id=?1", [user])?;
    Ok(())
}

/// 下载用的文本。用 CRLF，Windows 记事本也能正常换行。
pub fn recovery_txt(email: &str, codes: &[String]) -> String {
    format!("{ISSUER} 管理控制台 恢复码\n账号：{email}\n生成时间：{}\n\n{}\n\n- 手机不在身边时，用其中一个代替动态码登录。每个只能用一次。\n- 重新生成后，这份会全部作废。\n- 请放在安全的地方，不要和密码放在一起，也不要发给别人。\n", db::now_str(), codes.join("\n")).replace('\n', "\r\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    const KEY: &[u8] = b"12345678901234567890";

    /// RFC 6238 附录 B 的 SHA-1 样例，取后 6 位。
    #[test]
    fn matches_rfc_6238() {
        for (t, want) in [(59, "287082"), (1111111109, "081804"), (1111111111, "050471"), (1234567890, "005924"), (2000000000, "279037"), (20000000000, "353130")] {
            assert_eq!(code_at(KEY, t / 30), want);
        }
        assert_eq!(base32(KEY), "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ");
        assert_eq!(unbase32(&base32(KEY)), KEY);
        for n in 0..12u8 { let d: Vec<u8> = (0..n).map(|x| x.wrapping_mul(37).wrapping_add(200)).collect(); assert_eq!(unbase32(&base32(&d)), d); }
    }

    #[test]
    fn codes_work_once_and_only_after_confirmation() {
        let d = std::env::temp_dir().join(format!("finance-totp-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        let c = db::open_and_upgrade(&d.join("t.db"), &d).unwrap();
        let u = db::add_user(&c, "a@x.hk", "Ann", "", false, true).unwrap().id;
        let now = 1_800_000_000;
        start(&c, u).unwrap();
        let key = unbase32(&pending(&c, u).unwrap().unwrap());
        let code = |shift: i64| code_at(&key, now / 30 + shift);
        assert!(!enabled(&c, u).unwrap() && verify(&c, u, &code(0), now).unwrap().is_none(), "确认之前不生效");
        assert!(enable(&c, u, &code(-5), now).is_err(), "过期的码");
        let codes = enable(&c, u, &code(-1), now).unwrap();
        assert!(enabled(&c, u).unwrap() && pending(&c, u).unwrap().is_none() && start(&c, u).is_err());
        assert!(verify(&c, u, &code(-1), now).unwrap().is_none(), "同一个码不能再用");
        let spaced = format!("{} {}", &code(0)[..3], &code(0)[3..]);
        assert_eq!(verify(&c, u, &spaced, now).unwrap(), Some(Used::Code));
        assert!(verify(&c, u, &code(2), now).unwrap().is_none());
        assert_eq!((codes.len(), codes_left(&c, u).unwrap()), (10, 10));
        assert_eq!(verify(&c, u, &codes[0].to_lowercase(), now).unwrap(), Some(Used::Recovery));
        assert!(verify(&c, u, &codes[0], now).unwrap().is_none());
        let other = new_codes(&c, u).unwrap();
        assert!(verify(&c, u, &codes[1], now).unwrap().is_none(), "重新生成后旧码作废");
        assert!(recovery_txt("a@x.hk", &other).contains(&format!("\r\n{}\r\n", other[9])));
        disable(&c, u).unwrap();
        assert!(!enabled(&c, u).unwrap() && codes_left(&c, u).unwrap() == 0);
        std::fs::remove_dir_all(d).unwrap();
    }
}
