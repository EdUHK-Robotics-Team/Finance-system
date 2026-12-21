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

struct Server { child: Child, api: String, dir: PathBuf, fx_up: Arc<Mutex<bool>>, fx_url: String }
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
    let a = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().to_string();
    let child = cmd(&dir, &fx_url).envs(env.iter().copied()).env("LISTEN", &a).stdout(Stdio::null()).spawn().unwrap();
    let s = Server { child, api: format!("http://{a}"), dir, fx_up, fx_url };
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
fn admin(s: &Server, t: &str, op: AdminOp) -> (u16, Value) { req(s, t, "POST", "/api/admin", Some(json!(op))) }
fn info(s: &Server, t: &str) -> AdminInfo { serde_json::from_value(req(s, t, "GET", "/api/admin", None).1).unwrap() }
fn two(s: &Server, t: &str, op: TwoFactorOp) -> (u16, Value) { req(s, t, "POST", "/api/2fa", Some(json!(op))) }
/// 开启两步验证并解锁管理功能。返回密钥、用过的周期和恢复码。
fn enable(s: &Server, t: &str) -> (String, i64, Vec<String>) {
    let (c, v) = two(s, t, TwoFactorOp::Start);
    assert_eq!(c, 200, "{v}");
    let secret = v["secret"].as_str().unwrap().to_string();
    assert!(v["uri"].as_str().unwrap().contains(&format!("secret={secret}&")));
    // 靠近周期边界时，计算和提交可能落在相邻周期，服务端前后各容许一个
    let step = chrono::Utc::now().timestamp() / 30;
    let (c, v) = two(s, t, TwoFactorOp::Enable { code: phone(&secret, step) });
    assert_eq!(c, 200, "{v}");
    let r: TwoFactorReply = serde_json::from_value(v).unwrap();
    assert!(r.codes.len() == 10 && r.text.contains(&r.codes[9]));
    (secret, step, r.codes)
}
fn edit(s: &Server, t: &str, email: &str, change: impl FnOnce(&mut MemberEdit)) -> (u16, Value) {
    let m = info(s, t).members.into_iter().find(|m| m.user.email == email).unwrap();
    let mut now = m.edit();
    change(&mut now);
    admin(s, t, AdminOp::SaveMember { id: m.user.id, was: m.edit(), now })
}
fn pay(v: Value) -> Payment { serde_json::from_value(v).unwrap() }
fn act(s: &Server, t: &str, p: &Payment, a: Action, note: &str) -> (u16, Value) {
    req(s, t, "POST", &format!("/api/payments/{}/action", p.id), Some(json!(ActionRequest { action: a, note: note.into(), version: p.version, seen: Some(p.seen()), rate: None })))
}
fn send(s: &Server, t: &str, department: Department, no: i64, ps: &[&Payment]) -> (u16, Value) {
    let items = ps.iter().map(|p| SubmitItem { id: p.id.clone(), version: p.version, seen: p.seen() }).collect();
    req(s, t, "POST", "/api/submissions", Some(json!(SubmitRequest { department, no, items })))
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
    assert_eq!(p.code().unwrap(), format!("{}-TB-STZ-1", today().format("%Y%m%d")));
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
    assert!(act(&s, &fin, &p, Action::MarkPaid, "").1["error"].as_str().unwrap().contains("部门"));
    assert_eq!(send(&s, &ste, Department::Mit, 1, &[&p]).0, 403);
    assert_eq!(send(&s, &fin, Department::Mit, 2, &[&p]).0, 409, "次数由服务器核对");
    let p = pay(send(&s, &fin, Department::Mit, 1, &[&p]).1[0].clone());
    assert_eq!((p.stage(), p.submission.as_ref().unwrap().label().as_str()), (Status::Sent, "MIT 第 1 次"));
    let p = pay(act(&s, &fin, &p, Action::MarkPaid, "").1);
    assert_eq!(send(&s, &fin, Department::Mit, 2, &[&p]).0, 422, "已报销的不能再提交");
    assert!(p.submission.is_some(), "报销后仍看得到交给了哪个部门");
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

    // 采购获批前还没有付款：运费、优惠和凭证都不收，日期由服务端按提交当天写入
    let mut d4 = draft(Kind::Purchase);
    (d4.txn_date, d4.adjustment) = (ago(5), "-3".parse().unwrap());
    let d4_path = format!("/api/payments/{}", d4.id);
    let b = pay(req(&s, &ste, "PUT", &d4_path, Some(json!(d4))).1);
    assert_eq!((b.delivery_fee, b.adjustment, b.total()), ("0".parse().unwrap(), "0".parse().unwrap(), "204.50".parse().unwrap()));
    let (c, v) = upload(&s, &ste, &b, EvidenceKind::Payment, &jpg(7));
    assert!(c == 422 && v["error"].as_str().unwrap().contains("批准"), "{v}");
    let b = pay(act(&s, &ste, &b, Action::Submit, "").1);
    assert_eq!((b.status, b.txn_date), (Status::Submitted, today()));
    let mut b = pay(act(&s, &fin, &b, Action::Approve, "").1);
    (b.delivery_fee, b.adjustment, b.txn_date) = ("8".parse().unwrap(), "-3".parse().unwrap(), ago(1));
    let b = pay(req(&s, &ste, "PUT", &d4_path, Some(json!(b))).1);
    assert_eq!((b.total(), b.txn_date), ("209.50".parse().unwrap(), ago(1)), "批准后照实填写");
    assert_eq!(upload(&s, &ste, &b, EvidenceKind::Payment, &jpg(7)).0, 200);
    let b = pay(req(&s, &ste, "GET", "/api/sync?since=0", None).1["payments"].as_array().unwrap().iter().find(|x| x["id"] == json!(b.id)).unwrap().clone());
    assert_eq!(act(&s, &fin, &b, Action::Reject, "测试").0, 200);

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
    // 每个部门各自计数；一批里有一笔对不上就都不提交，也不占用次数
    assert_eq!(send(&s, &fin, Department::Ses, 1, &[&o, &p]).0, 422);
    let mut stale_o = o.clone();
    stale_o.version -= 1;
    assert_eq!(send(&s, &fin, Department::Ses, 1, &[&stale_o]).0, 409);
    let r = sync(&fin, 0);
    assert_eq!(r.submitted, [DepartmentCount { department: Department::Mit, last: 1 }, DepartmentCount { department: Department::Ses, last: 0 }]);
    assert!(sync(&ste, 0).submitted.is_empty(), "次数只给财务看");
    assert_eq!(r.payments.iter().find(|x| x.id == o.id).unwrap().stage(), Status::Approved);
    let o = pay(send(&s, &fin, Department::Ses, 1, &[&o]).1[0].clone());
    // 选错部门可以再交，以前的记录保留；退回修改后要重新提交
    let o = pay(send(&s, &fin, Department::Mit, 2, &[&o]).1[0].clone());
    assert_eq!(o.submission.as_ref().unwrap().label(), "MIT 第 2 次");
    assert!(o.events.iter().any(|e| e.text == "提交给 SES 第 1 次") && o.events.iter().any(|e| e.text.ends_with("上一次是 SES 第 1 次")));
    let o = pay(act(&s, &fin, &o, Action::Return, "部门要求补资料").1);
    assert!(o.status == Status::Returned && o.submission.is_none());
    let o = pay(act(&s, &fin, &o, Action::Submit, "").1);
    let o = pay(act(&s, &fin, &o, Action::Approve, "").1);
    assert_eq!(act(&s, &fin, &o, Action::MarkPaid, "").0, 422);
    let o = pay(send(&s, &fin, Department::Mit, 3, &[&o]).1[0].clone());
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

    // 管理功能
    let adm = run(&s.dir, &["client-token", ADMIN]);
    assert_eq!(req(&s, &fin, "GET", "/api/admin", None).0, 403);
    enable(&s, &adm);
    assert_eq!(admin(&s, &adm, AdminOp::AddMembers { lines: "new@example.edu,Stella Zhou\n\n".into() }).0, 200);
    let new = info(&s, &adm).members.into_iter().find(|m| m.user.email == "new@example.edu").unwrap();
    assert!(new.user.abbr == "SZH" && new.user.roles() == Roles::default() && !new.bound);
    // 一行有错，整批都不添加，并说明是哪一行
    let (c, v) = admin(&s, &adm, AdminOp::AddMembers { lines: "ok@example.edu,Ok Person\nnew@example.edu,Again".into() });
    assert!(c == 422 && v["error"].as_str().unwrap().contains("已存在"), "{v}");
    assert_eq!(admin(&s, &adm, AdminOp::AddMembers { lines: "x@example.edu,X Y,XY,finance".into() }).0, 422);
    assert!(info(&s, &adm).members.iter().all(|m| m.user.email != "ok@example.edu"));
    // 改缩写：已有编号一起改用新缩写，序号不变
    let old = done.code().unwrap();
    assert_eq!(edit(&s, &adm, &steven_email, |m| m.abbr = "SZH".into()).0, 422, "缩写重复");
    assert_eq!(edit(&s, &adm, &steven_email, |m| m.abbr = "szg".into()).0, 200);
    let r = sync(&ste, done.rev);
    assert_eq!(r.payments.iter().find(|p| p.id == done.id).unwrap().code().unwrap(), old.replace("-STZ-", "-SZG-"));

    // 领域：添加、改名、停用；重名、空名称和过期的内容不生效
    let add = |n: &str| admin(&s, &adm, AdminOp::AddCategory { name: n.into() }).0;
    assert_eq!((add("比赛 <差旅>"), add("日常材料"), add(" ")), (200, 422, 422));
    let cat = |id: &str| sync(&ste, 0).categories.into_iter().find(|k| k.id == id).unwrap();
    let mech = cat("mech");
    let now = Category { name: "机械".into(), archived: true, ..mech.clone() };
    assert_eq!(admin(&s, &adm, AdminOp::SaveCategory { was: mech.clone(), now: now.clone() }).0, 200);
    assert_eq!(admin(&s, &adm, AdminOp::SaveCategory { was: mech, now }).0, 409);
    assert_eq!(admin(&s, &adm, AdminOp::SaveCategory { was: cat("elec"), now: Category { name: "日常材料".into(), ..cat("elec") } }).0, 422);
    let cats: Vec<_> = sync(&ste, 0).categories.into_iter().map(|c| (c.name, c.archived)).collect();
    assert_eq!(cats, [("机械".into(), true), ("Elec & Software 相关".into(), false), ("日常材料".into(), false), ("比赛 <差旅>".to_string(), false)]);
    assert_eq!((admin(&s, &adm, AdminOp::Backup).0, info(&s, &adm).backup.ok), (200, true));
    let mut zip = vec![];
    let r = ureq::post(&format!("{}/api/admin/export", s.api)).set("Authorization", &format!("Bearer {adm}")).call().unwrap();
    let len: usize = r.header("content-length").unwrap().parse().unwrap();
    r.into_reader().read_to_end(&mut zip).unwrap();
    assert_eq!(zip.len(), len);
    assert!(std::fs::read_dir(s.dir.join("data")).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().starts_with("export-")), "服务器上不留下导出文件");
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

