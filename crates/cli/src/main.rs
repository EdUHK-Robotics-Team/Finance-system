//! 供 AI 助手和脚本使用的命令行接口。只包含申请人自己的操作，不含审核。
use anyhow::{anyhow, bail, ensure, Context, Result};
use chrono::NaiveDate;
use finance_core::*;
use finance_secret::place::Place;
use rust_decimal::Decimal;
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, Value};
use std::{io::Read, path::Path, time::Duration};

const TEMPLATE: &str = include_str!("template.json");
const TITLE_RULE: &str = "title 必须逐字照抄商品页上的完整标题：不缩写、不概括、不翻译、不改标点和空格";
const BUY_FIRST: &str = "采购获批前还没有付款，请去掉 date、pay_method、card_no、delivery_fee、adjustment 和 evidence；获批并付款后再用 update 填写，date 和 pay_method 都要有。已经买了就用 reimburse";

#[derive(Deserialize)]
#[serde(untagged)]
enum SpecIn { Text(String), Pair(Spec) }

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SkuIn { specs: Vec<SpecIn>, qty: u32, paid: Option<Decimal>, #[serde(default)] url: String }

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProductIn { title: String, #[serde(default)] title_verbatim: bool, #[serde(default)] url: String, skus: Vec<SkuIn> }

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields, default)]
struct EvidenceIn { delivered: Vec<String>, payment: Vec<String>, photo: Vec<String> }

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    kind: Kind,
    platform: Platform,
    #[serde(default)] platform_other: String,
    #[serde(default)] date: Option<NaiveDate>,
    currency: Currency,
    #[serde(default)] pay_method: Option<PayMethod>,
    #[serde(default)] card_no: String,
    expected_total: Decimal,
    #[serde(default)] delivery_fee: Decimal,
    #[serde(default)] adjustment: Decimal,
    #[serde(default)] note: String,
    #[serde(default)] category: Option<String>,
    products: Vec<ProductIn>,
    #[serde(default)] evidence: EvidenceIn,
}

fn today() -> NaiveDate { chrono::Utc::now().with_timezone(&chrono::FixedOffset::east_opt(28800).unwrap()).date_naive() }

fn read(file: &str) -> Result<String> {
    let b = if file == "-" { let mut b = vec![]; std::io::stdin().read_to_end(&mut b)?; b } else { std::fs::read(file).with_context(|| format!("无法读取 {file}"))? };
    // PowerShell 写出的文件可能带 BOM。
    Ok(String::from_utf8(b).context("文件必须是 UTF-8 编码")?.trim_start_matches('\u{feff}').to_string())
}

