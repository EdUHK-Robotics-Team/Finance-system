//! 限速、并发与存储上限。计数只在内存中，重启后清零。
use crate::{api::{self, fail, Shared}, App};
use anyhow::Result;
use axum::{extract::{Request, State}, http::{HeaderMap, StatusCode}, middleware::Next, response::{IntoResponse, Response}};
use std::{collections::HashMap, sync::{Mutex, MutexGuard}, time::{Duration, Instant}};
use tokio::sync::Semaphore;

const MINUTE: Duration = Duration::from_secs(60);
/// 输入一次动态码后，管理操作可用多久。
const UNLOCK: Duration = Duration::from_secs(600);
const UPLOADS_PER_USER: u32 = 3;

/// （种类，对象）→（时间窗起点，累计）
type Hits = HashMap<(&'static str, String), (Instant, u64)>;

pub struct Limits {
    hits: Mutex<Hits>,
    uploading: Mutex<HashMap<i64, u32>>,
    uploads: Semaphore,
    /// 已用动态码解锁的会话（令牌的哈希）和到期时间。
    unlocked: Mutex<HashMap<String, Instant>>,
    /// 登录要等待 Google，单独限制，免得占满处理线程。
    pub logins: Semaphore,
}

impl Default for Limits {
    fn default() -> Self { Limits { hits: Default::default(), uploading: Default::default(), uploads: Semaphore::new(8), unlocked: Default::default(), logins: Semaphore::new(8) } }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

impl Limits {
    /// 每个时间窗内累计不超过 max；超过返回 false，且不再累加。
    fn add(&self, kind: &'static str, key: &str, n: u64, max: u64, window: Duration) -> bool {
        let mut h = lock(&self.hits);
        if h.len() > 10_000 { h.retain(|_, (t, _)| t.elapsed() < window); }
        let e = h.entry((kind, key.into())).or_insert((Instant::now(), 0));
        if e.0.elapsed() >= window { *e = (Instant::now(), 0); }
        let ok = e.1 + n <= max;
        if ok { e.1 += n; }
        ok
    }
    pub fn login(&self, who: &str) -> Result<()> {
        if self.add("login", who, 1, 20, MINUTE) { Ok(()) } else { fail(StatusCode::TOO_MANY_REQUESTS, "登录尝试过于频繁，请一分钟后再试") }
    }
    /// 动态码只有 6 位，必须限制猜测次数。
    pub fn second_factor(&self, user: i64) -> Result<()> {
        if self.add("2fa", &user.to_string(), 1, 10, MINUTE * 15) { Ok(()) } else { fail(StatusCode::TOO_MANY_REQUESTS, "验证次数过多，请 15 分钟后再试") }
    }
    pub fn unlock(&self, key: String) {
        let mut m = lock(&self.unlocked);
        m.retain(|_, t| *t > Instant::now());
        m.insert(key, Instant::now() + UNLOCK);
    }
    /// 还剩多少秒。
    pub fn unlocked(&self, key: &str) -> u64 { lock(&self.unlocked).get(key).map_or(0, |t| t.saturating_duration_since(Instant::now()).as_secs()) }
    pub fn request(&self, user: i64) -> Result<()> {
        if self.add("request", &user.to_string(), 1, 1200, MINUTE) { Ok(()) } else { fail(StatusCode::TOO_MANY_REQUESTS, "操作过于频繁，请稍后再试") }
    }
    /// 凭证即使删除，文件也会为旧备份保留，所以另外按天限制上传量。
    pub fn upload_bytes(&self, app: &App, user: i64, used: u64, size: u64) -> Result<()> {
        let mb = 1u64 << 20;
        if used + size > app.cfg.user_quota_mb * mb { return fail(StatusCode::INSUFFICIENT_STORAGE, "你的凭证空间已用完，请联系管理员"); }
        let d = rustix::fs::statvfs(&app.cfg.data_dir)?;
        if d.f_bavail * d.f_frsize < app.cfg.min_free_mb * mb { return fail(StatusCode::INSUFFICIENT_STORAGE, "服务器磁盘空间不足，请联系管理员"); }
        if !self.add("bytes", &user.to_string(), size, 500 * mb, Duration::from_secs(86400)) { return fail(StatusCode::INSUFFICIENT_STORAGE, "今天上传的凭证过多，请明天再试或联系管理员"); }
        Ok(())
    }
}

/// 请求来源。服务只监听本机，外部请求必经反向代理，由它写入最后一段地址，客户端伪造不了。
pub fn peer(h: &HeaderMap) -> String {
    h.get_all("x-forwarded-for").iter().next_back().and_then(|v| v.to_str().ok()).and_then(|v| v.rsplit(',').next()).map_or("direct".into(), |s| s.trim().into())
}

/// 慢速连接不能无限占用资源。
pub async fn timeout(req: Request, next: Next) -> Response {
    tokio::time::timeout(MINUTE, next.run(req)).await
        .unwrap_or_else(|_| api::Err500(api::Fail(StatusCode::REQUEST_TIMEOUT, "请求超时，请重试".into()).into()).into_response())
}

struct Slot<'a>(&'a Limits, i64);
impl Drop for Slot<'_> {
    fn drop(&mut self) {
        let mut m = lock(&self.0.uploading);
        if let Some(n) = m.get_mut(&self.1) { *n -= 1; if *n == 0 { m.remove(&self.1); } }
    }
}

/// 先确认身份和名额，再接收图片内容，未登录者无法占用内存。
pub async fn upload(State(a): State<Shared>, req: Request, next: Next) -> Response {
    let (app, token) = (a.clone(), api::bearer(req.headers()));
    let me = match api::blocking(move || api::user(&app, &token)).await { Ok(u) => u, Err(e) => return e.into_response() };
    let slot = {
        let mut m = lock(&a.limits.uploading);
        let n = m.entry(me.id).or_default();
        (*n < UPLOADS_PER_USER).then(|| { *n += 1; Slot(&a.limits, me.id) })
    };
    let Some(_slot) = slot else { return api::Err500(api::Fail(StatusCode::TOO_MANY_REQUESTS, "同时上传的图片过多，请稍后再试".into()).into()).into_response() };
    let _permit = a.limits.uploads.acquire().await;
    next.run(req).await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_are_separate_and_expire() {
        let l = Limits::default();
        assert!((0..20).all(|_| l.login("1.1.1.1").is_ok()) && l.login("1.1.1.1").is_err() && l.login("2.2.2.2").is_ok());
        let w = Duration::from_millis(30);
        assert!(l.add("x", "k", 5, 8, w) && !l.add("x", "k", 5, 8, w) && l.add("x", "k", 3, 8, w));
        std::thread::sleep(w);
        assert!(l.add("x", "k", 5, 8, w));
        let mut h = HeaderMap::new();
        h.insert("x-forwarded-for", "6.6.6.6, 9.9.9.9".parse().unwrap());
        assert_eq!(peer(&h), "9.9.9.9", "只信任代理写入的最后一段");
    }
}
