//! 启动真实的服务端进程，走完整业务流程。汇率接口用本地假服务代替。
use finance_core::*;
use serde_json::{json, Value};
use std::{io::{BufRead, BufReader, Read, Write}, net::TcpListener, path::{Path, PathBuf}, process::{Child, Command, Stdio}, sync::{Arc, Mutex}, time::Duration};

const BIN: &str = env!("CARGO_BIN_EXE_finance-server");

const ADMIN: &str = "admin@example.edu";

// 本机可用指定邮箱验证名单；CI 和其他开发者不需要个人资料。
fn test_emails() -> [String; 3] {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/accounts.local");
    match std::fs::read_to_string(path) {
        Ok(text) => {
            let mut lines = text.lines().map(str::trim);
            let emails = std::array::from_fn(|_| {
                let value = lines.next().expect("测试名单应依次填写申请人、测试账号和团队邮箱");
                assert!(value.contains('@'), "测试邮箱格式不正确");
                value.to_owned()
            });
            assert!(lines.next().is_none(), "测试名单只需三行");
            emails
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound =>
            ["steven@example.edu", "testing@example.edu", "finance@example.edu"].map(String::from),
        Err(e) => panic!("无法读取本机测试名单：{e}"),
    }
}

struct Server { child: Child, api: String, admin: String, dir: PathBuf, fx_up: Arc<Mutex<bool>>, fx_url: String }
impl Drop for Server { fn drop(&mut self) { let _ = self.child.kill(); let _ = self.child.wait(); } }

fn fake_hsbc(up: Arc<Mutex<bool>>) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", l.local_addr().unwrap());
    std::thread::spawn(move || for s in l.incoming() {
        let mut s = s.unwrap();
        let mut r = BufReader::new(s.try_clone().unwrap());
        let mut line = String::new();
        let _ = r.read_line(&mut line);
        let history = line.contains("/history");
        line.clear();
        while r.read_line(&mut line).unwrap_or(0) > 2 { line.clear(); }
        let at = chrono::Utc::now().with_timezone(&chrono::FixedOffset::east_opt(28800).unwrap()).format("%Y-%m-%d %H:%M:%S +0800").to_string();
        let body = json!({"detailRates":[{"ccy":"CNY","lastUpdateDate":at,"ttSelRt":"1.17390"},{"ccy":"USD","lastUpdateDate":at,"ttSelRt":"7.8671"}]}).to_string();
        let day = |n: i64, r: &str| json!({"dt": format!("{} 23:44:06 +0800", ago(n)), "sellRt": r});
        let body = if history { json!({"ccy":"CNY","detailRateHistory":[day(30, "1.16540"), day(10, "1.18440")]}).to_string() } else { body };
        let code = if *up.lock().unwrap() { "200 OK" } else { "503 Unavailable" };
        let _ = write!(s, "HTTP/1.1 {code}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    });
    url
}

fn cmd(dir: &Path, fx: &str) -> Command {
    let mut c = Command::new(BIN);
    c.env("DATA_DIR", dir.join("data")).env("BACKUP_DIR", dir.join("backups")).env("HSBC_URL", fx).env("HSBC_HISTORY_URL", format!("{fx}/history?ccy="));
    c
}
fn run(dir: &Path, args: &[&str]) -> String {
    let o = cmd(dir, "http://127.0.0.1:1").args(args).output().unwrap();
    assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8(o.stdout).unwrap().trim().into()
}

fn start(dir: PathBuf, fx_up: Arc<Mutex<bool>>, fx_url: String) -> Server { start_with(dir, fx_up, fx_url, &[]) }
fn start_with(dir: PathBuf, fx_up: Arc<Mutex<bool>>, fx_url: String, env: &[(&str, &str)]) -> Server {
    let port = || TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().to_string();
    let (a, b) = (port(), port());
    let child = cmd(&dir, &fx_url).envs(env.iter().copied()).env("LISTEN", &a).env("ADMIN_LISTEN", &b).stdout(Stdio::null()).spawn().unwrap();
    let s = Server { child, api: format!("http://{a}"), admin: format!("http://{b}"), dir, fx_up, fx_url };
    for _ in 0..100 {
        if ureq::get(&format!("{}/healthz", s.api)).call().is_ok() { return s; }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("服务没有启动");
}

fn req(s: &Server, token: &str, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
    let r = ureq::request(method, &format!("{}{path}", s.api)).set("Authorization", &format!("Bearer {token}"));
    let r = match body { Some(b) => r.send_json(b), None => r.call() };
    let r = match r { Ok(r) | Err(ureq::Error::Status(_, r)) => r, Err(e) => panic!("{e}") };
    (r.status(), r.into_json().unwrap_or(Value::Null))
}
fn pay(v: Value) -> Payment { serde_json::from_value(v).unwrap() }
fn act(s: &Server, t: &str, p: &Payment, a: Action, note: &str) -> (u16, Value) {
    req(s, t, "POST", &format!("/api/payments/{}/action", p.id), Some(json!(ActionRequest { action: a, note: note.into(), version: p.version, seen: Some(p.seen()), rate: None })))
}
fn today() -> chrono::NaiveDate { chrono::Utc::now().with_timezone(&chrono::FixedOffset::east_opt(28800).unwrap()).date_naive() }
fn ago(days: i64) -> chrono::NaiveDate { today() - chrono::Duration::days(days) }
fn draft(kind: Kind) -> Payment {
    let mut p = Payment::new(uuid::Uuid::new_v4().to_string(), kind, today());
    let sku = |v: &str, q, u: &str| Sku { specs: vec![Spec { name: "规格".into(), value: v.into() }], qty: q, unit_price: Some(u.parse().unwrap()), url: String::new() };
    p.products = vec![
        Product { title: "螺母".into(), url: "https://item.taobao.com/1".into(), skus: vec![sku("M2", 10, "0.35"), sku("M3", 2, "1")] },
        Product { title: "电机".into(), url: "https://item.taobao.com/2".into(), skus: vec![sku("2006", 1, "199")] }];
    p.delivery_fee = "8".parse().unwrap();
    p
}
fn upload(s: &Server, t: &str, p: &Payment, k: EvidenceKind, bytes: &[u8]) -> (u16, Value) {
    let r = ureq::put(&format!("{}/api/payments/{}/evidence/{}/{}", s.api, p.id, k.code(), uuid::Uuid::new_v4())).set("Authorization", &format!("Bearer {t}")).send_bytes(bytes);
    let r = match r { Ok(r) | Err(ureq::Error::Status(_, r)) => r, Err(e) => panic!("{e}") };
    (r.status(), r.into_json().unwrap_or(Value::Null))
}
/// 真实可打开的图片；n 不同则内容不同。
fn jpg(n: u8) -> Vec<u8> {
    let (w, h) = (64u32, 64u32);
    let mut b = b"BM".to_vec();
    for v in [54 + w * h * 3, 0, 54, 40, w, h, 1 | 24 << 16, 0, w * h * 3, 0, 0, 0, 0] { b.extend(v.to_le_bytes()); }
    for y in 0..h { for x in 0..w { b.extend([(x * 4) as u8, (y * 4) as u8, n.wrapping_mul(40)]); } }
    evidence::compress(&b).unwrap()
}

#[test]
#[allow(clippy::result_large_err)]
fn full_workflow() {
    let [steven_email, testing_email, team_email] = test_emails();
    let dir = std::env::temp_dir().join(format!("finance-e2e-{}", uuid::Uuid::new_v4()));
    let up = Arc::new(Mutex::new(false));
    let fx = fake_hsbc(up.clone());
    run(&dir, &["add-user", &steven_email, "Steven Zhang"]);
    run(&dir, &["add-user", &team_email, "EdUHK Robotics Team", "finance"]);
    run(&dir, &["add-user", &testing_email, "Testing Acc"]);
    run(&dir, &["add-user", ADMIN, "Test Admin", "admin"]);
    let [ste, fin, testing] = [&steven_email, &team_email, &testing_email].map(|email| run(&dir, &["client-token", email]));
    let s = start(dir, up, fx);
    let sync = |t: &str, since: i64| -> SyncResponse { let (c, v) = req(&s, t, "GET", &format!("/api/sync?since={since}"), None); assert_eq!(c, 200, "{v}"); serde_json::from_value(v).unwrap() };

    // 未登录
    assert_eq!(req(&s, "nope", "GET", "/api/sync", None).0, 401);
    // 汇率不可用：所有人都能看到提醒
    let r = sync(&ste, 0);
    assert!(r.fx_alert.unwrap().contains("1.13"));
    let other = sync(&testing, 0);
    assert!(other.fx_alert.is_some());
    assert_eq!(r.me.name, "Steven Zhang");
    assert_eq!(other.me.name, "Testing Acc");
    assert_ne!(r.me.id, other.me.id);
    assert!(!other.me.is_admin && !other.me.is_finance);

    // 报销草稿 → 提交 → 待补凭证，用 Fallback 锁定
    let d = draft(Kind::Reimburse);
    let path = format!("/api/payments/{}", d.id);
    let mut forged = d.clone();
    forged.status = Status::Approved; forged.seq = Some(99); forged.rate = Some("9".parse().unwrap());
    let (c, v) = req(&s, &ste, "PUT", &path, Some(json!(forged)));
    assert_eq!(c, 200, "{v}");
    let p = pay(v);
    assert_eq!((p.status, p.seq, p.rate, p.version), (Status::Draft, None, None, 1), "服务端字段不可伪造");
    assert!(sync(&fin, 0).payments.is_empty(), "草稿对财务不可见");
    assert_eq!(req(&s, &testing, "PUT", &path, Some(json!(p))).0, 403);
    let stale = p.clone();
    let (c, v) = act(&s, &ste, &p, Action::Submit, "");
    assert_eq!(c, 200, "{v}");
    let p = pay(v);
    assert_eq!((p.status, p.seq, p.rate_source), (Status::AwaitingEvidence, Some(1), RateSource::Fallback));
    assert_eq!(p.code().unwrap(), format!("{}-TB-STE-1", today().format("%Y%m%d")));
    assert_eq!(req(&s, &ste, "PUT", &path, Some(json!(stale))).0, 409, "旧版本不能覆盖");
    assert_eq!(req(&s, &ste, "DELETE", &path, None).0, 422);

    // 凭证：缺一不可，旁人不可见
    assert_eq!(upload(&s, &ste, &p, EvidenceKind::Photo, b"GIF89a").0, 422);
    assert_eq!(upload(&s, &testing, &p, EvidenceKind::Photo, &jpg(3)).0, 404);
    assert_eq!(upload(&s, &ste, &p, EvidenceKind::Photo, &[0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3]).0, 422, "只有文件头的假图片");
    assert_eq!(upload(&s, &ste, &p, EvidenceKind::Photo, &jpg(3)[..400]).0, 422, "截断的图片");
    assert_eq!(upload(&s, &ste, &p, EvidenceKind::Delivered, &jpg(1)).0, 200);
    let dup = pay(upload(&s, &ste, &p, EvidenceKind::Payment, &jpg(1)).1);
    assert!(act(&s, &ste, &p, Action::Submit, "").1["error"].as_str().unwrap().contains("同一张图片"));
    assert_eq!(req(&s, &ste, "DELETE", &format!("/api/evidence/{}", dup.evidence[1].id), None).0, 200);
    assert_eq!(upload(&s, &ste, &p, EvidenceKind::Payment, &jpg(2)).0, 200);
    let (c, v) = act(&s, &ste, &p, Action::Submit, "");
    assert_eq!(c, 422);
    assert!(v["error"].as_str().unwrap().contains("实物照片"));
    let p = pay(upload(&s, &ste, &p, EvidenceKind::Photo, &jpg(3)).1);
    let ev = format!("/api/evidence/{}", p.evidence[0].id);
    assert_eq!(req(&s, &testing, "GET", &ev, None).0, 404);
    assert_eq!(req(&s, &fin, "GET", &ev, None).0, 200);
    let p = pay(act(&s, &ste, &p, Action::Submit, "").1);
    assert_eq!(p.status, Status::FinalReview);

    // 补录汇率：尚未通过的 Fallback 申请自动更正，财务手上的旧版本失效
    let old = p.clone();
    let m = json!(ManualRate { date: today(), currency: Currency::Cny, rate: "1.1739".parse().unwrap(), note: "汇丰网页".into() });
    assert_eq!(req(&s, &ste, "PUT", "/api/fx", Some(m.clone())).0, 403);
    assert_eq!(req(&s, &fin, "PUT", "/api/fx", Some(m)).1, json!(1));
    let p = sync(&fin, old.rev).payments.pop().unwrap();
    assert_eq!((p.rate_source, p.total_hkd(p.rate).unwrap().to_string()), (RateSource::Manual, "249.46".into()));
    assert!(sync(&ste, 0).fx_alert.is_none());
    assert_eq!(act(&s, &fin, &old, Action::Approve, "").0, 409);

    // 审批
    assert_eq!(act(&s, &ste, &p, Action::Approve, "").0, 422);
    assert_eq!(act(&s, &testing, &p, Action::Approve, "").0, 404);
    let p = pay(act(&s, &fin, &p, Action::Approve, "").1);
    assert_eq!(p.status, Status::Approved);
    assert_eq!(upload(&s, &ste, &p, EvidenceKind::Photo, &jpg(3)).0, 422, "通过后凭证冻结");
    let p = pay(act(&s, &fin, &p, Action::MarkPaid, "").1);
    assert_eq!(p.status, Status::Paid);

    // 美元没有汇率时不能套用 1.13
    let mut u = draft(Kind::Purchase);
    u.currency = Currency::Usd;
    let u = pay(req(&s, &ste, "PUT", &format!("/api/payments/{}", u.id), Some(json!(u))).1);
    let (c, v) = act(&s, &ste, &u, Action::Submit, "");
    assert_eq!(c, 422, "{v}");
    *s.fx_up.lock().unwrap() = true;

    // 采购：批准后才进入待补凭证
    let d2 = draft(Kind::Purchase);
    let q = pay(req(&s, &ste, "PUT", &format!("/api/payments/{}", d2.id), Some(json!(d2))).1);
    let q = pay(act(&s, &ste, &q, Action::Submit, "").1);
    assert_eq!((q.status, q.seq), (Status::Submitted, Some(2)));
    assert_eq!(act(&s, &fin, &q, Action::Return, "").0, 422, "退回必须写原因");
    let q = pay(act(&s, &fin, &q, Action::Approve, "").1);
    assert!(q.status == Status::AwaitingEvidence && q.purchase_approved && q.approved_hkd.is_some());

    // 财务成员可以审核自己的申请：采购批准、终审、标记报销
    let d3 = draft(Kind::Purchase);
    let o = pay(req(&s, &fin, "PUT", &format!("/api/payments/{}", d3.id), Some(json!(d3))).1);
    let o = pay(act(&s, &fin, &o, Action::Submit, "").1);
    let o = pay(act(&s, &fin, &o, Action::Approve, "").1);
    assert_eq!(o.status, Status::AwaitingEvidence);
    for (k, b) in EvidenceKind::ALL.iter().zip([4, 5, 6]) { assert_eq!(upload(&s, &fin, &o, *k, &jpg(b)).0, 200); }
    let o = pay(act(&s, &fin, &o, Action::Submit, "").1);
    let o = pay(act(&s, &fin, &o, Action::Approve, "").1);
    assert_eq!(o.status, Status::Approved);
    assert_eq!(pay(act(&s, &fin, &o, Action::MarkPaid, "").1).status, Status::Paid);

    // 预算：只有财务能设置和看到
    let b = json!({"total": "20000", "since": today()});
    assert_eq!(req(&s, &ste, "PUT", "/api/budget", Some(b.clone())).0, 403);
    assert_eq!(req(&s, &fin, "PUT", "/api/budget", Some(json!({"total": "-1", "since": today()}))).0, 422);
    assert_eq!(req(&s, &fin, "PUT", "/api/budget", Some(b)).0, 200);
    assert!(sync(&ste, 0).budget.is_none());
    let r = sync(&fin, 0);
    assert_eq!(r.budget.unwrap().total, "20000".parse().unwrap());
    let sum = budget_summary(None, &r.payments);
    assert!(sum.paid > "0".parse().unwrap() && sum.pending_count == 1, "{sum:?}");

    // 领域：默认三个；财务可更正已报销的申请，旧客户端保存时不会清掉
    let cats = sync(&ste, 0).categories;
    assert_eq!(cats.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["mech", "elec", "daily"]);
    let cat = |t: &str, p: &Payment, c: &str| req(&s, t, "PUT", &format!("/api/payments/{}/category", p.id), Some(json!({"category": c, "version": p.version})));
    assert_eq!(cat(&ste, &p, "mech").0, 403);
    assert_eq!(cat(&fin, &p, "nope").0, 422);
    let tagged = pay(cat(&fin, &p, "mech").1);
    assert_eq!((tagged.category.as_deref(), tagged.status, tagged.code(), tagged.total_hkd(tagged.rate)), (Some("mech"), Status::Paid, p.code(), p.total_hkd(p.rate)));
    assert_eq!(cat(&fin, &p, "elec").0, 409, "旧版本不能覆盖");
    let mut x = draft(Kind::Reimburse);
    x.category = Some("nope".into());
    let path = format!("/api/payments/{}", x.id);
    assert_eq!(req(&s, &ste, "PUT", &path, Some(json!(x))).0, 422);
    x.category = Some("elec".into());
    let x = pay(req(&s, &ste, "PUT", &path, Some(json!(x))).1);
    assert_eq!(cat(&fin, &x, "mech").0, 404, "草稿对财务不可见");
    let mut v = json!(x);
    v.as_object_mut().unwrap().remove("category");
    let x = pay(req(&s, &ste, "PUT", &path, Some(v)).1);
    assert_eq!(x.category.as_deref(), Some("elec"));
    assert_eq!(req(&s, &ste, "DELETE", &path, None).0, 200);

    // 别人不能用相同的 ID 覆盖已有申请
    let mut clash = draft(Kind::Reimburse);
    clash.id = p.id.clone();
    assert_eq!(req(&s, &testing, "PUT", &format!("/api/payments/{}", p.id), Some(json!(clash))).0, 403);

    // 每次上传后自动备份，且只保留最近 2 份上传备份
    let uploads = || -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(s.dir.join("backups")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).filter(|n| n.ends_with("-upload.db")).collect();
        v.sort();
        v
    };
    for _ in 0..3 {
        let last = uploads().pop();
        let x = draft(Kind::Reimburse);
        assert_eq!(req(&s, &testing, "PUT", &format!("/api/payments/{}", x.id), Some(json!(x))).0, 200);
        let mut saved = false;
        for _ in 0..100 {
            std::thread::sleep(Duration::from_millis(100));
            if let Some(n) = uploads().pop().filter(|n| Some(n) != last.as_ref()) {
                let c = rusqlite::Connection::open(s.dir.join("backups").join(n)).unwrap();
                saved = c.query_row("SELECT count(*) FROM payments WHERE id=?1", [&x.id], |r| r.get::<_, i64>(0)).unwrap() == 1;
                if saved { break; }
            }
        }
        assert!(saved, "上传后没有及时备份");
    }
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(uploads().len(), 2);

    // 财务只能批准自己看到的那一份内容
    let d4 = draft(Kind::Reimburse);
    let o = pay(req(&s, &ste, "PUT", &format!("/api/payments/{}", d4.id), Some(json!(d4))).1);
    for (k, b) in EvidenceKind::ALL.iter().zip([1, 2, 3]) { assert_eq!(upload(&s, &ste, &o, *k, &jpg(b)).0, 200); }
    let old = pay(act(&s, &ste, &o, Action::Submit, "").1);
    assert_eq!(old.status, Status::FinalReview);
    let o = pay(act(&s, &ste, &old, Action::Withdraw, "").1);
    let extra = pay(upload(&s, &ste, &o, EvidenceKind::Photo, &jpg(5)).1);
    let new = pay(act(&s, &ste, &extra, Action::Submit, "").1);
    assert_eq!(act(&s, &fin, &old, Action::Approve, "").0, 409, "撤回重交后，旧页面的批准无效");
    // 即使版本号相同，凭证不同也必须拒绝
    let mut stale = new.clone();
    stale.evidence.pop();
    assert_eq!(act(&s, &fin, &stale, Action::Approve, "").0, 409);
    let (c, v) = req(&s, &fin, "POST", &format!("/api/payments/{}/action", new.id), Some(json!({"action": "approve", "note": "", "version": new.version})));
    assert_eq!(c, 422, "{v}");
    // 凭证文件损坏时不能通过终审
    let sha = &new.evidence[0].sha256;
    let file = s.dir.join("data/evidence").join(&sha[..2]).join(sha);
    let good = std::fs::read(&file).unwrap();
    std::fs::write(&file, &good[..good.len() / 2]).unwrap();
    assert_eq!(act(&s, &fin, &new, Action::Approve, "").0, 422);
    std::fs::write(&file, good).unwrap();
    let done = pay(act(&s, &fin, &new, Action::Approve, "").1);
    assert_eq!(done.status, Status::Approved);
    assert_eq!(act(&s, &fin, &new, Action::MarkPaid, "").0, 409);

    // 管理控制台
    let jar = run(&s.dir, &["admin-token", ADMIN]);
    let agent = ureq::AgentBuilder::new().redirects(0).build();
    let login = |origin: &str, tok: &str| agent.post(&format!("{}/login", s.admin)).set("Origin", origin).send_form(&[("token", tok)]);
    assert_eq!(login("http://evil.example", &jar).unwrap_err().into_response().unwrap().status(), 403);
    let r = login(&s.admin, &jar).unwrap();
    let cookie = r.header("set-cookie").unwrap().split(';').next().unwrap().to_string();
    assert!(login(&s.admin, &jar).is_err(), "口令只能用一次");
    let home = agent.get(&format!("{}/", s.admin)).call().unwrap().into_string().unwrap();
    assert!(!home.contains(&steven_email));
    let home = agent.get(&format!("{}/", s.admin)).set("Cookie", &cookie).call().unwrap().into_string().unwrap();
    assert!(home.contains(&steven_email));
    let r = agent.post(&format!("{}/do", s.admin)).set("Origin", &s.admin).set("Cookie", &cookie).send_form(&[("do", "import"), ("csv", "new@example.edu,Stella Zhou\n")]).unwrap();
    assert_eq!(r.status(), 303);
    assert!(agent.get(&format!("{}/", s.admin)).set("Cookie", &cookie).call().unwrap().into_string().unwrap().contains("value=\"STZ\""));
    // 改缩写：已有编号一起改用新缩写，序号不变
    let (id, old) = (sync(&ste, 0).me.id.to_string(), done.code().unwrap());
    assert_eq!(agent.post(&format!("{}/do", s.admin)).set("Origin", &s.admin).set("Cookie", &cookie).send_form(&[("do", "save"), ("id", &id), ("name", "Steven Zhang"), ("abbr", "SZG")]).unwrap().status(), 303);
    let r = sync(&ste, done.rev);
    assert_eq!(r.payments.iter().find(|p| p.id == done.id).unwrap().code().unwrap(), old.replace("-STE-", "-SZG-"));

    // 领域：添加、改名、停用；重名和空名称不生效
    let form = |f: &[(&str, &str)]| assert_eq!(agent.post(&format!("{}/do", s.admin)).set("Origin", &s.admin).set("Cookie", &cookie).send_form(f).unwrap().status(), 303);
    form(&[("do", "add-category"), ("name", "比赛 <差旅>")]);
    form(&[("do", "add-category"), ("name", "日常材料")]);
    form(&[("do", "add-category"), ("name", " ")]);
    form(&[("do", "category"), ("id", "mech"), ("name", "机械"), ("archived", "on")]);
    form(&[("do", "category"), ("id", "elec"), ("name", "日常材料")]);
    let cats: Vec<_> = sync(&ste, 0).categories.into_iter().map(|c| (c.name, c.archived)).collect();
    assert_eq!(cats, [("机械".into(), true), ("Elec & Software 相关".into(), false), ("日常材料".into(), false), ("比赛 <差旅>".to_string(), false)]);
    let home = agent.get(&format!("{}/", s.admin)).set("Cookie", &cookie).call().unwrap().into_string().unwrap();
    assert!(home.contains("比赛 &lt;差旅&gt;") && !home.contains("<差旅>"));
    let mut zip = vec![];
    agent.post(&format!("{}/export", s.admin)).set("Origin", &s.admin).set("Cookie", &cookie).call().unwrap().into_reader().read_to_end(&mut zip).unwrap();
    let file = s.dir.join("export.zip");
    std::fs::write(&file, zip).unwrap();

    // 恢复：从导出包重建到全新目录，再从备份目录重建
    let before = sync(&ste, 0);
    let db = run(&s.dir, &["backup"]);
    let blocked = cmd(&s.dir, "x").args(["restore", file.to_str().unwrap()]).output().unwrap();
    assert!(!blocked.status.success(), "运行中不允许恢复");
    let (up, url) = (s.fx_up.clone(), s.fx_url.clone());
    for (i, src) in [file.to_str().unwrap(), db.as_str()].into_iter().enumerate() {
        let d = s.dir.join(format!("restored{i}"));
        run(&d, &["restore", src]);
        let t = run(&d, &["client-token", &steven_email]);
        let s2 = start(d, up.clone(), url.clone());
        let after: SyncResponse = serde_json::from_value(req(&s2, &t, "GET", "/api/sync", None).1).unwrap();
        assert_eq!(after.payments, before.payments);
        assert_ne!(after.epoch, before.epoch);
        assert_eq!(req(&s2, &t, "GET", &ev, None).0, 200);
    }
    let dir = s.dir.clone();
    drop(s);
    run(&dir, &["restore", file.to_str().unwrap()]);
    std::fs::remove_dir_all(dir).unwrap();
}

/// 与验证器相同的算法，用来扮演手机。
fn phone(secret: &str, step: i64) -> String {
    use hmac::{Hmac, KeyInit, Mac};
    let (mut key, mut acc, mut bits) = (vec![], 0u32, 0);
    for c in secret.chars() {
        acc = acc << 5 | "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567".find(c).unwrap() as u32;
        bits += 5;
        if bits >= 8 { bits -= 8; key.push((acc >> bits) as u8); acc &= (1 << bits) - 1; }
    }
    let mut m = Hmac::<sha1::Sha1>::new_from_slice(&key).unwrap();
    m.update(&step.to_be_bytes());
    let h = m.finalize().into_bytes();
    let o = (h[19] & 15) as usize;
    format!("{:06}", (u32::from_be_bytes([h[o], h[o + 1], h[o + 2], h[o + 3]]) & 0x7fff_ffff) % 1_000_000)
}

#[test]
#[allow(clippy::result_large_err)]
fn console_two_step_login() {
    let dir = std::env::temp_dir().join(format!("finance-e2e-{}", uuid::Uuid::new_v4()));
    let fx = fake_hsbc(Arc::new(Mutex::new(true)));
    run(&dir, &["add-user", ADMIN, "Test Admin", "admin"]);
    let s = start(dir.clone(), Arc::new(Mutex::new(true)), fx);
    let agent = ureq::AgentBuilder::new().redirects(0).build();
    // 返回（状态码，跳转地址，cookie，正文）
    let go = |method: &str, path: &str, cookie: &str, form: &[(&str, &str)]| -> (u16, String, String, String) {
        let r = agent.request(method, &format!("{}{path}", s.admin)).set("Origin", &s.admin).set("Cookie", cookie);
        let r = match if method == "GET" { r.call() } else { r.send_form(form) } { Ok(r) | Err(ureq::Error::Status(_, r)) => r, Err(e) => panic!("{e}") };
        let h = |n: &str| r.header(n).unwrap_or("").split(';').next().unwrap().to_string();
        (r.status(), h("location"), h("set-cookie"), r.into_string().unwrap())
    };
    let first = || go("POST", "/login", "", &[("token", &run(&dir, &["admin-token", ADMIN]))]);

    let (_, to, admin, _) = first();
    let (_, _, other, _) = first();
    assert_eq!(to, "/", "没开启时直接进入");
    assert_eq!(go("GET", "/2fa/setup", "", &[]).0, 401);
    assert_eq!(go("POST", "/2fa/do", &admin, &[("do", "start")]).1, "/2fa/setup");
    let html = go("GET", "/2fa/setup", &admin, &[]).3;
    assert!(html.contains("<svg") && html.contains("otpauth://totp/"));
    let secret = html.split("secret=").nth(1).unwrap()[..32].to_string();
    assert!(go("POST", "/2fa/do", &admin, &[("do", "enable"), ("code", "12345")]).1.starts_with("/2fa/setup?msg="));
    assert_eq!(first().1, "/", "没确认之前不能把人锁在外面");
    // 靠近周期边界时，计算和提交可能落在相邻周期，服务端前后各容许一个
    let step = chrono::Utc::now().timestamp() / 30;
    let (c, _, _, html) = go("POST", "/2fa/do", &admin, &[("do", "enable"), ("code", &phone(&secret, step))]);
    assert_eq!(c, 200);
    assert!(html.contains("download=\"finance-recovery-codes.txt\""));
    let codes: Vec<String> = html.split("line-height:1.8\">").nth(1).unwrap().split("</pre>").next().unwrap().lines().map(Into::into).collect();
    assert_eq!(codes.len(), 10);
    assert_eq!(go("GET", "/2fa/setup", &admin, &[]).1, "/", "开启后不再显示密钥");
    assert!(go("GET", "/", &admin, &[]).3.contains(ADMIN));
    assert!(!go("GET", "/", &other, &[]).3.contains(ADMIN), "其他会话要退出");

    // 只过第一步进不去
    let (_, to, half, _) = first();
    assert_eq!(to, "/2fa");
    let stolen = half.replace("admin2fa=", "admin=");
    for c in [&half, &stolen] { assert!(!go("GET", "/", c, &[]).3.contains(ADMIN)); }
    assert_eq!(go("POST", "/export", &stolen, &[]).0, 401);
    assert!(go("POST", "/2fa", &half, &[("code", &phone(&secret, step))]).1.starts_with("/2fa?msg="), "用过的动态码");
    let (_, to, admin, _) = go("POST", "/2fa", &half, &[("code", &phone(&secret, step + 1))]);
    assert_eq!(to, "/");
    assert!(go("GET", "/", &admin, &[]).3.contains(ADMIN));
    assert_eq!(go("POST", "/2fa", &half, &[("code", &codes[0])]).1, "/", "第一步的凭据只能用一次");
    assert!(go("GET", "/", &admin, &[]).3.contains("剩余 <span class=ok>10</span>"));

    // 恢复码
    let half = first().2;
    assert!(go("POST", "/2fa", &half, &[("code", &codes[0])]).2.starts_with("admin="));
    let half = first().2;
    assert!(go("POST", "/2fa", &half, &[("code", &codes[0])]).1.starts_with("/2fa?msg="), "恢复码只能用一次");
    // 关闭要再核对
    assert!(go("POST", "/2fa/do", &admin, &[("do", "off"), ("code", "")]).1.contains("msg="));
    assert_eq!(first().1, "/2fa");
    // 连续猜测会被拦下，连正确的恢复码也要等
    for _ in 0..10 { go("POST", "/2fa", &half, &[("code", "000000")]); }
    assert!(go("POST", "/2fa", &half, &[("code", &codes[1])]).2.is_empty());

    // 手机和恢复码都丢了：在服务器上关闭
    run(&dir, &["reset-2fa", ADMIN]);
    assert_eq!(first().1, "/");
    drop(s);
    std::fs::remove_dir_all(dir).unwrap();
}

/// 停用后旧登录永久失效；卡号在落库前只留后四位。
#[test]
fn disabled_logins_stay_dead_and_cards_are_trimmed() {
    let [_, testing_email, _] = test_emails();
    let dir = std::env::temp_dir().join(format!("finance-e2e-{}", uuid::Uuid::new_v4()));
    let up = Arc::new(Mutex::new(true));
    let fx = fake_hsbc(up.clone());
    run(&dir, &["add-user", &testing_email, "Testing Acc"]);
    run(&dir, &["add-user", ADMIN, "Test Admin", "admin"]);
    let testing = run(&dir, &["client-token", &testing_email]);
    let s = start(dir.clone(), up, fx);

    let mut d = draft(Kind::Reimburse);
    (d.pay_method, d.card_no) = (PayMethod::Card, "0000 1111 2222 3456".into());
    let path = format!("/api/payments/{}", d.id);
    let mut p = pay(req(&s, &testing, "PUT", &path, Some(json!(d))).1);
    let first = p.card_no.clone();
    p.pay_method = PayMethod::AlipayHk;
    let second = pay(req(&s, &testing, "PUT", &path, Some(json!(p))).1).card_no;

    let tok = run(&dir, &["admin-token", ADMIN]);
    let agent = ureq::AgentBuilder::new().redirects(0).build();
    let r = agent.post(&format!("{}/login", s.admin)).set("Origin", &s.admin).send_form(&[("token", &tok)]).unwrap();
    let cookie = r.header("set-cookie").unwrap().split(';').next().unwrap().to_string();
    let id = p.owner_id.to_string();
    let save = |extra: &[(&str, &str)]| {
        let form: Vec<_> = [("do", "save"), ("id", id.as_str()), ("name", "Testing Acc"), ("abbr", "TES")].into_iter().chain(extra.iter().copied()).collect();
        assert_eq!(agent.post(&format!("{}/do", s.admin)).set("Origin", &s.admin).set("Cookie", &cookie).send_form(&form).unwrap().status(), 303);
    };
    save(&[("finance", "on")]);
    assert_eq!(req(&s, &testing, "GET", "/api/sync", None).0, 200, "改权限不影响登录");
    save(&[("disabled", "on")]);
    assert_eq!(req(&s, &testing, "GET", "/api/sync", None).0, 401);
    save(&[]);
    let revived = req(&s, &testing, "GET", "/api/sync", None).0;
    assert_eq!((first.as_str(), second.as_str(), revived), ("3456", "", 401));
    drop(s);
    std::fs::remove_dir_all(dir).unwrap();
}

/// 简体、繁体、混写的标题，经服务器保存、同步和导出后都必须逐字不变。
#[test]
fn titles_keep_their_original_script() {
    let [steven_email, _, _] = test_emails();
    const TITLES: [&str; 3] = ["304不锈钢内六角螺丝钉【包邮】 服务器机柜用", "304不鏽鋼內六角螺絲釘【包郵】 伺服器機櫃用", "台灣製 贴片电阻 滙豐/汇丰 裏里 后後"];
    let dir = std::env::temp_dir().join(format!("finance-e2e-{}", uuid::Uuid::new_v4()));
    let up = Arc::new(Mutex::new(true));
    let fx = fake_hsbc(up.clone());
    run(&dir, &["add-user", &steven_email, "Steven Zhang"]);
    let ste = run(&dir, &["client-token", &steven_email]);
    let s = start(dir.clone(), up, fx);
    let mut d = draft(Kind::Reimburse);
    let one = d.products[0].clone();
    d.products = TITLES.iter().map(|t| Product { title: (*t).into(), ..one.clone() }).collect();
    let (c, v) = req(&s, &ste, "PUT", &format!("/api/payments/{}", d.id), Some(json!(d)));
    assert_eq!(c, 200, "{v}");
    let (c, v) = act(&s, &ste, &pay(v), Action::Submit, "");
    assert_eq!(c, 200, "{v}");
    let r: SyncResponse = serde_json::from_value(req(&s, &ste, "GET", "/api/sync?since=0", None).1).unwrap();
    let p = r.payments.iter().find(|p| p.id == d.id).unwrap();
    assert_eq!(p.products.iter().map(|x| x.title.as_str()).collect::<Vec<_>>(), TITLES);
    for (name, file) in [("Excel", excel::export(std::slice::from_ref(p), &r.categories).unwrap()), ("FO", fo_docx::export(std::slice::from_ref(p)).unwrap())] {
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(file)).unwrap();
        let mut all = String::new();
        for i in 0..z.len() {
            let mut b = vec![];
            std::io::Read::read_to_end(&mut z.by_index(i).unwrap(), &mut b).unwrap();
            all += &String::from_utf8_lossy(&b);
        }
        for t in TITLES { assert!(all.contains(t), "{name} 里的标题变了：{t}"); }
    }
    drop(s);
    std::fs::remove_dir_all(dir).unwrap();
}

/// 升级前留下的备份，升级后仍要能恢复。
#[test]
fn restores_backup_from_older_version() {
    let dir = std::env::temp_dir().join(format!("finance-e2e-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let old = dir.join("finance-old.db");
    let c = rusqlite::Connection::open(&old).unwrap();
    c.execute_batch("PRAGMA foreign_keys=OFF;").unwrap();
    c.execute_batch(include_str!("fixtures/v1.sql")).unwrap();
    // 样本没有附带图片文件
    c.execute("DELETE FROM evidence", []).unwrap();
    drop(c);
    let o = cmd(&dir, "http://127.0.0.1:1").args(["restore", old.to_str().unwrap()]).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let c = rusqlite::Connection::open(dir.join("data/finance.db")).unwrap();
    assert_eq!(c.query_row("SELECT count(*) FROM payments WHERE category=''", [], |r| r.get::<_, i64>(0)).unwrap(), 7);
    drop(c);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[allow(clippy::result_large_err)]
fn abuse_and_failures_are_contained() {
    let [steven_email, _, _] = test_emails();
    let dir = std::env::temp_dir().join(format!("finance-e2e-{}", uuid::Uuid::new_v4()));
    let up = Arc::new(Mutex::new(true));
    let fx = fake_hsbc(up.clone());
    run(&dir, &["add-user", &steven_email, "Steven Zhang"]);
    run(&dir, &["add-user", ADMIN, "Test Admin", "admin"]);
    let ste = run(&dir, &["client-token", &steven_email]);
    let s = start_with(dir.clone(), up, fx, &[("USER_QUOTA_MB", "1")]);

    // 一次性口令：并发提交也只有一个成功
    for _ in 0..4 {
        let tok = run(&dir, &["admin-token", ADMIN]);
        let gate = std::sync::Barrier::new(5);
        let won: usize = std::thread::scope(|sc| {
            let h: Vec<_> = (0..5).map(|_| sc.spawn(|| {
                let agent = ureq::AgentBuilder::new().redirects(0).build();
                gate.wait();
                agent.post(&format!("{}/login", s.admin)).set("Origin", &s.admin).send_form(&[("token", &tok)]).is_ok_and(|r| r.status() == 303) as usize
            })).collect();
            h.into_iter().map(|x| x.join().unwrap()).sum()
        });
        assert_eq!(won, 1);
    }

    // 未登录者的图片在接收内容前就被拒绝；配额用完后拒绝但不影响其他功能
    let d = draft(Kind::Reimburse);
    let p = pay(req(&s, &ste, "PUT", &format!("/api/payments/{}", d.id), Some(json!(d))).1);
    assert_eq!(upload(&s, "nope", &p, EvidenceKind::Photo, &jpg(3)).0, 401);
    assert_eq!(upload(&s, &ste, &p, EvidenceKind::Photo, &jpg(3)).0, 200);
    // 加入注释段，得到一张超过 1 MB 的有效图片
    let small = jpg(8);
    let pad = [&[0xFF, 0xFE, 0xFF, 0xFF][..], &[7; 65533]].concat();
    let big = [&small[..2], &pad.repeat(17), &small[2..]].concat();
    assert_eq!(upload(&s, &ste, &p, EvidenceKind::Payment, &big).0, 507);
    assert_eq!(req(&s, &ste, "GET", "/api/sync", None).0, 200);

    // 登录限速
    let body = json!({"code": "x", "verifier": "x", "redirect_uri": "http://127.0.0.1:1/", "nonce": "x"});
    let codes: Vec<u16> = (0..22).map(|_| req(&s, "", "POST", "/api/auth/google", Some(body.clone())).0).collect();
    assert_eq!((codes[0], codes[19], codes[21]), (403, 403, 429));

    // 凭证复制不全时，备份目录里不能出现看似正常的备份
    drop(s);
    let b = dir.join("backups");
    let dbs = || std::fs::read_dir(&b).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".db")).count();
    let (before, ev) = (dbs(), dir.join("data/evidence"));
    let _ = std::fs::remove_dir_all(b.join("evidence"));
    std::fs::rename(&ev, dir.join("hidden")).unwrap();
    assert!(!cmd(&dir, "x").arg("backup").output().unwrap().status.success());
    assert_eq!(dbs(), before);
    std::fs::rename(dir.join("hidden"), &ev).unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    run(&dir, &["backup"]);
    assert!(std::fs::read_dir(&b).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().ends_with(".partial")));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn repeated_backup_failures_reach_finance_and_admins() {
    let dir = std::env::temp_dir().join(format!("finance-e2e-{}", uuid::Uuid::new_v4()));
    run(&dir, &["add-user", "a@example.edu", "Ann Lee"]);
    run(&dir, &["add-user", "f@example.edu", "Fin Wong", "finance"]);
    run(&dir, &["add-user", ADMIN, "Test Admin", "admin"]);
    let [ann, fin, adm] = ["a@example.edu", "f@example.edu", ADMIN].map(|e| run(&dir, &["client-token", e]));
    let once = run(&dir, &["admin-token", ADMIN]);
    let up = Arc::new(Mutex::new(true));
    let fx = fake_hsbc(up.clone());
    let s = start_with(dir.clone(), up, fx, &[("BACKUP_RETRY_SECONDS", "4")]);
    let alert = |t: &str| { let (c, v) = req(&s, t, "GET", "/api/sync", None); assert_eq!(c, 200, "{v}"); v["backup_alert"].as_str().map(String::from) };
    let until = |what: &str, ok: &dyn Fn() -> bool| {
        for _ in 0..300 { if ok() { return; } std::thread::sleep(Duration::from_millis(100)); }
        panic!("等不到：{what}");
    };
    let agent = ureq::AgentBuilder::new().redirects(0).build();
    let r = agent.post(&format!("{}/login", s.admin)).set("Origin", &s.admin).send_form(&[("token", &once)]).unwrap();
    let cookie = r.header("set-cookie").unwrap().split(';').next().unwrap().to_string();
    let home = || agent.get(&format!("{}/", s.admin)).set("Cookie", &cookie).call().unwrap().into_string().unwrap();
    until("第一次备份", &|| home().contains("正常</span> 最近"));
    assert_eq!(alert(&fin), None);

    // 备份盘不见了：先失败一次，再失败才提醒
    let (b, away) = (dir.join("backups"), dir.join("away"));
    std::fs::rename(&b, &away).unwrap();
    std::fs::write(&b, "").unwrap();
    let d = draft(Kind::Reimburse);
    assert_eq!(req(&s, &ann, "PUT", &format!("/api/payments/{}", d.id), Some(json!(d))).0, 200);
    until("控制台显示失败", &|| home().contains("备份失败："));
    assert_eq!(alert(&fin), None, "失败一次不打扰");
    until("连续失败后提醒", &|| alert(&fin).is_some());
    let text = alert(&fin).unwrap();
    assert!(text.contains("最近一次成功是 20") && !text.contains(dir.to_str().unwrap()), "{text}");
    assert_eq!(alert(&adm), Some(text), "只有管理员身份也能看到");
    assert_eq!(alert(&ann), None, "普通队员看不到");

    std::fs::remove_file(&b).unwrap();
    std::fs::rename(&away, &b).unwrap();
    until("恢复后提醒消失", &|| alert(&fin).is_none() && alert(&adm).is_none());
    drop(s);
    std::fs::remove_dir_all(dir).unwrap();
}

/// 过去日期的汇率：服务端自己查历史牌价，终审前再查一次，有疑问时必须由财务选定。
#[test]
fn past_rates_are_verified_before_approval() {
    let dir = std::env::temp_dir().join(format!("finance-e2e-{}", uuid::Uuid::new_v4()));
    run(&dir, &["add-user", "a@example.edu", "Ann Lee"]);
    run(&dir, &["add-user", "f@example.edu", "Fin Wong", "finance"]);
    let [ann, fin] = ["a@example.edu", "f@example.edu"].map(|e| run(&dir, &["client-token", e]));
    let up = Arc::new(Mutex::new(false));
    let fx = fake_hsbc(up.clone());
    let with_rate = |s: &Server, t: &str, p: &Payment, a: Action, rate: &str| req(s, t, "POST", &format!("/api/payments/{}/action", p.id),
        Some(json!(ActionRequest { action: a, note: String::new(), version: p.version, seen: Some(p.seen()), rate: Some(rate.parse().unwrap()) })));
    // 提交并补齐凭证，直到最终审核
    let reach_final = |s: &Server, days: i64, seen_by_client: &str, n: u8| -> Payment {
        let mut d = draft(Kind::Reimburse);
        d.txn_date = ago(days);
        d.products[0].skus[0].set_qty(3);
        d.products[0].skus[0].set_paid(Some("51.29".parse().unwrap())); // 除不尽
        let p = pay(req(s, &ann, "PUT", &format!("/api/payments/{}", d.id), Some(json!(d))).1);
        let (c, v) = with_rate(s, &ann, &p, Action::Submit, seen_by_client);
        assert_eq!(c, 200, "{v}");
        let mut p = pay(v);
        for (i, k) in EvidenceKind::ALL.iter().enumerate() { p = pay(upload(s, &ann, &p, *k, &jpg(n + i as u8)).1); }
        let p = pay(act(s, &ann, &p, Action::Submit, "").1);
        assert_eq!(p.status, Status::FinalReview);
        p
    };
    let check = |s: &Server, t: &str, p: &Payment| req(s, t, "GET", &format!("/api/payments/{}/rate", p.id), None);

    // 服务端查不到：用 1.13，记下申请人查到的，财务不选定就不能通过
    let s = start(dir.clone(), up.clone(), fx.clone());
    let a = reach_final(&s, 30, "1.1654", 1);
    assert!(a.rate_source == RateSource::Fallback && a.rate_note.contains("申请人的客户端查到 1.1654，未采用"), "{}", a.rate_note);
    assert_eq!(act(&s, &fin, &a, Action::Approve, "").0, 428);
    assert_eq!(check(&s, &ann, &a).0, 403);
    assert_eq!(check(&s, &fin, &a).1["options"].as_array().unwrap().len(), 1);
    assert_eq!(with_rate(&s, &fin, &a, Action::Approve, "1.1654").0, 409, "不能采用服务端没有核实的汇率");
    drop(s);

    // 汇丰恢复后自动更正，旧内容不能再批准
    *up.lock().unwrap() = true;
    let s = start(dir.clone(), up.clone(), fx);
    let latest = |id: &str| -> Payment { serde_json::from_value::<SyncResponse>(req(&s, &fin, "GET", "/api/sync?since=0", None).1).unwrap().payments.into_iter().find(|p| p.id == id).unwrap() };
    for _ in 0..200 { if latest(&a.id).rate_source == RateSource::Hsbc { break; } std::thread::sleep(Duration::from_millis(50)); }
    let fixed = latest(&a.id);
    assert_eq!((fixed.rate_source, fixed.rate), (RateSource::Hsbc, Some("1.1654".parse().unwrap())));
    assert_eq!(act(&s, &fin, &a, Action::Approve, "").0, 409);
    assert_eq!(act(&s, &fin, &fixed, Action::Approve, "").0, 200, "与牌价一致，不打扰财务");

    // 当天没有牌价：列出最近一天的，由财务决定
    let b = reach_final(&s, 9, "1.13", 4);
    assert!(b.rate_source == RateSource::Fallback && b.rate_note.contains("没有牌价"), "{}", b.rate_note);
    assert_eq!(act(&s, &fin, &b, Action::Approve, "").0, 428);
    assert_eq!(check(&s, &fin, &b).1["options"][1]["rate"], json!("1.18440"));
    assert_eq!(with_rate(&s, &fin, &b, Action::Approve, "9.9").0, 409);
    let b = pay(with_rate(&s, &fin, &b, Action::Approve, "1.1844").1);
    assert_eq!((b.status, b.rate_source, b.rate), (Status::Approved, RateSource::Hsbc, Some("1.1844".parse().unwrap())));
    assert!(b.events.iter().any(|e| e.text.contains("已人工核对汇率，1.13 改为 1.1844")), "{:?}", b.events);

    // 财务录入的与牌价不同：同样要核对，可以保留
    let m = json!(ManualRate { date: ago(10), currency: Currency::Cny, rate: "1.2".parse().unwrap(), note: "银行单据".into() });
    assert_eq!(req(&s, &fin, "PUT", "/api/fx", Some(m)).0, 200);
    let c = reach_final(&s, 10, "1.1844", 7);
    assert!(c.rate_source == RateSource::Manual && !c.rate_note.contains("未采用"), "{}", c.rate_note);
    assert_eq!(act(&s, &fin, &c, Action::Approve, "").0, 428);
    let c = pay(with_rate(&s, &fin, &c, Action::Approve, "1.2").1);
    assert_eq!((c.status, c.rate_source), (Status::Approved, RateSource::Manual));
    drop(s);
    std::fs::remove_dir_all(dir).unwrap();
}

/// 系统管理员在客户端改权限；其他人（包括管理员）不行。
#[test]
fn sysadmin_changes_roles_from_the_client() {
    let dir = std::env::temp_dir().join(format!("finance-e2e-{}", uuid::Uuid::new_v4()));
    run(&dir, &["add-user", "s@example.edu", "Sys Chan", "sysadmin"]);
    run(&dir, &["add-user", "a@example.edu", "Ann Lee"]);
    run(&dir, &["add-user", ADMIN, "Test Admin", "admin"]);
    let [sys, ann, adm] = ["s@example.edu", "a@example.edu", ADMIN].map(|e| run(&dir, &["client-token", e]));
    let up = Arc::new(Mutex::new(true));
    let s = start(dir.clone(), up.clone(), fake_hsbc(up));
    let set = |t: &str, changes: Vec<RoleChange>, code: &str| req(&s, t, "PUT", "/api/members", Some(json!(SetRoles { changes, code: code.into() })));
    let me = |t: &str| -> SyncResponse { serde_json::from_value(req(&s, t, "GET", "/api/sync", None).1).unwrap() };
    assert_eq!(me(&ann).server_version, env!("CARGO_PKG_VERSION"));
    let (none, fin) = (Roles::default(), Roles { finance: true, ..Default::default() });
    let (sid, aid) = (me(&sys).me.id, me(&ann).me.id);
    let up_ann = || vec![RoleChange { id: aid, was: none, now: fin }];
    for t in [&ann, &adm] {
        assert_eq!(req(&s, t, "GET", "/api/members", None).0, 403);
        assert_eq!(set(t, up_ann(), "").0, 403);
    }
    let m: Members = serde_json::from_value(req(&s, &sys, "GET", "/api/members", None).1).unwrap();
    assert!(m.list.len() == 3 && !m.needs_code);

    assert_eq!(set(&sys, up_ann(), "").0, 200);
    assert!(me(&ann).me.is_finance);
    assert_eq!(set(&sys, up_ann(), "").0, 409, "看到的是旧权限");
    let own = Roles { sysadmin: true, ..Default::default() };
    // 一批里有一项不行，整批都不生效
    assert_eq!(set(&sys, vec![RoleChange { id: aid, was: fin, now: none }, RoleChange { id: sid, was: own, now: none }], "").0, 422);
    assert!(me(&ann).me.is_finance && me(&sys).me.is_sysadmin);

    // 开启两步验证后必须带动态码（密钥用 RFC 6238 的测试值）
    let db = rusqlite::Connection::open(dir.join("data/finance.db")).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    db.execute("INSERT INTO totp(user_id,secret,enabled,last_step,created_at) VALUES(?1,'GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ',1,0,'')", [sid]).unwrap();
    let hash: String = { use sha2::Digest; sha2::Sha256::digest("AAAAABBBBB").iter().map(|b| format!("{b:02x}")).collect() };
    db.execute("INSERT INTO recovery_codes VALUES(?1,?2)", rusqlite::params![sid, hash]).unwrap();
    let down = || vec![RoleChange { id: aid, was: fin, now: none }];
    assert_eq!(set(&sys, down(), "").0, 422);
    assert_eq!(set(&sys, down(), "ZZZZZ-ZZZZZ").0, 422);
    assert!(me(&ann).me.is_finance);
    assert_eq!(set(&sys, down(), "AAAAA-BBBBB").0, 200);
    assert!(!me(&ann).me.is_finance);
    let log: i64 = db.query_row("SELECT count(*) FROM audit WHERE actor='s@example.edu' AND text LIKE '在客户端修改 a@example.edu 的权限%'", [], |r| r.get(0)).unwrap();
    assert_eq!(log, 2);
    drop((db, s));
    std::fs::remove_dir_all(dir).unwrap();
}