/// 解析并检查。返回付款内容与全部问题；标题不做任何改动。
fn parse(text: &str) -> Result<(Payment, Vec<String>, EvidenceIn)> {
    let i: Input = serde_json::from_str(text).context("JSON 格式不正确，可用 template 查看样例")?;
    let mut p = Payment::new(uuid::Uuid::new_v4().to_string(), i.kind, i.date.unwrap_or_else(today));
    let mut bad = vec![];
    let e = &i.evidence;
    // 采购获批前没有这几项；只要填了一项，就按获批并付款后的内容检查。
    let bought = i.kind == Kind::Reimburse || i.date.is_some() || i.pay_method.is_some() || !i.card_no.is_empty() || !i.delivery_fee.is_zero() || !i.adjustment.is_zero()
        || [&e.delivered, &e.payment, &e.photo].iter().any(|x| !x.is_empty());
    p.purchase_approved = bought && i.kind == Kind::Purchase;
    if bought && (i.date.is_none() || i.pay_method.is_none()) { bad.push(if p.purchase_approved { BUY_FIRST } else { "请填写付款日期 date 和付款方式 pay_method" }.into()); }
    for (n, x) in i.products.iter().enumerate() {
        let at = format!("商品 {}", n + 1);
        if !x.title_verbatim { bad.push(format!("{at}：请先确认标题是原文，再写 \"title_verbatim\": true。{TITLE_RULE}")); }
        if x.title.contains(['\n', '\r', '\t']) { bad.push(format!("{at}：title 含有换行或制表符，请按商品页写成一行")); }
        if x.skus.iter().filter_map(|s| s.paid).any(|a| a != round2(a)) { bad.push(format!("{at}：paid 是这个型号实际付的总金额，只到分，不要填单价")); }
        if x.title != x.title.trim() { bad.push(format!("{at}：title 首尾有多余空格")); }
    }
    p.platform = i.platform;
    p.platform_other = i.platform_other;
    p.currency = i.currency;
    if let Some(m) = i.pay_method { p.pay_method = m; }
    p.card_no = i.card_no;
    p.tidy_card();
    p.delivery_fee = i.delivery_fee;
    p.adjustment = i.adjustment;
    p.note = i.note;
    p.category = i.category.map(|c| c.trim().to_string()).filter(|c| !c.is_empty());
    let link = |u: String| if is_url(&u) { u } else { extract_url(&u).unwrap_or(u) };
    p.products = i.products.into_iter().map(|x| Product {
        title: x.title,
        url: link(x.url),
        skus: x.skus.into_iter().map(|s| {
            let mut specs: Vec<Spec> = s.specs.into_iter().map(|v| match v { SpecIn::Text(value) => Spec { name: String::new(), value }, SpecIn::Pair(s) => s }).collect();
            while specs.len() < 3 { specs.push(Spec::default()); }
            let mut sku = Sku { specs, qty: s.qty, unit_price: None, url: link(s.url) };
            sku.set_paid(s.paid);
            sku
        }).collect(),
    }).collect();
    bad.extend(p.problems(today()));
    if p.total() != round2(i.expected_total) {
        bad.push(format!("各项合计 {} 与 expected_total {} 相差 {}。请核对各型号的实付金额、运费和优惠，不要凑数", money(p.total()), money(i.expected_total), money(p.total() - i.expected_total)));
    }
    Ok((p, bad, i.evidence))
}

/// 采购获批前不需要凭证，不能让 AI 以为还缺图片。
fn missing(p: &Payment) -> Vec<EvidenceKind> { if p.before_purchase() { vec![] } else { p.missing_evidence() } }

fn view(p: &Payment) -> Value {
    json!({
        "id": p.id, "code": p.code(), "seq": p.seq, "status": p.stage().code(), "status_label": p.stage().label(), "kind": p.kind,
        "platform": p.platform_label(), "date": (!p.before_purchase()).then_some(p.txn_date), "currency": p.currency, "pay_method": p.pay_label(),
        "products": p.products.iter().map(|x| json!({"title": x.title, "title_chars": x.title.chars().count(), "url": x.url,
            "skus": x.skus.iter().map(|s| json!({"spec": s.spec_text(), "qty": s.qty, "paid": s.paid()})).collect::<Vec<_>>()})).collect::<Vec<_>>(),
        "delivery_fee": money(p.delivery_fee), "adjustment": money(p.adjustment), "total": round2(p.total()).to_string(),
        "rate": p.rate, "rate_note": p.rate_note, "total_hkd": p.total_hkd(p.rate).map(|d| d.to_string()),
        "fallback_rate": p.rate_source == RateSource::Fallback, "note": p.note, "category": p.category,
        "missing_evidence": missing(p), "problems": p.problems(today()).into_iter().chain(p.duplicate_evidence()).collect::<Vec<_>>(), "suggestions": p.suggestions(),
        "last_event": p.events.last(),
    })
}

