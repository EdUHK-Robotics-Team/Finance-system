//! 管理功能：管理员和系统管理员在客户端的“团队设定”里使用。
//! 查看只需身份；任何改动和导出都要先开启两步验证，并用动态码解锁。
use crate::api::{bad, bearer, blocking, fail, user, Fail, Res, Shared};
use crate::{auth, backup, db, fx, totp, App};
use anyhow::Result;
use axum::{body::Body, extract::State, http::{header, HeaderMap, StatusCode}, response::{IntoResponse, Response}, routing::{get, post}, Json, Router};
use finance_core::*;
use rusqlite::{params, Connection};

pub fn router() -> Router<Shared> {
    Router::new()
        .route("/api/admin", get(info).post(act))
        .route("/api/admin/unlock", post(unlock))
        .route("/api/2fa", post(two_factor))
        .route("/api/members", get(members).put(put_roles))
}
/// 数据多时打包可能超过一分钟，不受普通请求的时限约束。
pub fn slow() -> Router<Shared> { Router::new().route("/api/admin/export", post(export)) }

fn manager(a: &App, h: &HeaderMap) -> Result<User> {
    let me = user(a, &bearer(h))?;
    if me.is_manager() { Ok(me) } else { fail(StatusCode::FORBIDDEN, "需要管理员权限") }
}

/// 核对动态码或恢复码。只凭一台已登录的电脑不够。
fn confirm(a: &App, c: &Connection, me: &User, code: &str) -> Result<()> {
    if code.trim().is_empty() { return bad("请输入两步验证的动态码"); }
    a.limits.second_factor(me.id)?;
    match totp::verify(c, me.id, code, chrono::Utc::now().timestamp())? {
        None => {
            db::audit(c, &me.email, "两步验证失败")?;
            bad("动态码不正确或已用过，请等下一个动态码")
        }
        Some(totp::Used::Code) => Ok(()),
        Some(totp::Used::Recovery) => db::audit(c, &me.email, &format!("使用了一个恢复码，剩余 {} 个", totp::codes_left(c, me.id)?)),
    }
}
/// 同一个动态码只能用一次，每步都要输的话，连续操作就得反复等，所以解锁一小段时间。
fn gate(a: &App, h: &HeaderMap, me: &User, code: &str) -> Result<()> {
    let c = a.db();
    if !totp::enabled(&c, me.id)? { return fail(StatusCode::FORBIDDEN, "请先开启两步验证，再使用管理功能"); }
    let key = auth::hash(&bearer(h));
    if a.limits.unlocked(&key) > 0 { return Ok(()); }
    confirm(a, &c, me, code)?;
    a.limits.unlock(key);
    Ok(())
}

async fn info(State(a): State<Shared>, h: HeaderMap) -> Res<Json<AdminInfo>> {
    blocking(move || { let me = manager(&a, &h)?; Ok(Json(collect(&a, &h, &me)?)) }).await
}
fn collect(a: &App, h: &HeaderMap, me: &User) -> Result<AdminInfo> {
    let rate = fx::resolve(a, db::today(), Currency::Cny)?;
    let fx = match fx::alert(a, &rate) {
        Some(text) => Health { ok: false, text },
        None => Health { ok: true, text: format!("1 RMB = {} HKD，{}", rate.rate.unwrap_or_default(), rate.note) },
    };
    let list = backup::list(&a.cfg);
    let backup = match (backup::health(a).error.clone(), list.first()) {
        (Some(e), _) => Health { ok: false, text: format!("备份失败：{e}") },
        (None, Some((n, _))) => Health { ok: true, text: format!("最近一份 {}，共 {} 份", backup::taken(n).map_or(n.clone(), |t| t.format("%Y-%m-%d %H:%M").to_string()), list.len()) },
        _ => Health { ok: false, text: "还没有备份".into() },
    };
    let c = a.db();
    let mut st = c.prepare("SELECT at,actor,text FROM audit ORDER BY id DESC LIMIT 60")?;
    let audit = st.query_map([], |r| Ok(AuditEntry { at: r.get(0)?, actor: r.get(1)?, text: r.get(2)? }))?.collect::<Result<_, _>>()?;
    let categories = db::categories(&c)?.into_iter().map(|category| {
        let count = c.query_row("SELECT count(*) FROM payments WHERE category=?1 AND seq IS NOT NULL", [&category.id], |r| r.get(0))?;
        Ok(CategoryUse { category, count })
    }).collect::<Result<_>>()?;
    Ok(AdminInfo {
        two_factor: totp::enabled(&c, me.id)?, codes_left: totp::codes_left(&c, me.id)?, unlocked: a.limits.unlocked(&auth::hash(&bearer(h))),
        members: member_list(&c)?, categories, backup, fx, audit,
    })
}

