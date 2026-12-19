use crate::{auth, backup, db, fx, limits, totp, App};
use anyhow::{Context, Result};
use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    middleware,
    response::{IntoResponse, Response},
    routing::{delete, get, post, put},
    Json, Router,
};
use finance_core::*;
use rusqlite::{params, OptionalExtension};
use rust_decimal::Decimal;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::sync::Arc;

pub type Shared = Arc<App>;

/// 接口有不兼容的改动时调高（例如 0.2.0 起财务操作必须带 seen）。见 docs/分支管理.md。
pub const MIN_CLIENT: &str = "0.2.0";

/// 给用户看的错误带状态码；其余一律记录日志并返回 500。
#[derive(Debug)]
pub struct Fail(pub StatusCode, pub String);
impl std::fmt::Display for Fail { fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str(&self.1) } }
impl std::error::Error for Fail {}
pub struct Err500(pub anyhow::Error);
impl<E: Into<anyhow::Error>> From<E> for Err500 { fn from(e: E) -> Self { Err500(e.into()) } }
impl IntoResponse for Err500 {
    fn into_response(self) -> Response {
        let (code, error) = match self.0.downcast_ref::<Fail>() {
            Some(f) => (f.0, f.1.clone()),
            None => { eprintln!("内部错误: {:?}", self.0); (StatusCode::INTERNAL_SERVER_ERROR, "服务器内部错误".into()) }
        };
        (code, Json(ApiError { error })).into_response()
    }
}
pub type Res<T> = Result<T, Err500>;
pub fn fail<T>(code: StatusCode, msg: impl Into<String>) -> Result<T> { Err(Fail(code, msg.into()).into()) }
fn bad<T>(msg: impl Into<String>) -> Result<T> { fail(StatusCode::UNPROCESSABLE_ENTITY, msg) }

/// SQLite 与外部 HTTP 都是阻塞调用，统一放到阻塞线程池。
pub async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Res<T> {
    Ok(tokio::task::spawn_blocking(f).await??)
}

pub fn bearer(h: &HeaderMap) -> String {
    h.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer ")).unwrap_or("").into()
}
pub fn user(app: &App, token: &str) -> Result<User> {
    match auth::session_user(&app.db(), token, "client")? {
        Some(u) => { app.limits.request(u.id)?; Ok(u) }
        None => fail(StatusCode::UNAUTHORIZED, "登录已失效，请重新登录"),
    }
}

pub fn router(app: Shared) -> Router {
    let uploads = Router::new()
        .route("/api/payments/{pid}/evidence/{kind}/{id}", put(put_evidence))
        .layer(DefaultBodyLimit::max(10 << 20))
        .layer(middleware::from_fn_with_state(app.clone(), limits::upload));
    Router::new()
        .route("/healthz", get(|State(a): State<Shared>| async move {
            blocking(move || { db::meta(&a.db(), "rev")?; Ok("ok") }).await
        }))
        .route("/api/auth/config", get(|State(a): State<Shared>| async move { Json(AuthConfig { client_id: a.cfg.google_id.clone() }) }))
        .route("/api/auth/google", post(login))
        .route("/api/auth/logout", post(|State(a): State<Shared>, h: HeaderMap| async move {
            blocking(move || { auth::end_session(&a.db(), &bearer(&h))?; Ok(Json(())) }).await
        }))
        .route("/api/sync", get(sync))
        .route("/api/payments/{id}", put(put_payment).delete(delete_payment))
        .route("/api/payments/{id}/action", post(action))
        .route("/api/payments/{id}/category", put(put_category))
        .route("/api/payments/{id}/rate", get(rate_check))
        .route("/api/evidence/{id}", get(get_evidence))
        .route("/api/evidence/{id}", delete(delete_evidence))
        .route("/api/fx", get(get_fx).put(put_fx))
        .route("/api/budget", put(put_budget))
        .route("/api/members", get(members).put(put_roles))
        .layer(DefaultBodyLimit::max(2 << 20))
        .merge(uploads)
        .layer(middleware::from_fn(limits::timeout))
        .with_state(app)
}