struct Api { base: String, token: String }
impl Api {
    /// 沿用桌面客户端的登录；FINANCE_SERVER + FINANCE_TOKEN 可用于没有界面的环境。
    fn open() -> Result<Self> {
        let api = Self::saved_login()?;
        if !server_ok(&api.base) { bail!("服务器地址没有加密，已停止连接。请改用 https:// 地址（本机测试可用 http://127.0.0.1）"); }
        Ok(api)
    }
    fn saved_login() -> Result<Self> {
        if let (Ok(base), Ok(token)) = (std::env::var("FINANCE_SERVER"), std::env::var("FINANCE_TOKEN")) { return Ok(Api { base: base.trim_end_matches('/').into(), token }); }
        let hint = "尚未登录：请队员打开 EdUHK Robotics Finance 桌面客户端并用 Google 登录，然后重试";
        let dir = match finance_secret::place::find() {
            Place::Ready(d) => d,
            Place::Missing(d) => bail!("找不到本机资料文件夹 {}。如果它在移动硬盘上，请先接上；否则请队员打开桌面客户端重新选择位置", d.display()),
            Place::Unset => bail!(hint),
        };
        let c = rusqlite::Connection::open_with_flags(dir.join(finance_secret::place::DB), rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE).context(hint)?;
        c.busy_timeout(Duration::from_secs(5))?;
        let get = |k: &str| c.query_row("SELECT value FROM kv WHERE key=?1", [k], |r| r.get::<_, String>(0));
        let base = get("server").context(hint)?;
        get("me").context(hint)?;
        let token = get("token").ok().or_else(|| finance_secret::get(&dir)).context("读不到登录信息：系统询问是否允许使用钥匙串时请选“始终允许”；如果 AI 在沙盒里运行，请允许它在沙盒外执行本命令。仍不行就请队员在桌面客户端重新登录")?;
        Ok(Api { base, token })
    }
    fn req(&self, method: &str, path: &str) -> ureq::Request {
        ureq::request(method, &format!("{}{path}", self.base)).timeout(Duration::from_secs(60)).set("Authorization", &format!("Bearer {}", self.token)).set("X-Finance-Client", "cli")
    }
    fn done<T: DeserializeOwned>(r: Result<ureq::Response, ureq::Error>) -> Result<T> {
        match r {
            Ok(r) => Ok(r.into_json()?),
            Err(ureq::Error::Status(401, _)) => bail!("登录已失效：请队员在桌面客户端重新登录"),
            Err(ureq::Error::Status(c, r)) => Err(anyhow!(r.into_json::<ApiError>().map(|e| e.error).unwrap_or(format!("服务器返回 {c}")))),
            Err(_) => bail!("无法连接服务器，请检查网络后重试"),
        }
    }
    fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> { Self::done(self.req("GET", path).call()) }
    fn mine(&self) -> Result<(User, Vec<Payment>)> {
        let mut r: SyncResponse = self.get("/api/sync?since=0")?;
        r.payments.retain(|p| p.owner_id == r.me.id);
        r.payments.sort_by_key(|p| (p.seq.unwrap_or(i64::MAX), p.rev));
        Ok((r.me, r.payments))
    }
    /// 可选的报销领域，不含已停用的。
    fn categories(&self) -> Result<Vec<Category>> {
        Ok(self.get::<SyncResponse>(&format!("/api/sync?since={}", i64::MAX))?.categories.into_iter().filter(|c| !c.archived).collect())
    }
    fn find(&self, id: &str) -> Result<Payment> {
        let seq = id.parse::<i64>().ok();
        self.mine()?.1.into_iter().find(|p| p.id == id || (seq.is_some() && p.seq == seq) || p.code().as_deref() == Some(id)).with_context(|| format!("在你的申请里找不到 {id}"))
    }
    fn save(&self, p: &Payment) -> Result<Payment> { Self::done(self.req("PUT", &format!("/api/payments/{}", p.id)).send_json(p)) }
    fn act(&self, p: &Payment, action: Action) -> Result<Payment> {
        Self::done(self.req("POST", &format!("/api/payments/{}/action", p.id)).send_json(ActionRequest { action, note: String::new(), version: p.version, seen: None, rate: None }))
    }
    fn upload(&self, id: &str, kind: EvidenceKind, jpg: &[u8]) -> Result<Payment> {
        Self::done(self.req("PUT", &format!("/api/payments/{id}/evidence/{}/{}", kind.code(), uuid::Uuid::new_v4())).send_bytes(jpg))
    }
}