async fn unlock(State(a): State<Shared>, h: HeaderMap, Json(r): Json<CodeRequest>) -> Res<Json<AdminInfo>> {
    blocking(move || {
        let me = manager(&a, &h)?;
        gate(&a, &h, &me, &r.code)?;
        Ok(Json(collect(&a, &h, &me)?))
    }).await
}

async fn act(State(a): State<Shared>, h: HeaderMap, Json(op): Json<AdminOp>) -> Res<Json<AdminInfo>> {
    blocking(move || {
        let me = manager(&a, &h)?;
        gate(&a, &h, &me, "")?;
        match op {
            AdminOp::Backup => {
                if let Err(e) = backup::run(&a.cfg, backup::Kind::Hourly) { return fail(StatusCode::INTERNAL_SERVER_ERROR, format!("备份失败：{e:#}")); }
                backup::succeeded(&a);
            }
            AdminOp::RefreshRate => if let Err(e) = fx::refresh(&a) { return fail(StatusCode::BAD_GATEWAY, format!("汇率更新失败：{e:#}")); },
            op => {
                let mut c = a.db();
                let tx = c.transaction()?;
                perform(&tx, &me, op)?;
                tx.commit()?;
            }
        }
        Ok(Json(collect(&a, &h, &me)?))
    }).await
}

/// 让操作者看到具体哪里不对；数据库内部错误仍只写日志。
fn said<T>(r: Result<T>) -> Result<T> {
    r.or_else(|e| if e.is::<rusqlite::Error>() || e.is::<Fail>() { Err(e) } else { bad(e.to_string()) })
}
fn member_list(c: &Connection) -> Result<Vec<Member>> {
    let mut st = c.prepare(&format!("SELECT {},disabled,google_sub IS NOT NULL AS bound FROM users ORDER BY disabled,name", db::USER_COLS))?;
    let v = st.query_map([], |r| Ok(Member { user: db::user_row(r)?, disabled: r.get("disabled")?, bound: r.get("bound")? }))?.collect::<Result<_, _>>()?;
    Ok(v)
}
fn find(c: &Connection, id: i64) -> Result<Member> {
    member_list(c)?.into_iter().find(|m| m.user.id == id).map_or_else(|| bad("找不到这位成员"), Ok)
}