async fn login(State(a): State<Shared>, h: HeaderMap, Json(l): Json<GoogleLogin>) -> Res<Json<Session>> {
    a.limits.login(&limits::peer(&h))?;
    let app = a.clone();
    let Ok(_permit) = app.limits.logins.try_acquire() else { return Ok(fail(StatusCode::TOO_MANY_REQUESTS, "登录人数较多，请稍后再试")?) };
    blocking(move || {
        let user = match auth::google(&a, &l) { Ok(u) => u, Err(e) => return fail(StatusCode::FORBIDDEN, e.to_string()) };
        let token = auth::new_session(&a.db(), user.id, "client")?;
        Ok(Json(Session { token, user }))
    }).await
}

#[derive(Deserialize)]
struct Since { #[serde(default)] since: i64 }

async fn sync(State(a): State<Shared>, h: HeaderMap, Query(q): Query<Since>) -> Res<Json<SyncResponse>> {
    blocking(move || {
        let me = user(&a, &bearer(&h))?;
        let today_rate = fx::resolve(&a, db::today(), Currency::Cny)?;
        let fx_alert = fx::alert(&a, &today_rate);
        let mut c = a.db();
        let tx = c.transaction()?;
        let (mut payments, mut deleted) = (vec![], vec![]);
        for p in db::payments(&tx, "p.rev>?1 AND (p.owner_id=?2 OR ?3) ORDER BY p.rev", params![q.since, me.id, me.is_finance])? {
            // 他人撤回成草稿后，从财务的缓存中移除。
            if p.owner_id != me.id && p.status == Status::Draft { deleted.push(p.id) } else { payments.push(p) }
        }
        let mut st = tx.prepare("SELECT id FROM deleted WHERE rev>?1 AND (owner_id=?2 OR ?3)")?;
        for id in st.query_map(params![q.since, me.id, me.is_finance], |r| r.get::<_, String>(0))? { deleted.push(id?); }
        let backup_alert = if me.is_finance || me.is_admin || me.is_sysadmin { backup::alert(&a) } else { None };
        let budget = if me.is_finance { db::budget(&tx)? } else { None };
        Ok(Json(SyncResponse { rev: db::meta(&tx, "rev")?.parse()?, epoch: db::meta(&tx, "epoch")?, me, payments, deleted, fx_alert, backup_alert, today_rate, budget, categories: db::categories(&tx)?, min_client: MIN_CLIENT.into(), server_version: env!("CARGO_PKG_VERSION").into() }))
    }).await
}

fn within_limits(p: &Payment) -> Result<()> {
    let long = |s: &str, n: usize| s.chars().count() > n;
    let too_big = |d: Decimal| d.abs() > Decimal::from(10_000_000) || d.scale() > 8;
    let skus = p.products.iter().flat_map(|x| &x.skus);
    if p.products.len() > 50 || skus.clone().count() > 1000 { return bad("商品或型号数量过多，请拆成多笔"); }
    if long(&p.note, 4000) || long(&p.platform_other, 100) || long(&p.card_no, 40)
        || p.products.iter().any(|x| long(&x.title, 300) || long(&x.url, 2000))
        || skus.clone().any(|s| long(&s.url, 2000) || s.specs.len() > 30 || s.specs.iter().any(|x| long(&x.name, 60) || long(&x.value, 300))) {
        return bad("有字段内容过长");
    }
    if skus.clone().any(|s| s.qty > 1_000_000 || s.unit_price.is_some_and(too_big)) || too_big(p.delivery_fee) || too_big(p.adjustment) {
        return bad("金额或数量超出范围");
    }
    Ok(())
}

/// 新建或修改。只采用申请人可编辑的字段，其余字段以服务器为准。
async fn put_payment(State(a): State<Shared>, h: HeaderMap, Path(id): Path<String>, Json(n): Json<Payment>) -> Res<Json<Payment>> {
    blocking(move || {
        let me = user(&a, &bearer(&h))?;
        if id != n.id || uuid::Uuid::parse_str(&id).is_err() { return bad("申请 ID 不正确"); }
        within_limits(&n)?;
        let mut c = a.db();
        let tx = c.transaction()?;
        let mut p = match db::payment(&tx, &id)? {
            Some(p) => {
                if p.owner_id != me.id { return fail(StatusCode::FORBIDDEN, "只能修改自己的申请"); }
                if p.version != n.version { return fail(StatusCode::CONFLICT, "这笔申请已在别处更新"); }
                if !p.status.owner_can_edit() { return bad(format!("“{}”状态下不能修改", p.status.label())); }
                if p.kind != n.kind && p.seq.is_some() { return bad("已编号的申请不能更改类型"); }
                p
            }
            None => {
                if n.version != 0 || tx.query_row("SELECT 1 FROM deleted WHERE id=?1", [&id], |_| Ok(())).optional()?.is_some() {
                    return fail(StatusCode::CONFLICT, "这笔申请已被删除");
                }
                let drafts: i64 = tx.query_row("SELECT count(*) FROM payments WHERE owner_id=?1 AND seq IS NULL", [me.id], |r| r.get(0))?;
                if drafts >= 200 { return bad("草稿过多，请先提交或删除不用的草稿"); }
                let mut p = Payment::new(id.clone(), n.kind, n.txn_date);
                p.owner_id = me.id;
                p
            }
        };
        if p.txn_date != n.txn_date || p.currency != n.currency {
            (p.rate, p.rate_source, p.rate_note) = (None, RateSource::Pending, String::new());
        }
        if n.category.is_some() && n.category != p.category { known_category(&tx, n.category.as_deref().unwrap_or(""))?; }
        p.copy_editable_from(&n);
        p.tidy_card();
        p.version += 1;
        db::save(&tx, &p)?;
        let p = db::payment(&tx, &id)?.context("保存后丢失")?;
        tx.commit()?;
        Ok(Json(p))
    }).await
}

/// 返回领域名称。停用的也接受：离线的客户端可能还不知道它已停用。
fn known_category(c: &rusqlite::Connection, id: &str) -> Result<String> {
    match category_name(&db::categories(c)?, Some(id)) { Some(n) => Ok(n.into()), None => bad("报销领域不存在，请重新选择") }
}

/// 财务更改领域，已报销的也可以：只影响统计，不影响金额、编号和状态。
async fn put_category(State(a): State<Shared>, h: HeaderMap, Path(id): Path<String>, Json(n): Json<SetCategory>) -> Res<Json<Payment>> {
    blocking(move || {
        let me = user(&a, &bearer(&h))?;
        if !me.is_finance { return fail(StatusCode::FORBIDDEN, "需要财务权限"); }
        let mut c = a.db();
        let tx = c.transaction()?;
        let Some(mut p) = db::payment(&tx, &id)?.filter(|p| p.status != Status::Draft) else { return fail(StatusCode::NOT_FOUND, "找不到这笔申请") };
        if p.version != n.version { return fail(StatusCode::CONFLICT, "这笔申请刚刚有更新，请查看最新内容后再操作"); }
        let to = known_category(&tx, &n.category)?;
        if p.category.as_deref() == Some(&n.category) { return Ok(Json(p)); }
        let from = p.category.as_deref().map_or(Ok("未分类".into()), |c| known_category(&tx, c))?;
        p.category = Some(n.category);
        p.version += 1;
        db::save(&tx, &p)?;
        db::event(&tx, &p.id, &me.name, &format!("更改领域：{from} → {to}"))?;
        let p = db::payment(&tx, &id)?.context("保存后丢失")?;
        tx.commit()?;
        Ok(Json(p))
    }).await
}

async fn delete_payment(State(a): State<Shared>, h: HeaderMap, Path(id): Path<String>) -> Res<Json<()>> {
    blocking(move || {
        let me = user(&a, &bearer(&h))?;
        let mut c = a.db();
        let tx = c.transaction()?;
        let Some(p) = db::payment(&tx, &id)? else { return Ok(Json(())) };
        if p.owner_id != me.id { return fail(StatusCode::FORBIDDEN, "只能删除自己的草稿"); }
        if p.status != Status::Draft || p.seq.is_some() { return bad("已编号的申请需要留档，不能删除"); }
        let rev = db::bump(&tx, "rev")?;
        tx.execute("DELETE FROM payments WHERE id=?1", [&id])?;
        tx.execute("INSERT INTO deleted VALUES(?1,?2,?3)", params![id, me.id, rev])?;
        tx.commit()?;
        Ok(Json(()))
    }).await
}

async fn action(State(a): State<Shared>, h: HeaderMap, Path(id): Path<String>, Json(r): Json<ActionRequest>) -> Res<Json<Payment>> {
    // 仅用于在记录里提示财务，不作为权限依据。
    let cli = h.get("x-finance-client").is_some_and(|v| v == "cli");
    blocking(move || {
        let me = user(&a, &bearer(&h))?;
        let find = |c: &rusqlite::Connection| -> Result<Payment> {
            match db::payment(c, &id)? {
                Some(p) if p.owner_id == me.id || (me.is_finance && p.status != Status::Draft) => Ok(p),
                _ => fail(StatusCode::NOT_FOUND, "找不到这笔申请"),
            }
        };
        // 取汇率可能要联网，先于事务完成。
        let rate = if r.action == Action::Submit {
            let p = find(&a.db())?;
            (p.rate.is_none() || p.rate_source == RateSource::Fallback).then(|| fx::resolve(&a, p.txn_date, p.currency)).transpose()?
        } else { None };
        let mut check = None;
        // 终审前逐张打开凭证。之后若有增减，下面的 seen 核对会发现。
        if r.action == Action::Approve {
            let p = find(&a.db())?;
            if p.status == Status::FinalReview {
                check_evidence(&a, &p)?;
                check = fx::check(&a, &p);
            }
        }
        let mut c = a.db();
        let tx = c.transaction()?;
        let mut p = find(&tx)?;
        if p.version != r.version { return fail(StatusCode::CONFLICT, "这笔申请刚刚有更新，请查看最新内容后再操作"); }
        if matches!(r.action, Action::Approve | Action::Return | Action::Reject | Action::MarkPaid) {
            match &r.seen {
                None => return bad("客户端版本过旧，请更新后再审核"),
                Some(s) if *s != p.seen() => return fail(StatusCode::CONFLICT, "这笔申请刚刚有更新，请查看最新内容后再操作"),
                _ => {}
            }
        }
        let next = match p.next(r.action, &me, &r.note) { Ok(s) => s, Err(e) => return bad(e) };
        let mut text = r.action.label().to_string();
        match r.action {
            Action::Submit => {
                let e = p.problems(db::today());
                if !e.is_empty() { return bad(e.join("\n")); }
                if let Some(i) = &rate {
                    if i.rate.is_none() { return bad(i.note.clone()); }
                }
                // 汇率没变又没有新的对照时，保留原来的说明，补凭证后再提交才不会丢掉上次的核对记录。
                if let Some(i) = rate.filter(|i| r.rate.is_some() || (i.rate, i.source) != (p.rate, p.rate_source)) {
                    (p.rate, p.rate_source, p.rate_note) = (i.rate, i.source, i.note);
                    // 以服务端查到的为准；对不上时留下记录，终审时财务看得到。
                    if let Some(x) = r.rate.filter(|x| p.rate != Some(*x) && p.rate_source != RateSource::Manual) { p.rate_note += &format!("；申请人的客户端查到 {}，未采用", x.normalize()); }
                }
                if p.seq.is_none() { p.seq = Some(db::bump(&tx, "seq")?); }
                let via = if cli { "经 AI / 命令行" } else { "" };
                text = format!("{via}提交 → {}，HK${}，汇率 {}（{}）", next.label(), money(p.total_hkd(p.rate).unwrap_or_default()), p.rate.unwrap_or_default().normalize(), p.rate_note);
            }
            Action::Approve if p.status == Status::Submitted => {
                p.purchase_approved = true;
                p.approved_hkd = p.total_hkd(p.rate);
                text = format!("批准采购，预算 HK${}", money(p.approved_hkd.unwrap_or_default()));
            }
            Action::Approve => {
                match (&check, r.rate) {
                    (Some(k), None) => return fail(StatusCode::PRECONDITION_REQUIRED, format!("汇率需要人工核对：{}。如果没有出现选择汇率的窗口，请更新客户端", k.reason)),
                    (Some(k), Some(x)) => {
                        let Some(o) = k.options.iter().find(|o| o.rate == Some(x)) else { return fail(StatusCode::CONFLICT, "汇率刚刚有变化，请重新核对") };
                        if p.rate == Some(x) { text += &format!("，已人工核对汇率，保留 {}", x.normalize()); }
                        else {
                            text += &format!("，已人工核对汇率，{} 改为 {}", p.rate.unwrap_or_default().normalize(), x.normalize());
                            (p.rate, p.rate_source, p.rate_note) = (o.rate, o.source, o.note.clone());
                        }
                    }
                    // 选定后再查时已不需要核对：只有选的就是现在的汇率才继续。
                    (None, Some(x)) if p.rate != Some(x) => return fail(StatusCode::CONFLICT, "汇率刚刚有变化，请重新核对"),
                    _ => {}
                }
                text += &format!("，HK${}", money(p.total_hkd(p.rate).unwrap_or_default()));
            }
            _ => {}
        }
        if !r.note.trim().is_empty() { text += &format!("：{}", r.note.trim().chars().take(1000).collect::<String>()); }
        p.status = next;
        p.version += 1;
        db::save(&tx, &p)?;
        db::event(&tx, &p.id, &me.name, &text)?;
        let p = db::payment(&tx, &id)?.context("保存后丢失")?;
        tx.commit()?;
        Ok(Json(p))
    }).await
}

pub fn blob_path(dir: &std::path::Path, sha: &str) -> std::path::PathBuf { dir.join(&sha[..2]).join(sha) }

/// 先写临时文件并落盘再改名，断电也不会留下半张图片。
pub fn write_blob(dir: &std::path::Path, sha: &str, data: &[u8]) -> Result<()> {
    use std::io::Write;
    let path = blob_path(dir, sha);
    if path.exists() { return Ok(()); }
    std::fs::create_dir_all(path.parent().unwrap())?;
    let tmp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(data)?;
    f.sync_all()?;
    std::fs::rename(tmp, path)?;
    Ok(())
}

/// 每张凭证都必须存在、未被改动并且打得开。
fn check_evidence(a: &App, p: &Payment) -> Result<()> {
    for e in &p.evidence {
        let ok = std::fs::read(blob_path(&a.cfg.evidence_dir(), &e.sha256)).is_ok_and(|b| auth::hex(&Sha256::digest(&b)) == e.sha256 && evidence::verify(&b).is_ok());
        if !ok { return bad(format!("“{}”里有图片打不开，请退回并让申请人重新上传", e.kind.label())); }
    }
    Ok(())
}

async fn put_evidence(State(a): State<Shared>, h: HeaderMap, Path((pid, kind, id)): Path<(String, String, String)>, body: Bytes) -> Res<Json<Payment>> {
    blocking(move || {
        let me = user(&a, &bearer(&h))?;
        let Ok(kind) = kind.parse::<EvidenceKind>() else { return bad("凭证类型不正确") };
        if uuid::Uuid::parse_str(&id).is_err() { return bad("凭证 ID 不正确"); }
        if let Err(e) = evidence::verify(&body) { return bad(format!("凭证无法使用：{e}")); }
        let mut c = a.db();
        let tx = c.transaction()?;
        let Some(p) = db::payment(&tx, &pid)?.filter(|p| p.owner_id == me.id) else { return fail(StatusCode::NOT_FOUND, "找不到这笔申请") };
        if p.evidence.iter().any(|e| e.id == id) { return Ok(Json(p)); } // 重试
        if !p.status.owner_can_edit() { return bad(format!("“{}”状态下不能更改凭证", p.status.label())); }
        if p.evidence.iter().filter(|e| e.kind == kind).count() >= 6 { return bad("每类凭证最多 6 张"); }
        let sha = auth::hex(&Sha256::digest(&body));
        let used: i64 = tx.query_row("SELECT coalesce(sum(e.size),0) FROM evidence e JOIN payments p ON p.id=e.payment_id WHERE p.owner_id=?1", [me.id], |r| r.get(0))?;
        a.limits.upload_bytes(&a, me.id, used as u64, body.len() as u64)?;
        write_blob(&a.cfg.evidence_dir(), &sha, &body)?;
        tx.execute("INSERT INTO evidence VALUES(?1,?2,?3,?4,?5,?6)", params![id, pid, kind.code(), sha, body.len(), db::now_str()])?;
        touch(&tx, &pid)?;
        let p = db::payment(&tx, &pid)?.context("保存后丢失")?;
        tx.commit()?;
        Ok(Json(p))
    }).await
}

fn touch(c: &rusqlite::Connection, pid: &str) -> Result<()> {
    let rev = db::bump(c, "rev")?;
    c.execute("UPDATE payments SET rev=?1,updated_at=?2 WHERE id=?3", params![rev, db::now_str(), pid])?;
    Ok(())
}

async fn delete_evidence(State(a): State<Shared>, h: HeaderMap, Path(id): Path<String>) -> Res<Json<Option<Payment>>> {
    blocking(move || {
        let me = user(&a, &bearer(&h))?;
        let mut c = a.db();
        let tx = c.transaction()?;
        let pid: Option<String> = tx.query_row("SELECT payment_id FROM evidence WHERE id=?1", [&id], |r| r.get(0)).optional()?;
        let Some(pid) = pid else { return Ok(Json(None)) };
        let Some(p) = db::payment(&tx, &pid)?.filter(|p| p.owner_id == me.id) else { return fail(StatusCode::NOT_FOUND, "找不到凭证") };
        if !p.status.owner_can_edit() { return bad(format!("“{}”状态下不能更改凭证", p.status.label())); }
        // 图片文件保留在磁盘上，旧备份仍可能引用它。
        tx.execute("DELETE FROM evidence WHERE id=?1", [&id])?;
        touch(&tx, &pid)?;
        let p = db::payment(&tx, &pid)?;
        tx.commit()?;
        Ok(Json(p))
    }).await
}

async fn get_evidence(State(a): State<Shared>, h: HeaderMap, Path(id): Path<String>) -> Res<Response> {
    let data = blocking(move || {
        let me = user(&a, &bearer(&h))?;
        let sha: Option<String> = a.db().query_row(
            "SELECT e.sha256 FROM evidence e JOIN payments p ON p.id=e.payment_id WHERE e.id=?1 AND (p.owner_id=?2 OR (?3 AND p.status<>'draft'))",
            params![id, me.id, me.is_finance], |r| r.get(0)).optional()?;
        let Some(sha) = sha else { return fail(StatusCode::NOT_FOUND, "找不到凭证") };
        Ok(std::fs::read(blob_path(&a.cfg.evidence_dir(), &sha))?)
    }).await?;
    Ok(([(header::CONTENT_TYPE, "image/jpeg")], data).into_response())
}

#[derive(Deserialize)]
struct FxQuery { date: chrono::NaiveDate, currency: Currency }

async fn get_fx(State(a): State<Shared>, h: HeaderMap, Query(q): Query<FxQuery>) -> Res<Json<RateInfo>> {
    blocking(move || { user(&a, &bearer(&h))?; Ok(Json(fx::resolve(&a, q.date, q.currency)?)) }).await
}

/// 终审前需要财务决定的汇率；不需要时为 null。
async fn rate_check(State(a): State<Shared>, h: HeaderMap, Path(id): Path<String>) -> Res<Json<Option<RateCheck>>> {
    blocking(move || {
        if !user(&a, &bearer(&h))?.is_finance { return fail(StatusCode::FORBIDDEN, "需要财务权限"); }
        let Some(p) = db::payment(&a.db(), &id)?.filter(|p| p.status != Status::Draft) else { return fail(StatusCode::NOT_FOUND, "找不到这笔申请") };
        Ok(Json(fx::check(&a, &p)))
    }).await
}

fn member_list(c: &rusqlite::Connection, me: &User) -> Result<Members> {
    let mut st = c.prepare(&format!("SELECT {},disabled FROM users ORDER BY disabled,name", db::USER_COLS))?;
    let list = st.query_map([], |r| Ok(Member { user: db::user_row(r)?, disabled: r.get("disabled")? }))?.collect::<Result<_, _>>()?;
    Ok(Members { list, needs_code: totp::enabled(c, me.id)? })
}
fn sysadmin(a: &App, h: &HeaderMap) -> Result<User> {
    let me = user(a, &bearer(h))?;
    if me.is_sysadmin { Ok(me) } else { fail(StatusCode::FORBIDDEN, "需要系统管理员权限") }
}
async fn members(State(a): State<Shared>, h: HeaderMap) -> Res<Json<Members>> {
    blocking(move || { let me = sysadmin(&a, &h)?; Ok(Json(member_list(&a.db(), &me)?)) }).await
}

/// 对外开放的只有“改身份”这一项。增删成员、停用、重置登录仍只能在服务器本机的控制台做。
async fn put_roles(State(a): State<Shared>, h: HeaderMap, Json(r): Json<SetRoles>) -> Res<Json<Members>> {
    blocking(move || {
        let me = sysadmin(&a, &h)?;
        if r.changes.is_empty() || r.changes.len() > 500 { return bad("没有要保存的修改"); }
        let mut c = a.db();
        let tx = c.transaction()?;
        // 客户端会话长达 30 天；开启了两步验证的，光有电脑或令牌不足以改权限。
        if totp::enabled(&tx, me.id)? {
            if r.code.trim().is_empty() { return bad("请输入两步验证的动态码"); }
            a.limits.second_factor(me.id)?;
            if totp::verify(&tx, me.id, &r.code, chrono::Utc::now().timestamp())?.is_none() { return bad("动态码不正确或已用过，请等下一个动态码"); }
        }
        for x in &r.changes {
            let Some(m) = member_list(&tx, &me)?.list.into_iter().find(|m| m.user.id == x.id) else { return bad("找不到这位成员") };
            if m.disabled { return bad(format!("{} 已停用，不能修改权限", m.user.name)); }
            if m.user.roles() != x.was { return fail(StatusCode::CONFLICT, format!("{} 的权限刚刚被别人改过，请核对后重试", m.user.name)); }
            if x.id == me.id && !x.now.sysadmin { return bad("不能取消自己的系统管理员权限"); }
            tx.execute("UPDATE users SET is_finance=?1,is_admin=?2,is_sysadmin=?3 WHERE id=?4", params![x.now.finance, x.now.admin, x.now.sysadmin, x.id])?;
            let show = |r: Roles| if r == Roles::default() { "队员".into() } else { r.labels().join("、") };
            db::audit(&tx, &me.email, &format!("在客户端修改 {} 的权限：{} → {}", m.user.email, show(x.was), show(x.now)))?;
        }
        db::bump(&tx, "rev")?; // 触发一次备份
        let out = member_list(&tx, &me)?;
        tx.commit()?;
        Ok(Json(out))
    }).await
}

async fn put_budget(State(a): State<Shared>, h: HeaderMap, Json(mut b): Json<Budget>) -> Res<Json<Budget>> {
    blocking(move || {
        let me = user(&a, &bearer(&h))?;
        if !me.is_finance { return fail(StatusCode::FORBIDDEN, "需要财务权限"); }
        if b.total <= Decimal::ZERO || b.total > Decimal::from(1_000_000_000) { return bad("预算金额不正确"); }
        b.total = round2(b.total);
        b.updated_by = me.name.clone();
        b.updated_at = db::now_str();
        let mut c = a.db();
        let tx = c.transaction()?;
        let old = db::budget(&tx)?.map_or("未设置".into(), |o| format!("HK${}（{} 起）", money(o.total), o.since));
        db::set_budget(&tx, &b)?;
        db::audit(&tx, &me.email, &format!("总预算 {old} → HK${}（{} 起）", money(b.total), b.since))?;
        tx.commit()?;
        Ok(Json(b))
    }).await
}

async fn put_fx(State(a): State<Shared>, h: HeaderMap, Json(m): Json<ManualRate>) -> Res<Json<usize>> {
    blocking(move || {
        let me = user(&a, &bearer(&h))?;
        if !me.is_finance { return fail(StatusCode::FORBIDDEN, "需要财务权限"); }
        if m.rate <= Decimal::ZERO || m.rate > Decimal::from(100) || m.currency == Currency::Hkd || m.date > db::today() { return bad("汇率或日期不正确"); }
        if m.note.trim().is_empty() { return bad("请填写汇率来源"); }
        let mut c = a.db();
        let tx = c.transaction()?;
        let n = fx::store(&tx, m.date, m.currency, m.rate, RateSource::Manual, &format!("{} 录入：{}", me.name, m.note.trim()))?;
        db::audit(&tx, &me.email, &format!("补录汇率 {} {} = {}，更新 {n} 笔", m.date, m.currency.code(), m.rate))?;
        tx.commit()?;
        Ok(Json(n))
    }).await
}
