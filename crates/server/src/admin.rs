//! 管理控制台：独立端口，只监听服务器本机，经 SSH 隧道访问。
use crate::api::{blocking, fail, Fail, Res, Shared};
use crate::{auth, backup, db, fx, totp, App};
use anyhow::{Context, Result};
use axum::{
    body::Body,
    extract::{Form, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
    Router,
};
use finance_core::GoogleLogin;
use rusqlite::params;
use serde::Deserialize;
use std::collections::HashMap;

type Fields = HashMap<String, String>;

pub fn router(app: Shared) -> Router {
    Router::new()
        .route("/", get(home))
        .route("/login", get(google_start).post(token_login))
        .route("/callback", get(google_done))
        .route("/2fa", get(second_page).post(second_step))
        .route("/2fa/setup", get(setup_page))
        .route("/2fa/do", post(second_act))
        .route("/do", post(act))
        .route("/export", post(export))
        .with_state(app)
}

fn esc(s: &str) -> String { s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;") }
fn cookie(h: &HeaderMap, name: &str) -> Option<String> {
    h.get(header::COOKIE)?.to_str().ok()?.split(';').find_map(|c| c.trim().strip_prefix(name)?.strip_prefix('=').map(String::from))
}
fn set_cookie(name: &str, v: &str, age: u32) -> String { format!("{name}={v}; HttpOnly; SameSite=Lax; Path=/; Max-Age={age}") }
fn admin(app: &App, h: &HeaderMap) -> Result<finance_core::User> {
    let u = auth::session_user(&app.db(), &cookie(h, "admin").unwrap_or_default(), "admin")?;
    match u { Some(u) if u.is_admin => Ok(u), _ => fail(StatusCode::UNAUTHORIZED, "请先登录管理控制台") }
}
/// 拒绝其他网站发起的表单提交。
fn same_origin(h: &HeaderMap) -> Result<()> {
    let get = |n| h.get(n).and_then(|v| v.to_str().ok()).unwrap_or("");
    if get("origin").split_once("://").map(|x| x.1) == Some(get("host")) { Ok(()) } else { fail(StatusCode::FORBIDDEN, "请求来源不正确") }
}

fn page(body: &str) -> Html<String> {
    Html(format!(r#"<!doctype html><html lang="zh-Hans"><meta charset="utf-8"><meta name="viewport" content="width=device-width"><title>Finance 管理控制台</title><style>
:root{{--g:#414f49;--m:#1f9d6b;--l:#dfe6e2}}*{{box-sizing:border-box}}body{{margin:0;font:14px/1.6 system-ui,"PingFang SC","Microsoft YaHei",sans-serif;background:#f4f7f5;color:#1d2522}}
header{{background:var(--g);color:#fff;padding:14px 28px;display:flex;justify-content:space-between}}main{{max-width:1120px;margin:24px auto;padding:0 20px;display:grid;gap:18px}}
section{{background:#fff;border:1px solid var(--l);border-radius:12px;padding:18px 22px;overflow-x:auto}}h2{{font-size:16px;margin:0 0 10px}}table{{border-collapse:collapse;width:100%}}td,th{{text-align:left;padding:7px 8px;border-bottom:1px solid var(--l)}}
input,textarea{{font:inherit;padding:6px 9px;border:1px solid #c6d0cb;border-radius:7px}}textarea{{width:100%;height:90px}}button,.b{{font:inherit;border:0;border-radius:7px;padding:7px 14px;background:var(--m);color:#fff;cursor:pointer;text-decoration:none}}
button.s{{background:#e8eeeb;color:var(--g)}}form{{display:inline-flex;gap:8px;flex-wrap:wrap;align-items:center}}.bad{{color:#b3261e;font-weight:600}}.ok{{color:var(--m);font-weight:600}}.off{{opacity:.5}}</style>
<header><b>EdUHK Robotics · Finance 管理控制台</b></header><main>{body}</main></html>"#))
}

async fn home(State(a): State<Shared>, h: HeaderMap, Query(q): Query<Fields>) -> Res<Response> {
    blocking(move || {
        let me = match admin(&a, &h) {
            Ok(u) => u,
            Err(e) if e.is::<Fail>() => return Ok(page(r#"<section><h2>登录</h2><p>只有管理员账号可以进入。</p><p><a class="b" href="/login">使用 Google 登录</a></p>
                <p>Google 无法使用时，在服务器运行 <code>finance-server admin-token 邮箱</code> 取得一次性口令：</p><form method="post" action="/login"><input name="token" type="password" size="48"><button>进入</button></form></section>"#).into_response()),
            Err(e) => return Err(e),
        };
        let mut b = String::new();
        if let Some(m) = q.get("msg") { b += &format!("<section>{}</section>", esc(m)); }
        let rate = fx::resolve(&a, db::today(), finance_core::Currency::Cny)?;
        let c = a.db();
        let backups = backup::list(&a.cfg);
        let bk = match (backup::health(&a).error.clone(), backups.first()) {
            (Some(e), _) => format!("<span class=bad>备份失败：{}</span>", esc(&e)),
            (None, Some((n, s))) => format!("<span class=ok>正常</span> 最近 {n}（{} KB），共 {} 份", s / 1024, backups.len()),
            _ => "<span class=bad>还没有备份</span>".into(),
        };
        let fx_line = match fx::alert(&a, &rate) { Some(s) => format!("<span class=bad>{}</span>", esc(&s)), None => format!("<span class=ok>正常</span> 1 RMB = {} HKD，{}", rate.rate.unwrap_or_default(), esc(&rate.note)) };
        b += &format!(r#"<section><h2>运行状态</h2><p>汇率：{fx_line}</p><p>备份：{bk}</p>
            <form method="post" action="/export"><button>一键导出全部数据</button></form>
            <form method="post" action="/do"><input type="hidden" name="do" value="backup"><button class="s">立即备份</button></form>
            <form method="post" action="/do"><input type="hidden" name="do" value="fx"><button class="s">重新获取汇率</button></form></section>"#);
        b += "<section><h2>队员</h2><table><tr><th>姓名</th><th>邮箱</th><th>缩写</th><th>权限</th><th>Google</th><th></th></tr>";
        let mut st = c.prepare("SELECT id,name,email,abbr,is_finance,is_admin,disabled,google_sub IS NOT NULL,is_sysadmin FROM users ORDER BY disabled,name")?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            let id: i64 = r.get(0)?;
            let s = |i| r.get::<_, String>(i).map(|s| esc(&s));
            let f = |i| r.get::<_, bool>(i);
            let ck = |v: bool| if v { "checked" } else { "" };
            b += &format!(r#"<tr class="{}"><td><input form="u{id}" name="name" value="{}" size="16"></td><td>{}</td><td><input form="u{id}" name="abbr" value="{}" size="5"></td>
                <td><label><input type="checkbox" form="u{id}" name="finance" {}>财务</label> <label><input type="checkbox" form="u{id}" name="admin" {}>管理员</label> <label title="可以在客户端修改成员权限、查看服务端版本"><input type="checkbox" form="u{id}" name="sysadmin" {}>系统管理员</label> <label><input type="checkbox" form="u{id}" name="disabled" {}>停用</label></td><td>{}</td>
                <td><form id="u{id}" method="post" action="/do"><input type="hidden" name="id" value="{id}"><button name="do" value="save">保存</button><button class="s" name="do" value="reset" title="解除 Google 绑定并退出所有设备">重置登录</button></form></td></tr>"#,
                if f(6)? { "off" } else { "" }, s(1)?, s(2)?, s(3)?, ck(f(4)?), ck(f(5)?), ck(f(8)?), ck(f(6)?), if f(7)? { "已绑定" } else { "未登录过" });
        }
        b += r#"</table></section><section><h2>批量添加队员</h2><p>每行一位：<code>邮箱,姓名,缩写(可空),权限(可空，finance / admin / sysadmin)</code>。姓名写“常用名 + 姓”，缩写留空会自动生成：Steven Zhang → STZ。</p>
            <form method="post" action="/do" style="display:block"><textarea name="csv" placeholder="finance@example.edu,EdUHK Robotics Team,EDU,finance"></textarea><br><button name="do" value="import">添加</button></form></section>"#;
        b += "<section><h2>报销领域</h2><p>填报时选择，用于预算看板的花销占比。停用后不能再选，旧申请仍显示原名称；改名会同时改变旧申请显示的名称。</p><table><tr><th>名称</th><th>申请</th><th></th><th></th></tr>";
        for (i, k) in db::categories(&c)?.iter().enumerate() {
            let n: i64 = c.query_row("SELECT count(*) FROM payments WHERE category=?1 AND seq IS NOT NULL", [&k.id], |r| r.get(0))?;
            b += &format!(r#"<tr class="{}"><td><input form="k{i}" name="name" value="{}" size="28" maxlength="30"></td><td>{n} 笔</td><td><label><input type="checkbox" form="k{i}" name="archived" {}>停用</label></td>
                <td><form id="k{i}" method="post" action="/do"><input type="hidden" name="id" value="{}"><button name="do" value="category">保存</button></form></td></tr>"#,
                if k.archived { "off" } else { "" }, esc(&k.name), if k.archived { "checked" } else { "" }, esc(&k.id));
        }
        b += r#"</table><form method="post" action="/do" style="margin-top:12px"><input name="name" placeholder="新领域的名称" size="28" maxlength="30"><button name="do" value="add-category">添加</button></form></section>"#;
        b += "<section><h2>两步验证</h2>";
        let two = if totp::enabled(&c, me.id)? {
            let n = totp::codes_left(&c, me.id)?;
            format!(r#"<p><span class=ok>已开启</span> 剩余 <span class={}>{n}</span> 个恢复码。</p><form method="post" action="/2fa/do"><input name="code" size="18" autocomplete="one-time-code" placeholder="动态码或恢复码"><button class="s" name="do" value="codes">重新生成恢复码</button><button class="s" name="do" value="off">关闭两步验证</button></form>"#, if n < 3 { "bad" } else { "ok" })
        } else {
            r#"<p>未开启。开启后，登录控制台除了 Google 账号，还要输入手机验证器上的动态码。支持 Google、Microsoft、Apple 等验证器。只影响你自己的账号。</p><form method="post" action="/2fa/do"><button name="do" value="start">开启两步验证</button></form>"#.into()
        };
        b += &format!("{two}</section>");
        b += "<section><h2>操作记录</h2><table>";
        let mut st = c.prepare("SELECT at,actor,text FROM audit ORDER BY id DESC LIMIT 60")?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            b += &format!("<tr><td>{}</td><td>{}</td><td>{}</td></tr>", r.get::<_, String>(0)?, esc(&r.get::<_, String>(1)?), esc(&r.get::<_, String>(2)?));
        }
        b += &format!(r#"</table></section><section>{} <form method="post" action="/do"><button class="s" name="do" value="logout">退出</button></form></section>"#, esc(&me.email));
        Ok(page(&b).into_response())
    }).await
}

/// 第一步（Google 或一次性口令）已通过。开启了两步验证的，还要再核对动态码才给控制台会话。
fn begin(a: &App, uid: i64, email: &str) -> Result<Response> {
    let c = a.db();
    if totp::enabled(&c, uid)? {
        let t = auth::new_session(&c, uid, "admin-2fa")?;
        return Ok(([(header::SET_COOKIE, set_cookie("admin2fa", &t, 600))], Redirect::to("/2fa")).into_response());
    }
    let t = auth::new_session(&c, uid, "admin")?;
    db::audit(&c, email, "登录管理控制台")?;
    Ok(([(header::SET_COOKIE, set_cookie("admin", &t, 8 * 3600))], Redirect::to("/")).into_response())
}

/// 含密钥或恢复码的页面不能留在浏览器缓存里。
fn private(body: &str) -> Response { ([(header::CACHE_CONTROL, "no-store")], page(body)).into_response() }
fn note(q: &Fields) -> String { q.get("msg").map(|m| format!("<p class=bad>{}</p>", esc(m))).unwrap_or_default() }
fn back(to: &str, msg: &str) -> Response { Redirect::to(&format!("{to}?msg={}", finance_core::bom::pct(msg))).into_response() }
fn half_in(a: &App, h: &HeaderMap) -> Result<Option<finance_core::User>> {
    Ok(auth::session_user(&a.db(), &cookie(h, "admin2fa").unwrap_or_default(), "admin-2fa")?.filter(|u| u.is_admin))
}

async fn second_page(State(a): State<Shared>, h: HeaderMap, Query(q): Query<Fields>) -> Res<Response> {
    blocking(move || {
        let Some(u) = half_in(&a, &h)? else { return Ok(Redirect::to("/").into_response()) };
        Ok(private(&format!(r#"<section><h2>两步验证</h2><p>{}</p>{}<form method="post" action="/2fa"><input name="code" size="18" autocomplete="one-time-code" autofocus placeholder="6 位动态码"><button>验证</button></form>
            <p>打开手机上的验证器查看动态码。手机不在身边时，可以输入一个恢复码。</p></section>"#, esc(&u.email), note(&q))))
    }).await
}

async fn second_step(State(a): State<Shared>, h: HeaderMap, Form(f): Form<Fields>) -> Res<Response> {
    blocking(move || {
        same_origin(&h)?;
        let Some(u) = half_in(&a, &h)? else { return Ok(Redirect::to("/").into_response()) };
        if let Err(e) = a.limits.second_factor(u.id) { return Ok(back("/2fa", &e.to_string())); }
        let mut c = a.db();
        let tx = c.transaction()?;
        let used = totp::verify(&tx, u.id, f.get("code").map_or("", |s| s), chrono::Utc::now().timestamp())?;
        let r = match used {
            None => {
                db::audit(&tx, &u.email, "两步验证失败")?;
                back("/2fa", "动态码或恢复码不正确")
            }
            Some(how) => {
                auth::end_session(&tx, &cookie(&h, "admin2fa").unwrap_or_default())?;
                let t = auth::new_session(&tx, u.id, "admin")?;
                let text = if how == totp::Used::Recovery { format!("用恢复码登录管理控制台，剩余 {} 个", totp::codes_left(&tx, u.id)?) } else { "登录管理控制台".into() };
                db::audit(&tx, &u.email, &text)?;
                ([(header::SET_COOKIE, set_cookie("admin", &t, 8 * 3600))], Redirect::to("/")).into_response()
            }
        };
        tx.commit()?;
        Ok(r)
    }).await
}

async fn setup_page(State(a): State<Shared>, h: HeaderMap, Query(q): Query<Fields>) -> Res<Response> {
    blocking(move || {
        let me = admin(&a, &h)?;
        let Some(secret) = totp::pending(&a.db(), me.id)? else { return Ok(Redirect::to("/").into_response()) };
        let uri = totp::uri(&me.email, &secret);
        let grouped = secret.as_bytes().chunks(4).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join(" ");
        Ok(private(&format!(r#"<section><h2>开启两步验证</h2>{}
            <p><b>1. 用验证器扫描二维码</b></p>{}
            <ul><li>Google Authenticator：点“＋”→ 扫描二维码</li><li>Microsoft Authenticator：点“＋”→ 其他账户</li><li>Apple“密码”：验证码 → 添加，或用 iPhone 相机扫描</li></ul>
            <p><a href="{}">在这台设备的验证器里打开</a></p>
            <details><summary>无法扫描？手动输入密钥</summary><table style="width:auto"><tr><td>账户名</td><td>{}</td></tr><tr><td>密钥</td><td><code>{grouped}</code><br><input readonly value="{secret}" size="38" aria-label="密钥，便于复制"></td></tr><tr><td>类型</td><td>基于时间，6 位，30 秒，SHA-1</td></tr></table></details>
            <p><b>2. 输入验证器显示的 6 位动态码</b></p>
            <form method="post" action="/2fa/do"><input name="code" size="12" inputmode="numeric" autocomplete="one-time-code" placeholder="6 位动态码"><button name="do" value="enable">确认开启</button></form>
            <p>确认之前不会生效。<a href="/">暂不开启</a></p></section>"#, note(&q), totp::qr_svg(&uri)?, esc(&uri), esc(&me.email))))
    }).await
}

async fn second_act(State(a): State<Shared>, h: HeaderMap, Form(f): Form<Fields>) -> Res<Response> {
    blocking(move || {
        same_origin(&h)?;
        let me = admin(&a, &h)?;
        let get = |k: &str| f.get(k).map(|s| s.trim()).unwrap_or("");
        let now = chrono::Utc::now().timestamp();
        if get("do") != "start" { if let Err(e) = a.limits.second_factor(me.id) { return Ok(back(if get("do") == "enable" { "/2fa/setup" } else { "/" }, &e.to_string())); } }
        let mut c = a.db();
        let tx = c.transaction()?;
        let (codes, what) = match get("do") {
            "start" => {
                if let Err(e) = totp::start(&tx, me.id) { return Ok(back("/", &e.to_string())); }
                tx.commit()?;
                return Ok(Redirect::to("/2fa/setup").into_response());
            }
            "enable" => match totp::enable(&tx, me.id, get("code"), now) {
                Ok(v) => {
                    // 开启前在别处登录的会话没有经过两步验证。
                    tx.execute("DELETE FROM sessions WHERE user_id=?1 AND scope='admin' AND token_hash<>?2", params![me.id, auth::hash(&cookie(&h, "admin").unwrap_or_default())])?;
                    (v, "开启两步验证")
                }
                Err(e) => return Ok(back("/2fa/setup", &e.to_string())),
            },
            // 只凭一个已登录的浏览器不能改动两步验证，要再核对一次。
            "codes" | "off" if totp::verify(&tx, me.id, get("code"), now)?.is_none() => return Ok(back("/", "操作失败：动态码或恢复码不正确")),
            "codes" => (totp::new_codes(&tx, me.id)?, "重新生成恢复码"),
            "off" => { totp::disable(&tx, me.id)?; (vec![], "关闭两步验证") }
            _ => return fail(StatusCode::BAD_REQUEST, "未知操作"),
        };
        db::audit(&tx, &me.email, what)?;
        db::bump(&tx, "rev")?; // 触发一次备份
        tx.commit()?;
        if codes.is_empty() { return Ok(back("/", "已关闭两步验证")); }
        let txt = finance_core::bom::pct(&totp::recovery_txt(&me.email, &codes));
        Ok(private(&format!(r#"<section><h2>保存恢复码</h2><p class=bad>只显示这一次，离开本页后无法再查看。</p><p>手机丢失或不在身边时，用其中一个代替动态码登录，每个只能用一次。</p>
            <pre style="font-size:16px;line-height:1.8">{}</pre><p><a class="b" download="finance-recovery-codes.txt" href="data:text/plain;charset=utf-8,{txt}">下载恢复码（.txt）</a></p>
            <p>两步验证已开启，其他浏览器上的控制台登录已退出。<a href="/">我已保存，返回控制台</a></p></section>"#, codes.join("
"))))
    }).await
}

async fn token_login(State(a): State<Shared>, h: HeaderMap, Form(f): Form<Fields>) -> Res<Response> {
    blocking(move || {
        same_origin(&h)?;
        let token = f.get("token").map(|s| s.trim()).unwrap_or("");
        a.limits.login("admin")?;
        let u = auth::take_once(&a.db(), token)?;
        let Some(u) = u.filter(|u| u.is_admin) else { return fail(StatusCode::FORBIDDEN, "口令无效或已使用") };
        begin(&a, u.id, &u.email)
    }).await
}

fn redirect_uri(h: &HeaderMap) -> Result<String> {
    let host = h.get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("");
    if host.starts_with("127.0.0.1:") || host.starts_with("localhost:") { Ok(format!("http://{host}/callback")) }
    else { fail(StatusCode::BAD_REQUEST, "请通过 SSH 隧道以 http://127.0.0.1:端口 打开本页面") }
}

async fn google_start(State(a): State<Shared>, h: HeaderMap) -> Res<Response> {
    blocking(move || {
        if a.cfg.google_id.is_empty() { return fail(StatusCode::SERVICE_UNAVAILABLE, "服务器尚未配置 Google 登录"); }
        let redirect = redirect_uri(&h)?;
        let (state, nonce, verifier) = (auth::random(), auth::random(), auth::random());
        let url = format!("https://accounts.google.com/o/oauth2/v2/auth?response_type=code&scope=openid%20email%20profile&prompt=select_account&code_challenge_method=S256&client_id={}&redirect_uri={}&state={state}&nonce={nonce}&code_challenge={}",
            finance_core::bom::pct(&a.cfg.google_id), finance_core::bom::pct(&redirect), auth::challenge(&verifier));
        Ok(([(header::SET_COOKIE, set_cookie("oauth", &format!("{state}.{nonce}.{verifier}"), 600))], Redirect::to(&url)).into_response())
    }).await
}

#[derive(Deserialize)]
struct Callback { #[serde(default)] code: String, #[serde(default)] state: String }

async fn google_done(State(a): State<Shared>, h: HeaderMap, Query(q): Query<Callback>) -> Res<Response> {
    blocking(move || {
        let saved = cookie(&h, "oauth").unwrap_or_default();
        let [state, nonce, verifier] = saved.split('.').collect::<Vec<_>>()[..] else { return fail(StatusCode::BAD_REQUEST, "登录已超时，请重试") };
        if state != q.state || q.code.is_empty() { return fail(StatusCode::BAD_REQUEST, "登录已取消或不匹配，请重试"); }
        let l = GoogleLogin { code: q.code, verifier: verifier.into(), redirect_uri: redirect_uri(&h)?, nonce: nonce.into() };
        let u = match auth::google(&a, &l) { Ok(u) => u, Err(e) => return fail(StatusCode::FORBIDDEN, e.to_string()) };
        if !u.is_admin { return fail(StatusCode::FORBIDDEN, "该账号不是管理员"); }
        begin(&a, u.id, &u.email)
    }).await
}

async fn act(State(a): State<Shared>, h: HeaderMap, Form(f): Form<Fields>) -> Res<Response> {
    blocking(move || {
        same_origin(&h)?;
        let me = admin(&a, &h)?;
        let msg = match perform(&a, &h, &me, &f) { Ok(m) => m, Err(e) => format!("操作失败：{e:#}") };
        Ok(Redirect::to(&format!("/?msg={}", finance_core::bom::pct(&msg))).into_response())
    }).await
}

fn perform(a: &App, h: &HeaderMap, me: &finance_core::User, f: &Fields) -> Result<String> {
    let get = |k: &str| f.get(k).map(|s| s.trim()).unwrap_or("");
    let id = || get("id").parse::<i64>().context("缺少用户");
    match get("do") {
        "backup" => { let p = backup::run(&a.cfg, backup::Kind::Hourly)?; backup::succeeded(a); return Ok(format!("备份完成：{}", p.display())); }
        "fx" => { fx::refresh(a)?; return Ok("汇率已更新".into()); }
        _ => {}
    }
    let mut c = a.db();
    let tx = c.transaction()?;
    let msg = match get("do") {
        "logout" => { auth::end_session(&tx, &cookie(h, "admin").unwrap_or_default())?; "已退出".into() }
        "save" => {
            let (id, abbr, on) = (id()?, db::check_abbr(get("abbr"))?, |k: &str| f.contains_key(k));
            anyhow::ensure!(!get("name").is_empty(), "姓名不能为空");
            anyhow::ensure!(id != me.id || (on("admin") && !on("disabled")), "不能取消自己的管理员权限");
            let email: String = tx.query_row("SELECT email FROM users WHERE id=?1", [id], |r| r.get(0))?;
            tx.execute("UPDATE users SET name=?1,abbr=?2,is_finance=?3,is_admin=?4,disabled=?5,is_sysadmin=?6 WHERE id=?7", params![get("name"), abbr, on("finance"), on("admin"), on("disabled"), on("sysadmin"), id]).context("缩写可能已被使用")?;
            // 只靠 disabled 标记的话，重新启用后旧登录会复活。
            if on("disabled") { tx.execute("DELETE FROM sessions WHERE user_id=?1", [id])?; }
            // 姓名和缩写出现在编号里，让客户端重新拉取。
            tx.execute("UPDATE payments SET rev=?1 WHERE owner_id=?2", params![db::bump(&tx, "rev")?, id])?;
            let m = format!("更新 {email}：{} {abbr} 财务={} 管理员={} 系统管理员={} 停用={}", get("name"), on("finance"), on("admin"), on("sysadmin"), on("disabled"));
            db::audit(&tx, &me.email, &m)?;
            m
        }
        "add-category" => {
            db::add_category(&tx, get("name"))?;
            db::bump(&tx, "rev")?; // 触发一次备份
            let m = format!("添加报销领域：{}", get("name"));
            db::audit(&tx, &me.email, &m)?;
            m
        }
        "category" => {
            let (name, off) = (db::check_category_name(get("name"))?, f.contains_key("archived"));
            let old = db::categories(&tx)?.into_iter().find(|k| k.id == get("id")).context("找不到这个领域")?;
            tx.execute("UPDATE categories SET name=?1,archived=?2 WHERE id=?3", params![name, off, old.id]).context("名称可能已被使用")?;
            db::bump(&tx, "rev")?;
            let m = format!("更新报销领域：{} → {name} 停用={off}", old.name);
            db::audit(&tx, &me.email, &m)?;
            m
        }
        "reset" => {
            let id = id()?;
            tx.execute("UPDATE users SET google_sub=NULL WHERE id=?1", [id])?;
            tx.execute("DELETE FROM sessions WHERE user_id=?1", [id])?;
            db::audit(&tx, &me.email, &format!("重置用户 {id} 的登录"))?;
            "已重置登录，对方需要重新登录".into()
        }
        "import" => {
            let mut n = 0;
            for line in get("csv").lines().map(str::trim).filter(|l| !l.is_empty()) {
                let v: Vec<&str> = line.split([',', '，', '\t']).map(str::trim).collect();
                let at = |i: usize| v.get(i).copied().unwrap_or("");
                anyhow::ensure!(matches!(at(3), "" | "finance" | "admin" | "sysadmin"), "“{line}”：权限只能是 finance、admin 或 sysadmin");
                let u = db::add_user(&tx, at(0), at(1), at(2), at(3) == "finance", at(3) == "admin").with_context(|| format!("“{line}”"))?;
                if at(3) == "sysadmin" { db::make_sysadmin(&tx, u.id)?; }
                n += 1;
            }
            db::audit(&tx, &me.email, &format!("添加 {n} 位队员"))?;
            format!("已添加 {n} 位队员")
        }
        _ => anyhow::bail!("未知操作"),
    };
    tx.commit()?;
    Ok(msg)
}

async fn export(State(a): State<Shared>, h: HeaderMap) -> Res<Response> {
    let name = format!("finance-export-{}.zip", db::now().format("%Y%m%d-%H%M%S"));
    let path = a.cfg.data_dir.join(&name);
    let p = path.clone();
    blocking(move || {
        same_origin(&h)?;
        let me = admin(&a, &h)?;
        backup::export(&a.cfg, &p)?;
        db::audit(&a.db(), &me.email, "导出全部数据")
    }).await?;
    let file = tokio::fs::File::open(&path).await?;
    // Linux 上删除后已打开的句柄仍可读完，不留下含全部数据的临时文件。
    tokio::fs::remove_file(&path).await?;
    Ok(([(header::CONTENT_TYPE, "application/zip".to_string()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\""))],
        Body::from_stream(tokio_util::io::ReaderStream::new(file))).into_response())
}