fn perform(tx: &Connection, me: &User, op: AdminOp) -> Result<()> {
    // 管理员若能停用系统管理员或重置他们的登录，就等于绕过了“只有系统管理员能改身份”。
    let above = |m: &Member| m.user.is_sysadmin && !me.is_sysadmin;
    match op {
        AdminOp::AddMembers { lines } => {
            let mut emails = vec![];
            for line in lines.lines().map(str::trim).filter(|l| !l.is_empty()) {
                let v: Vec<&str> = line.split([',', '，', '\t']).map(str::trim).collect();
                let at = |i: usize| v.get(i).copied().unwrap_or("");
                if v.len() > 3 { return bad(format!("这一行多了内容：{line}。身份请在添加后由系统管理员勾选")); }
                if at(1).chars().count() > 60 { return bad("姓名过长"); }
                match db::add_user(tx, at(0), at(1), at(2), false, false) {
                    Ok(u) => emails.push(u.email),
                    Err(e) if e.is::<rusqlite::Error>() => return Err(e),
                    Err(e) => return bad(format!("{e}（{line}）")),
                }
            }
            if emails.is_empty() { return bad("请填写要添加的成员"); }
            db::audit(tx, &me.email, &format!("添加成员：{}", emails.join("、")))?;
        }
        AdminOp::SaveMember { id, was, now } => {
            let m = find(tx, id)?;
            if m.edit() != was { return fail(StatusCode::CONFLICT, "这位成员的资料刚刚被别人改过，请核对后重试"); }
            let (name, abbr) = (now.name.trim(), said(db::check_abbr(&now.abbr))?);
            if name.is_empty() || name.chars().count() > 60 { return bad("请填写姓名，最多 60 个字"); }
            if now.disabled != was.disabled {
                if id == me.id { return bad("不能停用自己"); }
                if above(&m) { return fail(StatusCode::FORBIDDEN, "只有系统管理员能停用或恢复系统管理员"); }
            }
            if member_list(tx)?.iter().any(|x| x.user.id != id && x.user.abbr.eq_ignore_ascii_case(&abbr)) { return bad(format!("缩写 {abbr} 已被使用")); }
            tx.execute("UPDATE users SET name=?1,abbr=?2,disabled=?3 WHERE id=?4", params![name, abbr, now.disabled, id])?;
            // 只靠 disabled 标记的话，重新启用后旧登录会复活。
            if now.disabled { tx.execute("DELETE FROM sessions WHERE user_id=?1", [id])?; }
            // 姓名和缩写出现在编号里，让客户端重新拉取。
            tx.execute("UPDATE payments SET rev=?1 WHERE owner_id=?2", params![db::bump(tx, "rev")?, id])?;
            db::audit(tx, &me.email, &format!("更新成员 {}：{name} {abbr}{}", m.user.email, if now.disabled { "，停用" } else if was.disabled { "，恢复" } else { "" }))?;
        }
        AdminOp::ResetLogin { id } => {
            let m = find(tx, id)?;
            if id == me.id { return bad("不能重置自己的登录"); }
            if above(&m) { return fail(StatusCode::FORBIDDEN, "只有系统管理员能重置系统管理员的登录"); }
            tx.execute("UPDATE users SET google_sub=NULL WHERE id=?1", [id])?;
            tx.execute("DELETE FROM sessions WHERE user_id=?1", [id])?;
            db::audit(tx, &me.email, &format!("重置登录：{}", m.user.email))?;
        }
        AdminOp::SetRoles { changes } => set_roles(tx, me, &changes)?,
        AdminOp::AddCategory { name } => {
            if db::categories(tx)?.iter().any(|k| k.name == name.trim()) { return bad(format!("已经有“{}”了", name.trim())); }
            said(db::add_category(tx, &name))?;
            db::audit(tx, &me.email, &format!("添加报销领域：{}", name.trim()))?;
        }
        AdminOp::SaveCategory { was, now } => {
            let all = db::categories(tx)?;
            if !all.contains(&was) || was.id != now.id { return fail(StatusCode::CONFLICT, "这个领域刚刚被别人改过，请核对后重试"); }
            let name = said(db::check_category_name(&now.name))?;
            if all.iter().any(|k| k.id != now.id && k.name == name) { return bad(format!("已经有“{name}”了")); }
            tx.execute("UPDATE categories SET name=?1,archived=?2 WHERE id=?3", params![name, now.archived, now.id])?;
            db::audit(tx, &me.email, &format!("更新报销领域：{} → {name}{}", was.name, if now.archived { "，停用" } else { "" }))?;
        }
        AdminOp::Backup | AdminOp::RefreshRate => {}
    }
    db::bump(tx, "rev")?; // 触发一次备份
    Ok(())
}

fn set_roles(tx: &Connection, me: &User, changes: &[RoleChange]) -> Result<()> {
    if !me.is_sysadmin { return fail(StatusCode::FORBIDDEN, "需要系统管理员权限"); }
    if changes.is_empty() || changes.len() > 500 { return bad("没有要保存的修改"); }
    for x in changes {
        let m = find(tx, x.id)?;
        if m.disabled { return bad(format!("{} 已停用，不能修改权限", m.user.name)); }
        if m.user.roles() != x.was { return fail(StatusCode::CONFLICT, format!("{} 的权限刚刚被别人改过，请核对后重试", m.user.name)); }
        if x.id == me.id && !x.now.sysadmin { return bad("不能取消自己的系统管理员权限"); }
        tx.execute("UPDATE users SET is_finance=?1,is_admin=?2,is_sysadmin=?3 WHERE id=?4", params![x.now.finance, x.now.admin, x.now.sysadmin, x.id])?;
        let show = |r: Roles| if r == Roles::default() { "普通成员".into() } else { r.labels().join("、") };
        db::audit(tx, &me.email, &format!("修改权限：{} {} → {}", m.user.email, show(x.was), show(x.now)))?;
    }
    Ok(())
}