type Images = Vec<(EvidenceKind, Vec<u8>)>;

/// 先全部读取并压缩，有一张不行就不动服务器上的数据。
fn images(list: &[(EvidenceKind, &[String])]) -> Result<Images> {
    list.iter().flat_map(|(k, fs)| fs.iter().map(move |f| (*k, f)))
        .map(|(k, f)| Ok((k, std::fs::read(f).map_err(Into::into).and_then(|b| evidence::compress(&b)).with_context(|| format!("图片 {f}"))?))).collect()
}

fn run(args: &[&str]) -> Result<Value> {
    let verify = "把每个标题逐字与商品页核对，再把全部内容列给队员确认。队员同意后才能 submit";
    match args {
        ["whoami"] => { let (me, _) = Api::open()?.mine()?; Ok(json!({"name": me.name, "email": me.email, "abbr": me.abbr})) }
        ["categories"] => Ok(json!({"categories": Api::open()?.categories()?.iter().map(|c| json!({"id": c.id, "name": c.name})).collect::<Vec<_>>()})),
        ["check", f] => {
            let (p, problems, ev) = parse(&read(f)?)?;
            images(&[(EvidenceKind::Delivered, &ev.delivered), (EvidenceKind::Payment, &ev.payment), (EvidenceKind::Photo, &ev.photo)])?;
            Ok(json!({"ready": problems.is_empty(), "problems": problems, "suggestions": p.suggestions(), "total": p.total().to_string(), "titles": p.products.iter().map(|x| &x.title).collect::<Vec<_>>(), "title_rule": TITLE_RULE}))
        }
        [cmd @ ("create" | "update"), rest @ ..] => {
            let (old, f, dup) = match (*cmd, rest) {
                ("create", [f]) => (None, *f, false),
                ("create", [f, "--allow-duplicate"] | ["--allow-duplicate", f]) => (None, *f, true),
                ("update", [id, f]) => (Some(*id), *f, true),
                _ => bail!("用法：create <文件> [--allow-duplicate] 或 update <id> <文件>"),
            };
            let (mut p, problems, ev) = parse(&read(f)?)?;
            ensure!(problems.is_empty(), "没有保存，请先解决：\n{}", problems.join("\n"));
            ensure!(old.is_some() || !p.purchase_approved, BUY_FIRST);
            let imgs = images(&[(EvidenceKind::Delivered, &ev.delivered), (EvidenceKind::Payment, &ev.payment), (EvidenceKind::Photo, &ev.photo)])?;
            let api = Api::open()?;
            if let Some(want) = &p.category {
                let all = api.categories()?;
                let Some(c) = all.iter().find(|c| c.id == *want || c.name == *want) else { bail!("没有“{want}”这个领域，可选：{}", all.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join("、")) };
                p.category = Some(c.id.clone());
            }
            if let Some(id) = old {
                let mut cur = api.find(id)?;
                ensure!(!p.purchase_approved || cur.purchase_approved, BUY_FIRST);
                ensure!(!cur.purchase_approved || !p.before_purchase(), "这笔采购已获批，请填写实际的 date、pay_method、运费和优惠");
                let date = if p.before_purchase() { cur.txn_date } else { p.txn_date };
                cur.copy_editable_from(&p);
                cur.txn_date = date;
                p = cur;
            } else if !dup {
                use sha2::{Digest, Sha256};
                let shots: Vec<_> = imgs.iter().filter(|x| x.0 == EvidenceKind::Payment).map(|x| (p.id.clone(), Sha256::digest(&x.1).iter().map(|b| format!("{b:02x}")).collect())).collect();
                if let Some((x, why)) = api.mine()?.1.iter().find_map(|x| p.similar(x, &shots).map(|why| (x, why))) {
                    bail!("已有一笔申请（{}，{}）可能重复：{why}。确实是另一笔时加 --allow-duplicate", x.code().unwrap_or_else(|| x.id.clone()), x.title());
                }
            }
            let mut p = api.save(&p)?;
            for (k, jpg) in imgs {
                p = api.upload(&p.id, k, &jpg).with_context(|| format!("内容已保存（id {}），但“{}”没有上传成功，请用 evidence 命令补传", p.id, k.label()))?;
            }
            Ok(json!({"payment": view(&p), "next": verify}))
        }
        ["evidence", id, kind, files @ ..] if !files.is_empty() => {
            let kind: EvidenceKind = kind.parse().map_err(|_| anyhow!("凭证类型须为 delivered、payment 或 photo"))?;
            let files: Vec<String> = files.iter().map(|s| s.to_string()).collect();
            let imgs = images(&[(kind, &files)])?;
            let api = Api::open()?;
            let mut p = api.find(id)?;
            for (k, jpg) in imgs { p = api.upload(&p.id, k, &jpg)?; }
            Ok(json!({"payment": view(&p)}))
        }
        ["submit", id, rest @ ..] => {
            let api = Api::open()?;
            let p = api.find(id)?;
            let ["--confirm-total", t] = rest else { bail!("请先让队员核对标题和金额，同意后运行：submit {id} --confirm-total {}", p.total()) };
            let t: Decimal = t.parse().context("合计金额格式不正确")?;
            ensure!(t == p.total(), "合计不符：申请内是 {}，你填的是 {t}。请重新与队员核对", p.total());
            let p = api.act(&p, Action::Submit)?;
            let next = match p.status {
                Status::AwaitingEvidence => "已取得编号。用 evidence 补齐凭证后再 submit 一次",
                Status::Submitted => "等待财务批准采购。批准并付款后，用 update 填写实际的日期、付款方式、实付、运费和优惠，再用 evidence 补凭证并 submit",
                _ => "等待财务最终审核",
            };
            Ok(json!({"payment": view(&p), "next": next}))
        }
        ["withdraw", id] => { let api = Api::open()?; let p = api.act(&api.find(id)?, Action::Withdraw)?; Ok(json!({"payment": view(&p)})) }
        ["delete", id] => { let api = Api::open()?; let p = api.find(id)?; Api::done::<()>(api.req("DELETE", &format!("/api/payments/{}", p.id)).call())?; Ok(json!({"deleted": p.id})) }
        ["show", id] => Ok(json!({"payment": view(&Api::open()?.find(id)?)})),
        ["list"] => Ok(json!({"payments": Api::open()?.mine()?.1.iter().map(|p| json!({"id": p.id, "code": p.code(), "status": p.stage().code(), "status_label": p.stage().label(), "date": p.txn_date,
            "title": p.title(), "currency": p.currency, "total": p.total().to_string(), "missing_evidence": missing(p)})).collect::<Vec<_>>()})),
        ["bom", f, rest @ ..] => {
            let n: u32 = match rest { [] => 1, [n] => n.parse().context("套数必须是整数")?, _ => bail!("用法：bom <文件> [套数]") };
            let name = Path::new(f).file_name().unwrap_or_default().to_string_lossy();
            let b = bom::parse(&name, &std::fs::read(f).with_context(|| format!("无法读取 {f}"))?)?;
            let p = bom::to_product(&name, &b, n);
            let skus: Vec<_> = p.skus.iter().map(|s| json!({"specs": s.specs.iter().filter(|x| !x.value.is_empty()).collect::<Vec<_>>(), "qty": s.qty, "paid": s.paid(), "url": s.url})).collect();
            Ok(json!({"products": [{"title": p.title, "title_verbatim": true, "url": p.url, "skus": skus}], "warnings": b.warnings.iter().map(|w| w.to_string()).collect::<Vec<_>>(),
                "missing_prices": b.rows.iter().filter(|r| r.unit_price.is_none()).count(), "next": "paid 是按表中单价算出的，要与订单的实付核对；为 null 的按订单补上，不能估算"}))
        }
        ["rate", d, c] => {
            let d: NaiveDate = d.parse().context("日期格式为 YYYY-MM-DD")?;
            let c: Currency = c.parse().map_err(|e: String| anyhow!(e))?;
            Ok(json!({"rate": Api::open()?.get::<RateInfo>(&format!("/api/fx?date={d}&currency={}", c.code()))?}))
        }
        _ => bail!("未知命令或参数不完整。运行 guide 查看说明"),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a[..] {
        [] | ["guide" | "help" | "--help" | "-h"] => return println!("{}", include_str!("guide.md").replace("@TEMPLATE@", TEMPLATE.trim())),
        ["template"] => return println!("{}", TEMPLATE.trim()),
        ["--version"] => return println!("{}", env!("CARGO_PKG_VERSION")),
        _ => {}
    }
    let (v, code) = match run(&a) {
        Ok(mut v) => { v["ok"] = true.into(); (v, 0) }
        Err(e) => (json!({"ok": false, "error": format!("{e:#}")}), 1),
    };
    println!("{}", serde_json::to_string_pretty(&v).unwrap());
    std::process::exit(code);
}

#[cfg(test)]
mod tests {
    use super::*;
    fn with(f: impl Fn(&mut Value)) -> Vec<String> {
        let mut v: Value = serde_json::from_str(TEMPLATE).unwrap();
        f(&mut v);
        parse(&v.to_string()).unwrap().1
    }
    #[test]
    fn template_is_valid_and_title_untouched() {
        let (p, bad, _) = parse(TEMPLATE).unwrap();
        assert!(bad.is_empty(), "{bad:?}");
        let odd = "【正品】 DJI　M2006  P36 直流无刷，(含税)!!  新款～";
        let mut v: Value = serde_json::from_str(TEMPLATE).unwrap();
        v["products"][0]["title"] = odd.into();
        assert_eq!(parse(&v.to_string()).unwrap().0.products[0].title, odd);
        assert_eq!(p.total().to_string(), "20.50");
    }
    #[test]
    fn purchase_leaves_out_payment_details() {
        let mut v: Value = serde_json::from_str(TEMPLATE).unwrap();
        v["kind"] = "purchase".into();
        for k in ["date", "pay_method", "delivery_fee", "adjustment", "evidence"] { v.as_object_mut().unwrap().remove(k); }
        v["expected_total"] = "12.50".into();
        let (p, bad, _) = parse(&v.to_string()).unwrap();
        assert!(bad.is_empty() && p.before_purchase() && view(&p)["missing_evidence"] == json!([]), "{bad:?}");
        v["pay_method"] = "alipay".into();
        assert!(parse(&v.to_string()).unwrap().1[0].contains("获批前"));
        v["date"] = "2026-12-17".into();
        let (p, bad, _) = parse(&v.to_string()).unwrap();
        assert!(bad.is_empty() && p.purchase_approved, "获批后用 update 填写：{bad:?}");
        assert!(with(|v| { v.as_object_mut().unwrap().remove("date"); })[0].contains("date"), "报销仍必须填日期");
    }
    #[test]
    fn rejects_unconfirmed_or_truncated_titles_and_wrong_totals() {
        assert!(with(|v| { v["products"][0].as_object_mut().unwrap().remove("title_verbatim"); })[0].contains("逐字"));
        assert!(with(|v| v["products"][0]["title"] = "304不锈钢内六角螺…".into())[0].contains("省略号"));
        assert!(with(|v| v["products"][0]["title"] = "a\nb".into())[0].contains("换行"));
        assert!(with(|v| v["expected_total"] = "12.50".into())[0].contains("相差 8.00"));
        assert!(parse(r#"{"typo":1}"#).is_err());
    }
}