/// 没开两步验证或没解锁时只能看不能改；密钥和恢复码只出现一次。
#[test]
fn management_needs_two_step_codes() {
    let dir = std::env::temp_dir().join(format!("finance-e2e-{}", uuid::Uuid::new_v4()));
    let up = Arc::new(Mutex::new(true));
    run(&dir, &["add-user", ADMIN, "Test Admin", "admin"]);
    run(&dir, &["add-user", "a@example.edu", "Ann Lee"]);
    let login = || run(&dir, &["client-token", ADMIN]);
    let (one, other, ann) = (login(), login(), run(&dir, &["client-token", "a@example.edu"]));
    let s = start(dir.clone(), up.clone(), fake_hsbc(up));
    let export = |t: &str| req(&s, t, "POST", "/api/admin/export", None).0;
    let backup = |t: &str| admin(&s, t, AdminOp::Backup).0;
    let unlock = |t: &str, code: &str| req(&s, t, "POST", "/api/admin/unlock", Some(json!(CodeRequest { code: code.into() }))).0;
    assert!(!info(&s, &one).two_factor);
    assert_eq!((backup(&one), export(&one), unlock(&one, "000000")), (403, 403, 403));
    assert_eq!((two(&s, &ann, TwoFactorOp::Start).0, unlock(&ann, "1"), export(&ann), export("")), (403, 403, 403, 401));

    assert_eq!(two(&s, &one, TwoFactorOp::Start).0, 200);
    assert_eq!(two(&s, &one, TwoFactorOp::Enable { code: "12345".into() }).0, 422);
    assert!(!info(&s, &one).two_factor, "没确认之前不生效");
    let (secret, step, codes) = enable(&s, &one);
    assert_eq!(two(&s, &one, TwoFactorOp::Start).0, 422, "开启后不能再取得密钥");
    assert_eq!(req(&s, &other, "GET", "/api/sync", None).0, 401, "其他会话要退出");
    assert_eq!((backup(&one), info(&s, &one).unlocked > 500), (200, true));

    // 解锁只对那一台电脑有效；用过的动态码不行
    let two_ = login();
    assert_eq!((info(&s, &two_).unlocked, backup(&two_), export(&two_)), (0, 422, 422));
    assert_eq!(unlock(&two_, &phone(&secret, step)), 422, "用过的动态码");
    assert_eq!((unlock(&two_, &phone(&secret, step + 1)), export(&two_)), (200, 200));
    let three = login();
    assert_eq!((unlock(&three, &codes[0]), info(&s, &three).codes_left), (200, 9));
    let four = login();
    assert_eq!(unlock(&four, &codes[0]), 422, "恢复码只能用一次");
    // 已解锁时，换恢复码和关闭仍要再核对
    assert_eq!(two(&s, &three, TwoFactorOp::Disable { code: String::new() }).0, 422);
    let (c, v) = two(&s, &three, TwoFactorOp::NewCodes { code: codes[1].clone() });
    let fresh: TwoFactorReply = serde_json::from_value(v).unwrap();
    assert_eq!((c, fresh.codes.len(), unlock(&four, &codes[2])), (200, 10, 422));
    // 连续猜测会被拦下，连正确的恢复码也要等
    for _ in 0..10 { unlock(&four, "000000"); }
    assert_eq!(unlock(&four, &fresh.codes[0]), 429);

    // 手机和恢复码都丢了：在服务器上关闭，已解锁的也立即失效
    run(&dir, &["reset-2fa", ADMIN]);
    assert_eq!((info(&s, &one).two_factor, backup(&one)), (false, 403));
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

    let adm = run(&dir, &["client-token", ADMIN]);
    enable(&s, &adm);
    let disabled = |on: bool| assert_eq!(edit(&s, &adm, &testing_email, |m| m.disabled = on).0, 200);
    assert_eq!(edit(&s, &adm, &testing_email, |m| m.name = "Testing Account".into()).0, 200);
    assert_eq!(req(&s, &testing, "GET", "/api/sync", None).0, 200, "改资料不影响登录");
    disabled(true);
    assert_eq!(req(&s, &testing, "GET", "/api/sync", None).0, 401);
    disabled(false);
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
fn abuse_and_failures_are_contained() {
    let [steven_email, _, _] = test_emails();
    let dir = std::env::temp_dir().join(format!("finance-e2e-{}", uuid::Uuid::new_v4()));
    let up = Arc::new(Mutex::new(true));
    let fx = fake_hsbc(up.clone());
    run(&dir, &["add-user", &steven_email, "Steven Zhang"]);
    let ste = run(&dir, &["client-token", &steven_email]);
    let s = start_with(dir.clone(), up, fx, &[("USER_QUOTA_MB", "1")]);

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
    let up = Arc::new(Mutex::new(true));
    let fx = fake_hsbc(up.clone());
    let s = start_with(dir.clone(), up, fx, &[("BACKUP_RETRY_SECONDS", "4")]);
    let alert = |t: &str| { let (c, v) = req(&s, t, "GET", "/api/sync", None); assert_eq!(c, 200, "{v}"); v["backup_alert"].as_str().map(String::from) };
    let until = |what: &str, ok: &dyn Fn() -> bool| {
        for _ in 0..300 { if ok() { return; } std::thread::sleep(Duration::from_millis(100)); }
        panic!("等不到：{what}");
    };
    until("第一次备份", &|| info(&s, &adm).backup.ok);
    assert_eq!(alert(&fin), None);

    // 备份盘不见了：先失败一次，再失败才提醒
    let (b, away) = (dir.join("backups"), dir.join("away"));
    std::fs::rename(&b, &away).unwrap();
    std::fs::write(&b, "").unwrap();
    let d = draft(Kind::Reimburse);
    assert_eq!(req(&s, &ann, "PUT", &format!("/api/payments/{}", d.id), Some(json!(d))).0, 200);
    until("运行状态显示失败", &|| info(&s, &adm).backup.text.contains("备份失败："));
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

/// 只有系统管理员能改身份，管理员也不能用别的办法绕过。
#[test]
fn only_sysadmins_change_roles() {
    let dir = std::env::temp_dir().join(format!("finance-e2e-{}", uuid::Uuid::new_v4()));
    run(&dir, &["add-user", "s@example.edu", "Sys Chan"]);
    run(&dir, &["add-user", "a@example.edu", "Ann Lee"]);
    run(&dir, &["add-user", ADMIN, "Test Admin", "admin"]);
    let [sys, ann, adm] = ["s@example.edu", "a@example.edu", ADMIN].map(|e| run(&dir, &["client-token", e]));
    let up = Arc::new(Mutex::new(true));
    let s = start(dir.clone(), up.clone(), fake_hsbc(up));
    let me = |t: &str| -> SyncResponse { serde_json::from_value(req(&s, t, "GET", "/api/sync", None).1).unwrap() };
    assert_eq!(me(&ann).server_version, env!("CARGO_PKG_VERSION"));
    // 应急命令，运行中的服务立即生效
    run(&dir, &["make-sysadmin", "s@example.edu"]);
    assert!(me(&sys).me.is_sysadmin);
    let (none, fin) = (Roles::default(), Roles { finance: true, ..Default::default() });
    let (sid, aid) = (me(&sys).me.id, me(&ann).me.id);
    let set = |t: &str, changes: Vec<RoleChange>| admin(&s, t, AdminOp::SetRoles { changes }).0;
    let up_ann = || vec![RoleChange { id: aid, was: none, now: fin }];
    assert_eq!(set(&sys, up_ann()), 403, "没开两步验证");
    let (secret, step, _) = enable(&s, &sys);
    enable(&s, &adm);

    for t in [&ann, &adm] { assert_eq!(set(t, up_ann()), 403); }
    let sys_mail = "s@example.edu";
    assert_eq!(edit(&s, &adm, sys_mail, |m| m.disabled = true).0, 403);
    assert_eq!(admin(&s, &adm, AdminOp::ResetLogin { id: sid }).0, 403);
    assert_eq!(edit(&s, &adm, ADMIN, |m| m.disabled = true).0, 422, "不能停用自己");
    assert_eq!(edit(&s, &sys, sys_mail, |m| m.disabled = true).0, 422);
    assert!(me(&sys).me.is_sysadmin);

    assert_eq!(set(&sys, up_ann()), 200);
    assert!(me(&ann).me.is_finance);
    assert_eq!(set(&sys, up_ann()), 409, "看到的是旧权限");
    let own = Roles { sysadmin: true, ..Default::default() };
    // 一批里有一项不行，整批都不生效
    assert_eq!(set(&sys, vec![RoleChange { id: aid, was: fin, now: none }, RoleChange { id: sid, was: own, now: none }]), 422);
    assert!(me(&ann).me.is_finance && me(&sys).me.is_sysadmin);

    // 0.3.0-rc.5 的客户端仍能改身份，同样要动态码
    let old = run(&dir, &["client-token", sys_mail]);
    let legacy = |code: &str| req(&s, &old, "PUT", "/api/members", Some(json!(SetRoles { changes: vec![RoleChange { id: aid, was: fin, now: none }], code: code.into() }))).0;
    let m: Members = serde_json::from_value(req(&s, &old, "GET", "/api/members", None).1).unwrap();
    assert!(m.list.len() == 3 && m.needs_code);
    assert_eq!(req(&s, &adm, "GET", "/api/members", None).0, 403);
    assert_eq!((legacy(""), legacy("ZZZZZ-ZZZZZ"), legacy(&phone(&secret, step + 1))), (422, 422, 200));
    assert!(!me(&ann).me.is_finance);
    assert_eq!(info(&s, &sys).audit.iter().filter(|e| e.actor == sys_mail && e.text.starts_with("修改权限：a@example.edu ")).count(), 2);

    // 重置登录后要重新登录；停用的成员不能改身份
    assert_eq!(admin(&s, &adm, AdminOp::ResetLogin { id: aid }).0, 200);
    assert_eq!(req(&s, &ann, "GET", "/api/sync", None).0, 401);
    assert_eq!(edit(&s, &adm, "a@example.edu", |m| m.disabled = true).0, 200);
    assert_eq!(set(&sys, up_ann()), 422);
    drop(s);
    std::fs::remove_dir_all(dir).unwrap();
}