// ---------- 0.3.0-rc.5 的客户端仍用这两个接口改身份 ----------
fn old_list(c: &Connection, me: &User) -> Result<Json<Members>> { Ok(Json(Members { list: member_list(c)?, needs_code: totp::enabled(c, me.id)? })) }
async fn members(State(a): State<Shared>, h: HeaderMap) -> Res<Json<Members>> {
    blocking(move || {
        let me = manager(&a, &h)?;
        if !me.is_sysadmin { return fail(StatusCode::FORBIDDEN, "需要系统管理员权限"); }
        old_list(&a.db(), &me)
    }).await
}
async fn put_roles(State(a): State<Shared>, h: HeaderMap, Json(r): Json<SetRoles>) -> Res<Json<Members>> {
    blocking(move || {
        let me = manager(&a, &h)?;
        if !me.is_sysadmin { return fail(StatusCode::FORBIDDEN, "需要系统管理员权限"); }
        gate(&a, &h, &me, &r.code)?;
        let mut c = a.db();
        let tx = c.transaction()?;
        perform(&tx, &me, AdminOp::SetRoles { changes: r.changes })?;
        let out = old_list(&tx, &me)?;
        tx.commit()?;
        Ok(out)
    }).await
}

/// 密钥和恢复码只在这里的回应里出现一次。
async fn two_factor(State(a): State<Shared>, h: HeaderMap, Json(op): Json<TwoFactorOp>) -> Res<Json<TwoFactorReply>> {
    blocking(move || {
        let me = manager(&a, &h)?;
        let key = auth::hash(&bearer(&h));
        let mut c = a.db();
        // 已解锁也要再核对一次，否则借用电脑的人能换掉验证器。
        if let TwoFactorOp::NewCodes { code } | TwoFactorOp::Disable { code } = &op { confirm(&a, &c, &me, code)?; }
        let tx = c.transaction()?;
        let mut out = TwoFactorReply::default();
        let what = match op {
            TwoFactorOp::Start => {
                out.secret = said(totp::start(&tx, me.id))?;
                out.uri = totp::uri(&me.email, &out.secret);
                tx.commit()?;
                return Ok(Json(out));
            }
            TwoFactorOp::Enable { code } => {
                a.limits.second_factor(me.id)?;
                out.codes = said(totp::enable(&tx, me.id, &code, chrono::Utc::now().timestamp()))?;
                // 开启前在别处登录的会话没有经过两步验证。
                tx.execute("DELETE FROM sessions WHERE user_id=?1 AND token_hash<>?2", params![me.id, key])?;
                "开启两步验证"
            }
            TwoFactorOp::NewCodes { .. } => { out.codes = totp::new_codes(&tx, me.id)?; "重新生成恢复码" }
            TwoFactorOp::Disable { .. } => { totp::disable(&tx, me.id)?; "关闭两步验证" }
        };
        if !out.codes.is_empty() { out.text = totp::recovery_txt(&me.email, &out.codes); }
        db::audit(&tx, &me.email, what)?;
        db::bump(&tx, "rev")?; // 触发一次备份
        tx.commit()?;
        if totp::enabled(&c, me.id)? { a.limits.unlock(key); }
        Ok(Json(out))
    }).await
}

async fn export(State(a): State<Shared>, h: HeaderMap) -> Res<Response> {
    let (file, len) = blocking(move || {
        let me = manager(&a, &h)?;
        gate(&a, &h, &me, "")?;
        let path = a.cfg.data_dir.join(format!("export-{}.zip", uuid::Uuid::new_v4()));
        let r = backup::export(&a.cfg, &path).and_then(|_| Ok(std::fs::File::open(&path)?));
        // Linux 上删除后已打开的句柄仍可读完，不留下含全部数据的临时文件。
        let _ = std::fs::remove_file(&path);
        let file = match r { Ok(f) => f, Err(e) => return fail(StatusCode::INTERNAL_SERVER_ERROR, format!("导出失败：{e:#}")) };
        db::audit(&a.db(), &me.email, "导出全部数据")?;
        let len = file.metadata()?.len();
        Ok((file, len))
    }).await?;
    Ok(([(header::CONTENT_TYPE, "application/zip".to_string()), (header::CONTENT_LENGTH, len.to_string())],
        Body::from_stream(tokio_util::io::ReaderStream::new(tokio::fs::File::from_std(file)))).into_response())
}
